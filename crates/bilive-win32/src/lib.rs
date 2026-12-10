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
}

pub type TriggerWakeCallback = Arc<dyn Fn(&TargetInputContext) + Send + Sync>;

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
    _wake: TriggerWakeCallback,
) {
}

#[cfg(windows)]
pub fn start_ctrl_shift_click_listener(
    enabled: Arc<AtomicBool>,
    tx: mpsc::Sender<TargetInputContext>,
    wake: TriggerWakeCallback,
) {
    hook::spawn_hook_thread(enabled, tx, wake);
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
