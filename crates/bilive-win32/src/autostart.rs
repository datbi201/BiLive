//! "Chạy cùng Windows": ghi/xóa giá trị `BiLive` trong
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (chỉ cho người dùng hiện tại, không cần
//! quyền Admin). Registry là nguồn sự thật duy nhất, không lưu cờ này trong config.

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SAM_FLAGS, REG_SZ,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "BiLive";
/// Tham số dòng lệnh khi được Windows khởi động cùng hệ thống.
pub const AUTOSTART_ARG: &str = "--autostart";

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct RunKey(HKEY);

impl Drop for RunKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open_run_key(access: REG_SAM_FLAGS) -> Result<RunKey, String> {
    let sub = wide_null(RUN_KEY);
    let mut hkey = HKEY::default();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), 0, access, &mut hkey) };
    if rc == ERROR_SUCCESS {
        Ok(RunKey(hkey))
    } else {
        Err(format!("Không mở được khóa Run trong registry (mã {})", rc.0))
    }
}

fn current_exe_string() -> Result<String, String> {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .map_err(|e| format!("Không xác định được đường dẫn BiLive.exe: {e}"))
}

fn autostart_command() -> Result<String, String> {
    Ok(format!("\"{}\" {AUTOSTART_ARG}", current_exe_string()?))
}

fn read_value() -> Option<String> {
    let key = open_run_key(KEY_QUERY_VALUE).ok()?;
    let name = wide_null(VALUE_NAME);
    let mut size: u32 = 0;
    unsafe {
        let rc = RegQueryValueExW(key.0, PCWSTR(name.as_ptr()), None, None, None, Some(&mut size as *mut u32));
        if rc != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let rc = RegQueryValueExW(
            key.0,
            PCWSTR(name.as_ptr()),
            None,
            None,
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut size as *mut u32),
        );
        if rc != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

/// Đã bật và trỏ đúng file BiLive.exe đang chạy (nếu exe đã bị di chuyển thì coi như chưa bật,
/// để người dùng bật lại và cập nhật đường dẫn).
pub fn is_autostart_enabled() -> bool {
    let Some(value) = read_value() else {
        return false;
    };
    match current_exe_string() {
        Ok(exe) => value.to_lowercase().contains(&exe.to_lowercase()),
        Err(_) => true,
    }
}

pub fn set_autostart(enable: bool) -> Result<(), String> {
    let key = open_run_key(KEY_SET_VALUE)?;
    let name = wide_null(VALUE_NAME);
    let rc = unsafe {
        if enable {
            let cmd = wide_null(&autostart_command()?);
            let bytes = std::slice::from_raw_parts(cmd.as_ptr() as *const u8, cmd.len() * 2);
            RegSetValueExW(key.0, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(bytes))
        } else {
            let rc = RegDeleteValueW(key.0, PCWSTR(name.as_ptr()));
            // Không có giá trị để xóa cũng là "đã tắt".
            if rc.0 == 2 {
                ERROR_SUCCESS
            } else {
                rc
            }
        }
    };
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Ghi registry thất bại (mã {})", rc.0))
    }
}
