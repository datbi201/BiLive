use crate::paste::{
    clear_clipboard_for_copy, focus_external_window, read_clipboard_unicode_text,
    restore_clipboard, snapshot_clipboard, wake_and_focus_window, wake_window_no_activate,
};
use crate::uia::{is_focused_editable, read_focused_editable_text};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::System::Diagnostics::Debug::Beep;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
    VIRTUAL_KEY, VK_A, VK_BACK, VK_C, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1,
    VK_F10, VK_F11, VK_F12, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_HOME,
    VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_RWIN,
    VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetAncestor, GetCursorPos, GetForegroundWindow,
    GetWindowPlacement, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, IsZoomed, SetCursorPos, SetForegroundWindow, SetWindowPos,
    ShowWindow, WindowFromPoint, GA_ROOTOWNER, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_MAXIMIZE, SW_RESTORE, WINDOWPLACEMENT,
};

const FOCUS_DELAY_MS: u64 = 80;
const BACK_DELAY_MS: u64 = 150;
const STOP_WAIT_MS: u64 = 250;
const POLL_MS: u64 = 120;
const MAX_WAIT_MS: u64 = 8000;
const STABLE_MS: u64 = 700;
const MAX_SAFE_CHARS: usize = 15_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinVoiceApp {
    Agy,
    Claude,
    Gemini,
    Gpt,
}

impl WinVoiceApp {
    pub fn label(self) -> &'static str {
        match self {
            Self::Agy => "Agy",
            Self::Claude => "Claude",
            Self::Gemini => "Gemini",
            Self::Gpt => "GPT",
        }
    }

    pub fn ini_name(self) -> &'static str {
        match self {
            Self::Agy => "Agy.ini",
            Self::Claude => "Claude.ini",
            Self::Gemini => "Gemini.ini",
            Self::Gpt => "GPT.ini",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinVoiceMode {
    Hotkey,
    Coord,
}

#[derive(Debug, Clone, Default)]
pub struct WinVoiceCoordLayout {
    pub win_x: i32,
    pub win_y: i32,
    pub win_w: i32,
    pub win_h: i32,
    pub win_maximized: bool,
    pub has_win_rect: bool,
    pub mic: Option<(i32, i32)>,
    pub input: Option<(i32, i32)>,
    pub stop: Option<(i32, i32)>,
}

#[derive(Debug, Clone)]
pub struct WinVoiceWindow {
    pub hwnd: isize,
    pub title: String,
    pub process_name: String,
}

#[derive(Debug, Clone)]
pub struct WinVoiceStartRequest {
    pub app: WinVoiceApp,
    pub mode: WinVoiceMode,
    pub mic_key: String,
    pub layout: Option<WinVoiceCoordLayout>,
    pub auto_layout: bool,
    pub beep: bool,
    pub pinned_hwnd: isize,
    pub return_hwnd: isize,
}

#[derive(Debug, Clone)]
pub struct WinVoiceStopRequest {
    pub app: WinVoiceApp,
    pub mode: WinVoiceMode,
    pub mic_key: String,
    pub input_key: String,
    pub layout: Option<WinVoiceCoordLayout>,
    pub auto_layout: bool,
    pub keep_clipboard: bool,
    pub beep: bool,
    pub pinned_hwnd: isize,
    pub bilive_hwnd: isize,
    pub target_hwnd: isize,
    pub stop_first: bool,
}

#[derive(Debug, Clone)]
pub struct VoiceFetchError {
    pub message: String,
    pub still_recording: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinVoiceCalibTarget {
    Mic,
    Input,
    Stop,
}

#[derive(Debug, Clone)]
pub struct WinVoiceCalibResult {
    pub target: WinVoiceCalibTarget,
    pub rel_x: i32,
    pub rel_y: i32,
    pub win_x: i32,
    pub win_y: i32,
    pub win_w: i32,
    pub win_h: i32,
    pub win_maximized: bool,
    pub size_changed: bool,
    pub profile_key: String,
    pub pinned_hwnd: isize,
}

#[derive(Debug, Clone, Default)]
pub struct ImportedAppIni {
    pub mode: Option<WinVoiceMode>,
    pub mic_key: Option<String>,
    pub input_key: Option<String>,
    pub coord_profiles: HashMap<String, WinVoiceCoordLayout>,
}

#[derive(Debug, Clone, Default)]
pub struct ImportedVoiceIniData {
    pub last_app: Option<WinVoiceApp>,
    pub keep_clipboard: Option<bool>,
    pub auto_layout: Option<bool>,
    pub beep: Option<bool>,
    pub hotkey: Option<String>,
    pub agy: ImportedAppIni,
    pub claude: ImportedAppIni,
    pub gemini: ImportedAppIni,
    pub gpt: ImportedAppIni,
}

// ---------- Màn hình & Profile ----------

#[derive(Debug, Clone)]
struct MonInfo {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    pct: u32,
}

unsafe extern "system" fn collect_monitor_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<MonInfo>);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_err() || dpi_x == 0
        {
            dpi_x = 96;
        }
        let w = (mi.rcMonitor.right - mi.rcMonitor.left).max(1);
        let h = (mi.rcMonitor.bottom - mi.rcMonitor.top).max(1);
        let pct = (dpi_x * 100 + 48) / 96;
        list.push(MonInfo {
            left: mi.rcMonitor.left,
            top: mi.rcMonitor.top,
            width: w,
            height: h,
            pct,
        });
    }
    BOOL(1)
}

fn sorted_monitors() -> Vec<MonInfo> {
    let mut list: Vec<MonInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor_cb),
            LPARAM(&mut list as *mut Vec<MonInfo> as isize),
        );
    }
    list.sort_by(|a, b| a.left.cmp(&b.left).then_with(|| a.top.cmp(&b.top)));
    list
}

/// Tạo khóa profile màn hình khớp chuẩn VoiceToApp Rev6.x: `B_<COMPUTERNAME>_<W>x<H>@<PCT>+...`
pub fn display_signature() -> String {
    let computer = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".to_string());
    let mons = sorted_monitors();
    if mons.is_empty() {
        return format!("B_{computer}_default");
    }
    let tags: Vec<String> = mons
        .iter()
        .map(|m| format!("{}x{}@{}", m.width, m.height, m.pct))
        .collect();
    format!("B_{}_{}", computer, tags.join("+"))
}

pub fn display_friendly_name() -> String {
    let mons = sorted_monitors();
    if mons.is_empty() {
        return "Không rõ màn hình".to_string();
    }
    let parts: Vec<String> = mons
        .iter()
        .map(|m| format!("{}x{}@{}%", m.width, m.height, m.pct))
        .collect();
    format!("{} màn ({})", mons.len(), parts.join(" + "))
}

fn point_on_screen(cx: i32, cy: i32) -> bool {
    let mons = sorted_monitors();
    mons.iter()
        .any(|m| cx >= m.left && cx < m.left + m.width && cy >= m.top && cy < m.top + m.height)
}

fn rect_on_screen(x: i32, y: i32, w: i32, h: i32) -> bool {
    point_on_screen(x + w / 2, y + h / 2)
}

// ---------- Âm thanh & Phím tắt ----------

pub fn play_voice_beep(freq: u32, dur_ms: u32, enabled: bool) {
    if !enabled {
        return;
    }
    std::thread::spawn(move || unsafe {
        let _ = Beep(freq, dur_ms);
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HotkeyParsed {
    vk: u16,
    mods: u8, // bit 0=Ctrl, 1=Alt, 2=Shift, 3=Win
    extended: bool,
}

fn parse_key_token(tok: &str) -> Option<(u16, bool)> {
    let t = tok.trim().trim_matches(|c| c == '{' || c == '}');
    if t.is_empty() {
        return None;
    }
    let low = t.to_ascii_lowercase();
    if low.len() == 1 {
        let ch = low.as_bytes()[0];
        if ch.is_ascii_lowercase() {
            return Some((ch.to_ascii_uppercase() as u16, false));
        }
        if ch.is_ascii_digit() {
            return Some((ch as u16, false));
        }
    }
    match low.as_str() {
        "f1" => Some((VK_F1.0, false)),
        "f2" => Some((VK_F2.0, false)),
        "f3" => Some((VK_F3.0, false)),
        "f4" => Some((VK_F4.0, false)),
        "f5" => Some((VK_F5.0, false)),
        "f6" => Some((VK_F6.0, false)),
        "f7" => Some((VK_F7.0, false)),
        "f8" => Some((VK_F8.0, false)),
        "f9" => Some((VK_F9.0, false)),
        "f10" => Some((VK_F10.0, false)),
        "f11" => Some((VK_F11.0, false)),
        "f12" => Some((VK_F12.0, false)),
        "space" => Some((VK_SPACE.0, false)),
        "enter" | "return" => Some((VK_RETURN.0, false)),
        "tab" => Some((VK_TAB.0, false)),
        "esc" | "escape" => Some((VK_ESCAPE.0, false)),
        "backspace" | "bs" => Some((VK_BACK.0, false)),
        "insert" | "ins" => Some((VK_INSERT.0, true)),
        "delete" | "del" => Some((VK_DELETE.0, true)),
        "home" => Some((VK_HOME.0, true)),
        "end" => Some((VK_END.0, true)),
        "pgup" | "pageup" => Some((VK_PRIOR.0, true)),
        "pgdn" | "pagedown" => Some((VK_NEXT.0, true)),
        "up" => Some((VK_UP.0, true)),
        "down" => Some((VK_DOWN.0, true)),
        "left" => Some((VK_LEFT.0, true)),
        "right" => Some((VK_RIGHT.0, true)),
        _ => None,
    }
}

fn parse_hotkey(raw: &str) -> Option<HotkeyParsed> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut mods: u8 = 0;

    // Cú pháp dạng "Ctrl+Shift+M" (không bắt đầu bằng ký hiệu AHK ^ ! + #)
    if trimmed.contains('+') && !trimmed.starts_with(['^', '!', '+', '#']) {
        let parts: Vec<&str> = trimmed.split('+').map(str::trim).collect();
        if parts.is_empty() {
            return None;
        }
        for m in &parts[..parts.len() - 1] {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => mods |= 1,
                "alt" => mods |= 2,
                "shift" => mods |= 4,
                "win" | "super" => mods |= 8,
                _ => return None,
            }
        }
        let (vk, extended) = parse_key_token(parts[parts.len() - 1])?;
        return Some(HotkeyParsed { vk, mods, extended });
    }

    let mut rest = trimmed;
    while rest.len() > 1 {
        let first = rest.as_bytes()[0];
        match first {
            b'^' => {
                mods |= 1;
                rest = &rest[1..];
            }
            b'!' => {
                mods |= 2;
                rest = &rest[1..];
            }
            b'+' => {
                mods |= 4;
                rest = &rest[1..];
            }
            b'#' => {
                mods |= 8;
                rest = &rest[1..];
            }
            _ => break,
        }
    }
    let (vk, extended) = parse_key_token(rest)?;
    Some(HotkeyParsed { vk, mods, extended })
}

/// Đóng gói phím tắt thành `u32` (0 = không hợp lệ / trống) để truyền vào hook bàn phím.
pub fn parse_hotkey_packed(raw: &str) -> u32 {
    match parse_hotkey(raw) {
        Some(h) if h.vk != 0 => (h.vk as u32) | ((h.mods as u32) << 16),
        _ => 0,
    }
}

/// Chuyển chuỗi phím tắt (kể cả cú pháp AHK `^m`) sang dạng dễ đọc (`Ctrl+M`).
pub fn format_hotkey_human(raw: &str) -> String {
    let Some(h) = parse_hotkey(raw) else {
        return raw.trim().to_string();
    };
    let mut parts = Vec::new();
    if h.mods & 1 != 0 {
        parts.push("Ctrl".to_string());
    }
    if h.mods & 2 != 0 {
        parts.push("Alt".to_string());
    }
    if h.mods & 4 != 0 {
        parts.push("Shift".to_string());
    }
    if h.mods & 8 != 0 {
        parts.push("Win".to_string());
    }
    let key_name = match h.vk {
        x if x == VK_F1.0 => "F1".to_string(),
        x if x == VK_F2.0 => "F2".to_string(),
        x if x == VK_F3.0 => "F3".to_string(),
        x if x == VK_F4.0 => "F4".to_string(),
        x if x == VK_F5.0 => "F5".to_string(),
        x if x == VK_F6.0 => "F6".to_string(),
        x if x == VK_F7.0 => "F7".to_string(),
        x if x == VK_F8.0 => "F8".to_string(),
        x if x == VK_F9.0 => "F9".to_string(),
        x if x == VK_F10.0 => "F10".to_string(),
        x if x == VK_F11.0 => "F11".to_string(),
        x if x == VK_F12.0 => "F12".to_string(),
        x if x == VK_SPACE.0 => "Space".to_string(),
        x if x == VK_RETURN.0 => "Enter".to_string(),
        x if x == VK_TAB.0 => "Tab".to_string(),
        x if x == VK_ESCAPE.0 => "Esc".to_string(),
        x if x == VK_INSERT.0 => "Insert".to_string(),
        x if x == VK_DELETE.0 => "Delete".to_string(),
        x if (b'A' as u16..=b'Z' as u16).contains(&x)
            || (b'0' as u16..=b'9' as u16).contains(&x) =>
        {
            ((x as u8) as char).to_string()
        }
        _ => raw.trim().to_string(),
    };
    parts.push(key_name);
    parts.join("+")
}

unsafe fn key_is_down(vk: u16) -> bool {
    (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0
}

unsafe fn wait_modifiers_up() {
    let deadline = Instant::now() + Duration::from_millis(250);
    while Instant::now() < deadline {
        if !key_is_down(VK_CONTROL.0)
            && !key_is_down(VK_MENU.0)
            && !key_is_down(VK_SHIFT.0)
            && !key_is_down(VK_LWIN.0)
            && !key_is_down(VK_RWIN.0)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

unsafe fn send_hotkey_parsed(hk: HotkeyParsed) {
    wait_modifiers_up();
    let mut inputs: Vec<INPUT> = Vec::with_capacity(10);
    let mut mods_down: Vec<VIRTUAL_KEY> = Vec::new();
    if hk.mods & 1 != 0 {
        mods_down.push(VK_CONTROL);
    }
    if hk.mods & 2 != 0 {
        mods_down.push(VK_MENU);
    }
    if hk.mods & 4 != 0 {
        mods_down.push(VK_SHIFT);
    }
    if hk.mods & 8 != 0 {
        mods_down.push(VK_LWIN);
    }
    for &m in &mods_down {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: m,
                    ..Default::default()
                },
            },
        });
    }
    let ext = if hk.extended {
        KEYEVENTF_EXTENDEDKEY
    } else {
        Default::default()
    };
    inputs.push(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(hk.vk),
                dwFlags: ext,
                ..Default::default()
            },
        },
    });
    inputs.push(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(hk.vk),
                dwFlags: ext | KEYEVENTF_KEYUP,
                ..Default::default()
            },
        },
    });
    for &m in mods_down.iter().rev() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: m,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        });
    }
    let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}

fn send_hotkey_str(raw: &str) -> bool {
    let Some(hk) = parse_hotkey(raw) else {
        return false;
    };
    unsafe { send_hotkey_parsed(hk) };
    true
}

unsafe fn send_single_vk(vk: VIRTUAL_KEY, extended: bool) {
    send_hotkey_parsed(HotkeyParsed {
        vk: vk.0,
        mods: 0,
        extended,
    });
}

// ---------- Tìm & Kích hoạt cửa sổ B ----------

unsafe fn get_window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

unsafe fn get_process_name(hwnd: HWND) -> String {
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return String::new();
    }
    let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return String::new();
    };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(hproc, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
        .is_ok();
    let _ = CloseHandle(hproc);
    if !ok || len == 0 {
        return String::new();
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    full.rsplit('\\').next().unwrap_or(&full).to_string()
}

fn matches_app_candidate(app: WinVoiceApp, proc_name: &str, title: &str) -> bool {
    let p = proc_name.to_ascii_lowercase();
    let t = title.to_ascii_lowercase();
    let is_browser = matches!(
        p.as_str(),
        "chrome.exe" | "msedge.exe" | "firefox.exe" | "brave.exe"
    );
    match app {
        WinVoiceApp::Agy => p == "antigravity.exe",
        WinVoiceApp::Claude => p == "claude.exe",
        WinVoiceApp::Gemini => p == "gemini.exe" || (is_browser && t.contains("gemini")),
        WinVoiceApp::Gpt => p == "chatgpt.exe" || (is_browser && t.contains("chatgpt")),
    }
}

struct EnumWinCtx {
    app: WinVoiceApp,
    out: Vec<WinVoiceWindow>,
    seen: HashSet<isize>,
}

unsafe extern "system" fn enum_b_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumWinCtx);
    let raw = hwnd.0 as isize;
    if raw == 0 || ctx.seen.contains(&raw) || !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let title = get_window_title(hwnd);
    if title.trim().is_empty() {
        return BOOL(1);
    }
    let proc_name = get_process_name(hwnd);
    if matches_app_candidate(ctx.app, &proc_name, &title) {
        ctx.seen.insert(raw);
        ctx.out.push(WinVoiceWindow {
            hwnd: raw,
            title,
            process_name: proc_name,
        });
    }
    BOOL(1)
}

pub fn list_b_windows(app: WinVoiceApp) -> Vec<WinVoiceWindow> {
    let mut ctx = EnumWinCtx {
        app,
        out: Vec::new(),
        seen: HashSet::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_b_windows_cb),
            LPARAM(&mut ctx as *mut EnumWinCtx as isize),
        );
    }
    ctx.out
}

fn find_b_window(app: WinVoiceApp, pinned_hwnd: isize) -> Option<WinVoiceWindow> {
    if pinned_hwnd != 0 {
        unsafe {
            let h = HWND(pinned_hwnd as *mut c_void);
            if IsWindow(h).as_bool() {
                let title = get_window_title(h);
                let proc_name = get_process_name(h);
                return Some(WinVoiceWindow {
                    hwnd: pinned_hwnd,
                    title,
                    process_name: proc_name,
                });
            }
        }
    }
    list_b_windows(app).into_iter().next()
}

unsafe fn is_window_or_owner_active(b_hwnd: isize) -> bool {
    if b_hwnd == 0 {
        return false;
    }
    for _ in 0..4 {
        let act = GetForegroundWindow();
        if !act.0.is_null() {
            if act.0 as isize == b_hwnd {
                return true;
            }
            let root = GetAncestor(act, GA_ROOTOWNER);
            return root.0 as isize == b_hwnd;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    false
}

unsafe fn activate_b_window(hwnd_val: isize) -> bool {
    if hwnd_val == 0 {
        return false;
    }
    let h = HWND(hwnd_val as *mut c_void);
    if !IsWindow(h).as_bool() {
        return false;
    }
    if GetForegroundWindow() == h {
        return true;
    }
    for attempt in 0..4 {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        let attached =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();

        if attempt == 1 {
            let _ = SetWindowPos(
                h,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = SetWindowPos(
                h,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);

        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }

        let wait_end = Instant::now() + Duration::from_millis(450);
        while Instant::now() < wait_end {
            if GetForegroundWindow() == h {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    false
}

unsafe fn window_rect_tuple(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_err() {
        return None;
    }
    Some((rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top))
}

fn rect_matches(hwnd: HWND, sx: i32, sy: i32, sw: i32, sh: i32, check_pos: bool) -> bool {
    let Some((x, y, w, h)) = (unsafe { window_rect_tuple(hwnd) }) else {
        return false;
    };
    if (w - sw).abs() > 3 || (h - sh).abs() > 3 {
        return false;
    }
    if check_pos && ((x - sx).abs() > 2 || (y - sy).abs() > 2) {
        return false;
    }
    true
}

unsafe fn ensure_layout(
    hwnd_val: isize,
    app: WinVoiceApp,
    layout: Option<&WinVoiceCoordLayout>,
    auto_layout: bool,
) -> Result<(), String> {
    let Some(lay) = layout else {
        return Ok(());
    };
    if !lay.has_win_rect || lay.win_w <= 0 || lay.win_h <= 0 {
        return Ok(());
    }
    let h = HWND(hwnd_val as *mut c_void);
    let want_max = lay.win_maximized;
    let is_max = IsZoomed(h).as_bool();
    if is_max == want_max && rect_matches(h, lay.win_x, lay.win_y, lay.win_w, lay.win_h, true) {
        return Ok(());
    }
    if !auto_layout {
        if rect_matches(h, lay.win_x, lay.win_y, lay.win_w, lay.win_h, false) {
            return Ok(());
        }
        return Err(format!(
            "Kích thước cửa sổ {} đã đổi. Hãy cài lại vị trí nút trong Cài đặt.",
            app.label()
        ));
    }
    if !rect_on_screen(lay.win_x, lay.win_y, lay.win_w, lay.win_h) {
        return Err(format!(
            "Vị trí đã lưu của {} nằm ngoài màn hình hiện tại. Hãy cài lại vị trí nút.",
            app.label()
        ));
    }
    for _ in 0..2 {
        if !IsZoomed(h).as_bool() && !IsIconic(h).as_bool() {
            break;
        }
        let _ = ShowWindow(h, SW_RESTORE);
        std::thread::sleep(Duration::from_millis(60));
    }
    let _ = SetWindowPos(
        h,
        HWND::default(),
        lay.win_x,
        lay.win_y,
        lay.win_w,
        lay.win_h,
        SWP_NOACTIVATE,
    );
    std::thread::sleep(Duration::from_millis(100));
    let _ = SetWindowPos(
        h,
        HWND::default(),
        lay.win_x,
        lay.win_y,
        lay.win_w,
        lay.win_h,
        SWP_NOACTIVATE,
    );
    if want_max {
        let _ = ShowWindow(h, SW_MAXIMIZE);
        std::thread::sleep(Duration::from_millis(150));
    } else {
        std::thread::sleep(Duration::from_millis(60));
        if !rect_matches(h, lay.win_x, lay.win_y, lay.win_w, lay.win_h, false) {
            std::thread::sleep(Duration::from_millis(80));
            let _ = SetWindowPos(
                h,
                HWND::default(),
                lay.win_x,
                lay.win_y,
                lay.win_w,
                lay.win_h,
                SWP_NOACTIVATE,
            );
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    if rect_matches(h, lay.win_x, lay.win_y, lay.win_w, lay.win_h, false) {
        return Ok(());
    }
    let actual = window_rect_tuple(h).unwrap_or((0, 0, 0, 0));
    Err(format!(
        "Không đưa được {} về đúng kích thước ({}x{} thay vì {}x{}). Hãy cài lại vị trí nút.",
        app.label(),
        actual.2,
        actual.3,
        lay.win_w,
        lay.win_h
    ))
}

unsafe fn click_coord_on_b(
    b_hwnd_val: isize,
    b_proc: &str,
    rel_x: i32,
    rel_y: i32,
    bilive_hwnd: isize,
) -> Result<(), String> {
    let b_hwnd = HWND(b_hwnd_val as *mut c_void);
    let Some((wx, wy, _, _)) = window_rect_tuple(b_hwnd) else {
        return Err("Không đọc được vị trí cửa sổ phần mềm B.".to_string());
    };
    let tx = wx + rel_x;
    let ty = wy + rel_y;
    let _ = SetCursorPos(tx, ty);
    std::thread::sleep(Duration::from_millis(40));

    let pt = POINT { x: tx, y: ty };
    let mut under = WindowFromPoint(pt);
    let mut under_root = GetAncestor(under, GA_ROOTOWNER);

    // Nếu BiLive (AlwaysOnTop) đang che đúng điểm cần bấm trên B, tạm hạ BiLive xuống dưới 1 nhịp.
    if bilive_hwnd != 0 && (under.0 as isize == bilive_hwnd || under_root.0 as isize == bilive_hwnd)
    {
        let _ = SetWindowPos(
            HWND(bilive_hwnd as *mut c_void),
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        let _ = BringWindowToTop(b_hwnd);
        std::thread::sleep(Duration::from_millis(60));
        under = WindowFromPoint(pt);
        under_root = GetAncestor(under, GA_ROOTOWNER);
    }

    if under.0 as isize != b_hwnd_val && under_root.0 as isize != b_hwnd_val {
        let under_proc = get_process_name(under);
        if !under_proc.eq_ignore_ascii_case(b_proc) {
            return Err(format!(
                "Vị trí cần bấm bị che bởi cửa sổ '{under_proc}' (không phải {b_proc})."
            ));
        }
    }

    let click_inputs = [
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: MOUSEEVENTF_LEFTDOWN,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: MOUSEEVENTF_LEFTUP,
                    ..Default::default()
                },
            },
        },
    ];
    let _ = SendInput(&click_inputs, std::mem::size_of::<INPUT>() as i32);
    Ok(())
}

fn return_to_window(return_hwnd: isize) {
    if return_hwnd != 0 {
        wake_and_focus_window(return_hwnd, None);
    }
}

fn return_after_fetch(bilive_hwnd: isize, target_hwnd: isize) {
    if target_hwnd != 0 {
        focus_external_window(target_hwnd);
        if bilive_hwnd != 0 {
            wake_window_no_activate(bilive_hwnd, None);
        }
    } else if bilive_hwnd != 0 {
        wake_and_focus_window(bilive_hwnd, None);
    }
}

pub fn arrange_b_window(
    app: WinVoiceApp,
    pinned_hwnd: isize,
    layout: &WinVoiceCoordLayout,
) -> Result<isize, String> {
    let win = find_b_window(app, pinned_hwnd)
        .ok_or_else(|| format!("Không tìm thấy cửa sổ {}. Hãy mở trước.", app.label()))?;
    unsafe {
        if !activate_b_window(win.hwnd) {
            return Err(format!("Không đưa được {} lên trên cùng.", app.label()));
        }
        ensure_layout(win.hwnd, app, Some(layout), true)?;
    }
    Ok(win.hwnd)
}

// ---------- Bắt đầu & Dừng ghi âm ----------

pub fn start_voice_on_b(req: &WinVoiceStartRequest) -> Result<isize, String> {
    let win = find_b_window(req.app, req.pinned_hwnd)
        .ok_or_else(|| format!("Không tìm thấy cửa sổ {}. Hãy mở trước.", req.app.label()))?;

    if req.mode == WinVoiceMode::Hotkey && req.mic_key.trim().is_empty() {
        return Err(format!(
            "Chưa đặt phím bật/tắt mic cho {}. Mở Cài đặt > Giọng nói.",
            req.app.label()
        ));
    }

    unsafe {
        let mut orig_cursor = POINT::default();
        let has_cursor = GetCursorPos(&mut orig_cursor).is_ok();

        if !activate_b_window(win.hwnd) {
            return_to_window(req.return_hwnd);
            return Err(format!(
                "Không đưa được {} lên trên cùng. Chưa bật mic.",
                req.app.label()
            ));
        }

        if req.mode == WinVoiceMode::Hotkey {
            std::thread::sleep(Duration::from_millis(FOCUS_DELAY_MS));
            if !send_hotkey_str(&req.mic_key) {
                return_to_window(req.return_hwnd);
                return Err(format!(
                    "Phím bật mic '{}' không hợp lệ cho {}.",
                    req.mic_key,
                    req.app.label()
                ));
            }
        } else {
            let lay = req.layout.as_ref().ok_or_else(|| {
                return_to_window(req.return_hwnd);
                format!(
                    "Chưa cài đặt vị trí nút Mic cho {} trên profile màn hình này.",
                    req.app.label()
                )
            })?;
            let (mx, my) = lay.mic.ok_or_else(|| {
                return_to_window(req.return_hwnd);
                format!(
                    "Chưa cài đặt tọa độ nút Mic cho {} trên profile màn hình này.",
                    req.app.label()
                )
            })?;
            if let Err(e) = ensure_layout(win.hwnd, req.app, Some(lay), req.auto_layout) {
                return_to_window(req.return_hwnd);
                return Err(e);
            }
            std::thread::sleep(Duration::from_millis(FOCUS_DELAY_MS));
            if let Err(e) = click_coord_on_b(win.hwnd, &win.process_name, mx, my, req.return_hwnd)
            {
                return_to_window(req.return_hwnd);
                return Err(e);
            }
        }

        play_voice_beep(900, 70, req.beep);
        std::thread::sleep(Duration::from_millis(BACK_DELAY_MS));
        return_to_window(req.return_hwnd);
        if has_cursor {
            let _ = SetCursorPos(orig_cursor.x, orig_cursor.y);
        }
    }

    Ok(win.hwnd)
}

unsafe fn send_ctrl_key(vk: VIRTUAL_KEY, extended: bool) {
    send_hotkey_parsed(HotkeyParsed {
        vk: vk.0,
        mods: 1,
        extended,
    });
}

unsafe fn ensure_b_input_focused(
    b_hwnd: isize,
    b_proc: &str,
    input_key: &str,
    layout: Option<&WinVoiceCoordLayout>,
    uia: Option<&IUIAutomation>,
    bilive_hwnd: isize,
) -> Result<(), String> {
    if let Some(u) = uia {
        if is_focused_editable(u) {
            return Ok(());
        }
    }
    if !input_key.trim().is_empty() && send_hotkey_str(input_key) {
        std::thread::sleep(Duration::from_millis(80));
        return Ok(());
    }
    if let Some((ix, iy)) = layout.and_then(|l| l.input) {
        return click_coord_on_b(b_hwnd, b_proc, ix, iy, bilive_hwnd);
    }
    Ok(())
}

pub fn stop_and_fetch_from_b(req: &WinVoiceStopRequest) -> Result<String, VoiceFetchError> {
    let win = find_b_window(req.app, req.pinned_hwnd).ok_or_else(|| VoiceFetchError {
        message: format!("Không tìm thấy cửa sổ {}. Hãy mở trước.", req.app.label()),
        still_recording: false,
    })?;

    unsafe {
        let mut orig_cursor = POINT::default();
        let has_cursor = GetCursorPos(&mut orig_cursor).is_ok();

        if !activate_b_window(win.hwnd) {
            return_to_window(req.bilive_hwnd);
            return Err(VoiceFetchError {
                message: format!(
                    "Không đưa được {} lên trên cùng. Mic vẫn bật, hãy bấm lại.",
                    req.app.label()
                ),
                still_recording: req.stop_first,
            });
        }

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let uia: Option<IUIAutomation> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();

        if req.mode == WinVoiceMode::Hotkey {
            std::thread::sleep(Duration::from_millis(FOCUS_DELAY_MS));
            if req.stop_first {
                if !send_hotkey_str(&req.mic_key) {
                    return_to_window(req.bilive_hwnd);
                    return Err(VoiceFetchError {
                        message: format!(
                            "Phím dừng mic '{}' không hợp lệ cho {}.",
                            req.mic_key,
                            req.app.label()
                        ),
                        still_recording: true,
                    });
                }
                std::thread::sleep(Duration::from_millis(STOP_WAIT_MS));
            }
            if let Err(e) = ensure_b_input_focused(
                win.hwnd,
                &win.process_name,
                &req.input_key,
                req.layout.as_ref(),
                uia.as_ref(),
                req.bilive_hwnd,
            ) {
                return_to_window(req.bilive_hwnd);
                return Err(VoiceFetchError {
                    message: e,
                    still_recording: false,
                });
            }
        } else {
            let lay = req.layout.as_ref().ok_or_else(|| {
                return_to_window(req.bilive_hwnd);
                VoiceFetchError {
                    message: format!("Chưa cài đặt tọa độ cho {}.", req.app.label()),
                    still_recording: req.stop_first,
                }
            })?;
            if let Err(e) = ensure_layout(win.hwnd, req.app, Some(lay), req.auto_layout) {
                return_to_window(req.bilive_hwnd);
                return Err(VoiceFetchError {
                    message: e,
                    still_recording: req.stop_first,
                });
            }
            std::thread::sleep(Duration::from_millis(FOCUS_DELAY_MS));
            if req.stop_first {
                let (sx, sy) = lay.stop.or(lay.mic).ok_or_else(|| {
                    return_to_window(req.bilive_hwnd);
                    VoiceFetchError {
                        message: format!("Chưa cài đặt vị trí nút Dừng/Mic cho {}.", req.app.label()),
                        still_recording: true,
                    }
                })?;
                if let Err(e) =
                    click_coord_on_b(win.hwnd, &win.process_name, sx, sy, req.bilive_hwnd)
                {
                    return_to_window(req.bilive_hwnd);
                    return Err(VoiceFetchError {
                        message: e,
                        still_recording: true,
                    });
                }
                std::thread::sleep(Duration::from_millis(STOP_WAIT_MS));
            }
            let (ix, iy) = lay.input.ok_or_else(|| {
                return_to_window(req.bilive_hwnd);
                VoiceFetchError {
                    message: format!("Chưa cài đặt tọa độ Ô NHẬP CHỮ cho {}.", req.app.label()),
                    still_recording: false,
                }
            })?;
            if let Err(e) = click_coord_on_b(win.hwnd, &win.process_name, ix, iy, req.bilive_hwnd)
            {
                return_to_window(req.bilive_hwnd);
                return Err(VoiceFetchError {
                    message: e,
                    still_recording: false,
                });
            }
        }

        std::thread::sleep(Duration::from_millis(60));

        let saved_clip = if req.keep_clipboard {
            Some(snapshot_clipboard())
        } else {
            None
        };

        let mut text = String::new();
        let mut last_change_at: Option<Instant> = None;
        let mut last_ctrl_c: Option<Instant> = None;
        let poll_started = Instant::now();
        let poll_deadline = poll_started + Duration::from_millis(MAX_WAIT_MS);

        while Instant::now() < poll_deadline {
            if !is_window_or_owner_active(win.hwnd) {
                if let Some(ref clip) = saved_clip {
                    restore_clipboard(clip);
                }
                return_to_window(req.bilive_hwnd);
                return Err(VoiceFetchError {
                    message: format!("Cửa sổ đang active không phải {}. Đã hủy.", req.app.label()),
                    still_recording: false,
                });
            }

            let mut uia_read_empty = false;
            if let Some(ref u) = uia {
                if let Some(uv) = read_focused_editable_text(u) {
                    if !uv.is_empty() {
                        if uv == text {
                            if last_change_at
                                .map(|t| t.elapsed() >= Duration::from_millis(STABLE_MS))
                                .unwrap_or(false)
                            {
                                break;
                            }
                        } else {
                            text = uv;
                            last_change_at = Some(Instant::now());
                        }
                        std::thread::sleep(Duration::from_millis(POLL_MS));
                        continue;
                    }
                    uia_read_empty = true;
                }
            }

            // Nếu UIA đọc được là ô đang rỗng và chưa quá 600ms, chờ thêm để không cắt ngang streaming bằng Ctrl+A.
            if uia_read_empty && poll_started.elapsed() < Duration::from_millis(600) {
                std::thread::sleep(Duration::from_millis(POLL_MS));
                continue;
            }

            // Dự phòng Ctrl+A rồi Ctrl+Insert (tránh Ctrl+C kép kích hoạt STranslate).
            if let Some(prev_c) = last_ctrl_c {
                let elapsed = prev_c.elapsed();
                if elapsed < Duration::from_millis(560) {
                    std::thread::sleep(Duration::from_millis(560) - elapsed);
                }
            }
            clear_clipboard_for_copy();
            let seq_before = GetClipboardSequenceNumber();
            send_ctrl_key(VK_A, false);
            std::thread::sleep(Duration::from_millis(40));
            send_ctrl_key(VK_INSERT, true);

            let mut got_clip = false;
            for _ in 0..11 {
                std::thread::sleep(Duration::from_millis(20));
                if GetClipboardSequenceNumber() != seq_before {
                    got_clip = true;
                    break;
                }
            }
            if !got_clip {
                send_ctrl_key(VK_C, false);
                last_ctrl_c = Some(Instant::now());
                for _ in 0..11 {
                    std::thread::sleep(Duration::from_millis(20));
                    if GetClipboardSequenceNumber() != seq_before {
                        break;
                    }
                }
            }
            // Bỏ chọn vùng bôi đen để không bị ghi đè nếu app B đang stream tiếp chữ.
            send_single_vk(VK_END, true);

            let copied = read_clipboard_unicode_text()
                .unwrap_or_default()
                .trim_end_matches(&['\r', '\n'][..])
                .to_string();
            if !copied.is_empty() {
                if copied == text {
                    if last_change_at
                        .map(|t| t.elapsed() >= Duration::from_millis(STABLE_MS))
                        .unwrap_or(false)
                    {
                        break;
                    }
                } else {
                    text = copied;
                    last_change_at = Some(Instant::now());
                }
            }
            std::thread::sleep(Duration::from_millis(POLL_MS));
        }

        if text.trim().is_empty() {
            if let Some(ref clip) = saved_clip {
                restore_clipboard(clip);
            }
            return_to_window(req.bilive_hwnd);
            return Err(VoiceFetchError {
                message: format!(
                    "Không lấy được chữ từ {} (ô nhập trống hoặc chưa chuyển chữ xong).",
                    req.app.label()
                ),
                still_recording: false,
            });
        }

        if text.chars().count() > MAX_SAFE_CHARS {
            if let Some(ref clip) = saved_clip {
                restore_clipboard(clip);
            }
            return_to_window(req.bilive_hwnd);
            return Err(VoiceFetchError {
                message: format!(
                    "Chữ lấy được từ {} quá dài ({} ký tự > {MAX_SAFE_CHARS}), đã hủy để tránh copy nhầm trang.",
                    req.app.label(),
                    text.chars().count()
                ),
                still_recording: false,
            });
        }

        if !is_window_or_owner_active(win.hwnd) {
            if let Some(ref clip) = saved_clip {
                restore_clipboard(clip);
            }
            return_to_window(req.bilive_hwnd);
            return Err(VoiceFetchError {
                message: format!(
                    "Mất focus khỏi {} trước khi xóa ô nhập. Đã hủy an toàn.",
                    req.app.label()
                ),
                still_recording: false,
            });
        }

        // Xóa ô nhập của phần mềm B để sẵn sàng cho lần nói tiếp theo
        for _ in 0..2 {
            send_ctrl_key(VK_A, false);
            std::thread::sleep(Duration::from_millis(40));
            send_single_vk(VK_BACK, false);
            std::thread::sleep(Duration::from_millis(80));
        }

        if let Some(ref clip) = saved_clip {
            restore_clipboard(clip);
        }

        return_after_fetch(req.bilive_hwnd, req.target_hwnd);
        if has_cursor {
            let _ = SetCursorPos(orig_cursor.x, orig_cursor.y);
        }
        play_voice_beep(700, 70, req.beep);

        Ok(text)
    }
}

// ---------- Cài đặt tọa độ nút (Rê chuột + Enter) ----------

pub fn run_calib_capture(
    app: WinVoiceApp,
    pinned_hwnd: isize,
    target: WinVoiceCalibTarget,
    existing_layout: Option<&WinVoiceCoordLayout>,
    return_hwnd: isize,
) -> Result<WinVoiceCalibResult, String> {
    let win = find_b_window(app, pinned_hwnd)
        .ok_or_else(|| format!("Không tìm thấy cửa sổ {}. Hãy mở trước.", app.label()))?;

    unsafe {
        // Hạ BiLive khỏi AlwaysOnTop tạm thời nếu cần để không che nút của B khi rê chuột.
        if return_hwnd != 0 {
            let _ = SetWindowPos(
                HWND(return_hwnd as *mut c_void),
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        if !activate_b_window(win.hwnd) {
            return_to_window(return_hwnd);
            return Err(format!("Không đưa được {} lên trên cùng.", app.label()));
        }

        // Chờ nhả phím Enter/Esc cũ nếu có
        let release_end = Instant::now() + Duration::from_millis(350);
        while Instant::now() < release_end {
            if !key_is_down(VK_RETURN.0) && !key_is_down(VK_ESCAPE.0) {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }

        let deadline = Instant::now() + Duration::from_secs(90);
        let captured_pt = loop {
            if Instant::now() >= deadline {
                return_to_window(return_hwnd);
                return Err("Hết thời gian chờ cài vị trí nút (90 giây).".to_string());
            }
            if key_is_down(VK_ESCAPE.0) {
                return_to_window(return_hwnd);
                return Err("Đã hủy cài đặt vị trí nút.".to_string());
            }
            if key_is_down(VK_RETURN.0) {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                break pt;
            }
            std::thread::sleep(Duration::from_millis(25));
        };

        let under = WindowFromPoint(captured_pt);
        let under_root = GetAncestor(under, GA_ROOTOWNER);
        if under.0 as isize != win.hwnd && under_root.0 as isize != win.hwnd {
            let under_proc = get_process_name(under);
            if !under_proc.eq_ignore_ascii_case(&win.process_name) {
                return_to_window(return_hwnd);
                return Err(format!(
                    "Con trỏ đang ở cửa sổ '{under_proc}', không phải {} mục tiêu. Chưa lưu.",
                    app.label()
                ));
            }
        }

        let b_hwnd = HWND(win.hwnd as *mut c_void);
        let Some((wx, wy, ww, wh)) = window_rect_tuple(b_hwnd) else {
            return_to_window(return_hwnd);
            return Err("Không đọc được kích thước cửa sổ B.".to_string());
        };
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let is_max = if GetWindowPlacement(b_hwnd, &mut wp).is_ok() {
            wp.showCmd == SW_MAXIMIZE.0 as u32
        } else {
            IsZoomed(b_hwnd).as_bool()
        };

        let size_changed = existing_layout
            .filter(|l| l.has_win_rect && l.win_w > 0 && l.win_h > 0)
            .map(|l| {
                (ww - l.win_w).abs() > 2
                    || (wh - l.win_h).abs() > 2
                    || is_max != l.win_maximized
            })
            .unwrap_or(false);

        play_voice_beep(1000, 60, true);
        return_to_window(return_hwnd);

        Ok(WinVoiceCalibResult {
            target,
            rel_x: captured_pt.x - wx,
            rel_y: captured_pt.y - wy,
            win_x: wx,
            win_y: wy,
            win_w: ww,
            win_h: wh,
            win_maximized: is_max,
            size_changed,
            profile_key: display_signature(),
            pinned_hwnd: win.hwnd,
        })
    }
}

// ---------- Nhập cấu hình sẵn có từ %LOCALAPPDATA%\VoiceToApp ----------

fn read_ini_text_lossy(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return Some(String::from_utf16_lossy(&u16s));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return Some(String::from_utf16_lossy(&u16s));
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some(String::from_utf8_lossy(&bytes[3..]).into_owned());
    }
    // Heuristic UTF-16LE không có BOM
    if bytes.len() >= 4 && bytes[1] == 0 && bytes[3] == 0 {
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return Some(String::from_utf16_lossy(&u16s));
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn parse_ini_sections(raw: &str) -> HashMap<String, HashMap<String, String>> {
    let mut map: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut current = String::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with(';') || t.starts_with('#') {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
            current = t[1..t.len() - 1].trim().to_string();
            map.entry(current.clone()).or_default();
        } else if let Some((k, v)) = t.split_once('=') {
            map.entry(current.clone())
                .or_default()
                .insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

fn parse_coord_section(sec: &HashMap<String, String>) -> Option<WinVoiceCoordLayout> {
    let parse_i32 = |k: &str| sec.get(k).and_then(|v| v.parse::<i32>().ok());
    let wx = parse_i32("WinX");
    let wy = parse_i32("WinY");
    let ww = parse_i32("WinW");
    let wh = parse_i32("WinH");
    let has_win_rect = wx.is_some() && wy.is_some() && ww.is_some() && wh.is_some();
    let mic = parse_i32("MicX").zip(parse_i32("MicY"));
    let input = parse_i32("InputX").zip(parse_i32("InputY"));
    let stop = parse_i32("StopX").zip(parse_i32("StopY"));
    if !has_win_rect && mic.is_none() && input.is_none() && stop.is_none() {
        return None;
    }
    Some(WinVoiceCoordLayout {
        win_x: wx.unwrap_or(0),
        win_y: wy.unwrap_or(0),
        win_w: ww.unwrap_or(0),
        win_h: wh.unwrap_or(0),
        win_maximized: sec.get("WinState").map(|s| s == "1").unwrap_or(false),
        has_win_rect,
        mic,
        input,
        stop,
    })
}

fn import_single_app_ini(path: &Path) -> ImportedAppIni {
    let mut res = ImportedAppIni::default();
    let Some(raw) = read_ini_text_lossy(path) else {
        return res;
    };
    let sections = parse_ini_sections(&raw);
    if let Some(mode_sec) = sections.get("Mode") {
        if let Some(cm) = mode_sec.get("ControlMode") {
            res.mode = Some(if cm.eq_ignore_ascii_case("hotkey") {
                WinVoiceMode::Hotkey
            } else {
                WinVoiceMode::Coord
            });
        }
        if let Some(mk) = mode_sec.get("AppMicKey") {
            res.mic_key = Some(format_hotkey_human(mk));
        }
        if let Some(ik) = mode_sec.get("AppInputKey") {
            res.input_key = Some(format_hotkey_human(ik));
        }
    }
    let cur_sig = display_signature();
    for (sec_name, kv) in &sections {
        if sec_name == "B" || sec_name.starts_with("B_") {
            if let Some(lay) = parse_coord_section(kv) {
                if sec_name == "B" {
                    // Nếu là section [B] cũ của Rev5.x và còn nằm trong màn hình, ánh xạ vào profile hiện tại nếu chưa có.
                    if (!lay.has_win_rect || rect_on_screen(lay.win_x, lay.win_y, lay.win_w, lay.win_h))
                        && !sections.contains_key(&cur_sig)
                    {
                        res.coord_profiles.entry(cur_sig.clone()).or_insert_with(|| lay.clone());
                    }
                } else {
                    res.coord_profiles.insert(sec_name.clone(), lay);
                }
            }
        }
    }
    res
}

pub fn import_voicetoapp_inis() -> Option<ImportedVoiceIniData> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")?;
    let dir = PathBuf::from(local_app_data).join("VoiceToApp");
    if !dir.is_dir() {
        return None;
    }

    let mut out = ImportedVoiceIniData::default();
    let mut found_any = false;

    if let Some(raw) = read_ini_text_lossy(&dir.join("Settings.ini")) {
        found_any = true;
        let sections = parse_ini_sections(&raw);
        if let Some(gen) = sections.get("General") {
            if let Some(app) = gen.get("LastApp") {
                out.last_app = match app.trim().to_ascii_lowercase().as_str() {
                    "agy" => Some(WinVoiceApp::Agy),
                    "claude" => Some(WinVoiceApp::Claude),
                    "gemini" => Some(WinVoiceApp::Gemini),
                    "gpt" => Some(WinVoiceApp::Gpt),
                    _ => None,
                };
            }
            if let Some(v) = gen.get("KeepClipboard") {
                out.keep_clipboard = Some(v == "1");
            }
            if let Some(v) = gen.get("AutoLayout") {
                out.auto_layout = Some(v == "1");
            }
            if let Some(v) = gen.get("Beep") {
                out.beep = Some(v == "1");
            }
        }
        if let Some(keys) = sections.get("Keys") {
            if let Some(hk) = keys.get("Toggle") {
                if !hk.trim().is_empty() {
                    out.hotkey = Some(format_hotkey_human(hk));
                }
            }
        }
    }

    for (app, dst) in [
        (WinVoiceApp::Agy, &mut out.agy),
        (WinVoiceApp::Claude, &mut out.claude),
        (WinVoiceApp::Gemini, &mut out.gemini),
        (WinVoiceApp::Gpt, &mut out.gpt),
    ] {
        let p = dir.join(app.ini_name());
        if p.is_file() {
            found_any = true;
            *dst = import_single_app_ini(&p);
        }
    }

    if found_any {
        Some(out)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_ahk_and_human_hotkeys() {
        assert_eq!(format_hotkey_human("^m"), "Ctrl+M");
        assert_eq!(format_hotkey_human("^l"), "Ctrl+L");
        assert_eq!(format_hotkey_human("^+f8"), "Ctrl+Shift+F8");
        assert_eq!(format_hotkey_human("F8"), "F8");
        assert_ne!(parse_hotkey_packed("F8"), 0);
        assert_ne!(parse_hotkey_packed("^m"), 0);
        assert_eq!(parse_hotkey_packed(""), 0);
    }

    #[test]
    fn parses_voicetoapp_ini_sections() {
        let raw = "[Mode]\nControlMode=hotkey\nAppMicKey=^m\nAppInputKey=^l\n[B_PC_3840x2160@150]\nWinX=10\nWinY=20\nWinW=1000\nWinH=800\nWinState=0\nMicX=100\nMicY=200\n";
        let secs = parse_ini_sections(raw);
        let lay = parse_coord_section(&secs["B_PC_3840x2160@150"]).unwrap();
        assert_eq!(lay.win_w, 1000);
        assert_eq!(lay.mic, Some((100, 200)));
        assert_eq!(secs["Mode"]["AppMicKey"], "^m");
    }
}
