#[cfg(windows)]
pub mod autostart;
#[cfg(windows)]
pub mod hook;
#[cfg(windows)]
pub mod paste;
#[cfg(windows)]
pub mod secrets;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod uia;
#[cfg(windows)]
pub mod voice;

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct TargetInputContext {
    pub hwnd: isize,
    pub anchor_left: i32,
    pub anchor_top: i32,
    pub anchor_right: i32,
    pub anchor_bottom: i32,
    pub work_left: i32,
    pub work_top: i32,
    pub work_right: i32,
    pub work_bottom: i32,
    pub monitor_dpi: u32,
    pub control_name: String,
    pub initial_text: Option<String>,
    pub can_read_text: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetTextEvent {
    Text(String),
    BoundsChanged(i32),
    Unreadable,
    TargetClosed,
}

pub type TriggerWakeCallback = Arc<dyn Fn(&TargetInputContext) + Send + Sync>;
pub type RepaintWakeCallback = Arc<dyn Fn() + Send + Sync>;

#[cfg(not(windows))]
#[derive(Clone)]
pub struct TargetSyncController;

#[cfg(not(windows))]
impl TargetSyncController {
    pub fn set_watching(&self, _watching: bool) {}
    pub fn reset_last_text(&self, _text: Option<String>) {}
    pub fn clear_target(&self) {}
    pub fn set_intercept_ctrl_enter_hwnd(&self, _hwnd: isize) {}
    pub fn set_voice_hotkey(&self, _spec: u32) {}
}

#[cfg(windows)]
pub use hook::TargetSyncController;

#[cfg(not(windows))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeTrayAction {
    OpenComposer,
    OpenSettings,
    ResetSize,
    EnabledChanged,
    Quit,
}

#[cfg(windows)]
pub use tray::NativeTrayAction;

pub type TrayWakeFn = Arc<dyn Fn(NativeTrayAction) + Send + Sync>;

#[cfg(not(windows))]
pub struct TrayHandle;

#[cfg(not(windows))]
impl TrayHandle {
    pub fn shutdown(&self) {}
}

#[cfg(windows)]
pub use tray::TrayHandle;

#[cfg(not(windows))]
pub fn start_native_tray(
    _enabled: Arc<AtomicBool>,
    _on_action: TrayWakeFn,
) -> (Receiver<NativeTrayAction>, Arc<TrayHandle>) {
    let (_tx, rx) = mpsc::channel();
    (rx, Arc::new(TrayHandle))
}

#[cfg(windows)]
pub fn start_native_tray(
    enabled: Arc<AtomicBool>,
    on_action: TrayWakeFn,
) -> (Receiver<NativeTrayAction>, Arc<TrayHandle>) {
    tray::spawn_native_tray(enabled, on_action)
}

#[cfg(not(windows))]
pub fn start_ctrl_shift_click_listener(
    _enabled: Arc<AtomicBool>,
    _tx: mpsc::Sender<TargetInputContext>,
    _text_tx: mpsc::Sender<TargetTextEvent>,
    _export_tx: mpsc::Sender<()>,
    _voice_hotkey_tx: mpsc::Sender<()>,
    _wake: TriggerWakeCallback,
    _repaint_wake: RepaintWakeCallback,
) -> TargetSyncController {
    TargetSyncController
}

#[cfg(windows)]
pub fn start_ctrl_shift_click_listener(
    enabled: Arc<AtomicBool>,
    tx: mpsc::Sender<TargetInputContext>,
    text_tx: mpsc::Sender<TargetTextEvent>,
    export_tx: mpsc::Sender<()>,
    voice_hotkey_tx: mpsc::Sender<()>,
    wake: TriggerWakeCallback,
    repaint_wake: RepaintWakeCallback,
) -> TargetSyncController {
    hook::spawn_hook_thread(
        enabled,
        tx,
        text_tx,
        export_tx,
        voice_hotkey_tx,
        wake,
        repaint_wake,
    )
}

#[cfg(not(windows))]
pub fn shutdown_mouse_hook() {}

#[cfg(windows)]
pub fn shutdown_mouse_hook() {
    hook::shutdown_mouse_hook();
}

#[cfg(not(windows))]
pub fn paste_into_target(_hwnd: isize, _text: &str) -> Result<(), String> {
    Err("Auto-paste chỉ hỗ trợ trên Windows.".to_string())
}

#[cfg(windows)]
pub fn paste_into_target(hwnd: isize, text: &str) -> Result<(), String> {
    paste::paste_bilingual_text(hwnd, text)
}

#[cfg(not(windows))]
pub fn paste_into_target_preserving_clipboard(
    _hwnd: isize,
    _text: &str,
    _keep_clipboard: bool,
) -> Result<(), String> {
    Err("Auto-paste chỉ hỗ trợ trên Windows.".to_string())
}

#[cfg(windows)]
pub fn paste_into_target_preserving_clipboard(
    hwnd: isize,
    text: &str,
    keep_clipboard: bool,
) -> Result<(), String> {
    paste::paste_into_target_preserving_clipboard(hwnd, text, keep_clipboard)
}

#[cfg(not(windows))]
pub fn replace_target_text(
    _hwnd: isize,
    _paste_text: &str,
    _clipboard_after: Option<&str>,
) -> Result<(), String> {
    Err("Auto-replace chỉ hỗ trợ trên Windows.".to_string())
}

#[cfg(windows)]
pub fn replace_target_text(
    hwnd: isize,
    paste_text: &str,
    clipboard_after: Option<&str>,
) -> Result<(), String> {
    paste::replace_target_text(hwnd, paste_text, clipboard_after)
}

#[cfg(not(windows))]
pub fn copy_to_clipboard(_text: &str) -> Result<(), String> {
    Err("Clipboard chỉ hỗ trợ trên Windows.".to_string())
}

#[cfg(windows)]
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    paste::copy_text_to_clipboard(text)
}

#[cfg(not(windows))]
pub fn local_time_label() -> String {
    String::new()
}

#[cfg(windows)]
pub fn local_time_label() -> String {
    unsafe {
        let st = windows::Win32::System::SystemInformation::GetLocalTime();
        format!(
            "{:02}:{:02} {:02}/{:02}",
            st.wHour, st.wMinute, st.wDay, st.wMonth
        )
    }
}

#[cfg(not(windows))]
pub fn wake_and_focus_window(_hwnd: isize, _pos_phys: Option<(i32, i32)>) {}

#[cfg(windows)]
pub fn wake_and_focus_window(hwnd: isize, pos_phys: Option<(i32, i32)>) {
    paste::wake_and_focus_window(hwnd, pos_phys);
}

#[cfg(not(windows))]
pub fn wake_window_no_activate(_hwnd: isize, _pos_phys: Option<(i32, i32)>) {}

#[cfg(windows)]
pub fn wake_window_no_activate(hwnd: isize, pos_phys: Option<(i32, i32)>) {
    paste::wake_window_no_activate(hwnd, pos_phys);
}

#[cfg(not(windows))]
pub fn window_rect_metrics(_hwnd: isize) -> Option<(i32, i32, i32, i32, i32)> {
    None
}

#[cfg(windows)]
pub fn window_rect_metrics(hwnd: isize) -> Option<(i32, i32, i32, i32, i32)> {
    paste::window_rect_metrics(hwnd)
}

#[cfg(not(windows))]
pub fn hide_window_win32(_hwnd: isize) {}

#[cfg(windows)]
pub fn hide_window_win32(hwnd: isize) {
    paste::hide_window_win32(hwnd);
}

#[cfg(not(windows))]
pub fn wake_for_close_offscreen(_hwnd: isize) {}

#[cfg(windows)]
pub fn wake_for_close_offscreen(hwnd: isize) {
    paste::wake_for_close_offscreen(hwnd);
}

#[cfg(not(windows))]
pub fn centered_pos_on_cursor_monitor(popup_w: f32, popup_h: f32) -> (i32, i32, f32, f32) {
    (200, 160, popup_w.max(200.0), popup_h.max(160.0))
}

#[cfg(windows)]
pub fn centered_pos_on_cursor_monitor(popup_w: f32, popup_h: f32) -> (i32, i32, f32, f32) {
    uia::centered_pos_on_cursor_monitor(popup_w, popup_h)
}

// ---------- Chạy cùng Windows ----------

#[cfg(not(windows))]
pub const AUTOSTART_ARG: &str = "--autostart";
#[cfg(windows)]
pub use autostart::AUTOSTART_ARG;

#[cfg(not(windows))]
pub fn is_autostart_enabled() -> bool {
    false
}

#[cfg(windows)]
pub fn is_autostart_enabled() -> bool {
    autostart::is_autostart_enabled()
}

#[cfg(not(windows))]
pub fn set_autostart(_enable: bool) -> Result<(), String> {
    Err("Chạy cùng Windows chỉ hỗ trợ trên Windows.".to_string())
}

#[cfg(windows)]
pub fn set_autostart(enable: bool) -> Result<(), String> {
    autostart::set_autostart(enable)
}

// ---------- Lưu API key an toàn ----------

/// `true` nếu nền tảng có kho bí mật (Windows Credential Manager).
pub fn secret_store_available() -> bool {
    cfg!(windows)
}

#[cfg(not(windows))]
pub fn read_secret(_name: &str) -> Option<String> {
    None
}

#[cfg(windows)]
pub fn read_secret(name: &str) -> Option<String> {
    secrets::read_secret(name)
}

#[cfg(not(windows))]
pub fn write_secret(_name: &str, _secret: &str) -> Result<(), String> {
    Err("Không có kho bí mật trên nền tảng này.".to_string())
}

#[cfg(windows)]
pub fn write_secret(name: &str, secret: &str) -> Result<(), String> {
    secrets::write_secret(name, secret)
}

// ---------- VoiceToApp (Phần mềm B) ----------

#[cfg(windows)]
pub use voice::{
    arrange_b_window, display_friendly_name, display_signature, format_hotkey_human,
    import_voicetoapp_inis, list_b_windows, parse_hotkey_packed, run_calib_capture,
    start_voice_on_b, stop_and_fetch_from_b, ImportedAppIni, ImportedVoiceIniData,
    VoiceFetchError, WinVoiceApp, WinVoiceCalibResult, WinVoiceCalibTarget, WinVoiceCoordLayout,
    WinVoiceMode, WinVoiceStartRequest, WinVoiceStopRequest, WinVoiceWindow,
};
