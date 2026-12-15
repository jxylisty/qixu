#[cfg(not(windows))]
use crate::error::CoreError;
use crate::error::CoreResult;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedShortcut {
    pub target_path: PathBuf,
    pub arguments: String,
    pub working_dir: Option<PathBuf>,
}

pub trait ShortcutResolver {
    fn resolve(&self, lnk_path: &Path) -> CoreResult<ResolvedShortcut>;
}

/// Resolves Windows `.lnk` shell shortcuts via COM (`IShellLinkW` + `IPersistFile`).
///
/// Note for manual review / live verification:
/// Uses direct COM vtable offsets from `ShObjIdl_core.h` (`IShellLinkW`: slot 3 `GetPath`,
/// slot 8 `GetWorkingDirectory`, slot 10 `GetArguments`) and `objidl.h` (`IPersistFile`:
/// slot 5 `Load`). Confirm behavior against live Windows 10/11 `.lnk` fixtures during smoke testing.
pub struct WindowsComShortcutResolver;

impl ShortcutResolver for WindowsComShortcutResolver {
    fn resolve(&self, lnk_path: &Path) -> CoreResult<ResolvedShortcut> {
        #[cfg(windows)]
        {
            win_impl::resolve_lnk(lnk_path)
        }
        #[cfg(not(windows))]
        {
            let _ = lnk_path;
            Err(CoreError::UnsupportedPlatform)
        }
    }
}

#[cfg(windows)]
mod win_impl {
    use super::ResolvedShortcut;
    use crate::error::{CoreError, CoreResult};
    use std::ffi::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const CLSID_SHELL_LINK: Guid = Guid {
        data1: 0x0002_1401,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    const IID_ISHELL_LINK_W: Guid = Guid {
        data1: 0x0002_14F9,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    const IID_IPERSIST_FILE: Guid = Guid {
        data1: 0x0000_010B,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const STGM_READ: u32 = 0x0;
    const SLGP_RAWPATH: u32 = 0x4;
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
    }

    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init() -> CoreResult<Self> {
            let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED) };
            if hr >= 0 {
                Ok(Self {
                    should_uninit: true,
                })
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self {
                    should_uninit: false,
                })
            } else {
                Err(CoreError::ShortcutResolution(format!(
                    "CoInitializeEx failed: 0x{:08X}",
                    hr as u32
                )))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct ComPtr(*mut c_void);

    impl ComPtr {
        unsafe fn vtable(&self) -> *const *const c_void {
            *(self.0 as *const *const *const c_void)
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let vt = self.vtable();
                    let release: extern "system" fn(*mut c_void) -> u32 =
                        std::mem::transmute(*vt.add(2));
                    release(self.0);
                }
            }
        }
    }

    fn utf16_buf_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        std::ffi::OsString::from_wide(&buf[..len])
            .to_string_lossy()
            .into_owned()
    }

    pub fn resolve_lnk(lnk_path: &Path) -> CoreResult<ResolvedShortcut> {
        if !lnk_path.is_file() {
            return Err(CoreError::ShortcutResolution(format!(
                "快捷方式不存在: {}",
                lnk_path.display()
            )));
        }

        let _com = ComGuard::init()?;

        let mut shell_link_raw: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_SHELL_LINK,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ISHELL_LINK_W,
                &mut shell_link_raw,
            )
        };
        if hr < 0 || shell_link_raw.is_null() {
            return Err(CoreError::ShortcutResolution(format!(
                "CoCreateInstance(IShellLinkW) failed: 0x{:08X}",
                hr as u32
            )));
        }
        let shell_link = ComPtr(shell_link_raw);

        // Slot 0: QueryInterface(this, riid, ppvObject)
        let mut persist_raw: *mut c_void = std::ptr::null_mut();
        let hr_qi = unsafe {
            let vt = shell_link.vtable();
            let qi: extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
                std::mem::transmute(*vt.add(0));
            qi(shell_link.0, &IID_IPERSIST_FILE, &mut persist_raw)
        };
        if hr_qi < 0 || persist_raw.is_null() {
            return Err(CoreError::ShortcutResolution(format!(
                "QueryInterface(IPersistFile) failed: 0x{:08X}",
                hr_qi as u32
            )));
        }
        let persist = ComPtr(persist_raw);

        // IPersistFile::Load is slot 5
        let wide_path: Vec<u16> = lnk_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let hr_load = unsafe {
            let vt = persist.vtable();
            let load: extern "system" fn(*mut c_void, *const u16, u32) -> i32 =
                std::mem::transmute(*vt.add(5));
            load(persist.0, wide_path.as_ptr(), STGM_READ)
        };
        if hr_load < 0 {
            return Err(CoreError::ShortcutResolution(format!(
                "IPersistFile::Load failed: 0x{:08X}",
                hr_load as u32
            )));
        }

        // IShellLinkW::GetPath is slot 3
        let mut target_buf = vec![0u16; 1024];
        let hr_path = unsafe {
            let vt = shell_link.vtable();
            let get_path: extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32 =
                std::mem::transmute(*vt.add(3));
            get_path(
                shell_link.0,
                target_buf.as_mut_ptr(),
                target_buf.len() as i32,
                std::ptr::null_mut(),
                SLGP_RAWPATH,
            )
        };
        if hr_path < 0 {
            return Err(CoreError::ShortcutResolution(format!(
                "IShellLinkW::GetPath failed: 0x{:08X}",
                hr_path as u32
            )));
        }

        let target_str = utf16_buf_to_string(&target_buf);
        if target_str.is_empty() {
            return Err(CoreError::ShortcutResolution(
                "快捷方式未包含物理文件目标（可能是虚拟 Shell 对象）".into(),
            ));
        }

        // IShellLinkW::GetWorkingDirectory is slot 8
        let mut work_buf = vec![0u16; 1024];
        let hr_work = unsafe {
            let vt = shell_link.vtable();
            let get_work: extern "system" fn(*mut c_void, *mut u16, i32) -> i32 =
                std::mem::transmute(*vt.add(8));
            get_work(shell_link.0, work_buf.as_mut_ptr(), work_buf.len() as i32)
        };
        let working_dir = if hr_work >= 0 {
            let s = utf16_buf_to_string(&work_buf);
            if s.is_empty() {
                None
            } else {
                Some(PathBuf::from(s))
            }
        } else {
            None
        };

        // IShellLinkW::GetArguments is slot 10
        let mut args_buf = vec![0u16; 1024];
        let hr_args = unsafe {
            let vt = shell_link.vtable();
            let get_args: extern "system" fn(*mut c_void, *mut u16, i32) -> i32 =
                std::mem::transmute(*vt.add(10));
            get_args(shell_link.0, args_buf.as_mut_ptr(), args_buf.len() as i32)
        };
        let arguments = if hr_args >= 0 {
            utf16_buf_to_string(&args_buf)
        } else {
            String::new()
        };

        Ok(ResolvedShortcut {
            target_path: PathBuf::from(target_str),
            arguments,
            working_dir,
        })
    }
}
