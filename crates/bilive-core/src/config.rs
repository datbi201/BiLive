use crate::{OutputMode, TargetLanguage, Tone};
use anyhow::Result;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderKind {
    GeminiByok,
    OpenAiByok,
    DeepLByok,
    OllamaLocal,
    GoogleTranslateWeb,
}

impl ProviderKind {
    pub const ALL: &'static [ProviderKind] = &[
        ProviderKind::GoogleTranslateWeb,
        ProviderKind::GeminiByok,
        ProviderKind::OpenAiByok,
        ProviderKind::DeepLByok,
        ProviderKind::OllamaLocal,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::GeminiByok => "API Key: Gemini Flash",
            Self::OpenAiByok => "API Key: OpenAI / Compatible",
            Self::DeepLByok => "API Key: DeepL API",
            Self::OllamaLocal => "Local: Ollama (Offline)",
            Self::GoogleTranslateWeb => "Web Tab: Google Translate",
        }
    }

    pub fn requires_api_key(&self) -> bool {
        !matches!(self, Self::OllamaLocal | Self::GoogleTranslateWeb)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProfile {
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub endpoint: String,
}

impl ProviderProfile {
    pub fn default_for(kind: ProviderKind) -> Self {
        match kind {
            ProviderKind::GeminiByok => Self {
                api_key: String::new(),
                model: "gemini-2.5-flash".to_string(),
                endpoint: "https://generativelanguage.googleapis.com/v1beta".to_string(),
            },
            ProviderKind::OpenAiByok => Self {
                api_key: String::new(),
                model: "gpt-4o-mini".to_string(),
                endpoint: "https://api.openai.com/v1/chat/completions".to_string(),
            },
            ProviderKind::DeepLByok => Self {
                api_key: String::new(),
                model: "EN-US".to_string(),
                endpoint: String::new(),
            },
            ProviderKind::OllamaLocal => Self {
                api_key: String::new(),
                model: "qwen2.5:3b".to_string(),
                endpoint: "http://127.0.0.1:11434".to_string(),
            },
            ProviderKind::GoogleTranslateWeb => Self {
                api_key: String::new(),
                model: "translate.google.com".to_string(),
                endpoint: "17890".to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderProfiles {
    pub gemini: ProviderProfile,
    pub openai: ProviderProfile,
    pub deepl: ProviderProfile,
    pub ollama: ProviderProfile,
    pub google_web: ProviderProfile,
}

impl Default for ProviderProfiles {
    fn default() -> Self {
        Self {
            gemini: ProviderProfile::default_for(ProviderKind::GeminiByok),
            openai: ProviderProfile::default_for(ProviderKind::OpenAiByok),
            deepl: ProviderProfile::default_for(ProviderKind::DeepLByok),
            ollama: ProviderProfile::default_for(ProviderKind::OllamaLocal),
            google_web: ProviderProfile::default_for(ProviderKind::GoogleTranslateWeb),
        }
    }
}

impl ProviderProfiles {
    pub fn get(&self, kind: ProviderKind) -> &ProviderProfile {
        match kind {
            ProviderKind::GeminiByok => &self.gemini,
            ProviderKind::OpenAiByok => &self.openai,
            ProviderKind::DeepLByok => &self.deepl,
            ProviderKind::OllamaLocal => &self.ollama,
            ProviderKind::GoogleTranslateWeb => &self.google_web,
        }
    }

    pub fn get_mut(&mut self, kind: ProviderKind) -> &mut ProviderProfile {
        match kind {
            ProviderKind::GeminiByok => &mut self.gemini,
            ProviderKind::OpenAiByok => &mut self.openai,
            ProviderKind::DeepLByok => &mut self.deepl,
            ProviderKind::OllamaLocal => &mut self.ollama,
            ProviderKind::GoogleTranslateWeb => &mut self.google_web,
        }
    }
}

/// Legacy single-provider config structure from MVP v0.1.0 for migration compatibility.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LegacyProviderConfig {
    pub kind: ProviderKind,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub endpoint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProviderSignature {
    pub kind: ProviderKind,
    pub model: String,
    pub endpoint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyDetection {
    pub kind: ProviderKind,
    pub suggested_endpoint: Option<String>,
    pub label: &'static str,
}

fn is_uuid_like(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if *b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Detects the probable API provider (and compatible endpoint if applicable) from an API key format.
pub fn detect_provider_from_key(api_key: &str) -> Option<KeyDetection> {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("AIza") {
        return Some(KeyDetection {
            kind: ProviderKind::GeminiByok,
            suggested_endpoint: Some(
                "https://generativelanguage.googleapis.com/v1beta".to_string(),
            ),
            label: "Google Gemini",
        });
    }
    if trimmed.starts_with("sk-or-") {
        return Some(KeyDetection {
            kind: ProviderKind::OpenAiByok,
            suggested_endpoint: Some(
                "https://openrouter.ai/api/v1/chat/completions".to_string(),
            ),
            label: "OpenRouter (OpenAI-compatible)",
        });
    }
    if trimmed.starts_with("gsk_") {
        return Some(KeyDetection {
            kind: ProviderKind::OpenAiByok,
            suggested_endpoint: Some(
                "https://api.groq.com/openai/v1/chat/completions".to_string(),
            ),
            label: "Groq (OpenAI-compatible)",
        });
    }
    if trimmed.starts_with("sk-") {
        return Some(KeyDetection {
            kind: ProviderKind::OpenAiByok,
            suggested_endpoint: Some("https://api.openai.com/v1/chat/completions".to_string()),
            label: "OpenAI",
        });
    }
    if trimmed.starts_with("nvapi-") {
        return Some(KeyDetection {
            kind: ProviderKind::OpenAiByok,
            suggested_endpoint: Some(
                "https://integrate.api.nvidia.com/v1/chat/completions".to_string(),
            ),
            label: "NVIDIA NIM (OpenAI-compatible)",
        });
    }
    if trimmed.ends_with(":fx") || is_uuid_like(trimmed) {
        return Some(KeyDetection {
            kind: ProviderKind::DeepLByok,
            suggested_endpoint: None,
            label: "DeepL",
        });
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub enabled: bool,
    pub debounce_ms: u64,
    pub target_lang: TargetLanguage,
    pub tone: Tone,
    pub output_mode: OutputMode,
    pub popup_width: f32,
    pub popup_height: f32,
    pub active_provider: ProviderKind,
    pub deepl_english_variant: String,
    pub profiles: ProviderProfiles,
    /// Optional legacy field from v0.1.0; migrated automatically when loaded.
    #[serde(skip_serializing)]
    pub provider: Option<LegacyProviderConfig>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            debounce_ms: 350,
            target_lang: TargetLanguage::English,
            tone: Tone::Casual,
            output_mode: OutputMode::ChatNewline,
            popup_width: 480.0,
            popup_height: 360.0,
            active_provider: ProviderKind::GeminiByok,
            deepl_english_variant: "EN-US".to_string(),
            profiles: ProviderProfiles::default(),
            provider: None,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        if let Some(proj) = ProjectDirs::from("com", "datbi201", "BiLive") {
            proj.config_dir().join("config.toml")
        } else {
            PathBuf::from("bilive_config.toml")
        }
    }

    pub fn from_toml_str(raw: &str) -> Result<Self> {
        let mut cfg = toml::from_str::<Self>(raw)?;
        cfg.migrate_legacy_if_needed();
        Ok(cfg)
    }

    fn migrate_legacy_if_needed(&mut self) {
        if let Some(legacy) = self.provider.take() {
            self.active_provider = legacy.kind;
            let target = self.profiles.get_mut(legacy.kind);
            if !legacy.api_key.trim().is_empty() {
                target.api_key = legacy.api_key;
            }
            if !legacy.model.trim().is_empty() {
                target.model = legacy.model;
            }
            if !legacy.endpoint.trim().is_empty() {
                target.endpoint = legacy.endpoint;
            }
        }
        if self.deepl_english_variant != "EN-GB" {
            self.deepl_english_variant = "EN-US".to_string();
        }
    }

    pub fn active_profile(&self) -> &ProviderProfile {
        self.profiles.get(self.active_provider)
    }

    pub fn active_profile_mut(&mut self) -> &mut ProviderProfile {
        self.profiles.get_mut(self.active_provider)
    }

    pub fn active_signature(&self) -> ProviderSignature {
        let profile = self.active_profile();
        let model = if self.active_provider == ProviderKind::DeepLByok {
            self.deepl_english_variant.clone()
        } else {
            profile.model.clone()
        };
        ProviderSignature {
            kind: self.active_provider,
            model,
            endpoint: profile.endpoint.clone(),
        }
    }

    pub fn has_valid_credentials(&self) -> bool {
        if !self.active_provider.requires_api_key() {
            return true;
        }
        !self.active_profile().api_key.trim().is_empty()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(cfg) = Self::from_toml_str(&raw) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = toml::to_string_pretty(self)?;
        fs::write(path, raw)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_provider_preserves_independent_profiles() {
        let mut cfg = AppConfig::default();
        cfg.active_profile_mut().api_key = "gem-key".to_string();

        cfg.active_provider = ProviderKind::OpenAiByok;
        assert_eq!(cfg.active_profile().model, "gpt-4o-mini");
        assert!(cfg.active_profile().api_key.is_empty());

        cfg.active_provider = ProviderKind::GeminiByok;
        assert_eq!(cfg.active_profile().api_key, "gem-key");
        assert_eq!(cfg.active_profile().model, "gemini-2.5-flash");
    }

    #[test]
    fn migrates_legacy_v0_1_0_config_cleanly() {
        let legacy_toml = r#"
enabled = true
debounce_ms = 350
target_lang = "English"
tone = "Casual"
output_mode = "ChatNewline"
popup_width = 480.0
popup_height = 360.0

[provider]
kind = "OpenAiByok"
api_key = "sk-test"
model = "gpt-4.1-mini"
endpoint = "https://api.openai.com/v1/chat/completions"
"#;
        let cfg = AppConfig::from_toml_str(legacy_toml).unwrap();
        assert_eq!(cfg.active_provider, ProviderKind::OpenAiByok);
        assert_eq!(cfg.profiles.openai.api_key, "sk-test");
        assert_eq!(cfg.profiles.openai.model, "gpt-4.1-mini");
        assert_eq!(cfg.profiles.gemini.model, "gemini-2.5-flash");
    }

    #[test]
    fn detects_provider_from_api_key_prefixes() {
        let gem = detect_provider_from_key("AIzaSyFakeKeyForTest123456").unwrap();
        assert_eq!(gem.kind, ProviderKind::GeminiByok);

        let oai = detect_provider_from_key("sk-proj-test123").unwrap();
        assert_eq!(oai.kind, ProviderKind::OpenAiByok);
        assert_eq!(
            oai.suggested_endpoint.as_deref(),
            Some("https://api.openai.com/v1/chat/completions")
        );

        let groq = detect_provider_from_key("gsk_test123").unwrap();
        assert_eq!(groq.kind, ProviderKind::OpenAiByok);
        assert_eq!(
            groq.suggested_endpoint.as_deref(),
            Some("https://api.groq.com/openai/v1/chat/completions")
        );

        let deepl_free = detect_provider_from_key("12345678-1234-1234-1234-1234567890ab:fx").unwrap();
        assert_eq!(deepl_free.kind, ProviderKind::DeepLByok);

        let nvidia = detect_provider_from_key("nvapi-test-key-123").unwrap();
        assert_eq!(nvidia.kind, ProviderKind::OpenAiByok);
        assert_eq!(
            nvidia.suggested_endpoint.as_deref(),
            Some("https://integrate.api.nvidia.com/v1/chat/completions")
        );

        assert!(detect_provider_from_key("unknown-token").is_none());
    }
}
