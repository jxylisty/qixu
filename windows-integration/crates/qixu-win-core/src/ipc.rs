#[cfg(not(windows))]
use crate::error::CoreError;
use crate::error::CoreResult;
use crate::path::LaunchSource;
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub const PROTOCOL_VERSION: u32 = 1;
const MAX_MESSAGE_BYTES: usize = 8192;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchAction {
    OpenPath,
    FocusDefault,
    Ping,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherMessage {
    pub protocol_version: u32,
    pub action: LaunchAction,
    pub source: LaunchSource,
    pub path: Option<String>,
    pub raw_args: Vec<String>,
    pub timestamp_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopResponse {
    pub protocol_version: u32,
    pub ok: bool,
    pub pid: Option<u32>,
    pub message: Option<String>,
}

fn current_user_suffix() -> String {
    // Note: During desktop integration, Astra can upgrade this suffix to the
    // Windows User SID string via ConvertSidToStringSidW for stricter isolation.
    let raw = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "default".into());
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

pub fn pipe_name_for_current_user() -> String {
    format!(r"\\.\pipe\qixu-desktop-ipc-{}", current_user_suffix())
}

pub fn startup_mutex_name_for_current_user() -> String {
    format!(r"Local\QixuLauncherStartLock-{}", current_user_suffix())
}

pub fn lock_integration() -> CoreResult<StartupLock> {
    StartupLock::acquire(
        &format!(r"Local\QixuIntegration-{}", current_user_suffix()),
        3000,
    )
}

pub fn desktop_mutex_name_for_current_user() -> String {
    format!(r"Local\QixuDesktopInstance-{}", current_user_suffix())
}

pub fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn allow_desktop_foreground(pid: u32) {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn AllowSetForegroundWindow(dw_process_id: u32) -> i32;
        }
        unsafe {
            let _ = AllowSetForegroundWindow(pid);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
    }
}

pub fn send_pipe_message(
    pipe_name: &str,
    msg: &LauncherMessage,
    timeout_ms: u32,
) -> CoreResult<DesktopResponse> {
    #[cfg(windows)]
    {
        win_impl::send_pipe_message(pipe_name, msg, timeout_ms)
    }
    #[cfg(not(windows))]
    {
        let _ = (pipe_name, msg, timeout_ms);
        Err(CoreError::UnsupportedPlatform)
    }
}

/// Runs a blocking per-user Windows Named Pipe server on the calling thread.
pub fn run_pipe_server<F>(pipe_name: &str, stop: Arc<AtomicBool>, handler: F) -> CoreResult<()>
where
    F: FnMut(LauncherMessage) -> DesktopResponse,
{
    #[cfg(windows)]
    {
        win_impl::run_pipe_server(pipe_name, stop, handler)
    }
    #[cfg(not(windows))]
    {
        let _ = (pipe_name, stop, handler);
        Err(CoreError::UnsupportedPlatform)
    }
}

/// Sends a lightweight `Ping` to unblock a waiting `ConnectNamedPipe` during shutdown.
pub fn wake_pipe_server(pipe_name: &str) {
    let ping = LauncherMessage {
        protocol_version: PROTOCOL_VERSION,
        action: LaunchAction::Ping,
        source: LaunchSource::Direct,
        path: None,
        raw_args: Vec::new(),
        timestamp_unix: unix_now_secs(),
    };
    let _ = send_pipe_message(pipe_name, &ping, 150);
}

/// RAII single-instance startup lock backed by a per-user Windows named mutex.
/// Prevents multiple `qixu-launcher.exe` processes from racing to cold-start `Qixu.exe`.
pub struct StartupLock {
    #[cfg(windows)]
    handle: isize,
    #[cfg(windows)]
    acquired: bool,
}

impl StartupLock {
    pub fn acquire(mutex_name: &str, timeout_ms: u32) -> CoreResult<Self> {
        #[cfg(windows)]
        {
            win_impl::acquire_mutex(mutex_name, timeout_ms)
        }
        #[cfg(not(windows))]
        {
            let _ = (mutex_name, timeout_ms);
            Err(CoreError::UnsupportedPlatform)
        }
    }
}

#[cfg(windows)]
impl Drop for StartupLock {
    fn drop(&mut self) {
        if self.acquired && self.handle != 0 {
            unsafe {
                let _ = win_impl::ReleaseMutex(self.handle);
            }
        }
        if self.handle != 0 {
            unsafe {
                let _ = win_impl::CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(windows)]
mod win_impl {
    use super::{DesktopResponse, LauncherMessage, StartupLock, MAX_MESSAGE_BYTES};
    use crate::error::{CoreError, CoreResult};
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const INVALID_HANDLE_VALUE: isize = -1;
    const ERROR_PIPE_BUSY: u32 = 231;
    const ERROR_PIPE_CONNECTED: u32 = 535;
    const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    const PIPE_WAIT: u32 = 0x0000_0000;
    const PIPE_UNLIMITED_INSTANCES: u32 = 255;
    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const WAIT_ABANDONED: u32 = 0x0000_0080;
    const ERROR_NO_DATA: u32 = 232;
    const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
    const PIPE_NOWAIT: u32 = 0x0000_0001;
    const SDDL_REVISION_1: u32 = 1;

    #[repr(C)]
    struct SecurityAttributes {
        length: u32,
        descriptor: *mut c_void,
        inherit: i32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateNamedPipeW(
            lp_name: *const u16,
            dw_open_mode: u32,
            dw_pipe_mode: u32,
            n_max_instances: u32,
            n_out_buffer_size: u32,
            n_in_buffer_size: u32,
            n_default_time_out: u32,
            lp_security_attributes: *mut c_void,
        ) -> isize;
        fn ConnectNamedPipe(h_named_pipe: isize, lp_overlapped: *mut c_void) -> i32;
        fn DisconnectNamedPipe(h_named_pipe: isize) -> i32;
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *mut c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: isize,
        ) -> isize;
        fn WaitNamedPipeW(lp_named_pipe_name: *const u16, n_time_out: u32) -> i32;
        fn WriteFile(
            h_file: isize,
            lp_buffer: *const u8,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn ReadFile(
            h_file: isize,
            lp_buffer: *mut u8,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn CreateMutexW(
            lp_mutex_attributes: *mut c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> isize;
        fn WaitForSingleObject(h_handle: isize, dw_milliseconds: u32) -> u32;
        pub(super) fn ReleaseMutex(h_mutex: isize) -> i32;
        pub(super) fn CloseHandle(h_object: isize) -> i32;
        fn GetLastError() -> u32;
        fn SetNamedPipeHandleState(
            pipe: isize,
            mode: *const u32,
            max_collection_count: *const u32,
            collect_data_timeout: *const u32,
        ) -> i32;
        fn Sleep(milliseconds: u32);
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl: *const u16,
            revision: u32,
            descriptor: *mut *mut c_void,
            size: *mut u32,
        ) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    struct PipeHandle(isize);
    impl Drop for PipeHandle {
        fn drop(&mut self) {
            if self.0 != 0 && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    pub fn send_pipe_message(
        pipe_name: &str,
        msg: &LauncherMessage,
        timeout_ms: u32,
    ) -> CoreResult<DesktopResponse> {
        let wide = to_wide(pipe_name);
        let mut handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                0,
            )
        };

        if handle == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_BUSY {
                let ok = unsafe { WaitNamedPipeW(wide.as_ptr(), timeout_ms) };
                if ok != 0 {
                    handle = unsafe {
                        CreateFileW(
                            wide.as_ptr(),
                            GENERIC_READ | GENERIC_WRITE,
                            0,
                            std::ptr::null_mut(),
                            OPEN_EXISTING,
                            0,
                            0,
                        )
                    };
                }
            }
        }

        if handle == INVALID_HANDLE_VALUE || handle == 0 {
            return Err(CoreError::Ipc(format!(
                "无法连接主程序 IPC 管道 ({})",
                std::io::Error::last_os_error()
            )));
        }

        let _guard = PipeHandle(handle);
        let mode = PIPE_READMODE_BYTE | PIPE_NOWAIT;
        unsafe {
            if SetNamedPipeHandleState(handle, &mode, std::ptr::null(), std::ptr::null()) == 0 {
                return Err(CoreError::Ipc("无法设置管道模式".into()));
            }
        }
        let mut payload = serde_json::to_vec(msg)?;
        if payload.len() + 1 > MAX_MESSAGE_BYTES {
            return Err(CoreError::Ipc("IPC 消息超过长度限制".into()));
        }
        payload.push(b'\n');

        let mut written: u32 = 0;
        let write_ok = unsafe {
            WriteFile(
                handle,
                payload.as_ptr(),
                payload.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if write_ok == 0 || written as usize != payload.len() {
            return Err(CoreError::Ipc(format!(
                "写入 IPC 消息失败 ({})",
                std::io::Error::last_os_error()
            )));
        }

        let started = std::time::Instant::now();
        let mut buf = Vec::with_capacity(256);
        let mut chunk = [0u8; 512];
        loop {
            let mut read: u32 = 0;
            let ok = unsafe {
                ReadFile(
                    handle,
                    chunk.as_mut_ptr(),
                    chunk.len() as u32,
                    &mut read,
                    std::ptr::null_mut(),
                )
            };
            if ok != 0 && read > 0 {
                if let Some(end) = chunk[..read as usize].iter().position(|b| *b == b'\n') {
                    if buf.len() + end > 4096 {
                        return Err(CoreError::Ipc("IPC 响应超过长度限制".into()));
                    }
                    buf.extend_from_slice(&chunk[..end]);
                    return Ok(serde_json::from_slice(&buf)?);
                }
                if buf.len() + read as usize > 4096 {
                    return Err(CoreError::Ipc("IPC 响应超过长度限制".into()));
                }
                buf.extend_from_slice(&chunk[..read as usize]);
            } else {
                let err = unsafe { GetLastError() };
                if err != ERROR_NO_DATA {
                    return Err(CoreError::Ipc(format!(
                        "读取主程序 IPC 响应失败 ({})",
                        std::io::Error::last_os_error()
                    )));
                }
                if started.elapsed().as_millis() >= timeout_ms as u128 {
                    return Err(CoreError::Ipc("等待 IPC 响应超时".into()));
                }
                unsafe {
                    Sleep(10);
                }
            }
        }
    }

    pub fn acquire_mutex(mutex_name: &str, timeout_ms: u32) -> CoreResult<StartupLock> {
        let wide = to_wide(mutex_name);
        let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, wide.as_ptr()) };
        if handle == 0 {
            return Err(CoreError::Ipc(format!(
                "创建启动互斥锁失败 ({})",
                std::io::Error::last_os_error()
            )));
        }

        let wait_res = unsafe { WaitForSingleObject(handle, timeout_ms) };
        if wait_res == WAIT_OBJECT_0 || wait_res == WAIT_ABANDONED {
            Ok(StartupLock {
                handle,
                acquired: true,
            })
        } else {
            unsafe {
                let _ = CloseHandle(handle);
            }
            Err(CoreError::Ipc(format!(
                "等待启动互斥锁超时 (code={wait_res})"
            )))
        }
    }

    pub fn run_pipe_server<F>(
        pipe_name: &str,
        stop: Arc<AtomicBool>,
        mut handler: F,
    ) -> CoreResult<()>
    where
        F: FnMut(LauncherMessage) -> DesktopResponse,
    {
        let wide = to_wide(pipe_name);
        while !stop.load(Ordering::Relaxed) {
            let sddl = to_wide("D:P(A;;GA;;;OW)");
            let mut descriptor: *mut c_void = std::ptr::null_mut();
            if unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return Err(CoreError::Ipc("无法创建本用户 IPC 安全描述符".into()));
            }
            let mut security = SecurityAttributes {
                length: std::mem::size_of::<SecurityAttributes>() as u32,
                descriptor,
                inherit: 0,
            };
            let pipe = unsafe {
                CreateNamedPipeW(
                    wide.as_ptr(),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | 0x8, // PIPE_REJECT_REMOTE_CLIENTS
                    PIPE_UNLIMITED_INSTANCES,
                    4096,
                    4096,
                    0,
                    &mut security as *mut _ as *mut c_void,
                )
            };
            unsafe {
                let _ = LocalFree(descriptor);
            }
            if pipe == INVALID_HANDLE_VALUE || pipe == 0 {
                return Err(CoreError::Ipc(format!(
                    "CreateNamedPipeW 失败 ({})",
                    std::io::Error::last_os_error()
                )));
            }

            let connected = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) };
            let err = unsafe { GetLastError() };
            if connected == 0 && err != ERROR_PIPE_CONNECTED {
                unsafe {
                    let _ = CloseHandle(pipe);
                }
                continue;
            }

            if stop.load(Ordering::Relaxed) {
                unsafe {
                    let _ = DisconnectNamedPipe(pipe);
                    let _ = CloseHandle(pipe);
                }
                break;
            }

            let mode = PIPE_READMODE_BYTE | PIPE_NOWAIT;
            if unsafe { SetNamedPipeHandleState(pipe, &mode, std::ptr::null(), std::ptr::null()) }
                == 0
            {
                unsafe {
                    CloseHandle(pipe);
                }
                continue;
            }
            let started = std::time::Instant::now();
            let mut buf = Vec::with_capacity(1024);
            let mut chunk = [0u8; 1024];
            let mut complete = false;
            while buf.len() < MAX_MESSAGE_BYTES {
                let mut read: u32 = 0;
                let read_ok = unsafe {
                    ReadFile(
                        pipe,
                        chunk.as_mut_ptr(),
                        chunk.len() as u32,
                        &mut read,
                        std::ptr::null_mut(),
                    )
                };
                if read_ok == 0 || read == 0 {
                    if unsafe { GetLastError() } == ERROR_NO_DATA
                        && started.elapsed().as_millis() < 1200
                        && !stop.load(Ordering::Relaxed)
                    {
                        unsafe { Sleep(5) };
                        continue;
                    }
                    break;
                }
                if let Some(end) = chunk[..read as usize].iter().position(|b| *b == b'\n') {
                    let remaining = MAX_MESSAGE_BYTES.saturating_sub(buf.len());
                    buf.extend_from_slice(&chunk[..end.min(remaining)]);
                    complete = true;
                    break;
                }
                buf.extend_from_slice(&chunk[..read as usize]);
            }

            if !buf.is_empty() {
                let parsed = if !complete {
                    Err("IPC 消息缺少结束符或超过长度限制".to_string())
                } else {
                    serde_json::from_slice::<LauncherMessage>(&buf).map_err(|e| e.to_string())
                };
                let resp = match parsed {
                    Ok(msg)
                        if msg.protocol_version == super::PROTOCOL_VERSION
                            && msg.path.as_ref().map_or(true, |p| p.len() <= 32768)
                            && msg.raw_args.iter().all(|a| a.len() <= 32768)
                            && msg.raw_args.len() <= 128 =>
                    {
                        handler(msg)
                    }
                    Ok(_) => DesktopResponse {
                        protocol_version: super::PROTOCOL_VERSION,
                        ok: false,
                        pid: Some(std::process::id()),
                        message: Some("IPC 协议版本或字段长度无效".into()),
                    },
                    Err(e) => DesktopResponse {
                        protocol_version: super::PROTOCOL_VERSION,
                        ok: false,
                        pid: Some(std::process::id()),
                        message: Some(format!("无效 IPC 消息: {e}")),
                    },
                };
                if let Ok(mut out) = serde_json::to_vec(&resp) {
                    out.push(b'\n');
                    let mut written: u32 = 0;
                    unsafe {
                        let _ = WriteFile(
                            pipe,
                            out.as_ptr(),
                            out.len() as u32,
                            &mut written,
                            std::ptr::null_mut(),
                        );
                        // Wait for the client to drain the reply and close. Never block on FlushFileBuffers.
                        let start = std::time::Instant::now();
                        while start.elapsed().as_millis() < 400 {
                            let mut n = 0;
                            if ReadFile(pipe, chunk.as_mut_ptr(), 1, &mut n, std::ptr::null_mut())
                                != 0
                                || GetLastError() != ERROR_NO_DATA
                            {
                                break;
                            }
                            Sleep(5);
                        }
                    }
                }
            }

            unsafe {
                let _ = DisconnectNamedPipe(pipe);
                let _ = CloseHandle(pipe);
            }
        }
        Ok(())
    }
}
