//! Lưu API key trong Windows Credential Manager (mã hóa bằng DPAPI theo tài khoản Windows)
//! thay vì để dạng chữ thường trong `config.toml`.
//! Mỗi key là một "Generic credential" tên `BiLive/<tên>`, xem được ở
//! Control Panel → Credential Manager → Windows Credentials.

use std::ffi::c_void;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

const TARGET_PREFIX: &str = "BiLive/";

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn target_name(name: &str) -> Vec<u16> {
    wide_null(&format!("{TARGET_PREFIX}{name}"))
}

pub fn read_secret(name: &str) -> Option<String> {
    let target = target_name(name);
    unsafe {
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, 0, &mut cred).ok()?;
        if cred.is_null() {
            return None;
        }
        let c = &*cred;
        let value = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
            String::new()
        } else {
            let blob =
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
            String::from_utf8_lossy(blob).to_string()
        };
        CredFree(cred as *const c_void);
        Some(value)
    }
}

/// Ghi key; chuỗi rỗng = xóa credential.
pub fn write_secret(name: &str, secret: &str) -> Result<(), String> {
    if secret.is_empty() {
        delete_secret(name);
        return Ok(());
    }
    let mut target = target_name(name);
    let mut user = wide_null("BiLive");
    let mut blob = secret.as_bytes().to_vec();
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user.as_mut_ptr()),
        ..Default::default()
    };
    unsafe { CredWriteW(&cred, 0) }.map_err(|e| format!("Không ghi được Credential Manager: {e}"))
}

pub fn delete_secret(name: &str) {
    let target = target_name(name);
    unsafe {
        let _ = CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, 0);
    }
}
