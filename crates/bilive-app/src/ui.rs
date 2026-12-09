use crate::tray::{TrayAction, TrayController};
use bilive_core::config::{AppConfig, ProviderKind};
use bilive_core::engine::TranslatorEngine;
use bilive_core::formatter::format_bilingual;
use bilive_core::providers::build_provider;
use bilive_core::{OutputMode, TargetLanguage, Tone};
use bilive_win32::{paste_into_target, TargetInputContext};
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct TranslationResultMsg {
    pub seq: u64,
    pub result: Result<(String, String), String>,
}

pub struct BiLiveApp {
    config: AppConfig,
    enabled_flag: Arc<AtomicBool>,
    trigger_rx: Receiver<TargetInputContext>,
    result_rx: Receiver<TranslationResultMsg>,
    result_tx: Sender<TranslationResultMsg>,
    runtime: tokio::runtime::Handle,
    engine: Arc<tokio::sync::Mutex<TranslatorEngine>>,
    tray: Option<TrayController>,

    visible: bool,
    show_settings: bool,
    target_ctx: Option<TargetInputContext>,
    vi_text: String,
    translated_text: String,
    status_text: String,
    dirty_since: Option<Instant>,
    request_seq: u64,
    manual_override: bool,
}

impl BiLiveApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: AppConfig,
        enabled_flag: Arc<AtomicBool>,
        trigger_rx: Receiver<TargetInputContext>,
        runtime: tokio::runtime::Handle,
    ) -> Self {
        install_vietnamese_font(&cc.egui_ctx);
        let tray = TrayController::new(config.enabled).ok();
        let (result_tx, result_rx) = std::sync::mpsc::channel();

        Self {
            config,
            enabled_flag,
            trigger_rx,
            result_rx,
            result_tx,
            runtime,
            engine: Arc::new(tokio::sync::Mutex::new(TranslatorEngine::new())),
            tray,
            visible: true,
            show_settings: false,
            target_ctx: None,
            vi_text: String::new(),
            translated_text: String::new(),
            status_text: "Sẵn sàng (Ctrl+Shift+Click vào ô nhập liệu)".to_string(),
            dirty_since: None,
            request_seq: 0,
            manual_override: false,
        }
    }

    fn trigger_translation(&mut self) {
        let input = self.vi_text.clone();
        if input.trim().is_empty() {
            self.translated_text.clear();
            self.status_text = "Sẵn sàng".to_string();
            return;
        }
        self.request_seq += 1;
        let seq = self.request_seq;
        let provider = build_provider(&self.config.provider);
        let engine = self.engine.clone();
        let tx = self.result_tx.clone();
        let lang = self.config.target_lang;
        let tone = self.config.tone;

        self.status_text = format!("Đang dịch ({})...", provider.name());

        self.runtime.spawn(async move {
            let mut guard = engine.lock().await;
            let res = guard
                .translate_incremental(&provider, &input, lang, tone)
                .await
                .map(|o| {
                    let note = if !o.retranslated_indices.is_empty() {
                        format!("Autocheck ✓ (cập nhật câu {:?})", o.retranslated_indices)
                    } else {
                        format!("Đã đồng bộ ✓ (cache {}/{})", o.cache_hits, o.total_segments)
                    };
                    (o.translated, note)
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(TranslationResultMsg { seq, result: res });
        });
    }

    fn export_and_paste(&mut self, ctx: &egui::Context) {
        let combined = format_bilingual(
            &self.vi_text,
            &self.translated_text,
            self.config.target_lang,
            self.config.output_mode,
        );
        if combined.is_empty() {
            return;
        }
        let hwnd = self.target_ctx.as_ref().map(|c| c.hwnd).unwrap_or(0);
        self.visible = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        match paste_into_target(hwnd, &combined) {
            Ok(()) => self.status_text = "Đã xuất song ngữ ✓".to_string(),
            Err(e) => self.status_text = format!("Lỗi dán: {e}"),
        }
    }
}

impl eframe::App for BiLiveApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(60));

        // 1. Handle System Tray right-click menu events
        if let Some(action) = self.tray.as_ref().and_then(|t| t.poll_action()) {
            match action {
                TrayAction::ToggleEnabled => {
                    self.config.enabled = !self.config.enabled;
                    self.enabled_flag.store(self.config.enabled, Ordering::Relaxed);
                    if let Some(t) = &self.tray {
                        t.set_enabled(self.config.enabled);
                    }
                    let _ = self.config.save();
                }
                TrayAction::OpenSettings => {
                    self.show_settings = true;
                    self.visible = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayAction::ResetSize => {
                    self.config.popup_width = 480.0;
                    self.config.popup_height = 360.0;
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(480.0, 360.0)));
                    let _ = self.config.save();
                }
                TrayAction::Quit => {
                    let _ = self.config.save();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }

        // 2. Handle Ctrl+Shift+Click trigger on verified input fields
        while let Ok(target) = self.trigger_rx.try_recv() {
            let popup_h = self.config.popup_height;
            let pos_x = (target.anchor_x as f32).max(16.0);
            let pos_y = (target.anchor_y as f32 - popup_h - 14.0).max(24.0);
            self.target_ctx = Some(target);
            self.visible = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(pos_x, pos_y)));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        // 3. Receive async translation results (ignore stale seq)
        while let Ok(msg) = self.result_rx.try_recv() {
            if msg.seq == self.request_seq && !self.manual_override {
                match msg.result {
                    Ok((text, note)) => {
                        self.translated_text = text;
                        self.status_text = note;
                    }
                    Err(err) => {
                        self.status_text = format!("Lỗi: {err}");
                    }
                }
            }
        }

        // 4. Debounce timer check
        if let Some(since) = self.dirty_since {
            if since.elapsed() >= Duration::from_millis(self.config.debounce_ms) {
                self.dirty_since = None;
                self.trigger_translation();
            }
        }

        // 5. Persist resized popup dimensions
        let rect = ctx.screen_rect();
        if (rect.width() - self.config.popup_width).abs() > 4.0
            || (rect.height() - self.config.popup_height).abs() > 4.0
        {
            self.config.popup_width = rect.width().max(340.0);
            self.config.popup_height = rect.height().max(260.0);
        }

        // Keyboard shortcuts: Esc closes popup, Ctrl+Enter exports result
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.visible = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Enter)) {
            self.export_and_paste(ctx);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            // Header
            ui.horizontal(|ui| {
                ui.strong("BiLive");
                ui.separator();
                let target_label = self
                    .target_ctx
                    .as_ref()
                    .map(|c| format!("→ {}", c.control_name))
                    .unwrap_or_else(|| "Chờ Ctrl+Shift+Click".to_string());
                ui.label(target_label);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cài đặt").clicked() {
                        self.show_settings = !self.show_settings;
                    }
                    ui.label(self.config.provider.kind.label());
                });
            });
            ui.separator();

            if self.show_settings {
                self.render_settings(ui);
                return;
            }

            let avail_h = (ui.available_height() - 62.0).max(120.0);
            let box_h = avail_h * 0.48;

            // Step 4A: Vietnamese input
            ui.label("Nhập tiếng Việt:");
            let vi_resp = ui.add_sized(
                [ui.available_width(), box_h],
                egui::TextEdit::multiline(&mut self.vi_text)
                    .hint_text("Gõ tiếng Việt tại đây..."),
            );
            if vi_resp.changed() {
                self.manual_override = false;
                self.dirty_since = Some(Instant::now());
                self.status_text = format!("Chờ ngừng gõ ({}ms)...", self.config.debounce_ms);
            }

            ui.add_space(4.0);

            // Step 4B: Real-time translation output
            ui.horizontal(|ui| {
                ui.label("Bản dịch real-time:");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.small(&self.status_text);
                });
            });
            let tr_resp = ui.add_sized(
                [ui.available_width(), box_h],
                egui::TextEdit::multiline(&mut self.translated_text)
                    .hint_text("Bản dịch tự động hiển thị tại đây..."),
            );
            if tr_resp.changed() {
                self.manual_override = true;
                self.status_text = "Đã sửa tay".to_string();
            }

            ui.add_space(6.0);

            // Footer: Step 3 (Language/Mode/Tone) + Step 5 (Export)
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("lang_combo")
                    .selected_text(self.config.target_lang.display_name())
                    .show_ui(ui, |ui| {
                        for &lang in TargetLanguage::ALL {
                            if ui
                                .selectable_value(&mut self.config.target_lang, lang, lang.display_name())
                                .changed()
                            {
                                self.trigger_translation();
                            }
                        }
                    });

                egui::ComboBox::from_id_salt("mode_combo")
                    .selected_text(self.config.output_mode.label())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.config.output_mode, OutputMode::ChatNewline, OutputMode::ChatNewline.label());
                        ui.selectable_value(&mut self.config.output_mode, OutputMode::ChatSlash, OutputMode::ChatSlash.label());
                        ui.selectable_value(&mut self.config.output_mode, OutputMode::EmailBlock, OutputMode::EmailBlock.label());
                    });

                if ui.button(self.config.tone.label()).clicked() {
                    self.config.tone = match self.config.tone {
                        Tone::Casual => Tone::Formal,
                        Tone::Formal => Tone::Casual,
                    };
                    self.trigger_translation();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Xuất kết quả (Ctrl+Enter)").clicked() {
                        self.export_and_paste(ctx);
                    }
                });
            });
        });
    }
}

impl BiLiveApp {
    fn render_settings(&mut self, ui: &mut egui::Ui) {
        ui.heading("Cài đặt lõi dịch (BYOK / Local)");
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label("Động cơ dịch:");
            egui::ComboBox::from_id_salt("provider_kind")
                .selected_text(self.config.provider.kind.label())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.config.provider.kind, ProviderKind::GeminiByok, ProviderKind::GeminiByok.label());
                    ui.selectable_value(&mut self.config.provider.kind, ProviderKind::OpenAiByok, ProviderKind::OpenAiByok.label());
                    ui.selectable_value(&mut self.config.provider.kind, ProviderKind::DeepLByok, ProviderKind::DeepLByok.label());
                    ui.selectable_value(&mut self.config.provider.kind, ProviderKind::OllamaLocal, ProviderKind::OllamaLocal.label());
                });
        });

        if self.config.provider.kind != ProviderKind::OllamaLocal {
            ui.horizontal(|ui| {
                ui.label("API Key:");
                ui.add(egui::TextEdit::singleline(&mut self.config.provider.api_key).password(true));
            });
        }

        ui.horizontal(|ui| {
            ui.label("Model:");
            ui.text_edit_singleline(&mut self.config.provider.model);
        });

        ui.horizontal(|ui| {
            ui.label("Endpoint:");
            ui.text_edit_singleline(&mut self.config.provider.endpoint);
        });

        ui.horizontal(|ui| {
            ui.label("Debounce (ms):");
            ui.add(egui::Slider::new(&mut self.config.debounce_ms, 200..=800));
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Lưu & Quay lại").clicked() {
                let _ = self.config.save();
                self.show_settings = false;
            }
        });
    }
}

fn install_vietnamese_font(ctx: &egui::Context) {
    let candidates = [
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("vietnamese_ui".to_owned(), egui::FontData::from_owned(bytes));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "vietnamese_ui".to_owned());
            ctx.set_fonts(fonts);
            break;
        }
    }
}
