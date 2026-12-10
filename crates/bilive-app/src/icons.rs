use bilive_core::config::ProviderKind;
use eframe::egui;

const ICON_SIZE: [usize; 2] = [48, 48];

const SETTINGS_GEAR_RGBA: &[u8] = include_bytes!("../assets/icons/settings_gear_48.rgba");
const HISTORY_RGBA: &[u8] = include_bytes!("../assets/icons/history_48.rgba");
const GOOGLE_TRANSLATE_RGBA: &[u8] =
    include_bytes!("../assets/icons/provider_google_translate_48.rgba");
const GEMINI_RGBA: &[u8] = include_bytes!("../assets/icons/provider_gemini_48.rgba");
const OPENAI_RGBA: &[u8] = include_bytes!("../assets/icons/provider_openai_48.rgba");
const DEEPL_RGBA: &[u8] = include_bytes!("../assets/icons/provider_deepl_48.rgba");
const OLLAMA_RGBA: &[u8] = include_bytes!("../assets/icons/provider_ollama_48.rgba");
const NVIDIA_RGBA: &[u8] = include_bytes!("../assets/icons/provider_nvidia_48.rgba");
const GROQ_RGBA: &[u8] = include_bytes!("../assets/icons/provider_groq_48.rgba");
const OPENROUTER_RGBA: &[u8] = include_bytes!("../assets/icons/provider_openrouter_48.rgba");

fn load_rgba_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> egui::TextureHandle {
    let image = egui::ColorImage::from_rgba_unmultiplied(ICON_SIZE, bytes);
    ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
}

pub struct AppIcons {
    pub settings_gear: egui::TextureHandle,
    pub history: egui::TextureHandle,
    pub google_translate: egui::TextureHandle,
    pub gemini: egui::TextureHandle,
    pub openai: egui::TextureHandle,
    pub deepl: egui::TextureHandle,
    pub ollama: egui::TextureHandle,
    pub nvidia: egui::TextureHandle,
    pub groq: egui::TextureHandle,
    pub openrouter: egui::TextureHandle,
}

#[derive(Clone, Copy)]
pub struct ProviderBadge {
    pub texture_id: egui::TextureId,
    pub tint_override: Option<egui::Color32>,
    pub monochrome: bool,
    pub short_name: &'static str,
}

impl AppIcons {
    pub fn load(ctx: &egui::Context) -> Self {
        Self {
            settings_gear: load_rgba_texture(ctx, "icon_settings_gear", SETTINGS_GEAR_RGBA),
            history: load_rgba_texture(ctx, "icon_history", HISTORY_RGBA),
            google_translate: load_rgba_texture(
                ctx,
                "icon_provider_google_translate",
                GOOGLE_TRANSLATE_RGBA,
            ),
            gemini: load_rgba_texture(ctx, "icon_provider_gemini", GEMINI_RGBA),
            openai: load_rgba_texture(ctx, "icon_provider_openai", OPENAI_RGBA),
            deepl: load_rgba_texture(ctx, "icon_provider_deepl", DEEPL_RGBA),
            ollama: load_rgba_texture(ctx, "icon_provider_ollama", OLLAMA_RGBA),
            nvidia: load_rgba_texture(ctx, "icon_provider_nvidia", NVIDIA_RGBA),
            groq: load_rgba_texture(ctx, "icon_provider_groq", GROQ_RGBA),
            openrouter: load_rgba_texture(ctx, "icon_provider_openrouter", OPENROUTER_RGBA),
        }
    }

    pub fn for_provider(&self, kind: ProviderKind, endpoint: &str) -> ProviderBadge {
        match kind {
            ProviderKind::GoogleTranslateWeb => ProviderBadge {
                texture_id: self.google_translate.id(),
                tint_override: None,
                monochrome: false,
                short_name: "Google Translate",
            },
            ProviderKind::GeminiByok => ProviderBadge {
                texture_id: self.gemini.id(),
                tint_override: None,
                monochrome: false,
                short_name: "Gemini",
            },
            ProviderKind::DeepLByok => ProviderBadge {
                texture_id: self.deepl.id(),
                tint_override: None,
                monochrome: false,
                short_name: "DeepL",
            },
            ProviderKind::OllamaLocal => ProviderBadge {
                texture_id: self.ollama.id(),
                tint_override: None,
                monochrome: true,
                short_name: "Ollama",
            },
            ProviderKind::OpenAiByok => {
                let ep = endpoint.to_ascii_lowercase();
                if ep.contains("nvidia.com") {
                    ProviderBadge {
                        texture_id: self.nvidia.id(),
                        tint_override: None,
                        monochrome: false,
                        short_name: "NVIDIA NIM",
                    }
                } else if ep.contains("groq.com") {
                    ProviderBadge {
                        texture_id: self.groq.id(),
                        tint_override: Some(egui::Color32::from_rgb(0xF5, 0x50, 0x36)),
                        monochrome: true,
                        short_name: "Groq",
                    }
                } else if ep.contains("openrouter.ai") {
                    ProviderBadge {
                        texture_id: self.openrouter.id(),
                        tint_override: None,
                        monochrome: true,
                        short_name: "OpenRouter",
                    }
                } else {
                    ProviderBadge {
                        texture_id: self.openai.id(),
                        tint_override: None,
                        monochrome: true,
                        short_name: "OpenAI",
                    }
                }
            }
        }
    }
}

pub fn make_image(
    ui: &egui::Ui,
    tex_id: egui::TextureId,
    size: f32,
    monochrome: bool,
    tint_override: Option<egui::Color32>,
) -> egui::Image<'static> {
    let mut img = egui::Image::new(egui::load::SizedTexture::new(tex_id, egui::vec2(size, size)));
    if let Some(tint) = tint_override {
        img = img.tint(tint);
    } else if monochrome {
        img = img.tint(ui.visuals().strong_text_color());
    }
    img
}
