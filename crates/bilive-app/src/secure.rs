//! Đọc/ghi cấu hình với API key nằm trong Windows Credential Manager thay vì `config.toml`.
//!
//! - Khi tải: key còn dạng chữ thường trong file (bản cũ ≤ 0.2.2) được chuyển sang Credential
//!   Manager rồi xóa khỏi file; nếu file trống key thì đọc từ Credential Manager.
//! - Khi lưu: key ghi vào Credential Manager, file chỉ giữ phần còn lại. Nếu không ghi được kho
//!   bí mật thì giữ key trong file như trước để không bao giờ mất key.

use bilive_core::config::{AppConfig, ProviderKind};
use bilive_win32::{read_secret, secret_store_available, write_secret};

const SECRET_SLOTS: &[(ProviderKind, &str)] = &[
    (ProviderKind::GeminiByok, "gemini"),
    (ProviderKind::OpenAiByok, "openai"),
    (ProviderKind::DeepLByok, "deepl"),
];

pub fn load_config() -> AppConfig {
    let mut cfg = AppConfig::load();
    if !secret_store_available() {
        return cfg;
    }
    let mut has_plaintext = false;
    for (kind, slot) in SECRET_SLOTS {
        let profile = cfg.profiles.get_mut(*kind);
        if !profile.api_key.trim().is_empty() {
            has_plaintext = true;
        } else if let Some(key) = read_secret(slot) {
            profile.api_key = key;
        }
    }
    if has_plaintext {
        if let Err(e) = save_config(&cfg) {
            tracing::warn!("Chuyển API key sang Credential Manager thất bại: {e}");
        }
    }
    cfg
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    if !secret_store_available() {
        return cfg.save().map_err(|e| e.to_string());
    }
    let mut on_disk = cfg.clone();
    for (kind, slot) in SECRET_SLOTS {
        let key = cfg.profiles.get(*kind).api_key.trim().to_string();
        match write_secret(slot, &key) {
            Ok(()) => on_disk.profiles.get_mut(*kind).api_key.clear(),
            Err(e) => tracing::warn!("Giữ API key {slot} trong config.toml vì: {e}"),
        }
    }
    on_disk.save().map_err(|e| e.to_string())
}
