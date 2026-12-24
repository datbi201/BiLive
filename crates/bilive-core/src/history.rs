use crate::config::ProviderKind;
use crate::TargetLanguage;
use anyhow::Result;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_HISTORY_ENTRIES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u64,
    pub timestamp_secs: u64,
    #[serde(default)]
    pub time_label: String,
    pub vi_text: String,
    pub translated_text: String,
    #[serde(default)]
    pub exported_text: String,
    pub target_lang: TargetLanguage,
    pub provider: ProviderKind,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslationHistory {
    pub next_id: u64,
    pub entries: Vec<HistoryEntry>,
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl TranslationHistory {
    pub fn history_path() -> PathBuf {
        if let Some(proj) = ProjectDirs::from("com", "datbi201", "BiLive") {
            proj.config_dir().join("history.json")
        } else {
            PathBuf::from("bilive_history.json")
        }
    }

    pub fn load() -> Self {
        Self::load_from(&Self::history_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(mut history) => {
                let max_id = history.entries.iter().map(|e| e.id).max().unwrap_or(0);
                if history.next_id <= max_id {
                    history.next_id = max_id + 1;
                }
                if history.entries.len() > MAX_HISTORY_ENTRIES {
                    history.entries.truncate(MAX_HISTORY_ENTRIES);
                }
                history
            }
            Err(e) => {
                tracing::warn!(
                    "Lịch sử {} không đọc được ({e}); tạo danh sách mới",
                    path.display()
                );
                let _ = fs::copy(path, path.with_extension("json.bak"));
                Self::default()
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::history_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = serde_json::to_string_pretty(self)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, &raw)?;
        if let Err(e) = fs::rename(&tmp, path) {
            tracing::warn!("Đổi tên file lịch sử tạm thất bại ({e}); ghi trực tiếp");
            fs::write(path, &raw)?;
            let _ = fs::remove_file(&tmp);
        }
        Ok(())
    }

    /// Ghi lại một cặp văn bản gốc + đã dịch. Trả về `true` nếu danh sách có thay đổi.
    /// Bỏ qua nếu `vi_text` rỗng hoặc trùng khít với mục mới nhất.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        vi_text: &str,
        translated_text: &str,
        exported_text: &str,
        target_lang: TargetLanguage,
        provider: ProviderKind,
        time_label: String,
    ) -> bool {
        let vi = vi_text.trim();
        let tr = translated_text.trim();
        if vi.is_empty() {
            return false;
        }
        let exp = exported_text.trim();

        if let Some(latest) = self.entries.first_mut() {
            if latest.vi_text.trim() == vi
                && latest.translated_text.trim() == tr
                && latest.target_lang == target_lang
            {
                if !exp.is_empty() && latest.exported_text != exp {
                    latest.exported_text = exp.to_string();
                    latest.time_label = time_label;
                    latest.timestamp_secs = current_unix_secs();
                    return true;
                }
                return false;
            }
        }

        let id = self.next_id.max(1);
        self.next_id = id + 1;
        self.entries.insert(
            0,
            HistoryEntry {
                id,
                timestamp_secs: current_unix_secs(),
                time_label,
                vi_text: vi.to_string(),
                translated_text: tr.to_string(),
                exported_text: exp.to_string(),
                target_lang,
                provider,
            },
        );
        if self.entries.len() > MAX_HISTORY_ENTRIES {
            self.entries.truncate(MAX_HISTORY_ENTRIES);
        }
        true
    }

    pub fn remove_by_id(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn filter(&self, query: &str) -> Vec<&HistoryEntry> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return self.entries.iter().collect();
        }
        self.entries
            .iter()
            .filter(|e| {
                e.vi_text.to_lowercase().contains(&q)
                    || e.translated_text.to_lowercase().contains(&q)
                    || e.target_lang.display_name().to_lowercase().contains(&q)
                    || e.provider.label().to_lowercase().contains(&q)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_history_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("bilive-hist-{tag}-{}-{nanos}", std::process::id()))
            .join("history.json")
    }

    #[test]
    fn records_deduplicates_and_filters_entries() {
        let mut h = TranslationHistory::default();
        assert!(!h.record(
            "   ",
            "Hello",
            "",
            TargetLanguage::English,
            ProviderKind::GeminiByok,
            "10:00".into()
        ));
        assert!(h.record(
            "Xin chào",
            "Hello",
            "Xin chào\n---\nHello",
            TargetLanguage::English,
            ProviderKind::GeminiByok,
            "10:01".into()
        ));
        // Duplicate consecutive entry is skipped
        assert!(!h.record(
            "Xin chào",
            "Hello",
            "Xin chào\n---\nHello",
            TargetLanguage::English,
            ProviderKind::GeminiByok,
            "10:02".into()
        ));
        assert!(h.record(
            "Cảm ơn anh",
            "Thank you",
            "Cảm ơn anh\n---\nThank you",
            TargetLanguage::English,
            ProviderKind::DeepLByok,
            "10:03".into()
        ));

        assert_eq!(h.entries.len(), 2);
        assert_eq!(h.entries[0].vi_text, "Cảm ơn anh");
        assert_eq!(h.filter("thank").len(), 1);
        assert_eq!(h.filter("chào").len(), 1);
        assert_eq!(h.filter("").len(), 2);

        let first_id = h.entries[0].id;
        assert!(h.remove_by_id(first_id));
        assert_eq!(h.entries.len(), 1);
        h.clear();
        assert!(h.entries.is_empty());
    }

    #[test]
    fn saves_and_loads_atomically_and_backs_up_corrupt_file() {
        let path = temp_history_path("roundtrip");
        let mut h = TranslationHistory::default();
        h.record(
            "Họp lúc 2 giờ",
            "Meeting at 2 PM",
            "Họp lúc 2 giờ\n---\nMeeting at 2 PM",
            TargetLanguage::English,
            ProviderKind::OpenAiByok,
            "14:00 10/12".into(),
        );
        h.save_to(&path).unwrap();
        let loaded = TranslationHistory::load_from(&path);
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].translated_text, "Meeting at 2 PM");

        fs::write(&path, "{broken json").unwrap();
        let fallback = TranslationHistory::load_from(&path);
        assert!(fallback.entries.is_empty());
        assert!(path.with_extension("json.bak").exists());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn loads_legacy_ollama_history_entry_as_auto() {
        let legacy = r#"{
            "next_id": 2,
            "entries": [{
                "id": 1,
                "timestamp_secs": 100,
                "time_label": "10:00",
                "vi_text": "Xin chào",
                "translated_text": "Hello",
                "exported_text": "Hello",
                "target_lang": "English",
                "provider": "OllamaLocal"
            }]
        }"#;
        let parsed: TranslationHistory = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.entries[0].provider, ProviderKind::Auto);
    }
}
