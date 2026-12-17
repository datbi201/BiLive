use crate::{OutputMode, TargetLanguage, Tone};
use anyhow::Result;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderKind {
    GeminiByok,
    OpenAiByok,
    DeepLByok,
    OllamaLocal,
    #[serde(alias = "GoogleTranslateWeb")]
    GoogleTranslate,
}

impl ProviderKind {
    pub const ALL: &'static [ProviderKind] = &[
        ProviderKind::GoogleTranslate,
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
            Self::GoogleTranslate => "Miễn phí: Google Translate",
        }
    }

    /// Văn phong (Thân mật/Lịch sự) chỉ có tác dụng với các nhà cung cấp dùng prompt (LLM).
    /// Google Translate và DeepL chỉ nhận văn bản + ngôn ngữ đích nên bỏ qua văn phong.
    pub fn supports_tone(&self) -> bool {
        matches!(self, Self::GeminiByok | Self::OpenAiByok | Self::OllamaLocal)
    }

    /// Viết lại câu tiếng Việt bằng AI chỉ khả dụng với các nhà cung cấp LLM.
    pub fn supports_rewrite(&self) -> bool {
        self.supports_tone()
    }

    pub fn requires_api_key(&self) -> bool {
        !matches!(self, Self::OllamaLocal | Self::GoogleTranslate)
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
            ProviderKind::GoogleTranslate => Self {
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
    pub gemini: ProviderProfile,
    pub openai: ProviderProfile,
    pub deepl: ProviderProfile,
    pub ollama: ProviderProfile,
    #[serde(alias = "google_web")]
    pub google_translate: ProviderProfile,
}

impl Default for ProviderProfiles {
    fn default() -> Self {
        Self {
            gemini: ProviderProfile::default_for(ProviderKind::GeminiByok),
            openai: ProviderProfile::default_for(ProviderKind::OpenAiByok),
            deepl: ProviderProfile::default_for(ProviderKind::DeepLByok),
            ollama: ProviderProfile::default_for(ProviderKind::OllamaLocal),
            google_translate: ProviderProfile::default_for(ProviderKind::GoogleTranslate),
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
            ProviderKind::GoogleTranslate => &self.google_translate,
        }
    }

    pub fn get_mut(&mut self, kind: ProviderKind) -> &mut ProviderProfile {
        match kind {
            ProviderKind::GeminiByok => &mut self.gemini,
            ProviderKind::OpenAiByok => &mut self.openai,
            ProviderKind::DeepLByok => &mut self.deepl,
            ProviderKind::OllamaLocal => &mut self.ollama,
            ProviderKind::GoogleTranslate => &mut self.google_translate,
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

pub const DEFAULT_EDITOR_FONT_SIZE: f32 = 15.0;
pub const MIN_EDITOR_FONT_SIZE: f32 = 10.0;
pub const MAX_EDITOR_FONT_SIZE: f32 = 32.0;

pub const DEFAULT_EDITOR_SPLIT_RATIO: f32 = 0.5;
pub const MIN_EDITOR_SPLIT_RATIO: f32 = 0.18;
pub const MAX_EDITOR_SPLIT_RATIO: f32 = 0.82;

/// Ứng dụng B bên ngoài cung cấp nhập liệu bằng giọng nói (kế thừa từ VoiceToApp).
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

/// Tọa độ nút & kích thước cửa sổ B theo từng profile màn hình.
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
    /// Phím tắt toàn cục bật/tắt ghi âm (tắt mặc định để không đụng VoiceToApp nếu chạy song song).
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
    /// Khi xuất kết quả: true = kèm văn bản gốc (song ngữ), false = chỉ bản dịch.
    pub include_source: bool,
    pub popup_width: f32,
    pub popup_height: f32,
    pub active_provider: ProviderKind,
    pub deepl_english_variant: String,
    pub profiles: ProviderProfiles,
    /// Khởi động thẳng xuống khay hệ thống (không mở cửa sổ), nếu đã có thông tin đăng nhập.
    pub start_in_tray: bool,
    /// Cỡ chữ (pt logic) của 2 ô soạn thảo chính, chỉnh bằng nút +/−.
    pub editor_font_size: f32,
    /// Tỉ lệ chiều cao giữa ô nhập tiếng Việt và ô bản dịch (kéo cạnh ở giữa để chỉnh).
    pub editor_split_ratio: f32,
    /// Ẩn ô nhập tiếng Việt để đọc và đồng bộ trực tiếp từ ô nhập liệu của ứng dụng đích.
    pub hide_vi_input: bool,
    /// Cấu hình nhập giọng nói qua Phần mềm B (tích hợp từ VoiceToApp).
    pub voice: VoiceConfig,
    /// Optional legacy field from v0.1.0; migrated automatically when loaded.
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
            active_provider: ProviderKind::GeminiByok,
            deepl_english_variant: "EN-US".to_string(),
            profiles: ProviderProfiles::default(),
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
        Self::load_from(&Self::config_path())
    }

    /// Đọc cấu hình; nếu file hỏng thì giữ lại bản sao `.bak` (chứa API key) thay vì lặng lẽ
    /// bị ghi đè bằng cấu hình mặc định ở lần lưu kế tiếp.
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

    /// Ghi nguyên tử: ghi ra file tạm rồi đổi tên đè lên file thật, nên mất điện/crash giữa
    /// chừng không để lại file cấu hình cụt (làm mất API key).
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
        cfg.active_profile_mut().api_key = "gem-key".to_string();

        cfg.active_provider = ProviderKind::OpenAiByok;
        assert_eq!(cfg.active_profile().model, "gpt-4o-mini");
        assert!(cfg.active_profile().api_key.is_empty());

        cfg.active_provider = ProviderKind::GeminiByok;
        assert_eq!(cfg.active_profile().api_key, "gem-key");
        assert_eq!(cfg.active_profile().model, "gemini-2.5-flash");
    }

    #[test]
    fn tone_only_applies_to_prompt_based_providers() {
        assert!(ProviderKind::GeminiByok.supports_tone());
        assert!(ProviderKind::OpenAiByok.supports_tone());
        assert!(ProviderKind::OllamaLocal.supports_tone());
        assert!(!ProviderKind::GoogleTranslate.supports_tone());
        assert!(!ProviderKind::DeepLByok.supports_tone());
    }

    #[test]
    fn migrates_legacy_google_web_config_to_direct() {
        let old = r#"
active_provider = "GoogleTranslateWeb"

[profiles.google_web]
api_key = ""
model = "translate.google.com"
endpoint = "17890"
"#;
        let cfg = AppConfig::from_toml_str(old).unwrap();
        assert_eq!(cfg.active_provider, ProviderKind::GoogleTranslate);
        assert!(cfg.profiles.google_translate.endpoint.is_empty());
        assert!(cfg.profiles.google_translate.model.is_empty());
    }

    #[test]
    fn old_config_without_include_source_defaults_to_true() {
        let cfg: AppConfig = toml::from_str("enabled = true\n").unwrap();
        assert!(cfg.include_source);
        assert!(!cfg.hide_vi_input);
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
        cfg.active_profile_mut().api_key = "AIzaRoundTrip".to_string();
        cfg.save_to(&path).unwrap();
        assert!(!path.with_extension("toml.tmp").exists());
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.profiles.gemini.api_key, "AIzaRoundTrip");
        // Ghi đè lần 2 vẫn được (rename đè file cũ).
        cfg.debounce_ms = 650;
        cfg.save_to(&path).unwrap();
        assert_eq!(AppConfig::load_from(&path).debounce_ms, 650);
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
    fn new_fields_default_for_old_configs_and_font_is_clamped() {
        let cfg = AppConfig::from_toml_str("enabled = true\n").unwrap();
        assert!(cfg.start_in_tray);
        assert_eq!(cfg.editor_font_size, DEFAULT_EDITOR_FONT_SIZE);
        let big = AppConfig::from_toml_str("editor_font_size = 99.0\n").unwrap();
        assert_eq!(big.editor_font_size, MAX_EDITOR_FONT_SIZE);
        assert_eq!(big.editor_split_ratio, DEFAULT_EDITOR_SPLIT_RATIO);
        let split = AppConfig::from_toml_str("editor_split_ratio = 0.99\n").unwrap();
        assert_eq!(split.editor_split_ratio, MAX_EDITOR_SPLIT_RATIO);
    }

    #[test]
    fn rewrite_only_enabled_for_llm_providers() {
        assert!(ProviderKind::GeminiByok.supports_rewrite());
        assert!(ProviderKind::OpenAiByok.supports_rewrite());
        assert!(ProviderKind::OllamaLocal.supports_rewrite());
        assert!(!ProviderKind::DeepLByok.supports_rewrite());
        assert!(!ProviderKind::GoogleTranslate.supports_rewrite());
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
