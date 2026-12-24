use crate::{OutputMode, TargetLanguage, Tone};
use anyhow::Result;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderKind {
    /// Automatic free-tier rotation (defaults to Google first, then Microsoft, Bing, Yandex).
    /// Also accepts pre-v0.4.0 `"OllamaLocal"` values solely so legacy configs/history load safely.
    #[serde(alias = "OllamaLocal")]
    Auto,
    #[serde(alias = "GoogleTranslateWeb")]
    GoogleTranslate,
    MicrosoftTranslate,
    BingTranslate,
    YandexTranslate,
    GeminiByok,
    OpenAiByok,
    DeepLByok,
}

impl ProviderKind {
    pub const ALL: &'static [ProviderKind] = &[
        ProviderKind::Auto,
        ProviderKind::GoogleTranslate,
        ProviderKind::MicrosoftTranslate,
        ProviderKind::BingTranslate,
        ProviderKind::YandexTranslate,
        ProviderKind::GeminiByok,
        ProviderKind::OpenAiByok,
        ProviderKind::DeepLByok,
    ];

    pub const FREE_POOL: &'static [ProviderKind] = &[
        ProviderKind::GoogleTranslate,
        ProviderKind::MicrosoftTranslate,
        ProviderKind::BingTranslate,
        ProviderKind::YandexTranslate,
    ];

    pub const BYOK_POOL: &'static [ProviderKind] = &[
        ProviderKind::GeminiByok,
        ProviderKind::OpenAiByok,
        ProviderKind::DeepLByok,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Auto => "Auto (Miễn phí: Google → MS → Bing → Yandex)",
            Self::GoogleTranslate => "Miễn phí: Google Translate (đa endpoint)",
            Self::MicrosoftTranslate => "Miễn phí: Microsoft Translator",
            Self::BingTranslate => "Miễn phí: Bing Translator",
            Self::YandexTranslate => "Miễn phí: Yandex Translate",
            Self::GeminiByok => "API Key: Gemini Flash",
            Self::OpenAiByok => "API Key: OpenAI / Compatible",
            Self::DeepLByok => "API Key: DeepL API",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::GoogleTranslate => "Google Translate",
            Self::MicrosoftTranslate => "Microsoft Translator",
            Self::BingTranslate => "Bing Translator",
            Self::YandexTranslate => "Yandex Translate",
            Self::GeminiByok => "Gemini",
            Self::OpenAiByok => "OpenAI/Compat",
            Self::DeepLByok => "DeepL",
        }
    }

    pub fn health_key(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::GoogleTranslate => "google",
            Self::MicrosoftTranslate => "microsoft",
            Self::BingTranslate => "bing",
            Self::YandexTranslate => "yandex",
            Self::GeminiByok => "gemini",
            Self::OpenAiByok => "openai",
            Self::DeepLByok => "deepl",
        }
    }

    pub fn is_free(&self) -> bool {
        matches!(
            self,
            Self::Auto
                | Self::GoogleTranslate
                | Self::MicrosoftTranslate
                | Self::BingTranslate
                | Self::YandexTranslate
        )
    }

    /// Tone (Casual/Formal) only applies to prompt-based LLM providers.
    pub fn supports_tone(&self) -> bool {
        matches!(self, Self::GeminiByok | Self::OpenAiByok)
    }

    /// Vietnamese AI rewrite only works on LLM providers.
    pub fn supports_rewrite(&self) -> bool {
        self.supports_tone()
    }

    pub fn requires_api_key(&self) -> bool {
        !self.is_free()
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
            ProviderKind::Auto
            | ProviderKind::GoogleTranslate
            | ProviderKind::MicrosoftTranslate
            | ProviderKind::BingTranslate
            | ProviderKind::YandexTranslate => Self {
                api_key: String::new(),
                model: String::new(),
                endpoint: String::new(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderProfiles {
    pub auto: ProviderProfile,
    #[serde(alias = "google_web")]
    pub google_translate: ProviderProfile,
    pub microsoft_translate: ProviderProfile,
    pub bing_translate: ProviderProfile,
    pub yandex_translate: ProviderProfile,
    pub gemini: ProviderProfile,
    pub openai: ProviderProfile,
    pub deepl: ProviderProfile,
}

impl Default for ProviderProfiles {
    fn default() -> Self {
        Self {
            auto: ProviderProfile::default_for(ProviderKind::Auto),
            google_translate: ProviderProfile::default_for(ProviderKind::GoogleTranslate),
            microsoft_translate: ProviderProfile::default_for(ProviderKind::MicrosoftTranslate),
            bing_translate: ProviderProfile::default_for(ProviderKind::BingTranslate),
            yandex_translate: ProviderProfile::default_for(ProviderKind::YandexTranslate),
            gemini: ProviderProfile::default_for(ProviderKind::GeminiByok),
            openai: ProviderProfile::default_for(ProviderKind::OpenAiByok),
            deepl: ProviderProfile::default_for(ProviderKind::DeepLByok),
        }
    }
}

impl ProviderProfiles {
    pub fn get(&self, kind: ProviderKind) -> &ProviderProfile {
        match kind {
            ProviderKind::Auto => &self.auto,
            ProviderKind::GoogleTranslate => &self.google_translate,
            ProviderKind::MicrosoftTranslate => &self.microsoft_translate,
            ProviderKind::BingTranslate => &self.bing_translate,
            ProviderKind::YandexTranslate => &self.yandex_translate,
            ProviderKind::GeminiByok => &self.gemini,
            ProviderKind::OpenAiByok => &self.openai,
            ProviderKind::DeepLByok => &self.deepl,
        }
    }

    pub fn get_mut(&mut self, kind: ProviderKind) -> &mut ProviderProfile {
        match kind {
            ProviderKind::Auto => &mut self.auto,
            ProviderKind::GoogleTranslate => &mut self.google_translate,
            ProviderKind::MicrosoftTranslate => &mut self.microsoft_translate,
            ProviderKind::BingTranslate => &mut self.bing_translate,
            ProviderKind::YandexTranslate => &mut self.yandex_translate,
            ProviderKind::GeminiByok => &mut self.gemini,
            ProviderKind::OpenAiByok => &mut self.openai,
            ProviderKind::DeepLByok => &mut self.deepl,
        }
    }
}

/// Failover routing and circuit-breaker preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FailoverConfig {
    pub enabled: bool,
    pub to_other_byok: bool,
    pub to_free: bool,
    pub free_priority: Vec<ProviderKind>,
    pub byok_priority: Vec<ProviderKind>,
    pub cooldown_secs_429: u64,
}

impl Default for FailoverConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            to_other_byok: true,
            to_free: true,
            free_priority: ProviderKind::FREE_POOL.to_vec(),
            byok_priority: ProviderKind::BYOK_POOL.to_vec(),
            cooldown_secs_429: 60,
        }
    }
}

impl FailoverConfig {
    /// Ensures priority lists stay deduplicated, valid, and complete across upgrades.
    pub fn normalize(&mut self) {
        self.free_priority = normalize_pool(&self.free_priority, ProviderKind::FREE_POOL);
        self.byok_priority = normalize_pool(&self.byok_priority, ProviderKind::BYOK_POOL);
        self.cooldown_secs_429 = self.cooldown_secs_429.clamp(10, 600);
    }
}

fn normalize_pool(current: &[ProviderKind], canonical: &[ProviderKind]) -> Vec<ProviderKind> {
    let mut out = Vec::with_capacity(canonical.len());
    for &item in current {
        if canonical.contains(&item) && !out.contains(&item) {
            out.push(item);
        }
    }
    for &item in canonical {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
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

pub const DEFAULT_EDITOR_FONT_SIZE: f32 = 15.0;
pub const MIN_EDITOR_FONT_SIZE: f32 = 10.0;
pub const MAX_EDITOR_FONT_SIZE: f32 = 32.0;

pub const DEFAULT_EDITOR_SPLIT_RATIO: f32 = 0.5;
pub const MIN_EDITOR_SPLIT_RATIO: f32 = 0.18;
pub const MAX_EDITOR_SPLIT_RATIO: f32 = 0.82;

pub const MIN_DEBOUNCE_MS: u64 = 200;
pub const MAX_DEBOUNCE_MS: u64 = 2000;

/// External App B providing voice-to-text dictation (inherited from VoiceToApp).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VoiceAppKind {
    Agy,
    Claude,
    Gemini,
    #[serde(alias = "GPT")]
    Gpt,
}

impl VoiceAppKind {
    pub const ALL: &'static [VoiceAppKind] = &[
        VoiceAppKind::Agy,
        VoiceAppKind::Claude,
        VoiceAppKind::Gemini,
        VoiceAppKind::Gpt,
    ];

    pub fn id(&self) -> &'static str {
        match self {
            Self::Agy => "Agy",
            Self::Claude => "Claude",
            Self::Gemini => "Gemini",
            Self::Gpt => "GPT",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Agy => "Agy (Antigravity)",
            Self::Claude => "Claude",
            Self::Gemini => "Gemini",
            Self::Gpt => "GPT (ChatGPT)",
        }
    }

    pub fn default_mic_key(&self) -> &'static str {
        match self {
            Self::Agy => "Ctrl+M",
            _ => "",
        }
    }

    pub fn default_input_key(&self) -> &'static str {
        match self {
            Self::Agy => "Ctrl+L",
            _ => "",
        }
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        let low = raw.trim().to_ascii_lowercase();
        match low.as_str() {
            "agy" | "antigravity" => Some(Self::Agy),
            "claude" => Some(Self::Claude),
            "gemini" => Some(Self::Gemini),
            "gpt" | "chatgpt" => Some(Self::Gpt),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceControlMode {
    Hotkey,
    Coord,
}

impl VoiceControlMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Hotkey => "Dùng phím tắt của app",
            Self::Coord => "Bấm theo tọa độ",
        }
    }
}

/// Button coordinates & App B window bounds per monitor profile.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceCoordProfile {
    pub win_x: i32,
    pub win_y: i32,
    pub win_w: i32,
    pub win_h: i32,
    pub win_maximized: bool,
    pub has_win_rect: bool,
    pub mic: Option<(i32, i32)>,
    pub input: Option<(i32, i32)>,
    pub stop: Option<(i32, i32)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceAppProfile {
    pub control_mode: VoiceControlMode,
    pub mic_key: String,
    pub input_key: String,
    pub coord_profiles: HashMap<String, VoiceCoordProfile>,
}

impl Default for VoiceAppProfile {
    fn default() -> Self {
        Self::default_for(VoiceAppKind::Agy)
    }
}

impl VoiceAppProfile {
    pub fn default_for(kind: VoiceAppKind) -> Self {
        Self {
            control_mode: if kind == VoiceAppKind::Agy {
                VoiceControlMode::Hotkey
            } else {
                VoiceControlMode::Coord
            },
            mic_key: kind.default_mic_key().to_string(),
            input_key: kind.default_input_key().to_string(),
            coord_profiles: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceAppProfiles {
    pub agy: VoiceAppProfile,
    pub claude: VoiceAppProfile,
    pub gemini: VoiceAppProfile,
    pub gpt: VoiceAppProfile,
}

impl Default for VoiceAppProfiles {
    fn default() -> Self {
        Self {
            agy: VoiceAppProfile::default_for(VoiceAppKind::Agy),
            claude: VoiceAppProfile::default_for(VoiceAppKind::Claude),
            gemini: VoiceAppProfile::default_for(VoiceAppKind::Gemini),
            gpt: VoiceAppProfile::default_for(VoiceAppKind::Gpt),
        }
    }
}

impl VoiceAppProfiles {
    pub fn get(&self, kind: VoiceAppKind) -> &VoiceAppProfile {
        match kind {
            VoiceAppKind::Agy => &self.agy,
            VoiceAppKind::Claude => &self.claude,
            VoiceAppKind::Gemini => &self.gemini,
            VoiceAppKind::Gpt => &self.gpt,
        }
    }

    pub fn get_mut(&mut self, kind: VoiceAppKind) -> &mut VoiceAppProfile {
        match kind {
            VoiceAppKind::Agy => &mut self.agy,
            VoiceAppKind::Claude => &mut self.claude,
            VoiceAppKind::Gemini => &mut self.gemini,
            VoiceAppKind::Gpt => &mut self.gpt,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceConfig {
    pub active_app: VoiceAppKind,
    pub keep_clipboard: bool,
    pub auto_layout: bool,
    pub beep: bool,
    pub hotkey_enabled: bool,
    pub hotkey: String,
    pub imported_from_voicetoapp: bool,
    pub apps: VoiceAppProfiles,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            active_app: VoiceAppKind::Agy,
            keep_clipboard: true,
            auto_layout: true,
            beep: false,
            hotkey_enabled: false,
            hotkey: "F8".to_string(),
            imported_from_voicetoapp: false,
            apps: VoiceAppProfiles::default(),
        }
    }
}

impl VoiceConfig {
    pub fn active_profile(&self) -> &VoiceAppProfile {
        self.apps.get(self.active_app)
    }

    pub fn active_profile_mut(&mut self) -> &mut VoiceAppProfile {
        self.apps.get_mut(self.active_app)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub enabled: bool,
    pub debounce_ms: u64,
    pub target_lang: TargetLanguage,
    pub tone: Tone,
    pub output_mode: OutputMode,
    pub include_source: bool,
    pub popup_width: f32,
    pub popup_height: f32,
    pub active_provider: ProviderKind,
    pub deepl_english_variant: String,
    pub profiles: ProviderProfiles,
    pub failover: FailoverConfig,
    pub start_in_tray: bool,
    pub editor_font_size: f32,
    pub editor_split_ratio: f32,
    pub hide_vi_input: bool,
    pub voice: VoiceConfig,
    #[serde(skip_serializing)]
    pub provider: Option<LegacyProviderConfig>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            debounce_ms: 500,
            target_lang: TargetLanguage::English,
            tone: Tone::Casual,
            output_mode: OutputMode::ChatNewline,
            include_source: true,
            popup_width: 480.0,
            popup_height: 360.0,
            active_provider: ProviderKind::Auto,
            deepl_english_variant: "EN-US".to_string(),
            profiles: ProviderProfiles::default(),
            failover: FailoverConfig::default(),
            start_in_tray: true,
            editor_font_size: DEFAULT_EDITOR_FONT_SIZE,
            editor_split_ratio: DEFAULT_EDITOR_SPLIT_RATIO,
            hide_vi_input: false,
            voice: VoiceConfig::default(),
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
        if self.profiles.google_translate.endpoint.trim() == "17890" {
            self.profiles.google_translate.endpoint.clear();
        }
        if self.profiles.google_translate.model.trim() == "translate.google.com" {
            self.profiles.google_translate.model.clear();
        }
        if self.deepl_english_variant != "EN-GB" {
            self.deepl_english_variant = "EN-US".to_string();
        }
        self.failover.normalize();
        self.debounce_ms = self.debounce_ms.clamp(MIN_DEBOUNCE_MS, MAX_DEBOUNCE_MS);
        if !self.editor_font_size.is_finite() {
            self.editor_font_size = DEFAULT_EDITOR_FONT_SIZE;
        }
        self.editor_font_size = self
            .editor_font_size
            .clamp(MIN_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE);
        if !self.editor_split_ratio.is_finite() {
            self.editor_split_ratio = DEFAULT_EDITOR_SPLIT_RATIO;
        }
        self.editor_split_ratio = self
            .editor_split_ratio
            .clamp(MIN_EDITOR_SPLIT_RATIO, MAX_EDITOR_SPLIT_RATIO);
    }

    pub fn active_profile(&self) -> &ProviderProfile {
        self.profiles.get(self.active_provider)
    }

    pub fn active_profile_mut(&mut self) -> &mut ProviderProfile {
        self.profiles.get_mut(self.active_provider)
    }

    /// Returns the cache signature for a specific `ProviderKind`.
    pub fn signature_for(&self, kind: ProviderKind) -> ProviderSignature {
        let profile = self.profiles.get(kind);
        let model = if kind == ProviderKind::DeepLByok {
            self.deepl_english_variant.clone()
        } else {
            profile.model.clone()
        };
        ProviderSignature {
            kind,
            model,
            endpoint: profile.endpoint.clone(),
        }
    }

    pub fn active_signature(&self) -> ProviderSignature {
        self.signature_for(self.active_provider)
    }

    /// Returns `true` if `kind` can run right now (free providers always; BYOK requires a key).
    pub fn has_credentials_for(&self, kind: ProviderKind) -> bool {
        if !kind.requires_api_key() {
            return true;
        }
        !self.profiles.get(kind).api_key.trim().is_empty()
    }

    pub fn has_valid_credentials(&self) -> bool {
        self.has_credentials_for(self.active_provider)
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    /// Loads config; backs up corrupt files to `.toml.bak` instead of overwriting keys silently.
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        match Self::from_toml_str(&raw) {
            Ok(cfg) => cfg,
            Err(e) => {
                tracing::warn!("Cấu hình {} không đọc được ({e}); dùng mặc định", path.display());
                let _ = fs::copy(path, path.with_extension("toml.bak"));
                Self::default()
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::config_path())
    }

    /// Writes atomically via temp file + rename so crashes cannot truncate API keys.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, &raw)?;
        if let Err(e) = fs::rename(&tmp, path) {
            tracing::warn!("Đổi tên file cấu hình tạm thất bại ({e}); ghi trực tiếp");
            fs::write(path, &raw)?;
            let _ = fs::remove_file(&tmp);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_provider_preserves_independent_profiles() {
        let mut cfg = AppConfig::default();
        cfg.active_provider = ProviderKind::GeminiByok;
        cfg.active_profile_mut().api_key = "gem-key".to_string();

        cfg.active_provider = ProviderKind::OpenAiByok;
        assert_eq!(cfg.active_profile().model, "gpt-4o-mini");
        assert!(cfg.active_profile().api_key.is_empty());

        cfg.active_provider = ProviderKind::GeminiByok;
        assert_eq!(cfg.active_profile().api_key, "gem-key");
        assert_eq!(cfg.active_profile().model, "gemini-2.5-flash");
    }

    #[test]
    fn tone_and_rewrite_only_apply_to_cloud_llm_providers() {
        assert!(ProviderKind::GeminiByok.supports_tone());
        assert!(ProviderKind::OpenAiByok.supports_tone());
        assert!(!ProviderKind::Auto.supports_tone());
        assert!(!ProviderKind::GoogleTranslate.supports_tone());
        assert!(!ProviderKind::MicrosoftTranslate.supports_tone());
        assert!(!ProviderKind::BingTranslate.supports_tone());
        assert!(!ProviderKind::YandexTranslate.supports_tone());
        assert!(!ProviderKind::DeepLByok.supports_tone());

        assert!(ProviderKind::GeminiByok.supports_rewrite());
        assert!(ProviderKind::OpenAiByok.supports_rewrite());
        assert!(!ProviderKind::Auto.supports_rewrite());
        assert!(!ProviderKind::DeepLByok.supports_rewrite());
    }

    #[test]
    fn migrates_legacy_ollama_and_google_web_configs_safely() {
        let old_ollama = r#"
active_provider = "OllamaLocal"

[profiles.ollama]
api_key = ""
model = "qwen2.5:3b"
endpoint = "http://127.0.0.1:11434"
"#;
        let cfg = AppConfig::from_toml_str(old_ollama).unwrap();
        assert_eq!(cfg.active_provider, ProviderKind::Auto);
        assert_eq!(cfg.failover.free_priority, ProviderKind::FREE_POOL.to_vec());

        let old_google = r#"
active_provider = "GoogleTranslateWeb"

[profiles.google_web]
api_key = ""
model = "translate.google.com"
endpoint = "17890"
"#;
        let cfg2 = AppConfig::from_toml_str(old_google).unwrap();
        assert_eq!(cfg2.active_provider, ProviderKind::GoogleTranslate);
        assert!(cfg2.profiles.google_translate.endpoint.is_empty());
        assert!(cfg2.profiles.google_translate.model.is_empty());
    }

    #[test]
    fn normalizes_failover_priority_and_clamps_debounce() {
        let mut fc = FailoverConfig {
            free_priority: vec![ProviderKind::YandexTranslate, ProviderKind::YandexTranslate, ProviderKind::DeepLByok],
            cooldown_secs_429: 2,
            ..Default::default()
        };
        fc.normalize();
        assert_eq!(fc.free_priority[0], ProviderKind::YandexTranslate);
        assert_eq!(fc.free_priority.len(), 4);
        assert_eq!(fc.cooldown_secs_429, 10);

        let cfg = AppConfig::from_toml_str("debounce_ms = 5000\n").unwrap();
        assert_eq!(cfg.debounce_ms, MAX_DEBOUNCE_MS);
    }

    #[test]
    fn old_config_without_failover_defaults_enabled_with_google_first() {
        let cfg = AppConfig::from_toml_str("enabled = true\n").unwrap();
        assert!(cfg.failover.enabled);
        assert!(cfg.failover.to_other_byok);
        assert!(cfg.failover.to_free);
        assert_eq!(cfg.failover.free_priority[0], ProviderKind::GoogleTranslate);
        assert!(cfg.include_source);
        assert!(!cfg.hide_vi_input);
        assert!(cfg.start_in_tray);
        assert_eq!(cfg.editor_font_size, DEFAULT_EDITOR_FONT_SIZE);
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
        assert_eq!(
            detect_provider_from_key("AIzaSyFakeKeyForTest123456").unwrap().kind,
            ProviderKind::GeminiByok
        );
        assert_eq!(
            detect_provider_from_key("sk-proj-test123").unwrap().kind,
            ProviderKind::OpenAiByok
        );
        assert_eq!(
            detect_provider_from_key("gsk_test123").unwrap().suggested_endpoint.as_deref(),
            Some("https://api.groq.com/openai/v1/chat/completions")
        );
        assert_eq!(
            detect_provider_from_key("12345678-1234-1234-1234-1234567890ab:fx").unwrap().kind,
            ProviderKind::DeepLByok
        );
        assert_eq!(
            detect_provider_from_key("nvapi-test-key-123").unwrap().suggested_endpoint.as_deref(),
            Some("https://integrate.api.nvidia.com/v1/chat/completions")
        );
        assert!(detect_provider_from_key("unknown-token").is_none());
    }

    fn temp_cfg_path(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("bilive-test-{tag}-{}-{nanos}", std::process::id()))
            .join("config.toml")
    }

    #[test]
    fn save_is_atomic_and_roundtrips() {
        let path = temp_cfg_path("save");
        let mut cfg = AppConfig::default();
        cfg.active_provider = ProviderKind::GeminiByok;
        cfg.active_profile_mut().api_key = "AIzaRoundTrip".to_string();
        cfg.save_to(&path).unwrap();
        assert!(!path.with_extension("toml.tmp").exists());
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.profiles.gemini.api_key, "AIzaRoundTrip");
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn corrupt_config_is_backed_up_not_lost() {
        let path = temp_cfg_path("corrupt");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "debounce_ms = [not valid toml").unwrap();
        let cfg = AppConfig::load_from(&path);
        assert_eq!(cfg.debounce_ms, 500);
        let bak = path.with_extension("toml.bak");
        assert_eq!(fs::read_to_string(bak).unwrap(), "debounce_ms = [not valid toml");
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn voice_config_defaults_and_old_config_compat() {
        let cfg = AppConfig::from_toml_str("enabled = true\n").unwrap();
        assert_eq!(cfg.voice.active_app, VoiceAppKind::Agy);
        assert!(cfg.voice.keep_clipboard);
        assert!(cfg.voice.auto_layout);
        assert!(!cfg.voice.hotkey_enabled);
        assert_eq!(cfg.voice.hotkey, "F8");
        assert_eq!(cfg.voice.apps.agy.control_mode, VoiceControlMode::Hotkey);
        assert_eq!(cfg.voice.apps.agy.mic_key, "Ctrl+M");
        assert_eq!(cfg.voice.apps.agy.input_key, "Ctrl+L");
        assert_eq!(cfg.voice.apps.gemini.control_mode, VoiceControlMode::Coord);
    }
}
