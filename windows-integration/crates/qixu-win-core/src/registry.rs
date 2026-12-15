#[cfg(not(windows))]
use crate::error::CoreError;
use crate::error::CoreResult;
use crate::ledger::ManagedEntry;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Strictly scoped to `HKEY_CURRENT_USER` by design.
/// HKLM is intentionally excluded from this enum to enforce user-level isolation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum RegistryHive {
    Hkcu,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum RegValue {
    Sz(String),
    ExpandSz(String),
    Dword(u32),
    Binary(Vec<u8>),
    MultiSz(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegKeySnapshot {
    pub hive: RegistryHive,
    pub subkey: String,
    pub existed: bool,
    /// Empty string `""` represents the Windows `(Default)` value.
    pub values: BTreeMap<String, RegValue>,
}

pub trait RegistryBackend {
    fn read_key_snapshot(&self, hive: RegistryHive, subkey: &str) -> CoreResult<RegKeySnapshot>;

    fn write_values(
        &self,
        hive: RegistryHive,
        subkey: &str,
        values: &BTreeMap<String, RegValue>,
    ) -> CoreResult<()>;

    fn delete_value(&self, hive: RegistryHive, subkey: &str, name: &str) -> CoreResult<()>;

    /// Deletes `subkey` only if it exists and has neither subkeys nor values.
    /// Returns `Ok(true)` if deleted, `Ok(false)` if absent or non-empty.
    fn delete_key_if_empty(&self, hive: RegistryHive, subkey: &str) -> CoreResult<bool>;

    fn notify_shell_assoc_changed(&self);
}

pub struct HkcuRegistry;

impl RegistryBackend for HkcuRegistry {
    fn read_key_snapshot(&self, hive: RegistryHive, subkey: &str) -> CoreResult<RegKeySnapshot> {
        #[cfg(windows)]
        {
            let _ = hive;
            win_impl::read_key_snapshot(subkey)
        }
        #[cfg(not(windows))]
        {
            let _ = (hive, subkey);
            Err(CoreError::UnsupportedPlatform)
        }
    }

    fn write_values(
        &self,
        hive: RegistryHive,
        subkey: &str,
        values: &BTreeMap<String, RegValue>,
    ) -> CoreResult<()> {
        #[cfg(windows)]
        {
            let _ = hive;
            win_impl::write_values(subkey, values)
        }
        #[cfg(not(windows))]
        {
            let _ = (hive, subkey, values);
            Err(CoreError::UnsupportedPlatform)
        }
    }

    fn delete_value(&self, hive: RegistryHive, subkey: &str, name: &str) -> CoreResult<()> {
        #[cfg(windows)]
        {
            let _ = hive;
            win_impl::delete_value(subkey, name)
        }
        #[cfg(not(windows))]
        {
            let _ = (hive, subkey, name);
            Err(CoreError::UnsupportedPlatform)
        }
    }

    fn delete_key_if_empty(&self, hive: RegistryHive, subkey: &str) -> CoreResult<bool> {
        #[cfg(windows)]
        {
            let _ = hive;
            win_impl::delete_key_if_empty(subkey)
        }
        #[cfg(not(windows))]
        {
            let _ = (hive, subkey);
            Err(CoreError::UnsupportedPlatform)
        }
    }

    fn notify_shell_assoc_changed(&self) {
        #[cfg(windows)]
        {
            win_impl::notify_shell_assoc_changed();
        }
    }
}

fn escape_reg_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn format_reg_value_line(name: &str, value: &RegValue) -> String {
    let lhs = if name.is_empty() {
        "@".to_string()
    } else {
        format!("\"{}\"", escape_reg_str(name))
    };

    match value {
        RegValue::Sz(s) if s.contains(['\r', '\n', '\0']) => {
            let data = s
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join(",");
            format!("{lhs}=hex(1):{data}")
        }
        RegValue::Sz(s) => format!("{}=\"{}\"", lhs, escape_reg_str(s)),
        RegValue::Dword(d) => format!("{}=dword:{:08x}", lhs, d),
        RegValue::ExpandSz(s) => {
            let mut bytes = Vec::new();
            for unit in s.encode_utf16().chain(std::iter::once(0)) {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            let hex_list = bytes
                .iter()
                .map(|b| format!("{:02x}", b))
                .collect::<Vec<_>>()
                .join(",");
            format!("{}=hex(2):{}", lhs, hex_list)
        }
        RegValue::Binary(bytes) => {
            let hex_list = bytes
                .iter()
                .map(|b| format!("{:02x}", b))
                .collect::<Vec<_>>()
                .join(",");
            format!("{}=hex:{}", lhs, hex_list)
        }
        RegValue::MultiSz(items) => {
            let mut bytes = Vec::new();
            for item in items {
                for unit in item.encode_utf16().chain(std::iter::once(0)) {
                    bytes.extend_from_slice(&unit.to_le_bytes());
                }
            }
            bytes.extend_from_slice(&0u16.to_le_bytes());
            let hex_list = bytes
                .iter()
                .map(|b| format!("{:02x}", b))
                .collect::<Vec<_>>()
                .join(",");
            format!("{}=hex(7):{}", lhs, hex_list)
        }
    }
}

/// Generates a standalone `Windows Registry Editor Version 5.00` `.reg` script
/// that restores or removes all Qixu-managed HKCU entries recorded in the ledger.
pub fn export_restore_reg_script(entries: &[ManagedEntry]) -> String {
    let mut out = String::from("Windows Registry Editor Version 5.00\r\n");
    out.push_str("; Qixu Windows Integration - Emergency Restore Script\r\n");
    out.push_str("; Manual restore only. Review current values first; this file cannot check ownership.\r\n\r\n");

    // Process in reverse creation order so child keys are removed before parent keys.
    for entry in entries.iter().rev() {
        let full_key = format!("HKEY_CURRENT_USER\\{}", entry.subkey);
        if !entry.existed_before {
            // Remove only values Qixu wrote. A key-level delete could erase
            // values another application added after takeover was installed.
            out.push_str(&format!("[{}]\r\n", full_key));
            for name in entry.written_values.keys() {
                if name.is_empty() {
                    out.push_str("@=-\r\n");
                } else {
                    out.push_str(&format!("\"{}\"=-\r\n", escape_reg_str(name)));
                }
            }
            out.push_str("\r\n");
            continue;
        }

        out.push_str(&format!("[{}]\r\n", full_key));
        for (name, val) in &entry.original_values {
            out.push_str(&format_reg_value_line(name, val));
            out.push_str("\r\n");
        }
        for name in entry.written_values.keys() {
            if !entry.original_values.contains_key(name) {
                if name.is_empty() {
                    out.push_str("@=-\r\n");
                } else {
                    out.push_str(&format!("\"{}\"=-\r\n", escape_reg_str(name)));
                }
            }
        }
        out.push_str("\r\n");
    }

    out
}

pub fn reg_file_bytes(script: &str) -> Vec<u8> {
    std::iter::once(0xfeffu16)
        .chain(script.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(windows)]
mod win_impl {
    use super::{RegKeySnapshot, RegValue, RegistryHive};
    use crate::error::{CoreError, CoreResult};
    use std::collections::BTreeMap;
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const KEY_READ: u32 = 0x0002_0019;
    const KEY_WRITE: u32 = 0x0002_0006;
    const REG_OPTION_NON_VOLATILE: u32 = 0;

    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;
    const REG_BINARY: u32 = 3;
    const REG_DWORD: u32 = 4;
    const REG_MULTI_SZ: u32 = 7;

    const ERROR_SUCCESS: i32 = 0;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_NO_MORE_ITEMS: i32 = 259;

    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    const SHCNF_IDLIST: u32 = 0x0000;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            h_key: isize,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut isize,
        ) -> i32;
        fn RegCreateKeyExW(
            h_key: isize,
            lp_sub_key: *const u16,
            reserved: u32,
            lp_class: *mut u16,
            dw_options: u32,
            sam_desired: u32,
            lp_security_attributes: *mut c_void,
            phk_result: *mut isize,
            lpdw_disposition: *mut u32,
        ) -> i32;
        fn RegQueryInfoKeyW(
            h_key: isize,
            lp_class: *mut u16,
            lpcch_class: *mut u32,
            lp_reserved: *mut u32,
            lpc_sub_keys: *mut u32,
            lpcb_max_sub_key_len: *mut u32,
            lpcb_max_class_len: *mut u32,
            lpc_values: *mut u32,
            lpcb_max_value_name_len: *mut u32,
            lpcb_max_value_len: *mut u32,
            lpcb_security_descriptor: *mut u32,
            lpft_last_write_time: *mut c_void,
        ) -> i32;
        fn RegEnumValueW(
            h_key: isize,
            dw_index: u32,
            lp_value_name: *mut u16,
            lpcch_value_name: *mut u32,
            lp_reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            h_key: isize,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(h_key: isize, lp_value_name: *const u16) -> i32;
        fn RegDeleteKeyW(h_key: isize, lp_sub_key: *const u16) -> i32;
        fn RegCloseKey(h_key: isize) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHChangeNotify(
            w_event_id: i32,
            u_flags: u32,
            dw_item1: *const c_void,
            dw_item2: *const c_void,
        );
    }

    struct HkeyGuard(isize);
    impl Drop for HkeyGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn decode_utf16_bytes(bytes: &[u8]) -> String {
        let mut units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        std::ffi::OsString::from_wide(&units)
            .to_string_lossy()
            .into_owned()
    }

    fn decode_multi_sz_bytes(bytes: &[u8]) -> Vec<String> {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        units
            .split(|&u| u == 0)
            .filter(|slice| !slice.is_empty())
            .map(|slice| {
                std::ffi::OsString::from_wide(slice)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    pub fn read_key_snapshot(subkey: &str) -> CoreResult<RegKeySnapshot> {
        let wide_subkey = to_wide(subkey);
        let mut hkey: isize = 0;
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide_subkey.as_ptr(),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(RegKeySnapshot {
                hive: RegistryHive::Hkcu,
                subkey: subkey.to_string(),
                existed: false,
                values: BTreeMap::new(),
            });
        }
        if status != ERROR_SUCCESS {
            return Err(CoreError::Registry(format!(
                "RegOpenKeyExW({subkey}) 失败: error={status}"
            )));
        }
        let _guard = HkeyGuard(hkey);

        let mut values = BTreeMap::new();
        let mut index: u32 = 0;
        loop {
            let mut name_buf = vec![0u16; 512];
            let mut name_len = name_buf.len() as u32;
            let mut value_type: u32 = 0;
            let mut data_len: u32 = 0;

            let probe = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    &mut value_type,
                    std::ptr::null_mut(),
                    &mut data_len,
                )
            };
            if probe == ERROR_NO_MORE_ITEMS {
                break;
            }
            if probe != ERROR_SUCCESS {
                return Err(CoreError::Registry(format!(
                    "RegEnumValueW({subkey}, idx={index}) 失败: error={probe}"
                )));
            }

            let mut data_buf = vec![0u8; data_len as usize];
            name_len = name_buf.len() as u32;
            let read = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    &mut value_type,
                    data_buf.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if read != ERROR_SUCCESS {
                return Err(CoreError::Registry(format!(
                    "RegEnumValueW data({subkey}, idx={index}) 失败: error={read}"
                )));
            }

            let name = std::ffi::OsString::from_wide(&name_buf[..name_len as usize])
                .to_string_lossy()
                .into_owned();
            data_buf.truncate(data_len as usize);

            let val = match value_type {
                REG_SZ => RegValue::Sz(decode_utf16_bytes(&data_buf)),
                REG_EXPAND_SZ => RegValue::ExpandSz(decode_utf16_bytes(&data_buf)),
                REG_DWORD if data_buf.len() >= 4 => RegValue::Dword(u32::from_le_bytes([
                    data_buf[0],
                    data_buf[1],
                    data_buf[2],
                    data_buf[3],
                ])),
                REG_MULTI_SZ => RegValue::MultiSz(decode_multi_sz_bytes(&data_buf)),
                _ => RegValue::Binary(data_buf),
            };
            values.insert(name, val);
            index += 1;
        }

        Ok(RegKeySnapshot {
            hive: RegistryHive::Hkcu,
            subkey: subkey.to_string(),
            existed: true,
            values,
        })
    }

    pub fn write_values(subkey: &str, values: &BTreeMap<String, RegValue>) -> CoreResult<()> {
        let wide_subkey = to_wide(subkey);
        let mut hkey: isize = 0;
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide_subkey.as_ptr(),
                0,
                std::ptr::null_mut(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                std::ptr::null_mut(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(CoreError::Registry(format!(
                "RegCreateKeyExW({subkey}) 失败: error={status}"
            )));
        }
        let _guard = HkeyGuard(hkey);

        for (name, val) in values {
            let wide_name = to_wide(name);
            let name_ptr = if name.is_empty() {
                std::ptr::null()
            } else {
                wide_name.as_ptr()
            };

            let (reg_type, bytes): (u32, Vec<u8>) = match val {
                RegValue::Sz(s) => {
                    let mut out = Vec::new();
                    for unit in s.encode_utf16().chain(std::iter::once(0)) {
                        out.extend_from_slice(&unit.to_le_bytes());
                    }
                    (REG_SZ, out)
                }
                RegValue::ExpandSz(s) => {
                    let mut out = Vec::new();
                    for unit in s.encode_utf16().chain(std::iter::once(0)) {
                        out.extend_from_slice(&unit.to_le_bytes());
                    }
                    (REG_EXPAND_SZ, out)
                }
                RegValue::Dword(d) => (REG_DWORD, d.to_le_bytes().to_vec()),
                RegValue::Binary(b) => (REG_BINARY, b.clone()),
                RegValue::MultiSz(items) => {
                    let mut out = Vec::new();
                    for item in items {
                        for unit in item.encode_utf16().chain(std::iter::once(0)) {
                            out.extend_from_slice(&unit.to_le_bytes());
                        }
                    }
                    out.extend_from_slice(&0u16.to_le_bytes());
                    (REG_MULTI_SZ, out)
                }
            };

            let set_status = unsafe {
                RegSetValueExW(
                    hkey,
                    name_ptr,
                    0,
                    reg_type,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                )
            };
            if set_status != ERROR_SUCCESS {
                return Err(CoreError::Registry(format!(
                    "RegSetValueExW({subkey}, {name}) 失败: error={set_status}"
                )));
            }
        }

        Ok(())
    }

    pub fn delete_value(subkey: &str, name: &str) -> CoreResult<()> {
        let wide_subkey = to_wide(subkey);
        let mut hkey: isize = 0;
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide_subkey.as_ptr(),
                0,
                KEY_WRITE,
                &mut hkey,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if status != ERROR_SUCCESS {
            return Err(CoreError::Registry(format!(
                "RegOpenKeyExW({subkey}) 失败: error={status}"
            )));
        }
        let _guard = HkeyGuard(hkey);

        let wide_name = to_wide(name);
        let name_ptr = if name.is_empty() {
            std::ptr::null()
        } else {
            wide_name.as_ptr()
        };
        let del_status = unsafe { RegDeleteValueW(hkey, name_ptr) };
        if del_status != ERROR_SUCCESS && del_status != ERROR_FILE_NOT_FOUND {
            return Err(CoreError::Registry(format!(
                "RegDeleteValueW({subkey}, {name}) 失败: error={del_status}"
            )));
        }
        Ok(())
    }

    pub fn delete_key_if_empty(subkey: &str) -> CoreResult<bool> {
        let wide_subkey = to_wide(subkey);
        let mut hkey: isize = 0;
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide_subkey.as_ptr(),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if status != ERROR_SUCCESS {
            return Err(CoreError::Registry(format!(
                "RegOpenKeyExW({subkey}) 失败: error={status}"
            )));
        }

        let mut subkey_count: u32 = 0;
        let mut value_count: u32 = 0;
        let info_status = unsafe {
            RegQueryInfoKeyW(
                hkey,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut subkey_count,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut value_count,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if info_status != ERROR_SUCCESS {
            return Err(CoreError::Registry(format!(
                "RegQueryInfoKeyW({subkey}) 失败: error={info_status}"
            )));
        }
        if subkey_count > 0 || value_count > 0 {
            return Ok(false);
        }

        let del_status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide_subkey.as_ptr()) };
        if del_status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if del_status != ERROR_SUCCESS {
            return Err(CoreError::Registry(format!(
                "RegDeleteKeyW({subkey}) 失败: error={del_status}"
            )));
        }
        Ok(true)
    }

    pub fn notify_shell_assoc_changed() {
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
    }
}
