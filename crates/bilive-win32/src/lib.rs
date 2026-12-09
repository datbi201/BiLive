#[cfg(windows)]
pub mod hook;
#[cfg(windows)]
pub mod paste;
#[cfg(windows)]
pub mod uia;

#[derive(Debug, Clone)]
pub struct TargetInputContext {
    pub hwnd: isize,
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub control_name: String,
}

#[cfg(not(windows))]
pub fn start_ctrl_shift_click_listener(
    _enabled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    _tx: std::sync::mpsc::Sender<TargetInputContext>,
) {
    // Non-Windows stub for workspace compilation checks.
}

#[cfg(windows)]
pub fn start_ctrl_shift_click_listener(
    enabled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    tx: std::sync::mpsc::Sender<TargetInputContext>,
) {
    hook::spawn_hook_thread(enabled, tx);
}

#[cfg(not(windows))]
pub fn paste_into_target(_hwnd: isize, _text: &str) -> Result<(), String> {
    Err("Auto-paste chỉ hỗ trợ trên Windows.".to_string())
}

#[cfg(windows)]
pub fn paste_into_target(hwnd: isize, text: &str) -> Result<(), String> {
    paste::paste_bilingual_text(hwnd, text)
}
