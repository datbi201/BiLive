#[cfg(windows)]
pub mod hook;
#[cfg(windows)]
pub mod paste;
#[cfg(windows)]
pub mod uia;

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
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
pub fn start_ctrl_shift_click_listener(
    _enabled: Arc<AtomicBool>,
    _tx: Sender<TargetInputContext>,
    _wake: TriggerWakeCallback,
) {
    // Non-Windows stub for workspace compilation checks.
}

#[cfg(windows)]
pub fn start_ctrl_shift_click_listener(
    enabled: Arc<AtomicBool>,
    tx: Sender<TargetInputContext>,
    wake: TriggerWakeCallback,
) {
    hook::spawn_hook_thread(enabled, tx, wake);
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
