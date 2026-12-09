use crate::{OutputMode, TargetLanguage, Tone};
use anyhow::Result;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderKind {
    GeminiByok,
    OpenAiByok,
    DeepLByok,
    OllamaLocal,
}

impl ProviderKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::GeminiByok => "BYOK: Gemini Flash",
            Self::OpenAiByok => "BYOK: OpenAI / Compatible",
            Self::DeepLByok => "BYOK: DeepL API",
            Self::OllamaLocal => "Local: Ollama (Offline)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    pub api_key: String,
    pub model: String,
    pub endpoint: String,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            kind: ProviderKind::GeminiByok,
            api_key: String::new(),
            model: "gemini-2.5-flash".to_string(),
            endpoint: "http://127.0.0.1:11434".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub enabled: bool,
    pub debounce_ms: u64,
    pub target_lang: TargetLanguage,
    pub tone: Tone,
    pub output_mode: OutputMode,
    pub popup_width: f32,
    pub popup_height: f32,
    pub provider: ProviderConfig,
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
            provider: ProviderConfig::default(),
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

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(cfg) = toml::from_str::<Self>(&raw) {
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
