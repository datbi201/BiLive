//! Rotating diagnostic log for HTTP errors, rate limits (429), cooldowns, and failover events.
//!
//! Strictly excludes API keys, Authorization headers, and user message/translation contents.

use chrono::Local;
use directories::ProjectDirs;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

const MAX_LOG_BYTES: u64 = 1024 * 1024; // 1 MiB before rotating to `.log.1`
static LOG_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// Returns the default diagnostic log path alongside `config.toml` and `history.json`.
pub fn log_path() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("com", "datbi201", "BiLive") {
        proj.config_dir().join("bilive.log")
    } else {
        PathBuf::from("bilive.log")
    }
}

/// Appends one timestamped diagnostic line to the default log file, rotating when exceeding 1 MiB.
pub fn record_event(category: &str, detail: &str) {
    let path = log_path();
    let _ = append_line_to(&path, category, detail, MAX_LOG_BYTES);
}

/// Appends a line to `path`, rotating to `bilive.log.1` when size reaches `max_bytes`.
pub fn append_line_to(path: &Path, category: &str, detail: &str, max_bytes: u64) -> std::io::Result<()> {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let safe_detail = sanitize_single_line(detail);
    let ts = Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    let line = format!("[{ts}] [{category}] {safe_detail}\n");

    let current_len = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if current_len.saturating_add(line.len() as u64) > max_bytes && current_len > 0 {
        let backup = rotated_backup_path(path);
        let _ = fs::remove_file(&backup);
        let _ = fs::rename(path, &backup);
    }

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())?;
    Ok(())
}

fn rotated_backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| "bilive.log".into());
    name.push(".1");
    path.with_file_name(name)
}

fn sanitize_single_line(raw: &str) -> String {
    let collapsed: String = raw
        .chars()
        .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
        .collect();
    let trimmed = collapsed.trim();
    if trimmed.chars().count() > 400 {
        let head: String = trimmed.chars().take(400).collect();
        format!("{head}…")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_log_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("bilive-log-{tag}-{}-{nanos}", std::process::id()))
            .join("bilive.log")
    }

    #[test]
    fn appends_sanitized_lines_and_rotates() {
        let path = temp_log_path("rotate");
        append_line_to(&path, "HTTP", "provider=gemini status=429\nretry=60s", 120).unwrap();
        let first = fs::read_to_string(&path).unwrap();
        assert!(first.contains("[HTTP] provider=gemini status=429 retry=60s"));
        assert_eq!(first.lines().count(), 1);

        append_line_to(&path, "FAILOVER", "gemini -> microsoft reason=429 extra_padding_1234567890", 120).unwrap();
        let backup = rotated_backup_path(&path);
        assert!(backup.exists(), "expected rotated backup file");
        let current = fs::read_to_string(&path).unwrap();
        assert!(current.contains("[FAILOVER]"));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
