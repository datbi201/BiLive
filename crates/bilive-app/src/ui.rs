use crate::tray::{NativeTrayAction, TrayHandle};
use bilive_core::config::{
    detect_provider_from_key, AppConfig, ProviderKind, MAX_EDITOR_FONT_SIZE, MIN_EDITOR_FONT_SIZE,
};
use bilive_core::engine::{TranslateRequest, TranslatorEngine};
use bilive_core::formatter::format_bilingual;
use bilive_core::providers::build_provider;
use bilive_core::providers::google_web::GoogleWebBridge;
use bilive_core::{OutputMode, TargetLanguage, Tone};
use crate::secure::save_config;
use bilive_win32::{
    centered_pos_on_cursor_monitor, hide_window_win32, is_autostart_enabled, paste_into_target,
    secret_store_available, set_autostart, shutdown_mouse_hook, wake_and_focus_window,
    TargetInputContext,
};
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct TranslationResultMsg {
    pub seq: u64,
    pub result: Result<(String, String), String>,
}

pub struct ModelsResultMsg {
    pub kind: ProviderKind,
    pub result: Result<Vec<String>, String>,
}

pub struct BiLiveApp {
    config: AppConfig,
    enabled_flag: Arc<AtomicBool>,
    visible_flag: Arc<AtomicBool>,
    allow_quit: Arc<AtomicBool>,
    popup_size: Arc<Mutex<(f32, f32)>>,
    trigger_rx: Receiver<TargetInputContext>,
    tray_rx: Receiver<NativeTrayAction>,
    tray_handle: Arc<TrayHandle>,
    result_rx: Receiver<TranslationResultMsg>,
    result_tx: Sender<TranslationResultMsg>,
    test_rx: Receiver<Result<String, String>>,
    test_tx: Sender<Result<String, String>>,
    models_rx: Receiver<ModelsResultMsg>,
    models_tx: Sender<ModelsResultMsg>,
    bridge_status_rx: Receiver<(bool, bool)>,
    bridge_status_tx: Sender<(bool, bool)>,
    runtime: tokio::runtime::Handle,
    web_bridge: Arc<GoogleWebBridge>,
    engine: Arc<tokio::sync::Mutex<TranslatorEngine>>,
    bilive_hwnd: isize,

    visible: bool,
    hide_after_first_frame: bool,
    frame_count: u8,
    /// Bộ font hiện tại của egui (font CJK/Thái chỉ được thêm khi bản dịch thực sự cần).
    fonts: egui::FontDefinitions,
    loaded_scripts: u8,
    show_settings: bool,
    focus_vi_next_frame: bool,
    target_ctx: Option<TargetInputContext>,
    vi_text: String,
    translated_text: String,
    status_text: String,
    test_status: String,
    models_status: String,
    bridge_connected: (bool, bool),
    last_bridge_check: Instant,
    discovered_models: HashMap<ProviderKind, Vec<String>>,
    dirty_since: Option<Instant>,
    request_seq: u64,
    /// Task dịch đang chạy; bị hủy ngay khi có yêu cầu mới/xóa nháp để không xếp hàng các
    /// yêu cầu cũ (trước đây chúng vẫn chạy hết và giữ khóa engine).
    translation_task: Option<tokio::task::AbortHandle>,
    manual_override: bool,
    autostart_enabled: bool,
    startup_status: String,
}

impl BiLiveApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: AppConfig,
        enabled_flag: Arc<AtomicBool>,
        visible_flag: Arc<AtomicBool>,
        allow_quit: Arc<AtomicBool>,
        popup_size: Arc<Mutex<(f32, f32)>>,
        trigger_rx: Receiver<TargetInputContext>,
        tray_rx: Receiver<NativeTrayAction>,
        tray_handle: Arc<TrayHandle>,
        runtime: tokio::runtime::Handle,
        web_bridge: Arc<GoogleWebBridge>,
        bilive_hwnd: isize,
        initial_visible: bool,
    ) -> Self {
        let fonts = base_fonts();
        cc.egui_ctx.set_fonts(fonts.clone());
        // Ctrl +/− dùng để phóng chữ 2 ô soạn thảo, không phóng cả giao diện như mặc định của egui.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let (test_tx, test_rx) = std::sync::mpsc::channel();
        let (models_tx, models_rx) = std::sync::mpsc::channel();
        let (bridge_status_tx, bridge_status_rx) = std::sync::mpsc::channel();
        let show_settings = !config.has_valid_credentials();

        Self {
            config,
            enabled_flag,
            visible_flag,
            allow_quit,
            popup_size,
            trigger_rx,
            tray_rx,
            tray_handle,
            result_rx,
            result_tx,
            test_rx,
            test_tx,
            models_rx,
            models_tx,
            bridge_status_rx,
            bridge_status_tx,
            runtime,
            web_bridge,
            engine: Arc::new(tokio::sync::Mutex::new(TranslatorEngine::new())),
            bilive_hwnd,
            visible: initial_visible,
            hide_after_first_frame: !initial_visible,
            frame_count: 0,
            fonts,
            loaded_scripts: 0,
            show_settings,
            focus_vi_next_frame: false,
            target_ctx: None,
            vi_text: String::new(),
            translated_text: String::new(),
            status_text: "Sẵn sàng (Ctrl+Shift+Click vào ô nhập liệu)".to_string(),
            test_status: String::new(),
            models_status: String::new(),
            bridge_connected: (false, false),
            last_bridge_check: Instant::now() - Duration::from_secs(10),
            discovered_models: HashMap::new(),
            dirty_since: None,
            request_seq: 0,
            translation_task: None,
            manual_override: false,
            autostart_enabled: is_autostart_enabled(),
            startup_status: String::new(),
        }
    }

    fn show_window(
        &mut self,
        ctx: &egui::Context,
        logical_pos: Option<(f32, f32)>,
        phys_pos: Option<(i32, i32)>,
    ) {
        self.visible = true;
        self.hide_after_first_frame = false;
        self.visible_flag.store(true, Ordering::Relaxed);
        if let Some((lx, ly)) = logical_pos {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(lx, ly)));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        wake_and_focus_window(self.bilive_hwnd, phys_pos);
    }

    fn hide_window(&mut self, ctx: &egui::Context) {
        self.visible = false;
        self.visible_flag.store(false, Ordering::Relaxed);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        hide_window_win32(self.bilive_hwnd);
    }

    fn persist_config(&mut self) {
        self.config.enabled = self.enabled_flag.load(Ordering::Relaxed);
        if let Err(e) = save_config(&self.config) {
            tracing::warn!("Lưu cấu hình thất bại: {e}");
        }
    }

    fn change_editor_font(&mut self, delta: f32) {
        let next = (self.config.editor_font_size + delta)
            .round()
            .clamp(MIN_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE);
        if (next - self.config.editor_font_size).abs() > f32::EPSILON {
            self.config.editor_font_size = next;
            self.persist_config();
        }
    }

    /// Nạp font cho các bộ chữ vừa xuất hiện (mỗi bộ chữ chỉ nạp đúng 1 font, 1 lần).
    fn add_script_fonts(&mut self, ctx: &egui::Context, mask: u8) {
        let needed = mask & !self.loaded_scripts;
        if needed == 0 {
            return;
        }
        self.loaded_scripts |= needed;
        let groups: [(u8, &str, &[&str]); 4] = [
            (
                SCRIPT_JA,
                "cjk_ja",
                &[
                    "C:\\Windows\\Fonts\\meiryo.ttc",
                    "C:\\Windows\\Fonts\\YuGothR.ttc",
                    "C:\\Windows\\Fonts\\msgothic.ttc",
                ],
            ),
            (
                SCRIPT_ZH,
                "cjk_zh",
                &["C:\\Windows\\Fonts\\msyh.ttc", "C:\\Windows\\Fonts\\simsun.ttc"],
            ),
            (SCRIPT_KO, "cjk_ko", &["C:\\Windows\\Fonts\\malgun.ttf"]),
            (
                SCRIPT_TH,
                "thai",
                &["C:\\Windows\\Fonts\\leelawui.ttf", "C:\\Windows\\Fonts\\tahoma.ttf"],
            ),
        ];
        let mut changed = false;
        for (bit, name, paths) in groups {
            if needed & bit == 0 {
                continue;
            }
            if let Some(data) = paths.iter().find_map(|p| read_font(p)) {
                self.fonts.font_data.insert(name.to_owned(), data);
                self.fonts
                    .families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .push(name.to_owned());
                changed = true;
            }
        }
        if changed {
            ctx.set_fonts(self.fonts.clone());
            ctx.request_repaint();
        }
    }

    fn cancel_translation(&mut self) {
        if let Some(task) = self.translation_task.take() {
            task.abort();
        }
    }

    fn clear_draft(&mut self) {
        self.cancel_translation();
        self.vi_text.clear();
        self.translated_text.clear();
        self.manual_override = false;
        self.dirty_since = None;
        self.status_text = "Đã xóa nháp".to_string();
        let engine = self.engine.clone();
        self.runtime.spawn(async move {
            engine.lock().await.clear_session();
        });
    }

    fn refresh_bridge_status(&mut self, ctx: &egui::Context) {
        self.last_bridge_check = Instant::now();
        let bridge = self.web_bridge.clone();
        let tx = self.bridge_status_tx.clone();
        let repaint_ctx = ctx.clone();
        self.runtime.spawn(async move {
            let status = bridge.status_summary().await;
            let _ = tx.send(status);
            repaint_ctx.request_repaint();
        });
    }

    fn trigger_translation(&mut self, ctx: &egui::Context) {
        let input = self.vi_text.clone();
        self.cancel_translation();
        if input.trim().is_empty() {
            self.translated_text.clear();
            self.status_text = "Sẵn sàng".to_string();
            return;
        }
        self.request_seq += 1;
        let seq = self.request_seq;
        let provider = build_provider(&self.config, &self.web_bridge);
        let provider_sig = self.config.active_signature();
        let engine = self.engine.clone();
        let tx = self.result_tx.clone();
        let lang = self.config.target_lang;
        let tone = self.config.tone;
        let repaint_ctx = ctx.clone();

        self.status_text = format!("Đang dịch ({})...", provider.name());

        let task = self.runtime.spawn(async move {
            let mut guard = engine.lock().await;
            let res = guard
                .translate_incremental(&provider, &provider_sig, &input, lang, tone)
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
            repaint_ctx.request_repaint();
        });
        self.translation_task = Some(task.abort_handle());
    }

    fn trigger_connection_test(&mut self, ctx: &egui::Context) {
        let provider = build_provider(&self.config, &self.web_bridge);
        let tx = self.test_tx.clone();
        let lang = self.config.target_lang;
        let tone = self.config.tone;
        let repaint_ctx = ctx.clone();

        self.test_status = format!("Đang kiểm tra {}...", provider.name());

        self.runtime.spawn(async move {
            let started = Instant::now();
            let req = TranslateRequest {
                text: "Xin chào".to_string(),
                target_lang: lang,
                tone,
            };
            let res = provider
                .translate(&req)
                .await
                .map(|out| format!("OK ({} ms): {}", started.elapsed().as_millis(), out))
                .map_err(|e| format!("Lỗi: {e}"));
            let _ = tx.send(res);
            repaint_ctx.request_repaint();
        });
    }

    fn trigger_fetch_models(&mut self, ctx: &egui::Context) {
        let kind = self.config.active_provider;
        let provider = build_provider(&self.config, &self.web_bridge);
        let tx = self.models_tx.clone();
        let repaint_ctx = ctx.clone();

        self.models_status = format!("Đang kiểm tra model khả dụng ({})...", provider.name());

        self.runtime.spawn(async move {
            let res = provider.list_models().await.map_err(|e| e.to_string());
            let _ = tx.send(ModelsResultMsg { kind, result: res });
            repaint_ctx.request_repaint();
        });
    }

    fn detect_key_and_fetch_models(&mut self, ctx: &egui::Context) {
        let prev_kind = self.config.active_provider;
        let raw_key = self.config.active_profile().api_key.clone();
        match detect_provider_from_key(&raw_key) {
            Some(det) => {
                if det.kind != prev_kind {
                    self.config.profiles.get_mut(prev_kind).api_key.clear();
                }
                self.config.active_provider = det.kind;
                let profile = self.config.active_profile_mut();
                profile.api_key = raw_key;
                if let Some(ep) = det.suggested_endpoint {
                    profile.endpoint = ep;
                }
                self.test_status.clear();
                self.models_status =
                    format!("Đã nhận diện {} — đang tải danh sách model...", det.label);
                self.trigger_fetch_models(ctx);
            }
            None => {
                self.models_status = "Chưa nhận diện được định dạng key tự động. Chọn nhà cung cấp bên trên rồi bấm 'Kiểm tra model khả dụng'.".to_string();
            }
        }
    }

    fn export_and_paste(&mut self, ctx: &egui::Context) {
        let combined = format_bilingual(
            &self.vi_text,
            &self.translated_text,
            self.config.target_lang,
            self.config.output_mode,
            self.config.include_source,
        );
        if combined.is_empty() {
            return;
        }
        let hwnd = self.target_ctx.as_ref().map(|c| c.hwnd).unwrap_or(0);
        self.hide_window(ctx);
        match paste_into_target(hwnd, &combined) {
            Ok(()) => {
                self.clear_draft();
                self.status_text = "Đã xuất song ngữ ✓".to_string();
            }
            Err(e) => {
                self.show_window(ctx, None, None);
                self.status_text = format!("Lỗi dán (giữ nguyên nháp): {e}");
            }
        }
    }
}

impl eframe::App for BiLiveApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.config.enabled = self.enabled_flag.load(Ordering::Relaxed);
        self.persist_config();
        shutdown_mouse_hook();
        self.tray_handle.shutdown();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.config.enabled = self.enabled_flag.load(Ordering::Relaxed);

        if self.allow_quit.load(Ordering::SeqCst) {
            self.persist_config();
            shutdown_mouse_hook();
            self.tray_handle.shutdown();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_window(ctx);
        }

        // 1. Handle System Tray actions
        let mut pending_actions = Vec::new();
        while let Ok(action) = self.tray_rx.try_recv() {
            pending_actions.push(action);
        }
        for action in pending_actions {
            let pos = if !self.visible {
                let (w, h) = match action {
                    NativeTrayAction::ResetSize => (480.0, 360.0),
                    _ => (self.config.popup_width, self.config.popup_height),
                };
                let (_px, _py, lx, ly) = centered_pos_on_cursor_monitor(w, h);
                Some((lx, ly))
            } else {
                None
            };
            match action {
                NativeTrayAction::OpenComposer => {
                    self.show_settings = false;
                    self.focus_vi_next_frame = true;
                    self.show_window(ctx, pos, None);
                }
                NativeTrayAction::OpenSettings => {
                    self.show_settings = true;
                    self.show_window(ctx, pos, None);
                    self.refresh_bridge_status(ctx);
                }
                NativeTrayAction::ResetSize => {
                    self.config.popup_width = 480.0;
                    self.config.popup_height = 360.0;
                    if let Ok(mut g) = self.popup_size.lock() {
                        *g = (480.0, 360.0);
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        480.0, 360.0,
                    )));
                    self.persist_config();
                    self.show_window(ctx, pos, None);
                }
                NativeTrayAction::EnabledChanged => {
                    self.persist_config();
                }
                NativeTrayAction::Quit => {
                    self.allow_quit.store(true, Ordering::SeqCst);
                    self.persist_config();
                    shutdown_mouse_hook();
                    self.tray_handle.shutdown();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
            }
        }

        // 2. Handle Ctrl+Shift+Click trigger on verified input fields
        while let Ok(target) = self.trigger_rx.try_recv() {
            let (phys_x, phys_y, log_x, log_y) = compute_popup_position_from_metrics(
                &target,
                self.config.popup_width,
                self.config.popup_height,
            );
            self.target_ctx = Some(target);
            self.show_settings = false;
            self.focus_vi_next_frame = true;
            self.show_window(ctx, Some((log_x, log_y)), Some((phys_x, phys_y)));
        }

        // 3. Receive async translation, connection test, model discovery & bridge status
        while let Ok(msg) = self.result_rx.try_recv() {
            if msg.seq == self.request_seq && !self.manual_override {
                match msg.result {
                    Ok((text, note)) => {
                        let mask = script_mask(&text);
                        self.translated_text = text;
                        self.add_script_fonts(ctx, mask);
                        self.status_text = note;
                    }
                    Err(err) => {
                        self.status_text = format!("Lỗi: {err}");
                    }
                }
            }
        }
        while let Ok(res) = self.test_rx.try_recv() {
            self.test_status = match res {
                Ok(msg) | Err(msg) => msg,
            };
        }
        while let Ok(msg) = self.models_rx.try_recv() {
            match msg.result {
                Ok(models) => {
                    let count = models.len();
                    if msg.kind != ProviderKind::DeepLByok
                        && msg.kind != ProviderKind::GoogleTranslateWeb
                    {
                        let profile = self.config.profiles.get_mut(msg.kind);
                        if (profile.model.trim().is_empty()
                            || !models.iter().any(|m| m == &profile.model))
                            && !models.is_empty()
                        {
                            if let Some(best) = pick_preferred_chat_model(&models) {
                                profile.model = best;
                            }
                        }
                    }
                    self.discovered_models.insert(msg.kind, models);
                    self.models_status = format!(
                        "Key hợp lệ — tìm thấy {} mô hình khả dụng ({}).",
                        count,
                        msg.kind.label()
                    );
                }
                Err(err) => {
                    self.models_status = format!("Lỗi kiểm tra model: {err}");
                }
            }
        }
        while let Ok(status) = self.bridge_status_rx.try_recv() {
            self.bridge_connected = status;
        }

        if self.visible
            && self.show_settings
            && self.config.active_provider == ProviderKind::GoogleTranslateWeb
            && self.last_bridge_check.elapsed() >= Duration::from_secs(2)
        {
            self.refresh_bridge_status(ctx);
        }

        // 4. Debounce timer check
        if let Some(since) = self.dirty_since {
            let wait = Duration::from_millis(self.config.debounce_ms);
            let elapsed = since.elapsed();
            if elapsed >= wait {
                self.dirty_since = None;
                self.trigger_translation(ctx);
            } else {
                ctx.request_repaint_after(wait - elapsed);
            }
        }

        // 5. Persist resized popup dimensions only when visible
        if self.visible {
            let rect = ctx.screen_rect();
            if rect.width() >= 200.0
                && rect.height() >= 150.0
                && ((rect.width() - self.config.popup_width).abs() > 4.0
                    || (rect.height() - self.config.popup_height).abs() > 4.0)
            {
                self.config.popup_width = rect.width().max(340.0);
                self.config.popup_height = rect.height().max(260.0);
                if let Ok(mut g) = self.popup_size.lock() {
                    *g = (self.config.popup_width, self.config.popup_height);
                }
            }
        }

        // Cửa sổ đang ẩn (chạy dưới khay): không dựng giao diện, tránh tốn CPU vô ích.
        if !self.visible && !self.hide_after_first_frame {
            return;
        }

        // 6. Consume Esc and Ctrl+Enter BEFORE TextEdit handles keys
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if self.show_settings {
                self.show_settings = false;
            } else {
                self.hide_window(ctx);
            }
        }
        if !self.show_settings
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Enter))
        {
            self.export_and_paste(ctx);
        }
        if !self.show_settings {
            let (zoom_in, zoom_out) = ctx.input_mut(|i| {
                let zin = i.consume_key(egui::Modifiers::CTRL, egui::Key::Plus)
                    || i.consume_key(egui::Modifiers::CTRL, egui::Key::Equals);
                let zout = i.consume_key(egui::Modifiers::CTRL, egui::Key::Minus);
                (zin, zout)
            });
            if zoom_in {
                self.change_editor_font(1.0);
            }
            if zoom_out {
                self.change_editor_font(-1.0);
            }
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
                        if self.show_settings {
                            self.refresh_bridge_status(ctx);
                        }
                    }
                    ui.label(self.config.active_provider.label());
                });
            });
            ui.separator();

            if self.show_settings {
                self.render_settings(ctx, ui);
                return;
            }

            let avail_h = (ui.available_height() - 72.0).max(110.0);
            let box_h = avail_h * 0.48;

            let editor_font = egui::FontId::proportional(self.config.editor_font_size);

            // Step 4A: Vietnamese input (+ nút cỡ chữ cho cả 2 ô)
            ui.horizontal(|ui| {
                ui.label("Nhập tiếng Việt:");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_up = self.config.editor_font_size < MAX_EDITOR_FONT_SIZE;
                    let can_down = self.config.editor_font_size > MIN_EDITOR_FONT_SIZE;
                    if ui
                        .add_enabled(can_up, egui::Button::new(" + ").small())
                        .on_hover_text("Phóng to chữ (Ctrl + =)")
                        .clicked()
                    {
                        self.change_editor_font(1.0);
                    }
                    ui.small(format!("{:.0} pt", self.config.editor_font_size));
                    if ui
                        .add_enabled(can_down, egui::Button::new(" − ").small())
                        .on_hover_text("Thu nhỏ chữ (Ctrl + −)")
                        .clicked()
                    {
                        self.change_editor_font(-1.0);
                    }
                    ui.small("Cỡ chữ:");
                });
            });
            let vi_resp = ui.add_sized(
                [ui.available_width(), box_h],
                egui::TextEdit::multiline(&mut self.vi_text)
                    .font(editor_font.clone())
                    .hint_text("Gõ tiếng Việt tại đây..."),
            );
            if self.focus_vi_next_frame {
                vi_resp.request_focus();
                self.focus_vi_next_frame = false;
            }
            if vi_resp.changed() {
                let mask = script_mask(&self.vi_text);
                self.add_script_fonts(ctx, mask);
                self.manual_override = false;
                self.dirty_since = Some(Instant::now());
                self.status_text = format!("Chờ ngừng gõ ({}ms)...", self.config.debounce_ms);
                ctx.request_repaint_after(Duration::from_millis(self.config.debounce_ms));
            }

            // Horizontal divider between the two languages in the composer
            ui.add_space(3.0);
            ui.separator();
            ui.add_space(2.0);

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
                    .font(editor_font)
                    .hint_text("Bản dịch tự động hiển thị tại đây..."),
            );
            if tr_resp.changed() {
                self.manual_override = true;
                self.status_text = "Đã sửa tay".to_string();
            }

            ui.add_space(6.0);

            // Footer: Step 3 (Language/Mode/Tone) + Clear + Step 5 (Export)
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("lang_combo")
                    .selected_text(self.config.target_lang.display_name())
                    .show_ui(ui, |ui| {
                        for &lang in TargetLanguage::ALL {
                            if ui
                                .selectable_value(
                                    &mut self.config.target_lang,
                                    lang,
                                    lang.display_name(),
                                )
                                .changed()
                            {
                                self.manual_override = false;
                                self.trigger_translation(ctx);
                            }
                        }
                    });

                egui::ComboBox::from_id_salt("mode_combo")
                    .selected_text(self.config.output_mode.label())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.config.output_mode,
                            OutputMode::ChatNewline,
                            OutputMode::ChatNewline.label(),
                        );
                        ui.selectable_value(
                            &mut self.config.output_mode,
                            OutputMode::ChatCompact,
                            OutputMode::ChatCompact.label(),
                        );
                        ui.selectable_value(
                            &mut self.config.output_mode,
                            OutputMode::ChatSlash,
                            OutputMode::ChatSlash.label(),
                        );
                        ui.selectable_value(
                            &mut self.config.output_mode,
                            OutputMode::EmailBlock,
                            OutputMode::EmailBlock.label(),
                        );
                    });

                ui.checkbox(&mut self.config.include_source, "Gồm văn bản gốc");

                // Văn phong chỉ có tác dụng với Gemini/OpenAI/Ollama; Google Translate và DeepL bỏ qua.
                if self.config.active_provider.supports_tone()
                    && ui.button(self.config.tone.label()).clicked()
                {
                    self.config.tone = match self.config.tone {
                        Tone::Casual => Tone::Formal,
                        Tone::Formal => Tone::Casual,
                    };
                    self.manual_override = false;
                    self.trigger_translation(ctx);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Xuất kết quả (Ctrl+Enter)").clicked() {
                        self.export_and_paste(ctx);
                    }
                    if ui.button("Xóa").clicked() {
                        self.clear_draft();
                    }
                });
            });
        });

        if self.hide_after_first_frame {
            if self.frame_count == 0 {
                self.frame_count = 1;
                ctx.request_repaint();
            } else {
                self.hide_after_first_frame = false;
                self.hide_window(ctx);
            }
        }
    }
}

impl BiLiveApp {
    fn render_settings(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.heading("Cài đặt động cơ dịch");
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label("Chế độ dịch:");
            egui::ComboBox::from_id_salt("provider_kind")
                .selected_text(self.config.active_provider.label())
                .show_ui(ui, |ui| {
                    for &kind in ProviderKind::ALL {
                        if ui
                            .selectable_value(&mut self.config.active_provider, kind, kind.label())
                            .changed()
                        {
                            self.test_status.clear();
                            self.models_status.clear();
                            if kind == ProviderKind::GoogleTranslateWeb {
                                self.refresh_bridge_status(ctx);
                            }
                        }
                    }
                });
        });

        let active_kind = self.config.active_provider;

        if active_kind == ProviderKind::GoogleTranslateWeb {
            let (ext_ok, tab_ok) = self.bridge_connected;
            ui.add_space(4.0);
            ui.group(|ui| {
                ui.label(format!(
                    "1. Extension Chrome/Edge: {}",
                    if ext_ok {
                        "Đã kết nối ✓"
                    } else {
                        "Chưa kết nối"
                    }
                ));
                ui.label(format!(
                    "2. Tab translate.google.com: {}",
                    if tab_ok {
                        "Đang mở ✓"
                    } else {
                        "Chưa thấy tab mở"
                    }
                ));
                ui.small("Hướng dẫn: Mở chrome://extensions (hoặc edge://extensions) → bật Developer mode → Load unpacked thư mục 'chrome_extension' cạnh BiLive.exe → mở 1 tab Google Translate.");
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Mở tab Google Translate").clicked() {
                    let _ = std::process::Command::new("cmd")
                        .args([
                            "/C",
                            "start",
                            "",
                            "https://translate.google.com/?sl=vi&tl=en&op=translate",
                        ])
                        .spawn();
                }
                if ui.button("Mở thư mục chrome_extension").clicked() {
                    if let Some(dir) = find_extension_dir() {
                        let _ = std::process::Command::new("explorer").arg(dir).spawn();
                    }
                }
                if ui.button("Làm mới trạng thái").clicked() {
                    self.refresh_bridge_status(ctx);
                }
            });
        } else {
            if active_kind.requires_api_key() {
                ui.horizontal(|ui| {
                    ui.label("API Key:");
                    let key_ref = &mut self.config.active_profile_mut().api_key;
                    ui.add(egui::TextEdit::singleline(key_ref).password(true));
                });
                if secret_store_available() {
                    ui.small("🔒 API key được lưu mã hóa trong Windows Credential Manager, không ghi vào config.toml.");
                }
            }

            if active_kind != ProviderKind::DeepLByok {
                let fetched_list = self.discovered_models.get(&active_kind).cloned();
                ui.horizontal(|ui| {
                    ui.label("Model:");
                    let model_ref = &mut self.config.active_profile_mut().model;
                    ui.text_edit_singleline(model_ref);
                    if let Some(models) = fetched_list {
                        egui::ComboBox::from_id_salt("discovered_models_combo")
                            .selected_text("Chọn model khả dụng")
                            .show_ui(ui, |ui| {
                                for m in &models {
                                    ui.selectable_value(model_ref, m.clone(), m);
                                }
                            });
                    }
                });
            }

            ui.horizontal(|ui| {
                ui.label("Endpoint:");
                ui.text_edit_singleline(&mut self.config.active_profile_mut().endpoint);
            });

            if active_kind == ProviderKind::OpenAiByok {
                ui.horizontal_wrapped(|ui| {
                    ui.small("Preset:");
                    if ui.small_button("OpenAI").clicked() {
                        let p = self.config.active_profile_mut();
                        p.endpoint = "https://api.openai.com/v1/chat/completions".to_string();
                        p.model = "gpt-4o-mini".to_string();
                    }
                    if ui.small_button("NVIDIA NIM").clicked() {
                        let p = self.config.active_profile_mut();
                        p.endpoint = "https://integrate.api.nvidia.com/v1/chat/completions".to_string();
                        p.model = "meta/llama-3.3-70b-instruct".to_string();
                    }
                    if ui.small_button("OpenRouter").clicked() {
                        let p = self.config.active_profile_mut();
                        p.endpoint = "https://openrouter.ai/api/v1/chat/completions".to_string();
                        p.model = "google/gemini-2.5-flash".to_string();
                    }
                    if ui.small_button("Groq").clicked() {
                        let p = self.config.active_profile_mut();
                        p.endpoint = "https://api.groq.com/openai/v1/chat/completions".to_string();
                        p.model = "llama-3.3-70b-versatile".to_string();
                    }
                });
            }

            if active_kind == ProviderKind::DeepLByok {
                ui.horizontal(|ui| {
                    ui.label("DeepL EN:");
                    egui::ComboBox::from_id_salt("deepl_en_variant")
                        .selected_text(&self.config.deepl_english_variant)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.config.deepl_english_variant,
                                "EN-US".to_string(),
                                "EN-US (American)",
                            );
                            ui.selectable_value(
                                &mut self.config.deepl_english_variant,
                                "EN-GB".to_string(),
                                "EN-GB (British)",
                            );
                        });
                });
            }
        }

        ui.add_space(6.0);
        ui.group(|ui| {
            ui.label("Khởi động");
            let mut autostart = self.autostart_enabled;
            if ui
                .checkbox(&mut autostart, "Chạy cùng Windows")
                .on_hover_text("Tự mở BiLive khi đăng nhập Windows (chỉ cho tài khoản hiện tại)")
                .changed()
            {
                match set_autostart(autostart) {
                    Ok(()) => {
                        self.autostart_enabled = autostart;
                        self.startup_status = if autostart {
                            "Đã bật chạy cùng Windows ✓".to_string()
                        } else {
                            "Đã tắt chạy cùng Windows".to_string()
                        };
                    }
                    Err(e) => {
                        self.autostart_enabled = is_autostart_enabled();
                        self.startup_status = format!("Lỗi: {e}");
                    }
                }
            }
            if ui
                .checkbox(&mut self.config.start_in_tray, "Chạy thẳng xuống system tray")
                .on_hover_text("Khi mở BiLive chỉ hiện icon ở khay hệ thống, không bật cửa sổ")
                .changed()
            {
                self.persist_config();
            }
            if !self.startup_status.is_empty() {
                ui.small(&self.startup_status);
            }
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Debounce (ms):");
            ui.add(egui::Slider::new(&mut self.config.debounce_ms, 200..=800));
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if active_kind != ProviderKind::GoogleTranslateWeb
                && ui.button("Kiểm tra model khả dụng").clicked()
            {
                self.trigger_fetch_models(ctx);
            }
            if active_kind.requires_api_key()
                && ui.button("Tự nhận diện Key & Quét model").clicked()
            {
                self.detect_key_and_fetch_models(ctx);
            }
            if ui.button("Test dịch nhanh").clicked() {
                self.trigger_connection_test(ctx);
            }
            if ui.button("Lưu & Quay lại").clicked() {
                self.persist_config();
                self.show_settings = false;
                if !self.vi_text.trim().is_empty() {
                    self.manual_override = false;
                    self.trigger_translation(ctx);
                }
            }
        });

        if !self.models_status.is_empty() {
            ui.add_space(4.0);
            ui.small(&self.models_status);
        }
        if !self.test_status.is_empty() {
            ui.add_space(2.0);
            ui.small(&self.test_status);
        }
    }
}

fn pick_preferred_chat_model(models: &[String]) -> Option<String> {
    if models.is_empty() {
        return None;
    }
    let blocked = [
        "embed",
        "rerank",
        "guard",
        "reward",
        "whisper",
        "tts",
        "dall-e",
        "moderation",
        "image",
        "audio",
        "speech",
        "deplot",
        "kosmos",
        "fuyu",
        "neva",
        "paligemma",
        "vila",
    ];
    let preferred = [
        "meta/llama-3.3-70b-instruct",
        "meta/llama-3.1-8b-instruct",
        "gpt-4o-mini",
        "gemini-2.5-flash",
        "qwen2.5",
        "instruct",
        "chat",
        "llama-3",
        "qwen",
        "gemma",
        "deepseek",
        "mistral",
        "nemotron",
    ];

    let chat_candidates: Vec<&String> = models
        .iter()
        .filter(|m| {
            let low = m.to_ascii_lowercase();
            !blocked.iter().any(|b| low.contains(b))
        })
        .collect();

    for pat in preferred {
        if let Some(found) = chat_candidates
            .iter()
            .find(|m| m.to_ascii_lowercase().contains(pat))
        {
            return Some((*found).clone());
        }
    }

    chat_candidates
        .first()
        .map(|m| (*m).clone())
        .or_else(|| models.first().cloned())
}

fn find_extension_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("chrome_extension");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    let cwd_candidate = PathBuf::from("extension");
    if cwd_candidate.exists() {
        return Some(cwd_candidate);
    }
    None
}

const SCRIPT_JA: u8 = 1;
const SCRIPT_ZH: u8 = 2;
const SCRIPT_KO: u8 = 4;
const SCRIPT_TH: u8 = 8;

/// Đọc font hệ thống và giữ cố định trong bộ nhớ (chỉ một bản, không bị egui sao chép lại).
fn read_font(path: &str) -> Option<egui::FontData> {
    let bytes = std::fs::read(path).ok()?;
    let leaked: &'static [u8] = Box::leak(bytes.into_boxed_slice());
    Some(egui::FontData::from_static(leaked))
}

/// Font nền chỉ gồm Segoe UI (phủ tiếng Việt + Latin). Các font CJK/Thái mỗi cái 10–20 MB nên
/// không nạp sẵn: trước đây nạp cả 10 font lúc khởi động làm app chiếm hơn 300 MB dù đang ẩn.
fn base_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    for (name, path) in [
        ("vietnamese_ui", "C:\\Windows\\Fonts\\segoeui.ttf"),
        ("vietnamese_fallback", "C:\\Windows\\Fonts\\arial.ttf"),
    ] {
        if let Some(data) = read_font(path) {
            fonts.font_data.insert(name.to_owned(), data);
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, name.to_owned());
            break;
        }
    }
    fonts
}

/// Cho biết văn bản cần những bộ chữ nào ngoài Latin/Việt.
fn script_mask(text: &str) -> u8 {
    let mut mask = 0u8;
    for c in text.chars() {
        let u = c as u32;
        if u < 0x0E00 {
            continue;
        }
        match u {
            0x0E00..=0x0E7F => mask |= SCRIPT_TH,
            0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => mask |= SCRIPT_JA,
            0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => mask |= SCRIPT_KO,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0x3000..=0x303F | 0xFF00..=0xFFEF => {
                mask |= SCRIPT_ZH
            }
            _ => {}
        }
    }
    // Có kana thì font tiếng Nhật đã phủ cả chữ Hán.
    if mask & SCRIPT_JA != 0 {
        mask &= !SCRIPT_ZH;
    }
    mask
}

/// Returns `(phys_x, phys_y, logical_x, logical_y)` for positioning the popup cleanly
/// above (or below if near top edge) the target input box, clamped within monitor work area.
pub fn compute_popup_position_from_metrics(
    target: &TargetInputContext,
    popup_w: f32,
    popup_h: f32,
) -> (i32, i32, f32, f32) {
    let scale = (target.monitor_dpi.max(96) as f32) / 96.0;
    let work_l = target.work_left as f32 / scale;
    let work_t = target.work_top as f32 / scale;
    let work_r = target.work_right as f32 / scale;
    let work_b = target.work_bottom as f32 / scale;

    let anchor_l = target.anchor_left as f32 / scale;
    let anchor_t = target.anchor_top as f32 / scale;
    let anchor_b = target.anchor_bottom as f32 / scale;

    let margin = 8.0;

    let mut pos_y = anchor_t - popup_h - 14.0;
    if pos_y < work_t + margin {
        pos_y = anchor_b + 10.0;
    }

    let max_x = (work_r - popup_w - margin).max(work_l + margin);
    let max_y = (work_b - popup_h - margin).max(work_t + margin);
    let log_x = anchor_l.clamp(work_l + margin, max_x);
    let log_y = pos_y.clamp(work_t + margin, max_y);

    let phys_x = (log_x * scale).round() as i32;
    let phys_y = (log_y * scale).round() as i32;
    (phys_x, phys_y, log_x, log_y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flips_below_when_near_top_and_handles_dpi() {
        let target = TargetInputContext {
            hwnd: 1,
            anchor_left: 300,
            anchor_top: 120,
            anchor_right: 900,
            anchor_bottom: 180,
            work_left: 0,
            work_top: 0,
            work_right: 2880,
            work_bottom: 1620,
            monitor_dpi: 144, // 150% scaling -> logical 1920x1080
            control_name: "Subject".to_string(),
        };
        let (px, py, lx, ly) = compute_popup_position_from_metrics(&target, 480.0, 360.0);
        assert!((lx - 200.0).abs() < 0.01);
        assert!((ly - 130.0).abs() < 0.01);
        assert_eq!(px, 300);
        assert_eq!(py, 195);
    }

    #[test]
    fn clamps_on_negative_secondary_monitor() {
        let target = TargetInputContext {
            hwnd: 1,
            anchor_left: -200,
            anchor_top: 800,
            anchor_right: -10,
            anchor_bottom: 840,
            work_left: -1920,
            work_top: 0,
            work_right: 0,
            work_bottom: 1040,
            monitor_dpi: 96,
            control_name: "Chat".to_string(),
        };
        let (px, py, lx, ly) = compute_popup_position_from_metrics(&target, 480.0, 360.0);
        assert!((lx - (-488.0)).abs() < 0.01);
        assert!((ly - 426.0).abs() < 0.01);
        assert_eq!(px, -488);
        assert_eq!(py, 426);
    }

    #[test]
    fn picks_chat_instruct_model_over_embedding_on_nvidia_catalog() {
        let catalog = vec![
            "adept/fuyu-8b".to_string(),
            "baai/bge-m3".to_string(),
            "meta/llama-3.3-70b-instruct".to_string(),
            "nvidia/nv-embedqa-e5-v5".to_string(),
        ];
        assert_eq!(
            pick_preferred_chat_model(&catalog).as_deref(),
            Some("meta/llama-3.3-70b-instruct")
        );
    }
}

#[cfg(test)]
mod font_tests {
    use super::*;

    #[test]
    fn script_mask_nhan_dien_bo_chu() {
        assert_eq!(script_mask("Xin chào, đây là tiếng Việt"), 0);
        assert_eq!(script_mask("Hello world 123"), 0);
        assert_eq!(script_mask("こんにちは世界"), SCRIPT_JA);
        assert_eq!(script_mask("你好，世界"), SCRIPT_ZH);
        assert_eq!(script_mask("안녕하세요"), SCRIPT_KO);
        assert_eq!(script_mask("สวัสดี"), SCRIPT_TH);
        assert_eq!(script_mask("Hi こんにちは 안녕"), SCRIPT_JA | SCRIPT_KO);
    }
}
