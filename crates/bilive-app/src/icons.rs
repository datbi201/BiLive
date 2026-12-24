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
const NVIDIA_RGBA: &[u8] = include_bytes!("../assets/icons/provider_nvidia_48.rgba");
const GROQ_RGBA: &[u8] = include_bytes!("../assets/icons/provider_groq_48.rgba");
const OPENROUTER_RGBA: &[u8] = include_bytes!("../assets/icons/provider_openrouter_48.rgba");

fn load_rgba_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> egui::TextureHandle {
    let image = egui::ColorImage::from_rgba_unmultiplied(ICON_SIZE, bytes);
    ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
}

fn fill_rounded_rect(buf: &mut [u8], x0: f32, y0: f32, x1: f32, y1: f32, r: f32, rgb: [u8; 3]) {
    let w = ICON_SIZE[0];
    let h = ICON_SIZE[1];
    for py in 0..h {
        for px in 0..w {
            let x = px as f32 + 0.5;
            let y = py as f32 + 0.5;
            let cx = x.clamp(x0 + r, x1 - r);
            let cy = y.clamp(y0 + r, y1 - r);
            let dx = x - cx;
            let dy = y - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= r + 0.5 {
                let alpha = (r + 0.5 - dist).clamp(0.0, 1.0);
                let idx = (py * w + px) * 4;
                buf[idx] = rgb[0];
                buf[idx + 1] = rgb[1];
                buf[idx + 2] = rgb[2];
                buf[idx + 3] = (alpha * 255.0).round() as u8;
            }
        }
    }
}

fn blend_rect(buf: &mut [u8], x0: usize, y0: usize, x1: usize, y1: usize, rgb: [u8; 3]) {
    let w = ICON_SIZE[0];
    for py in y0..y1.min(ICON_SIZE[1]) {
        for px in x0..x1.min(w) {
            let idx = (py * w + px) * 4;
            buf[idx] = rgb[0];
            buf[idx + 1] = rgb[1];
            buf[idx + 2] = rgb[2];
            buf[idx + 3] = 255;
        }
    }
}

fn build_microsoft_rgba() -> Vec<u8> {
    let mut buf = vec![0u8; ICON_SIZE[0] * ICON_SIZE[1] * 4];
    blend_rect(&mut buf, 4, 4, 22, 22, [0xF2, 0x50, 0x22]);
    blend_rect(&mut buf, 26, 4, 44, 22, [0x7F, 0xBA, 0x00]);
    blend_rect(&mut buf, 4, 26, 22, 44, [0x00, 0xA4, 0xEF]);
    blend_rect(&mut buf, 26, 26, 44, 44, [0xFF, 0xB9, 0x00]);
    buf
}

fn draw_line(buf: &mut [u8], x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, rgb: [u8; 3]) {
    let w = ICON_SIZE[0];
    let h = ICON_SIZE[1];
    let vx = x1 - x0;
    let vy = y1 - y0;
    let len2 = vx * vx + vy * vy;
    if len2 < f32::EPSILON {
        return;
    }
    for py in 0..h {
        for px in 0..w {
            let x = px as f32 + 0.5;
            let y = py as f32 + 0.5;
            let t = (((x - x0) * vx + (y - y0) * vy) / len2).clamp(0.0, 1.0);
            let dx = x - (x0 + t * vx);
            let dy = y - (y0 + t * vy);
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= thickness * 0.5 + 0.5 {
                let a = (thickness * 0.5 + 0.5 - dist).clamp(0.0, 1.0);
                let idx = (py * w + px) * 4;
                let inv = 1.0 - a;
                buf[idx] = (buf[idx] as f32 * inv + rgb[0] as f32 * a).round() as u8;
                buf[idx + 1] = (buf[idx + 1] as f32 * inv + rgb[1] as f32 * a).round() as u8;
                buf[idx + 2] = (buf[idx + 2] as f32 * inv + rgb[2] as f32 * a).round() as u8;
                buf[idx + 3] = buf[idx + 3].max((a * 255.0).round() as u8);
            }
        }
    }
}

fn build_auto_rgba() -> Vec<u8> {
    let mut buf = vec![0u8; ICON_SIZE[0] * ICON_SIZE[1] * 4];
    fill_rounded_rect(&mut buf, 2.0, 2.0, 46.0, 46.0, 12.0, [0x02, 0x84, 0xC7]);
    // Bold stylized "A" + lightning accent representing automatic free failover
    let white = [0xFF, 0xFF, 0xFF];
    draw_line(&mut buf, 14.0, 35.0, 24.0, 11.0, 4.5, white);
    draw_line(&mut buf, 34.0, 35.0, 24.0, 11.0, 4.5, white);
    draw_line(&mut buf, 17.5, 27.0, 30.5, 27.0, 3.8, white);
    buf
}

fn build_bing_rgba() -> Vec<u8> {
    let mut buf = vec![0u8; ICON_SIZE[0] * ICON_SIZE[1] * 4];
    fill_rounded_rect(&mut buf, 2.0, 2.0, 46.0, 46.0, 12.0, [0x00, 0x83, 0x73]);
    let white = [0xFF, 0xFF, 0xFF];
    draw_line(&mut buf, 16.0, 10.0, 16.0, 38.0, 5.0, white);
    draw_line(&mut buf, 16.0, 22.0, 28.0, 20.0, 4.5, white);
    draw_line(&mut buf, 28.0, 20.0, 32.0, 29.0, 4.5, white);
    draw_line(&mut buf, 32.0, 29.0, 16.0, 36.5, 4.5, white);
    buf
}

fn build_yandex_rgba() -> Vec<u8> {
    let mut buf = vec![0u8; ICON_SIZE[0] * ICON_SIZE[1] * 4];
    fill_rounded_rect(&mut buf, 2.0, 2.0, 46.0, 46.0, 12.0, [0xFC, 0x3F, 0x1D]);
    let white = [0xFF, 0xFF, 0xFF];
    draw_line(&mut buf, 15.0, 11.0, 24.0, 24.0, 5.0, white);
    draw_line(&mut buf, 33.0, 11.0, 24.0, 24.0, 5.0, white);
    draw_line(&mut buf, 24.0, 24.0, 24.0, 38.0, 5.0, white);
    buf
}

pub struct AppIcons {
    pub settings_gear: egui::TextureHandle,
    pub history: egui::TextureHandle,
    pub auto: egui::TextureHandle,
    pub google_translate: egui::TextureHandle,
    pub microsoft: egui::TextureHandle,
    pub bing: egui::TextureHandle,
    pub yandex: egui::TextureHandle,
    pub gemini: egui::TextureHandle,
    pub openai: egui::TextureHandle,
    pub deepl: egui::TextureHandle,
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
            auto: load_rgba_texture(ctx, "icon_provider_auto", &build_auto_rgba()),
            google_translate: load_rgba_texture(
                ctx,
                "icon_provider_google_translate",
                GOOGLE_TRANSLATE_RGBA,
            ),
            microsoft: load_rgba_texture(ctx, "icon_provider_microsoft", &build_microsoft_rgba()),
            bing: load_rgba_texture(ctx, "icon_provider_bing", &build_bing_rgba()),
            yandex: load_rgba_texture(ctx, "icon_provider_yandex", &build_yandex_rgba()),
            gemini: load_rgba_texture(ctx, "icon_provider_gemini", GEMINI_RGBA),
            openai: load_rgba_texture(ctx, "icon_provider_openai", OPENAI_RGBA),
            deepl: load_rgba_texture(ctx, "icon_provider_deepl", DEEPL_RGBA),
            nvidia: load_rgba_texture(ctx, "icon_provider_nvidia", NVIDIA_RGBA),
            groq: load_rgba_texture(ctx, "icon_provider_groq", GROQ_RGBA),
            openrouter: load_rgba_texture(ctx, "icon_provider_openrouter", OPENROUTER_RGBA),
        }
    }

    pub fn for_provider(&self, kind: ProviderKind, endpoint: &str) -> ProviderBadge {
        match kind {
            ProviderKind::Auto => ProviderBadge {
                texture_id: self.auto.id(),
                tint_override: None,
                monochrome: false,
                short_name: "Auto",
            },
            ProviderKind::GoogleTranslate => ProviderBadge {
                texture_id: self.google_translate.id(),
                tint_override: None,
                monochrome: false,
                short_name: "Google Translate",
            },
            ProviderKind::MicrosoftTranslate => ProviderBadge {
                texture_id: self.microsoft.id(),
                tint_override: None,
                monochrome: false,
                short_name: "Microsoft",
            },
            ProviderKind::BingTranslate => ProviderBadge {
                texture_id: self.bing.id(),
                tint_override: None,
                monochrome: false,
                short_name: "Bing",
            },
            ProviderKind::YandexTranslate => ProviderBadge {
                texture_id: self.yandex.id(),
                tint_override: None,
                monochrome: false,
                short_name: "Yandex",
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
