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

pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

#[cfg(not(windows))]
pub fn start_ctrl_shift_click_listener(
    _enabled: Arc<AtomicBool>,
    _tx: Sender<TargetInputContext>,
    _wake: WakeCallback,
) {
    // Non-Windows stub for workspace compilation checks.
}

#[cfg(windows)]
pub fn start_ctrl_shift_click_listener(
    enabled: Arc<AtomicBool>,
    tx: Sender<TargetInputContext>,
    wake: WakeCallback,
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
pub fn show_and_focus_hwnd(_hwnd: isize) {}

#[cfg(windows)]
pub fn show_and_focus_hwnd(hwnd: isize) {
    paste::show_and_focus_hwnd(hwnd);
}
