use crate::icons::{make_image, AppIcons};
use crate::secure::save_config;
use crate::theme::{
    apply_modern_theme, draw_mic_icon, draw_rewrite_wand_icon, editor_card_frame, primary_button,
    section_card_frame, status_color, ACCENT, ACCENT_SOFT, BG_SUBTLE, BORDER_INPUT, MIC_REC_DIM,
    MIC_REC_FILL, MIC_REC_STROKE, REWRITE_ACCENT, REWRITE_SOFT, TEXT_MUTED, TEXT_SECONDARY,
};
use crate::tray::{NativeTrayAction, TrayHandle};
use crate::voice_bridge::{
    apply_imported_ini, calib_target_label, current_coord_profile, to_win_app, to_win_layout,
    to_win_mode, VoiceBgEvent, VoiceUiState,
};
use bilive_core::config::{
    detect_provider_from_key, AppConfig, ProviderKind, VoiceAppKind, VoiceControlMode,
    DEFAULT_EDITOR_SPLIT_RATIO, MAX_DEBOUNCE_MS, MAX_EDITOR_FONT_SIZE, MAX_EDITOR_SPLIT_RATIO,
    MIN_DEBOUNCE_MS, MIN_EDITOR_FONT_SIZE, MIN_EDITOR_SPLIT_RATIO,
};
use bilive_core::diag_log;
use bilive_core::engine::{rewrite_with_failover, TranslatorEngine};
use bilive_core::failover::ProviderHealth;
use bilive_core::formatter::{
    append_voice_text, compose_with_baseline, extract_new_after_baseline, format_bilingual,
    voice_paste_suffix,
};
use bilive_core::history::TranslationHistory;
use bilive_core::providers::google_translate::{google_sub_label, GOOGLE_SUB_ENDPOINTS};
use bilive_core::providers::build_provider;
use bilive_core::{OutputMode, TargetLanguage, Tone};
use bilive_win32::{
    arrange_b_window, centered_pos_on_cursor_monitor, copy_to_clipboard, display_friendly_name,
    display_signature, hide_window_win32, import_voicetoapp_inis, is_autostart_enabled,
    list_b_windows, local_time_label, parse_hotkey_packed, paste_into_target,
    paste_into_target_preserving_clipboard, replace_target_text, run_calib_capture,
    secret_store_available, set_autostart, shutdown_mouse_hook, start_voice_on_b,
    stop_and_fetch_from_b, wake_and_focus_window, wake_window_no_activate, window_rect_metrics,
    TargetInputContext, TargetSyncController, TargetTextEvent, WinVoiceCalibTarget,
    WinVoiceStartRequest, WinVoiceStopRequest, WinVoiceWindow,
};
use eframe::egui;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MIN_EDITOR_BOX_H: f32 = 68.0;
const MAX_EDITOR_AUTO_BOX_H: f32 = 380.0;
const MAX_AUTO_LINES: usize = 10;
const WINDOW_CHROME_H: f32 = 140.0;
const COMPACT_CHROME_H: f32 = 158.0;
const MIN_COMPACT_WIN_H: f32 = 228.0;

pub struct TranslationResultMsg {
    pub seq: u64,
    pub result: Result<TranslationSuccess, String>,
}

pub struct TranslationSuccess {
    pub text: String,
    pub note: String,
    pub used_provider: ProviderKind,
    pub used_label: String,
    pub fallback_reason: Option<String>,
}

pub struct RewriteResultMsg {
    pub seq: u64,
    pub result: Result<RewriteSuccess, String>,
}

pub struct RewriteSuccess {
    pub text: String,
    pub used_label: String,
    pub fallback_reason: Option<String>,
}

pub struct ModelsResultMsg {
    pub kind: ProviderKind,
    pub result: Result<Vec<String>, String>,
}

pub struct BiLiveApp {
    config: AppConfig,
    enabled_flag: Arc<AtomicBool>,
    visible_flag: Arc<AtomicBool>,
    hide_vi_flag: Arc<AtomicBool>,
    allow_quit: Arc<AtomicBool>,
    popup_size: Arc<Mutex<(f32, f32)>>,
    trigger_rx: Receiver<TargetInputContext>,
    target_text_rx: Receiver<TargetTextEvent>,
    export_hotkey_rx: Receiver<()>,
    voice_hotkey_rx: Receiver<()>,
    voice_tx: Sender<VoiceBgEvent>,
    voice_rx: Receiver<VoiceBgEvent>,
    target_sync: TargetSyncController,
    tray_rx: Receiver<NativeTrayAction>,
    tray_handle: Arc<TrayHandle>,
    result_rx: Receiver<TranslationResultMsg>,
    result_tx: Sender<TranslationResultMsg>,
    rewrite_rx: Receiver<RewriteResultMsg>,
    rewrite_tx: Sender<RewriteResultMsg>,
    test_rx: Receiver<Result<String, String>>,
    test_tx: Sender<Result<String, String>>,
    models_rx: Receiver<ModelsResultMsg>,
    models_tx: Sender<ModelsResultMsg>,
    runtime: tokio::runtime::Handle,
    health: Arc<ProviderHealth>,
    engine: Arc<tokio::sync::Mutex<TranslatorEngine>>,
    bilive_hwnd: isize,
    last_used_provider: Option<ProviderKind>,
    last_used_label: String,
    last_fallback_reason: Option<String>,

    icons: AppIcons,
    history: TranslationHistory,
    visible: bool,
    hide_after_first_frame: bool,
    frame_count: u8,
    /// Bộ font hiện tại của egui (font CJK/Thái chỉ được thêm khi bản dịch thực sự cần).
    fonts: egui::FontDefinitions,
    loaded_scripts: u8,
    show_settings: bool,
    show_history: bool,
    history_search: String,
    history_status: String,
    confirm_clear_history: bool,
    focus_vi_next_frame: bool,
    target_ctx: Option<TargetInputContext>,
    target_full_text: String,
    target_baseline: String,
    target_sync_new_only: bool,
    target_unreadable: bool,
    suppress_poll_until: Option<Instant>,
    last_watching_state: bool,
    last_intercept_hwnd: isize,
    vi_text: String,
    translated_text: String,
    status_text: String,
    test_status: String,
    models_status: String,
    discovered_models: HashMap<ProviderKind, Vec<String>>,
    dirty_since: Option<Instant>,
    request_seq: u64,
    rewrite_seq: u64,
    rewrite_in_flight: bool,
    /// Task dịch đang chạy; bị hủy ngay khi có yêu cầu mới/xóa nháp để không xếp hàng các
    /// yêu cầu cũ (trước đây chúng vẫn chạy hết và giữ khóa engine).
    translation_task: Option<tokio::task::AbortHandle>,
    rewrite_task: Option<tokio::task::AbortHandle>,
    vi_focused: bool,
    tr_focused: bool,
    manual_override: bool,
    autostart_enabled: bool,
    startup_status: String,
    base_popup_height: f32,
    last_auto_height: Option<f32>,
    user_pinned_split: bool,
    anchor_above_target: bool,
    expected_outer_pos_phys: Option<(i32, i32)>,
    last_programmatic_move: Instant,
    voice_state: VoiceUiState,
    voice_pinned_hwnd: isize,
    voice_window_choices: Vec<WinVoiceWindow>,
    voice_show_window_picker: bool,
    voice_calib_active: Option<WinVoiceCalibTarget>,
    voice_settings_status: String,
    last_voice_hotkey_spec: u32,
    voice_blink_started: Instant,
    voice_hold_until_target_nonempty: bool,
}

impl BiLiveApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: AppConfig,
        enabled_flag: Arc<AtomicBool>,
        visible_flag: Arc<AtomicBool>,
        hide_vi_flag: Arc<AtomicBool>,
        allow_quit: Arc<AtomicBool>,
        popup_size: Arc<Mutex<(f32, f32)>>,
        trigger_rx: Receiver<TargetInputContext>,
        target_text_rx: Receiver<TargetTextEvent>,
        export_hotkey_rx: Receiver<()>,
        voice_hotkey_rx: Receiver<()>,
        target_sync: TargetSyncController,
        tray_rx: Receiver<NativeTrayAction>,
        tray_handle: Arc<TrayHandle>,
        runtime: tokio::runtime::Handle,
        bilive_hwnd: isize,
        initial_visible: bool,
    ) -> Self {
        let fonts = base_fonts();
        cc.egui_ctx.set_fonts(fonts.clone());
        apply_modern_theme(&cc.egui_ctx);
        // Ctrl +/− dùng để phóng chữ 2 ô soạn thảo, không phóng cả giao diện như mặc định của egui.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let icons = AppIcons::load(&cc.egui_ctx);
        let history = TranslationHistory::load();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let (rewrite_tx, rewrite_rx) = std::sync::mpsc::channel();
        let (test_tx, test_rx) = std::sync::mpsc::channel();
        let (models_tx, models_rx) = std::sync::mpsc::channel();
        let (voice_tx, voice_rx) = std::sync::mpsc::channel();
        let show_settings = !config.has_valid_credentials();
        let base_popup_height = config.popup_height.max(260.0);

        let health = Arc::new(ProviderHealth::new());
        let engine = Arc::new(tokio::sync::Mutex::new(TranslatorEngine::new_with_health(
            health.clone(),
        )));

        Self {
            config,
            enabled_flag,
            visible_flag,
            hide_vi_flag,
            allow_quit,
            popup_size,
            trigger_rx,
            target_text_rx,
            export_hotkey_rx,
            voice_hotkey_rx,
            voice_tx,
            voice_rx,
            target_sync,
            tray_rx,
            tray_handle,
            result_rx,
            result_tx,
            rewrite_rx,
            rewrite_tx,
            test_rx,
            test_tx,
            models_rx,
            models_tx,
            runtime,
            health,
            engine,
            bilive_hwnd,
            last_used_provider: None,
            last_used_label: String::new(),
            last_fallback_reason: None,
            icons,
            history,
            visible: initial_visible,
            hide_after_first_frame: !initial_visible,
            frame_count: 0,
            fonts,
            loaded_scripts: 0,
            show_settings,
            show_history: false,
            history_search: String::new(),
            history_status: String::new(),
            confirm_clear_history: false,
            focus_vi_next_frame: false,
            target_ctx: None,
            target_full_text: String::new(),
            target_baseline: String::new(),
            target_sync_new_only: false,
            target_unreadable: false,
            suppress_poll_until: None,
            last_watching_state: false,
            last_intercept_hwnd: 0,
            vi_text: String::new(),
            translated_text: String::new(),
            status_text: "Sẵn sàng (Ctrl+Shift+Click vào ô nhập liệu)".to_string(),
            test_status: String::new(),
            models_status: String::new(),
            discovered_models: HashMap::new(),
            dirty_since: None,
            request_seq: 0,
            rewrite_seq: 0,
            rewrite_in_flight: false,
            translation_task: None,
            rewrite_task: None,
            vi_focused: false,
            tr_focused: false,
            manual_override: false,
            autostart_enabled: is_autostart_enabled(),
            startup_status: String::new(),
            base_popup_height,
            last_auto_height: None,
            user_pinned_split: false,
            anchor_above_target: false,
            expected_outer_pos_phys: None,
            last_programmatic_move: Instant::now() - Duration::from_secs(5),
            voice_state: VoiceUiState::Idle,
            voice_pinned_hwnd: 0,
            voice_window_choices: Vec::new(),
            voice_show_window_picker: false,
            voice_calib_active: None,
            voice_settings_status: String::new(),
            last_voice_hotkey_spec: 0,
            voice_blink_started: Instant::now(),
            voice_hold_until_target_nonempty: false,
        }
    }

    fn sync_target_hooks(&mut self) {
        self.hide_vi_flag
            .store(self.config.hide_vi_input, Ordering::Relaxed);
        let in_composer = self.visible && !self.show_settings && !self.show_history;
        let active_sync = in_composer && self.config.hide_vi_input && self.target_ctx.is_some();
        if active_sync != self.last_watching_state {
            self.last_watching_state = active_sync;
            self.target_sync.set_watching(active_sync);
        }
        let intercept_hwnd = if active_sync && self.config.enabled {
            self.target_ctx.as_ref().map(|t| t.hwnd).unwrap_or(0)
        } else {
            0
        };
        if intercept_hwnd != self.last_intercept_hwnd {
            self.last_intercept_hwnd = intercept_hwnd;
            self.target_sync
                .set_intercept_ctrl_enter_hwnd(intercept_hwnd);
        }
        let want_voice_spec = if self.config.enabled
            && self.config.voice.hotkey_enabled
            && !self.show_settings
            && self.voice_calib_active.is_none()
        {
            parse_hotkey_packed(&self.config.voice.hotkey)
        } else {
            0
        };
        if want_voice_spec != self.last_voice_hotkey_spec {
            self.last_voice_hotkey_spec = want_voice_spec;
            self.target_sync.set_voice_hotkey(want_voice_spec);
        }
    }

    fn toggle_voice_recording(&mut self, ctx: &egui::Context) {
        match self.voice_state {
            VoiceUiState::Idle => self.start_voice_recording(ctx),
            VoiceUiState::Recording => self.stop_voice_and_fetch(ctx, true),
            VoiceUiState::Starting | VoiceUiState::Fetching => {}
        }
    }

    fn start_voice_recording(&mut self, ctx: &egui::Context) {
        if self.voice_state != VoiceUiState::Idle {
            return;
        }
        let app = self.config.voice.active_app;
        let prof = self.config.voice.active_profile().clone();
        let layout = current_coord_profile(&prof).map(|p| to_win_layout(&p));
        let req = WinVoiceStartRequest {
            app: to_win_app(app),
            mode: to_win_mode(prof.control_mode),
            mic_key: prof.mic_key,
            layout,
            auto_layout: self.config.voice.auto_layout,
            beep: self.config.voice.beep,
            pinned_hwnd: self.voice_pinned_hwnd,
            return_hwnd: self.bilive_hwnd,
        };
        self.voice_state = VoiceUiState::Starting;
        self.status_text = format!("Đang bật mic ({})...", app.label());
        let tx = self.voice_tx.clone();
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            let ev = match start_voice_on_b(&req) {
                Ok(_) => VoiceBgEvent::Started,
                Err(e) => VoiceBgEvent::StartFailed(e),
            };
            let _ = tx.send(ev);
            repaint_ctx.request_repaint();
        });
    }

    fn stop_voice_and_fetch(&mut self, ctx: &egui::Context, stop_first: bool) {
        if self.voice_state != VoiceUiState::Recording {
            return;
        }
        let app = self.config.voice.active_app;
        let prof = self.config.voice.active_profile().clone();
        let layout = current_coord_profile(&prof).map(|p| to_win_layout(&p));
        let target_hwnd = if self.config.hide_vi_input {
            self.target_ctx
                .as_ref()
                .map(|t| t.hwnd)
                .filter(|&h| h != 0)
                .unwrap_or(0)
        } else {
            0
        };
        let req = WinVoiceStopRequest {
            app: to_win_app(app),
            mode: to_win_mode(prof.control_mode),
            mic_key: prof.mic_key,
            input_key: prof.input_key,
            layout,
            auto_layout: self.config.voice.auto_layout,
            keep_clipboard: self.config.voice.keep_clipboard,
            beep: self.config.voice.beep,
            pinned_hwnd: self.voice_pinned_hwnd,
            bilive_hwnd: self.bilive_hwnd,
            target_hwnd,
            stop_first,
        };
        self.voice_state = VoiceUiState::Fetching;
        self.status_text = format!("Đang lấy chữ từ {}...", app.label());
        let tx = self.voice_tx.clone();
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            let ev = match stop_and_fetch_from_b(&req) {
                Ok(text) => VoiceBgEvent::TextReady(text),
                Err(err) => VoiceBgEvent::FetchFailed {
                    message: err.message,
                    still_recording: err.still_recording,
                },
            };
            let _ = tx.send(ev);
            repaint_ctx.request_repaint();
        });
    }

    fn start_voice_calib(&mut self, ctx: &egui::Context, target: WinVoiceCalibTarget) {
        if self.voice_calib_active.is_some() {
            return;
        }
        let app = self.config.voice.active_app;
        let prof = self.config.voice.active_profile().clone();
        let existing_layout = current_coord_profile(&prof).map(|p| to_win_layout(&p));
        let pinned = self.voice_pinned_hwnd;
        let return_hwnd = self.bilive_hwnd;
        self.voice_calib_active = Some(target);
        self.voice_settings_status = format!(
            "Đang cài {}: rê chuột lên nút đó ở cửa sổ {} rồi bấm Enter (Esc để hủy)...",
            calib_target_label(target),
            app.label()
        );
        let tx = self.voice_tx.clone();
        let repaint_ctx = ctx.clone();
        std::thread::spawn(move || {
            let ev = match run_calib_capture(
                to_win_app(app),
                pinned,
                target,
                existing_layout.as_ref(),
                return_hwnd,
            ) {
                Ok(res) => VoiceBgEvent::CalibDone(res),
                Err(e) => VoiceBgEvent::CalibFailed(e),
            };
            let _ = tx.send(ev);
            repaint_ctx.request_repaint();
        });
    }

    fn deliver_voice_text(&mut self, ctx: &egui::Context, incoming: &str) {
        let trimmed = incoming.trim_matches(|c| c == '\r' || c == '\n');
        if trimmed.trim().is_empty() {
            return;
        }

        if self.config.hide_vi_input {
            if let Some(target) = self.target_ctx.clone() {
                if target.hwnd != 0 {
                    let paste_text = voice_paste_suffix(&self.target_full_text, trimmed);
                    match paste_into_target_preserving_clipboard(
                        target.hwnd,
                        &paste_text,
                        self.config.voice.keep_clipboard,
                    ) {
                        Ok(()) => {
                            wake_window_no_activate(self.bilive_hwnd, None);
                            ctx.request_repaint_after(Duration::from_millis(150));

                            let was_unreadable = !target.can_read_text || self.target_unreadable;
                            self.voice_hold_until_target_nonempty = was_unreadable;
                            self.target_full_text =
                                append_voice_text(&self.target_full_text, trimmed);
                            let next_vi = if self.target_sync_new_only {
                                extract_new_after_baseline(
                                    &self.target_full_text,
                                    &mut self.target_baseline,
                                )
                            } else {
                                self.target_full_text.clone()
                            };
                            self.vi_text = next_vi;
                            self.target_sync
                                .reset_last_text(Some(self.target_full_text.clone()));
                            self.suppress_poll_until =
                                Some(Instant::now() + Duration::from_millis(650));

                            let mask = script_mask(&self.vi_text);
                            self.add_script_fonts(ctx, mask);
                            self.manual_override = false;
                            self.dirty_since = None;
                            self.trigger_translation(ctx);
                            return;
                        }
                        Err(_) => {
                            // Nếu không dán được vào app đích, rơi về ô tiếng Việt của BiLive để không mất chữ.
                            self.config.hide_vi_input = false;
                            self.sync_target_hooks();
                        }
                    }
                }
            } else {
                self.config.hide_vi_input = false;
                self.sync_target_hooks();
            }
        }

        self.vi_text = append_voice_text(&self.vi_text, trimmed);
        let mask = script_mask(&self.vi_text);
        self.add_script_fonts(ctx, mask);
        self.manual_override = false;
        self.dirty_since = None;
        self.focus_vi_next_frame = true;
        self.trigger_translation(ctx);
    }

    fn recompute_vi_from_target(&mut self, ctx: &egui::Context) {
        let effective = if self.target_sync_new_only {
            extract_new_after_baseline(&self.target_full_text, &mut self.target_baseline)
        } else {
            self.target_full_text.clone()
        };
        self.manual_override = false;
        self.dirty_since = None;
        if effective != self.vi_text {
            let mask = script_mask(&effective);
            self.add_script_fonts(ctx, mask);
            self.vi_text = effective;
            if self.vi_text.trim().is_empty() {
                self.cancel_translation();
                self.translated_text.clear();
                self.status_text = if self.target_sync_new_only {
                    "Chờ gõ thêm tiếng Việt ở ô đích...".to_string()
                } else {
                    "Đang đồng bộ ô đích".to_string()
                };
            } else {
                self.trigger_translation(ctx);
            }
        }
    }

    fn on_toggle_hide_vi_input(&mut self, ctx: &egui::Context) {
        self.persist_config();
        self.sync_target_hooks();
        if self.config.hide_vi_input {
            if let Some(target) = &self.target_ctx {
                if !target.can_read_text {
                    self.target_unreadable = true;
                }
                if !self.target_full_text.is_empty() {
                    self.recompute_vi_from_target(ctx);
                }
            }
        } else {
            self.target_unreadable = false;
            self.focus_vi_next_frame = true;
        }
    }

    fn show_window(
        &mut self,
        ctx: &egui::Context,
        logical_pos: Option<(f32, f32)>,
        phys_pos: Option<(i32, i32)>,
        steal_focus: bool,
    ) {
        self.visible = true;
        self.hide_after_first_frame = false;
        self.visible_flag.store(true, Ordering::Relaxed);
        if let Some((lx, ly)) = logical_pos {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(lx, ly)));
        }
        if steal_focus {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            wake_and_focus_window(self.bilive_hwnd, phys_pos);
        } else {
            wake_window_no_activate(self.bilive_hwnd, phys_pos);
        }
        self.sync_target_hooks();
    }

    fn hide_window(&mut self, ctx: &egui::Context) {
        self.visible = false;
        self.visible_flag.store(false, Ordering::Relaxed);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        hide_window_win32(self.bilive_hwnd);
        self.sync_target_hooks();
    }

    fn persist_config(&mut self) {
        self.config.enabled = self.enabled_flag.load(Ordering::Relaxed);
        self.config.popup_height = self.base_popup_height.max(260.0);
        if let Err(e) = save_config(&self.config) {
            tracing::warn!("Lưu cấu hình thất bại: {e}");
        }
    }

    fn record_current_to_history(&mut self, exported_text: &str) {
        if self.history.record(
            &self.vi_text,
            &self.translated_text,
            exported_text,
            self.config.target_lang,
            self.config.active_provider,
            local_time_label(),
        ) {
            if let Err(e) = self.history.save() {
                tracing::warn!("Lưu lịch sử thất bại: {e}");
            }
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

    fn cancel_rewrite(&mut self) {
        if let Some(task) = self.rewrite_task.take() {
            task.abort();
        }
        self.rewrite_in_flight = false;
    }

    fn clear_draft(&mut self) {
        self.record_current_to_history("");
        self.cancel_translation();
        self.cancel_rewrite();
        self.vi_text.clear();
        self.translated_text.clear();
        self.manual_override = false;
        self.user_pinned_split = false;
        self.dirty_since = None;
        self.voice_hold_until_target_nonempty = false;
        self.status_text = "Đã xóa nháp".to_string();
        let engine = self.engine.clone();
        self.runtime.spawn(async move {
            engine.lock().await.clear_session();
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
        let cfg_snapshot = self.config.clone();
        let engine = self.engine.clone();
        let tx = self.result_tx.clone();
        let lang = self.config.target_lang;
        let tone = self.config.tone;
        let repaint_ctx = ctx.clone();

        self.status_text = format!("Đang dịch ({})...", cfg_snapshot.active_provider.short_label());

        let task = self.runtime.spawn(async move {
            let mut guard = engine.lock().await;
            let res = guard
                .translate_with_failover(&cfg_snapshot, &input, lang, tone)
                .await
                .map(|o| {
                    let base = if !o.retranslated_indices.is_empty() {
                        format!("Autocheck ✓ (cập nhật câu {:?})", o.retranslated_indices)
                    } else {
                        format!("Đã đồng bộ ✓ (cache {}/{})", o.cache_hits, o.total_segments)
                    };
                    let note = match &o.fallback_reason {
                        Some(reason) => format!("{base} · {} (dự phòng: {reason})", o.used_label),
                        None => format!("{base} · {}", o.used_label),
                    };
                    TranslationSuccess {
                        text: o.translated,
                        note,
                        used_provider: o.used_provider,
                        used_label: o.used_label,
                        fallback_reason: o.fallback_reason,
                    }
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(TranslationResultMsg { seq, result: res });
            repaint_ctx.request_repaint();
        });
        self.translation_task = Some(task.abort_handle());
    }

    fn trigger_rewrite(&mut self, ctx: &egui::Context) {
        if !self.config.active_provider.supports_rewrite() {
            return;
        }
        let input = self.vi_text.clone();
        if input.trim().is_empty() {
            return;
        }
        self.cancel_rewrite();
        self.rewrite_seq += 1;
        let seq = self.rewrite_seq;
        self.rewrite_in_flight = true;

        let cfg_snapshot = self.config.clone();
        let health = self.health.clone();
        let tx = self.rewrite_tx.clone();
        let tone = self.config.tone;
        let repaint_ctx = ctx.clone();

        self.status_text = format!(
            "Đang viết lại tiếng Việt ({})...",
            cfg_snapshot.active_provider.short_label()
        );

        let task = self.runtime.spawn(async move {
            let res = rewrite_with_failover(&cfg_snapshot, &health, &input, tone)
                .await
                .map(|o| RewriteSuccess {
                    text: o.text,
                    used_label: o.used_label,
                    fallback_reason: o.fallback_reason,
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(RewriteResultMsg { seq, result: res });
            repaint_ctx.request_repaint();
        });
        self.rewrite_task = Some(task.abort_handle());
    }

    fn trigger_connection_test(&mut self, ctx: &egui::Context) {
        let cfg_snapshot = self.config.clone();
        let health = self.health.clone();
        health.reset_key(cfg_snapshot.active_provider.health_key());
        let tx = self.test_tx.clone();
        let lang = self.config.target_lang;
        let tone = self.config.tone;
        let repaint_ctx = ctx.clone();

        self.test_status = format!(
            "Đang kiểm tra {}...",
            cfg_snapshot.active_provider.short_label()
        );

        self.runtime.spawn(async move {
            let started = Instant::now();
            let mut probe_engine = TranslatorEngine::new_with_health(health);
            let res = probe_engine
                .translate_with_failover(&cfg_snapshot, "Xin chào", lang, tone)
                .await
                .map(|out| {
                    let ms = started.elapsed().as_millis();
                    match out.fallback_reason {
                        Some(reason) => format!(
                            "OK qua {} ({ms} ms, dự phòng: {reason}): {}",
                            out.used_label, out.translated
                        ),
                        None => format!("OK qua {} ({ms} ms): {}", out.used_label, out.translated),
                    }
                })
                .map_err(|e| format!("Lỗi: {e}"));
            let _ = tx.send(res);
            repaint_ctx.request_repaint();
        });
    }

    fn trigger_fetch_models(&mut self, ctx: &egui::Context) {
        let kind = self.config.active_provider;
        let provider = build_provider(&self.config);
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
        self.record_current_to_history(&combined);
        let hwnd = self.target_ctx.as_ref().map(|c| c.hwnd).unwrap_or(0);
        if hwnd == 0 {
            match copy_to_clipboard(&combined) {
                Ok(()) => {
                    self.clear_draft();
                    self.status_text = "Đã lưu lịch sử & copy vào clipboard ✓".to_string();
                }
                Err(e) => {
                    self.status_text = format!("Lỗi copy clipboard: {e}");
                }
            }
            return;
        }
        self.hide_window(ctx);
        if self.config.hide_vi_input {
            let final_target = compose_with_baseline(
                &self.target_baseline,
                &combined,
                self.target_sync_new_only,
            );
            match replace_target_text(hwnd, &final_target, Some(&combined)) {
                Ok(()) => {
                    self.clear_draft();
                    self.target_full_text.clear();
                    self.target_baseline.clear();
                    self.target_sync_new_only = false;
                    self.voice_hold_until_target_nonempty = false;
                    self.target_sync.clear_target();
                    self.status_text = "Đã thay thế bản dịch & copy vào clipboard ✓".to_string();
                }
                Err(e) => {
                    self.show_window(ctx, None, None, false);
                    self.status_text = format!("Lỗi dán (giữ nguyên nháp): {e}");
                }
            }
        } else {
            match paste_into_target(hwnd, &combined) {
                Ok(()) => {
                    self.clear_draft();
                    self.status_text = "Đã xuất song ngữ & copy vào clipboard ✓".to_string();
                }
                Err(e) => {
                    self.show_window(ctx, None, None, true);
                    self.status_text = format!("Lỗi dán (giữ nguyên nháp): {e}");
                }
            }
        }
    }

    fn max_auto_window_height(&self) -> f32 {
        if let Some(t) = &self.target_ctx {
            let scale = (t.monitor_dpi.max(96) as f32) / 96.0;
            let work_h = (t.work_bottom - t.work_top) as f32 / scale;
            let base_max = (work_h * 0.78).clamp(380.0, 740.0);
            if self.anchor_above_target {
                let frame_log = window_frame_logical_h(self.bilive_hwnd, scale);
                let avail_above =
                    ((t.anchor_top - t.work_top) as f32 / scale) - 14.0 - 8.0 - frame_log;
                return base_max.min(avail_above.max(MIN_COMPACT_WIN_H));
            }
            return base_max;
        }
        660.0
    }

    fn maybe_resize_window_height(&mut self, ctx: &egui::Context, target_h: f32) {
        let current_h = ctx.screen_rect().height();
        if current_h < 150.0 {
            return;
        }
        let height_changed = (target_h - current_h).abs() > 2.5;
        if height_changed {
            self.last_auto_height = Some(target_h);
            if let Ok(mut g) = self.popup_size.lock() {
                *g = (self.config.popup_width, target_h);
            }
        }

        if self.anchor_above_target && !self.show_settings && !self.show_history {
            if let Some(t) = &self.target_ctx {
                if let Some((wl, wt, _wr, _wb, frame_extra_h)) =
                    window_rect_metrics(self.bilive_hwnd)
                {
                    if self.last_programmatic_move.elapsed() > Duration::from_millis(250) {
                        if let Some((exp_x, exp_y)) = self.expected_outer_pos_phys {
                            if (wl - exp_x).abs() > 16 || (wt - exp_y).abs() > 16 {
                                self.anchor_above_target = false;
                            }
                        }
                    }
                    if self.anchor_above_target {
                        let scale = ctx.pixels_per_point().max(1.0);
                        let frame_h = if frame_extra_h > 0 {
                            frame_extra_h
                        } else {
                            (32.0 * scale).round() as i32
                        };
                        let gap_phys = (14.0 * scale).round() as i32;
                        let margin_phys = (8.0 * scale).round() as i32;
                        let new_outer_h_phys = (target_h * scale).round() as i32 + frame_h;
                        let new_top_phys = (t.anchor_top - gap_phys - new_outer_h_phys)
                            .max(t.work_top + margin_phys);
                        let already_pending = self
                            .expected_outer_pos_phys
                            .map(|(_, ey)| (ey - new_top_phys).abs() <= 2)
                            .unwrap_or(false)
                            && self.last_programmatic_move.elapsed() <= Duration::from_millis(250);
                        if !already_pending && (height_changed || (new_top_phys - wt).abs() > 3) {
                            let new_log_x = wl as f32 / scale;
                            let new_log_y = new_top_phys as f32 / scale;
                            self.expected_outer_pos_phys = Some((wl, new_top_phys));
                            self.last_programmatic_move = Instant::now();
                            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(
                                egui::pos2(new_log_x, new_log_y),
                            ));
                        }
                    }
                }
            }
        }

        if height_changed {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                self.config.popup_width,
                target_h,
            )));
        }
    }
}

impl eframe::App for BiLiveApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.record_current_to_history("");
        self.config.enabled = self.enabled_flag.load(Ordering::Relaxed);
        self.persist_config();
        shutdown_mouse_hook();
        self.tray_handle.shutdown();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.config.enabled = self.enabled_flag.load(Ordering::Relaxed);

        if self.allow_quit.load(Ordering::SeqCst) {
            self.record_current_to_history("");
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
                    _ => (self.config.popup_width, self.base_popup_height),
                };
                let (_px, _py, lx, ly) = centered_pos_on_cursor_monitor(w, h);
                Some((lx, ly))
            } else {
                None
            };
            match action {
                NativeTrayAction::OpenComposer => {
                    self.show_settings = false;
                    self.show_history = false;
                    self.focus_vi_next_frame = !self.config.hide_vi_input;
                    self.show_window(ctx, pos, None, true);
                }
                NativeTrayAction::OpenSettings => {
                    self.show_settings = true;
                    self.show_history = false;
                    self.show_window(ctx, pos, None, true);
                }
                NativeTrayAction::ResetSize => {
                    self.config.popup_width = 480.0;
                    self.base_popup_height = 360.0;
                    self.config.popup_height = 360.0;
                    self.config.editor_split_ratio = DEFAULT_EDITOR_SPLIT_RATIO;
                    self.user_pinned_split = false;
                    self.last_auto_height = Some(360.0);
                    if let Ok(mut g) = self.popup_size.lock() {
                        *g = (480.0, 360.0);
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        480.0, 360.0,
                    )));
                    self.persist_config();
                    self.show_window(ctx, pos, None, true);
                }
                NativeTrayAction::EnabledChanged => {
                    self.persist_config();
                }
                NativeTrayAction::Quit => {
                    self.record_current_to_history("");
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
            let h_hint = if self.config.hide_vi_input {
                MIN_COMPACT_WIN_H
            } else {
                self.base_popup_height
            };
            let outer_h_hint =
                compute_popup_outer_height_hint(self.bilive_hwnd, h_hint, target.monitor_dpi);
            let (phys_x, phys_y, log_x, log_y) =
                compute_popup_position_from_metrics(&target, self.config.popup_width, outer_h_hint);
            let scale = (target.monitor_dpi.max(96) as f32) / 96.0;
            self.anchor_above_target =
                (phys_y + (outer_h_hint * scale).round() as i32) <= target.anchor_top;
            self.expected_outer_pos_phys = Some((phys_x, phys_y));
            self.last_programmatic_move = Instant::now();
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                self.config.popup_width,
                h_hint,
            )));
            let initial_opt = target.initial_text.clone();
            let can_read = target.can_read_text;
            self.target_ctx = Some(target);
            // Mặc định khi mở cửa sổ luôn là "Dịch toàn bộ chữ đang có trong ô".
            self.target_sync_new_only = false;
            self.target_unreadable = !can_read;
            self.suppress_poll_until = None;
            self.voice_hold_until_target_nonempty = false;
            self.show_settings = false;
            self.show_history = false;

            let init_text = initial_opt.unwrap_or_default();
            self.target_full_text = init_text.clone();
            self.target_baseline = init_text.clone();

            if self.config.hide_vi_input {
                self.focus_vi_next_frame = false;
                self.cancel_translation();
                self.cancel_rewrite();
                self.dirty_since = None;
                self.manual_override = false;
                self.vi_text = init_text.clone();
                if init_text.trim().is_empty() {
                    self.translated_text.clear();
                    self.status_text = if can_read {
                        "Đang đồng bộ ô đích (gõ thẳng vào ứng dụng)".to_string()
                    } else {
                        "Lỗi: không đọc được ô nhập của ứng dụng này".to_string()
                    };
                } else {
                    let mask = script_mask(&init_text);
                    self.add_script_fonts(ctx, mask);
                    self.trigger_translation(ctx);
                }
                self.show_window(ctx, Some((log_x, log_y)), Some((phys_x, phys_y)), false);
            } else {
                self.focus_vi_next_frame = true;
                self.show_window(ctx, Some((log_x, log_y)), Some((phys_x, phys_y)), true);
            }
        }

        // 2B. Handle live text updates polled from target input box (when hide_vi_input is on)
        while let Ok(ev) = self.target_text_rx.try_recv() {
            if !self.config.hide_vi_input {
                continue;
            }
            match ev {
                TargetTextEvent::Text(full_text) => {
                    if let Some(until) = self.suppress_poll_until {
                        if Instant::now() < until {
                            continue;
                        }
                        self.suppress_poll_until = None;
                    }
                    if self.voice_hold_until_target_nonempty {
                        if full_text.trim().is_empty() {
                            continue;
                        }
                        self.voice_hold_until_target_nonempty = false;
                    }
                    self.target_unreadable = false;
                    self.target_full_text = full_text.clone();
                    let effective_vi = if self.target_sync_new_only {
                        extract_new_after_baseline(&full_text, &mut self.target_baseline)
                    } else {
                        full_text
                    };
                    if effective_vi != self.vi_text {
                        let mask = script_mask(&effective_vi);
                        self.add_script_fonts(ctx, mask);
                        self.vi_text = effective_vi;
                        self.manual_override = false;
                        if self.vi_text.trim().is_empty() {
                            self.cancel_translation();
                            self.dirty_since = None;
                            self.translated_text.clear();
                            self.status_text = if self.target_sync_new_only {
                                "Chờ gõ thêm tiếng Việt ở ô đích...".to_string()
                            } else {
                                "Đang đồng bộ ô đích".to_string()
                            };
                        } else {
                            self.dirty_since = Some(Instant::now());
                            self.status_text =
                                format!("Đang đọc ô đích · chờ {}ms...", self.config.debounce_ms);
                            ctx.request_repaint_after(Duration::from_millis(
                                self.config.debounce_ms,
                            ));
                        }
                    }
                }
                TargetTextEvent::BoundsChanged(new_top) => {
                    if let Some(t) = &mut self.target_ctx {
                        t.anchor_top = new_top;
                    }
                }
                TargetTextEvent::Unreadable => {
                    self.target_unreadable = true;
                    self.status_text =
                        "Lỗi: không đọc được chữ từ ô nhập của ứng dụng này".to_string();
                }
                TargetTextEvent::TargetClosed => {
                    self.target_ctx = None;
                    self.status_text = "Cửa sổ đích đã đóng".to_string();
                }
            }
        }

        // 2C. Handle global Ctrl+Enter hotkey intercepted while user is typing in target app
        while let Ok(()) = self.export_hotkey_rx.try_recv() {
            if self.visible
                && !self.show_settings
                && !self.show_history
                && self.config.hide_vi_input
            {
                self.export_and_paste(ctx);
            }
        }

        // 2D. Handle optional global Voice toggle hotkey
        while let Ok(()) = self.voice_hotkey_rx.try_recv() {
            if !self.visible {
                let (w, h) = (self.config.popup_width, self.base_popup_height);
                let (_px, _py, lx, ly) = centered_pos_on_cursor_monitor(w, h);
                self.show_window(ctx, Some((lx, ly)), None, true);
            }
            self.show_settings = false;
            self.show_history = false;
            self.toggle_voice_recording(ctx);
        }

        // 2E. Handle background VoiceToApp worker events
        while let Ok(ev) = self.voice_rx.try_recv() {
            match ev {
                VoiceBgEvent::Started => {
                    self.voice_state = VoiceUiState::Recording;
                    self.voice_blink_started = Instant::now();
                    self.status_text = format!(
                        "Đang nói qua {}... Bấm lại nút micro để dừng",
                        self.config.voice.active_app.label()
                    );
                    ctx.request_repaint_after(Duration::from_millis(400));
                }
                VoiceBgEvent::StartFailed(err) => {
                    self.voice_state = VoiceUiState::Idle;
                    self.status_text = format!("Lỗi: {err}");
                }
                VoiceBgEvent::TextReady(text) => {
                    self.voice_state = VoiceUiState::Idle;
                    self.deliver_voice_text(ctx, &text);
                }
                VoiceBgEvent::FetchFailed {
                    message,
                    still_recording,
                } => {
                    self.voice_state = if still_recording {
                        VoiceUiState::Recording
                    } else {
                        VoiceUiState::Idle
                    };
                    self.status_text = format!("Lỗi: {message}");
                }
                VoiceBgEvent::CalibDone(res) => {
                    self.voice_calib_active = None;
                    let app = self.config.voice.active_app;
                    let prof = self.config.voice.apps.get_mut(app);
                    let entry = prof
                        .coord_profiles
                        .entry(res.profile_key.clone())
                        .or_default();
                    let mut note = String::new();
                    if res.size_changed {
                        entry.mic = None;
                        entry.input = None;
                        entry.stop = None;
                        note = " (cửa sổ đổi cỡ: đã xóa các nút cũ, hãy cài lại đủ)".to_string();
                    }
                    entry.win_x = res.win_x;
                    entry.win_y = res.win_y;
                    entry.win_w = res.win_w;
                    entry.win_h = res.win_h;
                    entry.win_maximized = res.win_maximized;
                    entry.has_win_rect = true;
                    match res.target {
                        WinVoiceCalibTarget::Mic => entry.mic = Some((res.rel_x, res.rel_y)),
                        WinVoiceCalibTarget::Input => entry.input = Some((res.rel_x, res.rel_y)),
                        WinVoiceCalibTarget::Stop => entry.stop = Some((res.rel_x, res.rel_y)),
                    }
                    self.voice_pinned_hwnd = res.pinned_hwnd;
                    self.persist_config();
                    self.voice_settings_status = format!(
                        "Đã lưu {} tại ({}, {}) | cửa sổ {}x{}{}",
                        calib_target_label(res.target),
                        res.rel_x,
                        res.rel_y,
                        res.win_w,
                        res.win_h,
                        note
                    );
                }
                VoiceBgEvent::CalibFailed(err) => {
                    self.voice_calib_active = None;
                    self.voice_settings_status = err;
                }
            }
        }

        // 3. Receive async translation, rewrite, connection test, model discovery & bridge status
        while let Ok(msg) = self.result_rx.try_recv() {
            if msg.seq == self.request_seq && !self.manual_override {
                match msg.result {
                    Ok(ok) => {
                        let mask = script_mask(&ok.text);
                        self.translated_text = ok.text;
                        self.add_script_fonts(ctx, mask);
                        self.status_text = ok.note;
                        self.last_used_provider = Some(ok.used_provider);
                        self.last_used_label = ok.used_label;
                        self.last_fallback_reason = ok.fallback_reason;
                    }
                    Err(err) => {
                        self.status_text = format!("Lỗi: {err}");
                    }
                }
            }
        }
        while let Ok(msg) = self.rewrite_rx.try_recv() {
            if msg.seq == self.rewrite_seq {
                self.rewrite_in_flight = false;
                self.rewrite_task = None;
                match msg.result {
                    Ok(ok) => {
                        let rewritten = ok.text;
                        let mask = script_mask(&rewritten);
                        self.add_script_fonts(ctx, mask);
                        self.vi_text = rewritten.clone();
                        self.manual_override = false;
                        self.dirty_since = None;
                        let suffix = match &ok.fallback_reason {
                            Some(reason) => format!(" · {} (dự phòng: {reason})", ok.used_label),
                            None => format!(" · {}", ok.used_label),
                        };

                        if self.config.hide_vi_input {
                            if let Some(hwnd) =
                                self.target_ctx.as_ref().map(|t| t.hwnd).filter(|&h| h != 0)
                            {
                                let next_full = compose_with_baseline(
                                    &self.target_baseline,
                                    &rewritten,
                                    self.target_sync_new_only,
                                );
                                self.target_full_text = next_full.clone();
                                self.target_sync.reset_last_text(Some(next_full.clone()));
                                self.suppress_poll_until =
                                    Some(Instant::now() + Duration::from_millis(450));
                                match replace_target_text(hwnd, &next_full, None) {
                                    Ok(()) => {
                                        self.status_text =
                                            format!("Đã viết lại & cập nhật ô đích ✓{suffix}");
                                    }
                                    Err(e) => {
                                        self.status_text =
                                            format!("Lỗi cập nhật ô đích sau viết lại: {e}");
                                    }
                                }
                            } else {
                                self.status_text = format!("Đã viết lại tiếng Việt ✓{suffix}");
                            }
                        } else {
                            self.status_text = format!("Đã viết lại tiếng Việt ✓{suffix}");
                        }
                        self.trigger_translation(ctx);
                    }
                    Err(err) => {
                        self.status_text = format!("Lỗi viết lại: {err}");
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
                    if msg.kind.supports_rewrite() {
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

        // 5. Track manual window resize (ignore programmatic auto-height adjustments & compact mode)
        if self.visible {
            let rect = ctx.screen_rect();
            if rect.width() >= 200.0 && rect.height() >= 150.0 {
                let w_changed = (rect.width() - self.config.popup_width).abs() > 4.0;
                if w_changed {
                    self.config.popup_width = rect.width().max(340.0);
                }
                let h_changed = (rect.height() - self.base_popup_height).abs() > 4.0;
                let matches_auto = self
                    .last_auto_height
                    .map(|ah| (rect.height() - ah).abs() <= 5.0)
                    .unwrap_or(false);
                if h_changed
                    && !matches_auto
                    && !self.show_settings
                    && !self.show_history
                    && !self.config.hide_vi_input
                {
                    self.base_popup_height = rect.height().max(260.0);
                    self.config.popup_height = self.base_popup_height;
                    self.last_auto_height = None;
                }
                if let Ok(mut g) = self.popup_size.lock() {
                    *g = (self.config.popup_width, rect.height().max(185.0));
                }
            }
        }

        self.sync_target_hooks();

        // Cửa sổ đang ẩn (chạy dưới khay): không dựng giao diện, tránh tốn CPU vô ích.
        if !self.visible && !self.hide_after_first_frame {
            return;
        }

        // 6. Consume Esc, Ctrl+H, Ctrl+Enter and Ctrl+ +/- BEFORE TextEdit handles keys
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if self.show_settings {
                self.show_settings = false;
            } else if self.show_history {
                self.show_history = false;
            } else {
                self.hide_window(ctx);
            }
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::H)) {
            self.show_history = !self.show_history;
            self.show_settings = false;
            self.confirm_clear_history = false;
            self.history_status.clear();
        }
        if !self.show_settings
            && !self.show_history
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Enter))
        {
            self.export_and_paste(ctx);
        }
        if !self.show_settings && !self.show_history {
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

        let mut desired_composer_win_h: Option<f32> = None;

        egui::CentralPanel::default().show(ctx, |ui| {
            // Header
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(
                    egui::RichText::new("BiLive")
                        .strong()
                        .size(14.5)
                        .color(ACCENT),
                );

                if !self.show_settings && !self.show_history {
                    // Ngôn ngữ & Kiểu xuất được đưa lên thanh Header
                    egui::ComboBox::from_id_salt("lang_combo")
                        .width(74.0)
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
                        .width(68.0)
                        .selected_text(output_mode_short_label(self.config.output_mode))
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

                    // Nút viết lại câu tiếng Việt bằng AI (disabled trên DeepL & Google Translate)
                    let can_rewrite = self.config.active_provider.supports_rewrite();
                    let has_vi = !self.vi_text.trim().is_empty();
                    let rewrite_enabled = can_rewrite && has_vi && !self.rewrite_in_flight;
                    let wand_size = egui::vec2(26.0, 24.0);
                    let (wand_rect, wand_resp) = ui.allocate_exact_size(
                        wand_size,
                        if rewrite_enabled {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    let wand_fill = if !can_rewrite {
                        BG_SUBTLE
                    } else if self.rewrite_in_flight || (rewrite_enabled && wand_resp.hovered()) {
                        REWRITE_SOFT
                    } else {
                        egui::Color32::WHITE
                    };
                    let wand_stroke = if !can_rewrite {
                        egui::Stroke::new(1.0_f32, crate::theme::BORDER_SUBTLE)
                    } else if rewrite_enabled && wand_resp.hovered() {
                        egui::Stroke::new(1.2_f32, REWRITE_ACCENT)
                    } else {
                        egui::Stroke::new(1.0_f32, BORDER_INPUT)
                    };
                    let wand_color = if !can_rewrite {
                        egui::Color32::from_rgb(0x94, 0xA3, 0xB8)
                    } else if !has_vi {
                        REWRITE_ACCENT.gamma_multiply(0.45)
                    } else {
                        REWRITE_ACCENT
                    };
                    ui.painter().rect(
                        wand_rect,
                        egui::Rounding::same(6.0),
                        wand_fill,
                        wand_stroke,
                    );
                    draw_rewrite_wand_icon(ui.painter(), wand_rect.shrink(3.0), wand_color);

                    let wand_tip = if !can_rewrite {
                        "Không có tác dụng với dịch vụ miễn phí hoặc DeepL.\nChỉ khả dụng với AI provider (Gemini, OpenAI/Compatible)."
                    } else if self.rewrite_in_flight {
                        "Đang viết lại câu tiếng Việt cho rõ ràng, mạch lạc..."
                    } else if !has_vi {
                        "Viết lại câu tiếng Việt cho rõ ràng, mạch lạc, chuẩn ngữ pháp (hãy nhập văn bản trước)."
                    } else {
                        "Viết lại câu tiếng Việt cho rõ ràng, mạch lạc, chuẩn ngữ pháp (dùng AI đang chọn)."
                    };
                    let wand_resp = wand_resp.on_hover_text(wand_tip);
                    if rewrite_enabled && wand_resp.clicked() {
                        self.trigger_rewrite(ctx);
                    }

                    // Nút Micro nhập giọng nói qua Phần mềm B (tích hợp VoiceToApp)
                    let mic_size = egui::vec2(26.0, 24.0);
                    let mic_busy = matches!(
                        self.voice_state,
                        VoiceUiState::Starting | VoiceUiState::Fetching
                    );
                    let (mic_rect, mic_resp) = ui.allocate_exact_size(
                        mic_size,
                        if mic_busy {
                            egui::Sense::hover()
                        } else {
                            egui::Sense::click()
                        },
                    );
                    let blink_on = if self.voice_state == VoiceUiState::Recording {
                        ctx.request_repaint_after(Duration::from_millis(400));
                        (self.voice_blink_started.elapsed().as_millis() / 400) % 2 == 0
                    } else {
                        false
                    };
                    let (mic_fill, mic_stroke, mic_color) = match self.voice_state {
                        VoiceUiState::Recording => (
                            if blink_on { MIC_REC_FILL } else { MIC_REC_DIM },
                            egui::Stroke::new(1.2_f32, MIC_REC_STROKE),
                            egui::Color32::WHITE,
                        ),
                        VoiceUiState::Starting | VoiceUiState::Fetching => (
                            ACCENT_SOFT,
                            egui::Stroke::new(1.2_f32, ACCENT),
                            ACCENT,
                        ),
                        VoiceUiState::Idle => (
                            if mic_resp.hovered() {
                                ACCENT_SOFT
                            } else {
                                egui::Color32::WHITE
                            },
                            if mic_resp.hovered() {
                                egui::Stroke::new(1.2_f32, ACCENT)
                            } else {
                                egui::Stroke::new(1.0_f32, BORDER_INPUT)
                            },
                            ACCENT,
                        ),
                    };
                    ui.painter().rect(
                        mic_rect,
                        egui::Rounding::same(6.0),
                        mic_fill,
                        mic_stroke,
                    );
                    draw_mic_icon(ui.painter(), mic_rect.shrink(3.0), mic_color);

                    let active_b_label = self.config.voice.active_app.label();
                    let mic_tip = match self.voice_state {
                        VoiceUiState::Idle => format!(
                            "Nói để nhập văn bản qua {active_b_label}\nBấm để bật mic · Bấm lại để lấy chữ & dịch\n(Chuột phải để đổi Phần mềm B / cài đặt)"
                        ),
                        VoiceUiState::Starting => format!("Đang bật mic của {active_b_label}..."),
                        VoiceUiState::Recording => format!(
                            "Đang ghi âm qua {active_b_label}... Bấm lại để dừng, dán vào ô nhập và dịch"
                        ),
                        VoiceUiState::Fetching => format!("Đang chờ {active_b_label} truyền chữ về..."),
                    };
                    let mic_resp = mic_resp.on_hover_text(mic_tip);
                    if !mic_busy && mic_resp.clicked() {
                        self.toggle_voice_recording(ctx);
                    }
                    mic_resp.context_menu(|ui| {
                        if self.voice_state == VoiceUiState::Recording {
                            if ui
                                .button(format!("Dừng và lấy chữ từ {}", active_b_label))
                                .clicked()
                            {
                                self.stop_voice_and_fetch(ctx, true);
                                ui.close_menu();
                            }
                            if ui
                                .button(format!("Chỉ lấy chữ từ {} (không bấm dừng)", active_b_label))
                                .clicked()
                            {
                                self.stop_voice_and_fetch(ctx, false);
                                ui.close_menu();
                            }
                            if ui.button("Hủy trạng thái ghi âm").clicked() {
                                self.voice_state = VoiceUiState::Idle;
                                self.status_text = "Đã hủy trạng thái ghi âm".to_string();
                                ui.close_menu();
                            }
                            ui.separator();
                        }
                        ui.label(egui::RichText::new("Phần mềm B:").small().color(TEXT_MUTED));
                        for &app in VoiceAppKind::ALL {
                            let selected = self.config.voice.active_app == app;
                            if ui.selectable_label(selected, app.label()).clicked() {
                                self.config.voice.active_app = app;
                                self.voice_pinned_hwnd = 0;
                                self.persist_config();
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        if ui.button("Cài đặt Giọng nói...").clicked() {
                            self.show_settings = true;
                            self.show_history = false;
                            ui.close_menu();
                        }
                    });

                    // Nút bật/tắt nhanh chế độ Ẩn ô tiếng Việt (gõ thẳng ở ô đích)
                    let hide_btn = egui::Button::new(
                        egui::RichText::new("Ẩn ô Việt").small(),
                    )
                    .selected(self.config.hide_vi_input);
                    let hide_tip = if self.config.hide_vi_input {
                        "Đang bật: Ẩn ô tiếng Việt, đọc trực tiếp từ ô nhập liệu đích.\nBấm để hiện lại ô nhập tiếng Việt trên BiLive."
                    } else {
                        "Bấm để ẩn ô nhập tiếng Việt và lấy dữ liệu trực tiếp từ ô nhập liệu của ứng dụng đích."
                    };
                    if ui.add(hide_btn).on_hover_text(hide_tip).clicked() {
                        self.config.hide_vi_input = !self.config.hide_vi_input;
                        self.on_toggle_hide_vi_input(ctx);
                    }
                } else {
                    ui.separator();
                    let target_label = self
                        .target_ctx
                        .as_ref()
                        .map(|c| format!("→ {}", c.control_name))
                        .unwrap_or_else(|| "Chờ Ctrl+Shift+Click".to_string());
                    ui.label(egui::RichText::new(target_label).color(TEXT_SECONDARY));
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Gear Settings icon button
                    let gear_img = make_image(ui, self.icons.settings_gear.id(), 16.0, true, None);
                    let gear_btn = egui::Button::image(gear_img)
                        .selected(self.show_settings)
                        .min_size(egui::vec2(26.0, 24.0));
                    if ui
                        .add(gear_btn)
                        .on_hover_text("Cài đặt (Esc để đóng)")
                        .clicked()
                    {
                        self.show_settings = !self.show_settings;
                        self.show_history = false;
                    }

                    // Active provider icon (switches to actual fallback provider when failover occurred)
                    let display_kind = if self.config.active_provider == ProviderKind::Auto
                        || self.last_fallback_reason.is_some()
                    {
                        self.last_used_provider
                            .unwrap_or(self.config.active_provider)
                    } else {
                        self.config.active_provider
                    };
                    let endpoint = self.config.profiles.get(display_kind).endpoint.as_str();
                    let badge = self.icons.for_provider(display_kind, endpoint);
                    let badge_img = make_image(
                        ui,
                        badge.texture_id,
                        17.0,
                        badge.monochrome,
                        badge.tint_override,
                    )
                    .sense(egui::Sense::click());
                    let badge_tip = match (&self.last_fallback_reason, self.last_used_label.as_str()) {
                        (Some(reason), lbl) if !lbl.is_empty() => format!(
                            "Đang dịch dự phòng bằng: {lbl}\nLý do: {reason}\nCấu hình gốc: {}\nBấm để mở Cài đặt",
                            self.config.active_provider.label()
                        ),
                        (_, lbl) if !lbl.is_empty() && self.config.active_provider == ProviderKind::Auto => format!(
                            "Chế độ Auto · đang dùng: {lbl}\nBấm để mở Cài đặt"
                        ),
                        _ => format!(
                            "Đang dùng: {} ({})\nBấm để mở Cài đặt",
                            self.config.active_provider.label(),
                            badge.short_name
                        ),
                    };
                    let icon_resp = ui.add(badge_img).on_hover_text(badge_tip);
                    if icon_resp.clicked() {
                        self.show_settings = true;
                        self.show_history = false;
                    }
                    if self.show_settings || self.show_history {
                        ui.small(badge.short_name);
                    }

                    ui.separator();

                    // History button
                    let hist_img = make_image(ui, self.icons.history.id(), 14.0, true, None);
                    let hist_label = if self.history.entries.is_empty() {
                        "Lịch sử".to_string()
                    } else {
                        format!("Lịch sử ({})", self.history.entries.len())
                    };
                    let hist_btn =
                        egui::Button::image_and_text(hist_img, hist_label).selected(self.show_history);
                    if ui
                        .add(hist_btn)
                        .on_hover_text("Xem lịch sử nhập liệu (Ctrl+H)")
                        .clicked()
                    {
                        self.show_history = !self.show_history;
                        self.show_settings = false;
                        self.confirm_clear_history = false;
                        self.history_status.clear();
                    }
                });
            });
            ui.add_space(2.0);
            ui.separator();
            ui.add_space(2.0);

            if self.show_settings {
                desired_composer_win_h = Some(self.base_popup_height.max(400.0));
                self.render_settings(ctx, ui);
            } else if self.show_history {
                desired_composer_win_h = Some(self.base_popup_height.max(380.0));
                self.render_history(ctx, ui);
            } else {
                let editor_font = egui::FontId::proportional(self.config.editor_font_size);
                let avail_w = ui.available_width();
                let wrap_width = (avail_w - 32.0).max(100.0);
                let max_win_h = if self.anchor_above_target {
                    self.max_auto_window_height()
                } else {
                    self.max_auto_window_height().max(self.base_popup_height)
                };

                let max_10_lines_h =
                    measure_max_lines_height(ui, &editor_font, wrap_width, MAX_AUTO_LINES);

                if self.config.hide_vi_input {
                    let extra_banner_h = if self.target_unreadable && self.target_ctx.is_some() {
                        26.0
                    } else {
                        0.0
                    };
                    let max_compact_box_h = max_10_lines_h
                        .min((max_win_h - COMPACT_CHROME_H - extra_banner_h).max(MIN_EDITOR_BOX_H));
                    let tr_needed = measure_editor_height_capped(
                        ui,
                        &self.translated_text,
                        &editor_font,
                        wrap_width,
                        max_compact_box_h,
                    );
                    let min_h = (MIN_COMPACT_WIN_H + extra_banner_h).min(max_win_h);
                    desired_composer_win_h = Some(
                        (tr_needed + COMPACT_CHROME_H + extra_banner_h).clamp(min_h, max_win_h),
                    );

                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Bản dịch real-time")
                                .strong()
                                .size(12.5)
                                .color(TEXT_SECONDARY),
                        );
                        if let Some(target) = &self.target_ctx {
                            let short_name = truncate_label(&target.control_name, 16);
                            ui.label(
                                egui::RichText::new(format!("→ {short_name}"))
                                    .small()
                                    .color(TEXT_MUTED),
                            )
                            .on_hover_text(&target.control_name);
                        } else {
                            ui.label(
                                egui::RichText::new("(Chờ Ctrl+Shift+Click ô đích)")
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                        }

                        if self.target_ctx.is_some() {
                            let scope_label = if self.target_sync_new_only {
                                "Chỉ phần mới"
                            } else {
                                "Toàn bộ ô"
                            };
                            let scope_tip = if self.target_sync_new_only {
                                "Đang dịch chỉ phần gõ thêm từ lúc mở BiLive.\nBấm để chuyển sang dịch toàn bộ chữ đang có trong ô."
                            } else {
                                "Mặc định: dịch toàn bộ chữ đang có trong ô đích.\nBấm để chỉ dịch phần gõ thêm từ lúc mở BiLive."
                            };
                            if ui
                                .add(
                                    egui::Button::new(egui::RichText::new(scope_label).small())
                                        .selected(self.target_sync_new_only),
                                )
                                .on_hover_text(scope_tip)
                                .clicked()
                            {
                                self.target_sync_new_only = !self.target_sync_new_only;
                                if self.target_sync_new_only
                                    && self.target_baseline.is_empty()
                                    && !self.target_full_text.is_empty()
                                {
                                    self.target_baseline = self.target_full_text.clone();
                                }
                                self.recompute_vi_from_target(ctx);
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            self.render_font_size_controls(ui);
                        });
                    });

                    if self.target_unreadable && self.target_ctx.is_some() {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Ứng dụng đích chặn đọc chữ tự động (UIA).",
                                )
                                .small()
                                .color(crate::theme::STATUS_ERR),
                            );
                            if ui.small_button("Hiện lại ô tiếng Việt").clicked() {
                                self.config.hide_vi_input = false;
                                self.on_toggle_hide_vi_input(ctx);
                            }
                        });
                    }

                    let tr_h = (ui.available_height() - 68.0).max(MIN_EDITOR_BOX_H);
                    let tr_hint = if self.target_ctx.is_none() {
                        "Ctrl+Shift+Click vào ô nhập liệu đích rồi gõ tiếng Việt tại đó..."
                    } else {
                        "Đang theo dõi ô đích — hãy gõ tiếng Việt trực tiếp vào ứng dụng..."
                    };
                    let tr_resp = editor_card_frame(true, self.tr_focused)
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("tr_editor_scroll")
                                .max_height((tr_h - 12.0).max(48.0))
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.add_sized(
                                        [ui.available_width(), (tr_h - 12.0).max(48.0)],
                                        egui::TextEdit::multiline(&mut self.translated_text)
                                            .frame(false)
                                            .font(editor_font)
                                            .hint_text(tr_hint),
                                    )
                                })
                                .inner
                        })
                        .inner;
                    self.tr_focused = tr_resp.has_focus();
                    if tr_resp.changed() {
                        self.manual_override = true;
                        self.status_text = "Đã sửa tay".to_string();
                    }

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(&self.status_text)
                                .small()
                                .color(status_color(&self.status_text)),
                        );
                    });
                } else {
                    let two_box_cap = max_10_lines_h.min(MAX_EDITOR_AUTO_BOX_H);
                    let vi_needed = measure_editor_height_capped(
                        ui,
                        &self.vi_text,
                        &editor_font,
                        wrap_width,
                        two_box_cap,
                    );
                    let tr_needed = measure_editor_height_capped(
                        ui,
                        &self.translated_text,
                        &editor_font,
                        wrap_width,
                        two_box_cap,
                    );

                    let split = self
                        .config
                        .editor_split_ratio
                        .clamp(MIN_EDITOR_SPLIT_RATIO, MAX_EDITOR_SPLIT_RATIO);
                    let base_avail_h =
                        (self.base_popup_height - WINDOW_CHROME_H).max(MIN_EDITOR_BOX_H * 2.0);
                    let extra_vi = (vi_needed - base_avail_h * split).max(0.0);
                    let extra_tr = (tr_needed - base_avail_h * (1.0 - split)).max(0.0);
                    let min_two_box_h = self.base_popup_height.min(max_win_h);
                    desired_composer_win_h = Some(
                        (self.base_popup_height + extra_vi + extra_tr)
                            .clamp(min_two_box_h, max_win_h),
                    );

                    let avail_h = (ui.available_height() - 102.0).max(MIN_EDITOR_BOX_H * 2.0);
                    let (vi_h, tr_h) = compute_box_heights(
                        avail_h,
                        base_avail_h,
                        vi_needed,
                        tr_needed,
                        split,
                        self.user_pinned_split,
                    );

                    // Step 4A: Vietnamese input card (+ đích đến & nút cỡ chữ)
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Nhập tiếng Việt")
                                .strong()
                                .size(12.5)
                                .color(TEXT_SECONDARY),
                        );
                        if let Some(target) = &self.target_ctx {
                            ui.label(
                                egui::RichText::new(format!("→ {}", target.control_name))
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            self.render_font_size_controls(ui);
                        });
                    });
                    let vi_resp = editor_card_frame(false, self.vi_focused)
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("vi_editor_scroll")
                                .max_height((vi_h - 12.0).max(48.0))
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.add_sized(
                                        [ui.available_width(), (vi_h - 12.0).max(48.0)],
                                        egui::TextEdit::multiline(&mut self.vi_text)
                                            .frame(false)
                                            .font(editor_font.clone())
                                            .hint_text("Gõ tiếng Việt tại đây..."),
                                    )
                                })
                                .inner
                        })
                        .inner;
                    self.vi_focused = vi_resp.has_focus();
                    if self.focus_vi_next_frame {
                        vi_resp.request_focus();
                        self.focus_vi_next_frame = false;
                    }
                    if vi_resp.changed() {
                        let mask = script_mask(&self.vi_text);
                        self.add_script_fonts(ctx, mask);
                        self.manual_override = false;
                        self.dirty_since = Some(Instant::now());
                        self.status_text =
                            format!("Chờ ngừng gõ ({}ms)...", self.config.debounce_ms);
                        ctx.request_repaint_after(Duration::from_millis(self.config.debounce_ms));
                    }

                    // Draggable horizontal divider between the 2 text cards
                    let (split_rect, split_resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 10.0),
                        egui::Sense::click_and_drag(),
                    );
                    if split_resp.hovered() || split_resp.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    }
                    let line_color = if split_resp.dragged() {
                        ACCENT
                    } else if split_resp.hovered() {
                        TEXT_MUTED
                    } else {
                        crate::theme::BORDER_SUBTLE
                    };
                    let cy = split_rect.center().y;
                    ui.painter().line_segment(
                        [
                            egui::pos2(split_rect.left(), cy),
                            egui::pos2(split_rect.right(), cy),
                        ],
                        egui::Stroke::new(1.0_f32, line_color),
                    );
                    let grip =
                        egui::Rect::from_center_size(split_rect.center(), egui::vec2(44.0, 3.5));
                    ui.painter().rect_filled(grip, 1.75, line_color);

                    if split_resp.double_clicked() {
                        self.config.editor_split_ratio = DEFAULT_EDITOR_SPLIT_RATIO;
                        self.user_pinned_split = false;
                        self.persist_config();
                    } else if split_resp.dragged() {
                        let delta_y = split_resp.drag_delta().y;
                        if delta_y.abs() > 0.01 {
                            let max_vi = (avail_h - MIN_EDITOR_BOX_H).max(MIN_EDITOR_BOX_H);
                            let next_vi = (vi_h + delta_y).clamp(MIN_EDITOR_BOX_H, max_vi);
                            self.config.editor_split_ratio = (next_vi / avail_h)
                                .clamp(MIN_EDITOR_SPLIT_RATIO, MAX_EDITOR_SPLIT_RATIO);
                            self.user_pinned_split = true;
                        }
                    }
                    if split_resp.drag_stopped() {
                        self.persist_config();
                    }
                    split_resp.on_hover_text(
                        "Kéo lên/xuống để đổi chiều cao 2 ô (nhấp đúp để cân bằng)",
                    );

                    // Step 4B: Real-time translation output card
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Bản dịch real-time")
                                .strong()
                                .size(12.5)
                                .color(TEXT_SECONDARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(&self.status_text)
                                    .small()
                                    .color(status_color(&self.status_text)),
                            );
                        });
                    });
                    let tr_resp = editor_card_frame(true, self.tr_focused)
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("tr_editor_scroll")
                                .max_height((tr_h - 12.0).max(48.0))
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.add_sized(
                                        [ui.available_width(), (tr_h - 12.0).max(48.0)],
                                        egui::TextEdit::multiline(&mut self.translated_text)
                                            .frame(false)
                                            .font(editor_font)
                                            .hint_text("Bản dịch tự động hiển thị tại đây..."),
                                    )
                                })
                                .inner
                        })
                        .inner;
                    self.tr_focused = tr_resp.has_focus();
                    if tr_resp.changed() {
                        self.manual_override = true;
                        self.status_text = "Đã sửa tay".to_string();
                    }
                }

                ui.add_space(6.0);

                // Footer: Gồm văn bản gốc (+ Văn phong nếu LLM) bên trái; Xóa & Xuất kết quả bên phải
                ui.horizontal(|ui| {
                    if ui
                        .checkbox(&mut self.config.include_source, "Gồm văn bản gốc")
                        .on_hover_text(
                            "Bật: xuất cả tiếng Việt + bản dịch. Tắt: chỉ xuất bản dịch.",
                        )
                        .changed()
                    {
                        self.persist_config();
                    }

                    if self.config.active_provider.supports_tone()
                        && ui
                            .button(self.config.tone.label())
                            .on_hover_text("Đổi văn phong dịch & viết lại (Thân mật / Lịch sự)")
                            .clicked()
                    {
                        self.config.tone = match self.config.tone {
                            Tone::Casual => Tone::Formal,
                            Tone::Formal => Tone::Casual,
                        };
                        self.manual_override = false;
                        self.trigger_translation(ctx);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(primary_button("Xuất kết quả (Ctrl+Enter)")).clicked() {
                            self.export_and_paste(ctx);
                        }
                        if !self.config.hide_vi_input && ui.button("Xóa").clicked() {
                            self.clear_draft();
                        }
                    });
                });
            }
        });

        if let Some(target_h) = desired_composer_win_h {
            self.maybe_resize_window_height(ctx, target_h);
        }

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
    fn render_font_size_controls(&mut self, ui: &mut egui::Ui) {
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
    }

    fn render_history(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Lịch sử nhập liệu");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Quay lại").clicked() {
                    self.show_history = false;
                }
                if !self.history.entries.is_empty() {
                    if self.confirm_clear_history {
                        if ui.button("Xác nhận xóa hết").clicked() {
                            self.history.clear();
                            let _ = self.history.save();
                            self.confirm_clear_history = false;
                            self.history_status = "Đã xóa toàn bộ lịch sử".to_string();
                        }
                        if ui.button("Hủy").clicked() {
                            self.confirm_clear_history = false;
                        }
                    } else if ui.button("Xóa hết").clicked() {
                        self.confirm_clear_history = true;
                    }
                }
            });
        });
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            ui.label("Tìm kiếm:");
            ui.add(
                egui::TextEdit::singleline(&mut self.history_search)
                    .hint_text("Lọc theo văn bản gốc hoặc bản dịch...")
                    .desired_width(f32::INFINITY),
            );
        });
        if !self.history_status.is_empty() {
            ui.small(&self.history_status);
        }
        ui.add_space(4.0);

        let matches: Vec<_> = self.history.filter(&self.history_search).into_iter().cloned().collect();
        if matches.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(if self.history.entries.is_empty() {
                    "Chưa có lịch sử nào. Khi bạn xuất kết quả hoặc xóa nháp, cặp văn bản gốc & bản dịch sẽ được lưu tại đây."
                } else {
                    "Không tìm thấy mục nào khớp với từ khóa."
                });
            });
            return;
        }

        let mut load_entry: Option<bilive_core::history::HistoryEntry> = None;
        let mut copy_text: Option<String> = None;
        let mut remove_id: Option<u64> = None;

        egui::ScrollArea::vertical()
            .id_salt("history_list_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for entry in &matches {
                    section_card_frame().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let badge = self.icons.for_provider(entry.provider, "");
                            ui.add(make_image(
                                ui,
                                badge.texture_id,
                                14.0,
                                badge.monochrome,
                                badge.tint_override,
                            ));
                            let time_txt = if entry.time_label.is_empty() {
                                "Đã lưu".to_string()
                            } else {
                                entry.time_label.clone()
                            };
                            ui.small(format!("{} · {}", entry.target_lang.code(), time_txt));

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button("Xóa")
                                        .on_hover_text("Xóa mục này")
                                        .clicked()
                                    {
                                        remove_id = Some(entry.id);
                                    }
                                    if ui
                                        .small_button("Copy")
                                        .on_hover_text("Copy kết quả vào clipboard")
                                        .clicked()
                                    {
                                        let txt = if !entry.exported_text.is_empty() {
                                            entry.exported_text.clone()
                                        } else {
                                            format_bilingual(
                                                &entry.vi_text,
                                                &entry.translated_text,
                                                entry.target_lang,
                                                self.config.output_mode,
                                                self.config.include_source,
                                            )
                                        };
                                        copy_text = Some(txt);
                                    }
                                    if ui
                                        .small_button("Nạp lại")
                                        .on_hover_text("Đưa lại vào 2 ô soạn thảo")
                                        .clicked()
                                    {
                                        load_entry = Some(entry.clone());
                                    }
                                },
                            );
                        });
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new(&entry.vi_text)
                                .strong()
                                .size(13.0),
                        );
                        if !entry.translated_text.is_empty() {
                            ui.label(egui::RichText::new(&entry.translated_text).size(13.0));
                        }
                    });
                    ui.add_space(4.0);
                }
            });

        if let Some(entry) = load_entry {
            self.cancel_translation();
            self.dirty_since = None;
            let mask = script_mask(&entry.vi_text) | script_mask(&entry.translated_text);
            self.vi_text = entry.vi_text;
            self.translated_text = entry.translated_text;
            self.config.target_lang = entry.target_lang;
            self.manual_override = true;
            if self.config.hide_vi_input {
                self.config.hide_vi_input = false;
                self.persist_config();
                self.sync_target_hooks();
            }
            self.add_script_fonts(ctx, mask);
            self.show_history = false;
            self.focus_vi_next_frame = true;
            self.status_text = "Đã nạp lại từ lịch sử ✓".to_string();
        }
        if let Some(txt) = copy_text {
            match copy_to_clipboard(&txt) {
                Ok(()) => self.history_status = "Đã copy vào clipboard ✓".to_string(),
                Err(e) => self.history_status = format!("Lỗi copy: {e}"),
            }
        }
        if let Some(id) = remove_id {
            if self.history.remove_by_id(id) {
                let _ = self.history.save();
            }
        }
    }

    fn render_settings(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new("Cài đặt động cơ dịch")
                        .strong()
                        .size(16.0),
                );
                ui.add_space(4.0);

                section_card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Chế độ dịch:");
                        let active_ep = self.config.active_profile().endpoint.as_str();
                        let cur_badge =
                            self.icons.for_provider(self.config.active_provider, active_ep);
                        ui.add(make_image(
                            ui,
                            cur_badge.texture_id,
                            16.0,
                            cur_badge.monochrome,
                            cur_badge.tint_override,
                        ));
                        let mut picked_kind = None;
                        egui::ComboBox::from_id_salt("provider_kind")
                            .selected_text(self.config.active_provider.label())
                            .show_ui(ui, |ui| {
                                for &kind in ProviderKind::ALL {
                                    let ep = self.config.profiles.get(kind).endpoint.as_str();
                                    let badge = self.icons.for_provider(kind, ep);
                                    let selected = self.config.active_provider == kind;
                                    ui.horizontal(|ui| {
                                        ui.add(make_image(
                                            ui,
                                            badge.texture_id,
                                            15.0,
                                            badge.monochrome,
                                            badge.tint_override,
                                        ));
                                        if ui.selectable_label(selected, kind.label()).clicked() {
                                            picked_kind = Some(kind);
                                            ui.close_menu();
                                        }
                                    });
                                }
                            });
                        if let Some(kind) = picked_kind {
                            self.config.active_provider = kind;
                            self.test_status.clear();
                            self.models_status.clear();
                        }
                    });

                    let active_kind = self.config.active_provider;

                    if active_kind.requires_api_key() {
                        ui.horizontal(|ui| {
                            ui.label("API Key:");
                            let key_ref = &mut self.config.active_profile_mut().api_key;
                            ui.add(egui::TextEdit::singleline(key_ref).password(true));
                        });
                        if secret_store_available() {
                            ui.label(
                                egui::RichText::new("🔒 API key lưu mã hóa trong Windows Credential Manager, không ghi vào config.toml.")
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                        }
                    }

                    if active_kind == ProviderKind::Auto {
                        ui.label(
                            egui::RichText::new("Tự xoay vòng 4 engine miễn phí (mặc định ưu tiên Google đầu bảng → Microsoft → Bing → Yandex). Không tiêu quota API key trả phí.")
                                .small()
                                .color(TEXT_MUTED),
                        );
                    }

                    if active_kind == ProviderKind::GoogleTranslate {
                        ui.label(
                            egui::RichText::new("Xoay vòng nội bộ 5 endpoint Google miễn phí (gtx, chrome-ex, translateHtml, RPC MkEWBc, single POST) có cooldown độc lập khi gặp 429.")
                                .small()
                                .color(TEXT_MUTED),
                        );
                    }

                    if matches!(
                        active_kind,
                        ProviderKind::MicrosoftTranslate
                            | ProviderKind::BingTranslate
                            | ProviderKind::YandexTranslate
                    ) {
                        ui.label(
                            egui::RichText::new("Engine miễn phí không cần API key; tự động dự phòng sang engine khác khi bật Failover.")
                                .small()
                                .color(TEXT_MUTED),
                        );
                    }

                    if active_kind.supports_rewrite() {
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

                    if matches!(
                        active_kind,
                        ProviderKind::GoogleTranslate
                            | ProviderKind::GeminiByok
                            | ProviderKind::OpenAiByok
                            | ProviderKind::DeepLByok
                    ) {
                        ui.horizontal(|ui| {
                            ui.label("Endpoint:");
                            let hint = if active_kind == ProviderKind::GoogleTranslate {
                                "Để trống = xoay vòng 5 endpoint mặc định"
                            } else {
                                ""
                            };
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut self.config.active_profile_mut().endpoint,
                                )
                                .hint_text(hint),
                            );
                        });
                    }

                    if active_kind == ProviderKind::OpenAiByok {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("Preset:").small().color(TEXT_MUTED));
                            if ui.small_button("OpenAI").clicked() {
                                let p = self.config.active_profile_mut();
                                p.endpoint =
                                    "https://api.openai.com/v1/chat/completions".to_string();
                                p.model = "gpt-4o-mini".to_string();
                            }
                            if ui.small_button("NVIDIA NIM").clicked() {
                                let p = self.config.active_profile_mut();
                                p.endpoint =
                                    "https://integrate.api.nvidia.com/v1/chat/completions"
                                        .to_string();
                                p.model = "meta/llama-3.3-70b-instruct".to_string();
                            }
                            if ui.small_button("OpenRouter").clicked() {
                                let p = self.config.active_profile_mut();
                                p.endpoint =
                                    "https://openrouter.ai/api/v1/chat/completions".to_string();
                                p.model = "google/gemini-2.5-flash".to_string();
                            }
                            if ui.small_button("Groq").clicked() {
                                let p = self.config.active_profile_mut();
                                p.endpoint =
                                    "https://api.groq.com/openai/v1/chat/completions"
                                        .to_string();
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
                });

                ui.add_space(6.0);
                section_card_frame().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new("Failover & Chống lỗi 429")
                            .strong()
                            .size(12.5)
                            .color(TEXT_SECONDARY),
                    );
                    let mut fo_changed = false;
                    if ui
                        .checkbox(
                            &mut self.config.failover.enabled,
                            "Bật tự động chuyển đổi dự phòng (Failover)",
                        )
                        .changed()
                    {
                        fo_changed = true;
                    }
                    ui.add_enabled_ui(self.config.failover.enabled, |ui| {
                        if ui
                            .checkbox(
                                &mut self.config.failover.to_other_byok,
                                "Cho phép chuyển sang BYOK khác đã có API key",
                            )
                            .on_hover_text(
                                "Áp dụng khi engine đang chọn là BYOK (Gemini/OpenAI/DeepL). Cũng áp dụng cho nút Viết lại tiếng Việt giữa Gemini và OpenAI/Compatible.",
                            )
                            .changed()
                        {
                            fo_changed = true;
                        }
                        if ui
                            .checkbox(
                                &mut self.config.failover.to_free,
                                "Cho phép chuyển sang chuỗi engine miễn phí",
                            )
                            .changed()
                        {
                            fo_changed = true;
                        }
                        ui.horizontal(|ui| {
                            ui.label("Cooldown mặc định khi gặp 429 (giây):");
                            if ui
                                .add(egui::Slider::new(
                                    &mut self.config.failover.cooldown_secs_429,
                                    10..=300,
                                ))
                                .changed()
                            {
                                fo_changed = true;
                            }
                        });
                    });

                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new("Thứ tự ưu tiên miễn phí (Google đầu bảng mặc định):")
                            .small()
                            .color(TEXT_MUTED),
                    );
                    let free_len = self.config.failover.free_priority.len();
                    let mut free_swap: Option<(usize, usize)> = None;
                    for idx in 0..free_len {
                        let kind = self.config.failover.free_priority[idx];
                        let snap = self.health.snapshot(kind.health_key());
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{}. {}", idx + 1, kind.short_label()))
                                    .small(),
                            );
                            let (status_lbl, status_clr) = match snap {
                                Some(s) if s.remaining_secs > 0 => (
                                    format!("Cooldown {}s ({})", s.remaining_secs, s.last_reason),
                                    crate::theme::STATUS_WARN,
                                ),
                                _ => ("Sẵn sàng".to_string(), crate::theme::STATUS_OK),
                            };
                            ui.label(egui::RichText::new(status_lbl).small().color(status_clr));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .add_enabled(idx + 1 < free_len, egui::Button::new("↓").small())
                                    .clicked()
                                {
                                    free_swap = Some((idx, idx + 1));
                                }
                                if ui
                                    .add_enabled(idx > 0, egui::Button::new("↑").small())
                                    .clicked()
                                {
                                    free_swap = Some((idx, idx - 1));
                                }
                            });
                        });
                    }
                    if let Some((a, b)) = free_swap {
                        self.config.failover.free_priority.swap(a, b);
                        fo_changed = true;
                    }

                    // Show cooling-down Google sub-endpoints briefly if any are blocked
                    let cooling_google: Vec<String> = GOOGLE_SUB_ENDPOINTS
                        .iter()
                        .filter_map(|sub| {
                            let s = self.health.snapshot(sub)?;
                            (s.remaining_secs > 0).then(|| {
                                format!(
                                    "{}: {}s ({})",
                                    google_sub_label(sub),
                                    s.remaining_secs,
                                    s.last_reason
                                )
                            })
                        })
                        .collect();
                    if !cooling_google.is_empty() {
                        ui.label(
                            egui::RichText::new(format!(
                                "Google endpoint đang cooldown: {}",
                                cooling_google.join(" · ")
                            ))
                            .small()
                            .color(crate::theme::STATUS_WARN),
                        );
                    }

                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new("Thứ tự ưu tiên BYOK (dùng khi cho phép chuyển BYOK):")
                            .small()
                            .color(TEXT_MUTED),
                    );
                    let byok_len = self.config.failover.byok_priority.len();
                    let mut byok_swap: Option<(usize, usize)> = None;
                    for idx in 0..byok_len {
                        let kind = self.config.failover.byok_priority[idx];
                        let has_key = self.config.has_credentials_for(kind);
                        let snap = self.health.snapshot(kind.health_key());
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{}. {}", idx + 1, kind.short_label()))
                                    .small(),
                            );
                            let (status_lbl, status_clr) = if !has_key {
                                ("Chưa có key".to_string(), TEXT_MUTED)
                            } else if let Some(s) = snap {
                                if s.remaining_secs > 0 {
                                    (
                                        format!("Cooldown {}s ({})", s.remaining_secs, s.last_reason),
                                        crate::theme::STATUS_WARN,
                                    )
                                } else {
                                    ("Sẵn sàng".to_string(), crate::theme::STATUS_OK)
                                }
                            } else {
                                ("Sẵn sàng".to_string(), crate::theme::STATUS_OK)
                            };
                            ui.label(egui::RichText::new(status_lbl).small().color(status_clr));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .add_enabled(idx + 1 < byok_len, egui::Button::new("↓").small())
                                    .clicked()
                                {
                                    byok_swap = Some((idx, idx + 1));
                                }
                                if ui
                                    .add_enabled(idx > 0, egui::Button::new("↑").small())
                                    .clicked()
                                {
                                    byok_swap = Some((idx, idx - 1));
                                }
                            });
                        });
                    }
                    if let Some((a, b)) = byok_swap {
                        self.config.failover.byok_priority.swap(a, b);
                        fo_changed = true;
                    }

                    ui.horizontal(|ui| {
                        if ui.small_button("Xóa cooldown tất cả").clicked() {
                            self.health.reset_all();
                            self.test_status = "Đã xóa cooldown tất cả engine.".to_string();
                        }
                        if ui.small_button("Mở file log").clicked() {
                            let lp = diag_log::log_path();
                            if lp.exists() {
                                let _ = std::process::Command::new("notepad.exe").arg(&lp).spawn();
                            } else if let Some(dir) = lp.parent() {
                                let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
                            }
                        }
                        ui.label(
                            egui::RichText::new(format!(
                                "Log: {}",
                                diag_log::log_path().file_name().and_then(|n| n.to_str()).unwrap_or("bilive.log")
                            ))
                            .small()
                            .color(TEXT_MUTED),
                        );
                    });

                    if fo_changed {
                        self.persist_config();
                    }
                });

                ui.add_space(6.0);
                section_card_frame().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new("Khởi động & Phản hồi")
                            .strong()
                            .size(12.5)
                            .color(TEXT_SECONDARY),
                    );
                    let mut autostart = self.autostart_enabled;
                    if ui
                        .checkbox(&mut autostart, "Chạy cùng Windows")
                        .on_hover_text(
                            "Tự mở BiLive khi đăng nhập Windows (chỉ cho tài khoản hiện tại)",
                        )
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
                        .on_hover_text(
                            "Khi mở BiLive chỉ hiện icon ở khay hệ thống, không bật cửa sổ",
                        )
                        .changed()
                    {
                        self.persist_config();
                    }
                    if ui
                        .checkbox(
                            &mut self.config.hide_vi_input,
                            "Ẩn ô nhập tiếng Việt (gõ trực tiếp ở ứng dụng đích)",
                        )
                        .on_hover_text(
                            "Khi bật: BiLive chỉ hiện ô Bản dịch real-time và đọc chữ trực tiếp từ ô nhập liệu bạn đã Ctrl+Shift+Click.",
                        )
                        .changed()
                    {
                        self.on_toggle_hide_vi_input(ctx);
                    }
                    if !self.startup_status.is_empty() {
                        ui.label(
                            egui::RichText::new(&self.startup_status)
                                .small()
                                .color(status_color(&self.startup_status)),
                        );
                    }
                    ui.horizontal(|ui| {
                        ui.label("Debounce (ms):");
                        ui.add(egui::Slider::new(
                            &mut self.config.debounce_ms,
                            MIN_DEBOUNCE_MS..=MAX_DEBOUNCE_MS,
                        ));
                    });
                    if self.config.active_provider.supports_rewrite()
                        && self.config.debounce_ms < 700
                    {
                        ui.label(
                            egui::RichText::new("Gợi ý: Khi dùng Gemini/OpenAI free tier, nên tăng Debounce lên 800–1200 ms để giảm nguy cơ 429.")
                                .small()
                                .color(crate::theme::STATUS_WARN),
                        );
                    }
                });

                ui.add_space(6.0);
                section_card_frame().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new("Nhập giọng nói (Phần mềm B — VoiceToApp)")
                            .strong()
                            .size(12.5)
                            .color(TEXT_SECONDARY),
                    );
                    let mut voice_changed = false;
                    let cur_app = self.config.voice.active_app;
                    ui.horizontal(|ui| {
                        ui.label("Phần mềm B:");
                        egui::ComboBox::from_id_salt("voice_app_combo")
                            .selected_text(cur_app.label())
                            .show_ui(ui, |ui| {
                                for &app in VoiceAppKind::ALL {
                                    if ui
                                        .selectable_value(
                                            &mut self.config.voice.active_app,
                                            app,
                                            app.label(),
                                        )
                                        .changed()
                                    {
                                        self.voice_pinned_hwnd = 0;
                                        self.voice_window_choices.clear();
                                        self.voice_show_window_picker = false;
                                        voice_changed = true;
                                    }
                                }
                            });
                        if ui.button("Chọn cửa sổ B...").clicked() {
                            self.voice_window_choices =
                                list_b_windows(to_win_app(self.config.voice.active_app));
                            self.voice_show_window_picker = !self.voice_show_window_picker;
                        }
                    });

                    if self.voice_show_window_picker {
                        if self.voice_window_choices.is_empty() {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Không thấy cửa sổ {} nào đang mở.",
                                    self.config.voice.active_app.label()
                                ))
                                .small()
                                .color(TEXT_MUTED),
                            );
                        } else {
                            for w in &self.voice_window_choices {
                                let is_pinned = self.voice_pinned_hwnd == w.hwnd;
                                let label = if is_pinned {
                                    format!("[Đang ghim] {} | {}", w.process_name, w.title)
                                } else {
                                    format!("{} | {}", w.process_name, w.title)
                                };
                                if ui.selectable_label(is_pinned, label).clicked() {
                                    self.voice_pinned_hwnd = if is_pinned { 0 } else { w.hwnd };
                                }
                            }
                            if self.voice_pinned_hwnd != 0 && ui.small_button("Bỏ ghim").clicked() {
                                self.voice_pinned_hwnd = 0;
                            }
                        }
                    }

                    let active_app = self.config.voice.active_app;
                    let sig = display_signature();
                    let friendly_mon = display_friendly_name();
                    let cur_mode = self.config.voice.apps.get(active_app).control_mode;
                    ui.horizontal(|ui| {
                        ui.label("Cách điều khiển:");
                        egui::ComboBox::from_id_salt("voice_mode_combo")
                            .selected_text(cur_mode.label())
                            .show_ui(ui, |ui| {
                                for mode in [VoiceControlMode::Hotkey, VoiceControlMode::Coord] {
                                    if ui
                                        .selectable_value(
                                            &mut self.config.voice.apps.get_mut(active_app).control_mode,
                                            mode,
                                            mode.label(),
                                        )
                                        .changed()
                                    {
                                        voice_changed = true;
                                    }
                                }
                            });
                    });

                    if cur_mode == VoiceControlMode::Hotkey {
                        let app_prof = self.config.voice.apps.get_mut(active_app);
                        ui.horizontal(|ui| {
                            ui.label("Phím bật/tắt mic:");
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut app_prof.mic_key)
                                        .desired_width(110.0)
                                        .hint_text("VD: Ctrl+M"),
                                )
                                .changed()
                            {
                                voice_changed = true;
                            }
                            ui.label(egui::RichText::new("(VD: Agy = Ctrl+M)").small().color(TEXT_MUTED));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Phím focus ô nhập:");
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut app_prof.input_key)
                                        .desired_width(110.0)
                                        .hint_text("VD: Ctrl+L"),
                                )
                                .changed()
                            {
                                voice_changed = true;
                            }
                            ui.label(egui::RichText::new("(tùy chọn, VD: Ctrl+L)").small().color(TEXT_MUTED));
                        });
                    } else {
                        ui.label(
                            egui::RichText::new(format!("Profile màn hình: {friendly_mon}"))
                                .small()
                                .color(TEXT_MUTED),
                        );
                        let calib_busy = self.voice_calib_active.is_some();
                        let lay_opt = self
                            .config
                            .voice
                            .apps
                            .get(active_app)
                            .coord_profiles
                            .get(&sig)
                            .cloned();
                        let fmt_pt = |pt: Option<(i32, i32)>| match pt {
                            Some((x, y)) => format!("đã cài ({x}, {y})"),
                            None => "chưa cài".to_string(),
                        };
                        ui.horizontal(|ui| {
                            ui.label(format!("Nút MIC: {}", fmt_pt(lay_opt.as_ref().and_then(|l| l.mic))));
                            if ui.add_enabled(!calib_busy, egui::Button::new("Cài").small()).clicked() {
                                self.start_voice_calib(ctx, WinVoiceCalibTarget::Mic);
                            }
                            ui.label(format!("Ô nhập: {}", fmt_pt(lay_opt.as_ref().and_then(|l| l.input))));
                            if ui.add_enabled(!calib_busy, egui::Button::new("Cài").small()).clicked() {
                                self.start_voice_calib(ctx, WinVoiceCalibTarget::Input);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(format!("Nút DỪNG: {}", fmt_pt(lay_opt.as_ref().and_then(|l| l.stop))));
                            if ui.add_enabled(!calib_busy, egui::Button::new("Cài").small()).clicked() {
                                self.start_voice_calib(ctx, WinVoiceCalibTarget::Stop);
                            }
                            if lay_opt.as_ref().and_then(|l| l.stop).is_some()
                                && ui.small_button("Xóa nút DỪNG").clicked()
                            {
                                if let Some(p) = self
                                    .config
                                    .voice
                                    .apps
                                    .get_mut(active_app)
                                    .coord_profiles
                                    .get_mut(&sig)
                                {
                                    p.stop = None;
                                    voice_changed = true;
                                }
                            }
                            if let Some(ref lay) = lay_opt {
                                if lay.has_win_rect && ui.small_button("Đưa B về vị trí").clicked() {
                                    match arrange_b_window(
                                        to_win_app(active_app),
                                        self.voice_pinned_hwnd,
                                        &to_win_layout(lay),
                                    ) {
                                        Ok(hwnd) => {
                                            self.voice_pinned_hwnd = hwnd;
                                            self.voice_settings_status = format!(
                                                "Đã đưa {} về vị trí đã lưu ✓",
                                                active_app.label()
                                            );
                                        }
                                        Err(e) => self.voice_settings_status = format!("Lỗi: {e}"),
                                    }
                                }
                            }
                        });
                        if ui
                            .checkbox(
                                &mut self.config.voice.auto_layout,
                                "Tự đưa cửa sổ B về vị trí đã lưu (chế độ tọa độ)",
                            )
                            .changed()
                        {
                            voice_changed = true;
                        }
                    }

                    ui.horizontal(|ui| {
                        if ui
                            .checkbox(&mut self.config.voice.keep_clipboard, "Bảo toàn clipboard gốc")
                            .changed()
                        {
                            voice_changed = true;
                        }
                        if ui
                            .checkbox(&mut self.config.voice.beep, "Phát tiếng bíp")
                            .changed()
                        {
                            voice_changed = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui
                            .checkbox(
                                &mut self.config.voice.hotkey_enabled,
                                "Phím tắt toàn cục bật/tắt ghi âm:",
                            )
                            .on_hover_text(
                                "Tắt mặc định để tránh đụng phím F8 nếu bạn vẫn chạy VoiceToApp ngoài.",
                            )
                            .changed()
                        {
                            voice_changed = true;
                        }
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.config.voice.hotkey)
                                    .desired_width(80.0),
                            )
                            .changed()
                        {
                            voice_changed = true;
                        }
                        if ui.small_button("Nạp từ VoiceToApp").clicked() {
                            if let Some(data) = import_voicetoapp_inis() {
                                apply_imported_ini(&mut self.config.voice, &data);
                                voice_changed = true;
                                self.voice_settings_status = format!(
                                    "Đã nạp cấu hình từ VoiceToApp (đang chọn {}) ✓",
                                    self.config.voice.active_app.label()
                                );
                            } else {
                                self.voice_settings_status =
                                    "Không tìm thấy dữ liệu trong %LOCALAPPDATA%\\VoiceToApp".to_string();
                            }
                        }
                    });

                    if voice_changed {
                        self.persist_config();
                    }
                    if !self.voice_settings_status.is_empty() {
                        ui.label(
                            egui::RichText::new(&self.voice_settings_status)
                                .small()
                                .color(status_color(&self.voice_settings_status)),
                        );
                    }
                });

                ui.add_space(6.0);
                let active_kind = self.config.active_provider;
                ui.horizontal_wrapped(|ui| {
                    if !active_kind.is_free() && ui.button("Kiểm tra model khả dụng").clicked() {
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
                    if ui.add(primary_button("Lưu & Quay lại")).clicked() {
                        self.health.reset_key(self.config.active_provider.health_key());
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
                    ui.label(
                        egui::RichText::new(&self.models_status)
                            .small()
                            .color(status_color(&self.models_status)),
                    );
                }
                if !self.test_status.is_empty() {
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new(&self.test_status)
                            .small()
                            .color(status_color(&self.test_status)),
                    );
                }

                // Footer Cài đặt: Hướng dẫn sử dụng ngắn gọn (trái) + Thông tin phần mềm & số Rev (phải)
                ui.add_space(8.0);
                let total_w = ui.available_width();
                let gap = 8.0;
                let left_w = ((total_w - gap) * 0.65).max(180.0);
                let right_w = (total_w - gap - left_w).max(120.0);

                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            section_card_frame().show(ui, |ui| {
                                ui.set_min_width(left_w - 22.0);
                                ui.label(
                                    egui::RichText::new("Hướng dẫn nhanh")
                                        .strong()
                                        .size(12.5)
                                        .color(ACCENT),
                                );
                                ui.add_space(2.0);
                                for line in [
                                    "• Ctrl+Shift+Click vào ô chat/email để mở khung dịch tại chỗ.",
                                    "• Nút Micro: bật/dừng nói qua Phần mềm B (Agy/Claude/Gemini/GPT) rồi tự dịch.",
                                    "• Ẩn ô Việt: gõ thẳng ở app đích, chọn Toàn bộ ô / Chỉ phần mới.",
                                    "• Ctrl+Enter: Xuất & dán/thay thế vào ô đích (giữ bản xuất ở Clipboard).",
                                    "• Esc / X: Ẩn xuống khay; Ctrl+H: Lịch sử; Ctrl+−/=: Cỡ chữ.",
                                    "• Tray: 1 click bật/tắt · kích đúp mở · chuột phải cài đặt/thoát.",
                                ] {
                                    ui.label(egui::RichText::new(line).small().color(TEXT_SECONDARY));
                                }
                            });
                        },
                    );

                    ui.add_space(gap);

                    ui.allocate_ui_with_layout(
                        egui::vec2(right_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            section_card_frame().show(ui, |ui| {
                                ui.set_min_width(right_w - 22.0);
                                ui.label(
                                    egui::RichText::new("Thông tin phần mềm")
                                        .strong()
                                        .size(12.5)
                                        .color(ACCENT),
                                );
                                ui.add_space(2.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "BiLive · Rev v{}",
                                        env!("CARGO_PKG_VERSION")
                                    ))
                                    .strong()
                                    .small(),
                                );
                                ui.label(
                                    egui::RichText::new("Tác giả: datbi201")
                                        .small()
                                        .color(TEXT_SECONDARY),
                                );
                                ui.label(
                                    egui::RichText::new("Rust · Win32 UIA")
                                        .small()
                                        .color(TEXT_MUTED),
                                );
                            });
                        },
                    );
                });
            });
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn output_mode_short_label(mode: OutputMode) -> &'static str {
    match mode {
        OutputMode::ChatNewline => "Chat (---)",
        OutputMode::ChatCompact => "Chat gọn",
        OutputMode::ChatSlash => "Chat (/)",
        OutputMode::EmailBlock => "Email",
    }
}

fn measure_max_lines_height(
    ui: &egui::Ui,
    font: &egui::FontId,
    wrap_width: f32,
    max_lines: usize,
) -> f32 {
    let lines = std::iter::repeat("Ag")
        .take(max_lines.max(1))
        .collect::<Vec<_>>()
        .join("\n");
    let text_h = ui.fonts(|f| {
        f.layout(lines, font.clone(), egui::Color32::TRANSPARENT, wrap_width)
            .size()
            .y
    });
    (text_h + 16.0).max(MIN_EDITOR_BOX_H)
}

fn measure_editor_height_capped(
    ui: &egui::Ui,
    text: &str,
    font: &egui::FontId,
    wrap_width: f32,
    max_box_h: f32,
) -> f32 {
    let measure_text = if text.is_empty() {
        " ".to_string()
    } else if text.ends_with('\n') {
        format!("{text} ")
    } else {
        text.to_string()
    };
    let text_h = ui.fonts(|f| {
        f.layout(measure_text, font.clone(), egui::Color32::TRANSPARENT, wrap_width)
            .size()
            .y
    });
    (text_h + 16.0).clamp(MIN_EDITOR_BOX_H, max_box_h.max(MIN_EDITOR_BOX_H))
}

fn compute_box_heights(
    avail_h: f32,
    base_avail_h: f32,
    vi_needed: f32,
    tr_needed: f32,
    split: f32,
    user_pinned_split: bool,
) -> (f32, f32) {
    let max_one = (avail_h - MIN_EDITOR_BOX_H).max(MIN_EDITOR_BOX_H);
    if user_pinned_split {
        let vi_h = (avail_h * split).clamp(MIN_EDITOR_BOX_H, max_one);
        let tr_h = (avail_h - vi_h).max(MIN_EDITOR_BOX_H);
        return (vi_h, tr_h);
    }

    let d_vi = vi_needed.max(base_avail_h * split);
    let d_tr = tr_needed.max(base_avail_h * (1.0 - split));
    let sum = d_vi + d_tr;
    if sum <= avail_h {
        let spare = avail_h - sum;
        let vi_h = (d_vi + spare * split).clamp(MIN_EDITOR_BOX_H, max_one);
        let tr_h = (avail_h - vi_h).max(MIN_EDITOR_BOX_H);
        (vi_h, tr_h)
    } else {
        let ratio = (d_vi / sum).clamp(MIN_EDITOR_SPLIT_RATIO, MAX_EDITOR_SPLIT_RATIO);
        let vi_h = (avail_h * ratio).clamp(MIN_EDITOR_BOX_H, max_one);
        let tr_h = (avail_h - vi_h).max(MIN_EDITOR_BOX_H);
        (vi_h, tr_h)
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

fn window_frame_logical_h(hwnd: isize, scale: f32) -> f32 {
    if let Some((_, _, _, _, frame_extra_h)) = window_rect_metrics(hwnd) {
        if frame_extra_h > 0 {
            return frame_extra_h as f32 / scale.max(1.0);
        }
    }
    32.0
}

pub fn compute_popup_outer_height_hint(hwnd: isize, inner_h: f32, dpi: u32) -> f32 {
    let scale = (dpi.max(96) as f32) / 96.0;
    inner_h + window_frame_logical_h(hwnd, scale)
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
            initial_text: None,
            can_read_text: true,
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
            initial_text: None,
            can_read_text: true,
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

    #[test]
    fn auto_box_heights_respect_split_and_expand_for_long_text() {
        let (vi_short, tr_short) = compute_box_heights(240.0, 240.0, 70.0, 70.0, 0.5, false);
        assert!((vi_short - 120.0).abs() < 0.1);
        assert!((tr_short - 120.0).abs() < 0.1);

        let (vi_long, tr_short2) = compute_box_heights(320.0, 240.0, 200.0, 70.0, 0.5, false);
        assert!((vi_long - 200.0).abs() < 0.1);
        assert!((tr_short2 - 120.0).abs() < 0.1);

        let (vi_pin, tr_pin) = compute_box_heights(240.0, 240.0, 200.0, 70.0, 0.7, true);
        assert!((vi_pin - 168.0).abs() < 0.1);
        assert!((tr_pin - 72.0).abs() < 0.1);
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
