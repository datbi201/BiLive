use std::ffi::c_void;
use std::ptr::copy_nonoverlapping;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_A, VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetAncestor, GetClientRect, GetForegroundWindow, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, PostMessageW, SetForegroundWindow, SetWindowPos,
    ShowWindow, GA_ROOT, HWND_BOTTOM, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, WM_CLOSE,
};

const CF_UNICODETEXT: u32 = 13;

unsafe fn is_key_down(vk: u16) -> bool {
    (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0
}

/// Polls until Ctrl, Shift, Alt, and Enter are physically released (max 250ms).
unsafe fn wait_for_modifiers_release() {
    let deadline = Instant::now() + Duration::from_millis(250);
    while Instant::now() < deadline {
        let busy = is_key_down(VK_CONTROL.0)
            || is_key_down(VK_SHIFT.0)
            || is_key_down(VK_MENU.0)
            || is_key_down(VK_RETURN.0);
        if !busy {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

unsafe fn open_clipboard_with_retry() -> Result<(), String> {
    let mut last_err = String::new();
    for attempt in 0..5 {
        match OpenClipboard(None) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = format!("OpenClipboard thất bại: {e}");
                if attempt < 4 {
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
        }
    }
    Err(last_err)
}

unsafe fn set_global(fmt: u32, bytes: &[u8]) -> Result<(), String> {
    let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))
        .map_err(|e| format!("GlobalAlloc thất bại: {e}"))?;
    let ptr = GlobalLock(hmem) as *mut u8;
    if ptr.is_null() {
        let _ = GlobalFree(hmem);
        return Err("GlobalLock trả về null".to_string());
    }
    copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    let _ = GlobalUnlock(hmem);
    if let Err(e) = SetClipboardData(fmt, HANDLE(hmem.0)) {
        let _ = GlobalFree(hmem);
        return Err(format!("SetClipboardData thất bại: {e}"));
    }
    Ok(())
}

/// Ghi toàn bộ `items` vào clipboard hệ thống và giữ nguyên trong clipboard.
unsafe fn write_clipboard(items: &[(u32, Vec<u8>)]) -> Result<(), String> {
    open_clipboard_with_retry()?;
    let res = (|| {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard thất bại: {e}"))?;
        let mut first_err = None;
        for (fmt, bytes) in items {
            if let Err(e) = set_global(*fmt, bytes) {
                first_err.get_or_insert(e);
            }
        }
        match first_err {
            Some(e) if items.len() == 1 => Err(e),
            _ => Ok(()),
        }
    })();
    let _ = CloseClipboard();
    res
}

/// Sao chép văn bản UTF-8 vào clipboard Windows (giữ nguyên để người dùng có thể dán lại).
pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
    unsafe { write_clipboard(&[(CF_UNICODETEXT, bytes)]) }
}

/// Lưu lại toàn bộ các định dạng bộ nhớ đang có trong Clipboard để khôi phục sau.
pub(crate) fn snapshot_clipboard() -> Vec<(u32, Vec<u8>)> {
    unsafe {
        if open_clipboard_with_retry().is_err() {
            return Vec::new();
        }
        let mut items = Vec::new();
        let mut fmt = EnumClipboardFormats(0);
        while fmt != 0 {
            // Bỏ qua các định dạng GDI handle không phải HGLOBAL (CF_BITMAP=2, CF_PALETTE=9, CF_ENHMETAFILE=14, CF_METAFILEPICT=3)
            if !matches!(fmt, 2 | 3 | 9 | 14) {
                if let Ok(handle) = GetClipboardData(fmt) {
                    let hglobal = HGLOBAL(handle.0);
                    let size = GlobalSize(hglobal);
                    if size > 0 && size <= 32 * 1024 * 1024 {
                        let ptr = GlobalLock(hglobal) as *const u8;
                        if !ptr.is_null() {
                            let slice = std::slice::from_raw_parts(ptr, size);
                            items.push((fmt, slice.to_vec()));
                            let _ = GlobalUnlock(hglobal);
                        }
                    }
                }
            }
            fmt = EnumClipboardFormats(fmt);
        }
        let _ = CloseClipboard();
        items
    }
}

/// Khôi phục clipboard từ snapshot trước đó.
pub(crate) fn restore_clipboard(items: &[(u32, Vec<u8>)]) {
    unsafe {
        if items.is_empty() {
            if open_clipboard_with_retry().is_ok() {
                let _ = EmptyClipboard();
                let _ = CloseClipboard();
            }
            return;
        }
        let _ = write_clipboard(items);
    }
}

/// Đọc văn bản Unicode hiện tại trong Clipboard (nếu có).
pub(crate) fn read_clipboard_unicode_text() -> Option<String> {
    unsafe {
        if open_clipboard_with_retry().is_err() {
            return None;
        }
        let res = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let size = GlobalSize(hglobal);
            if size < 2 {
                return None;
            }
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let u16_len = size / 2;
            let slice = std::slice::from_raw_parts(ptr, u16_len);
            let nul_pos = slice.iter().position(|&c| c == 0).unwrap_or(u16_len);
            let s = String::from_utf16_lossy(&slice[..nul_pos]);
            let _ = GlobalUnlock(hglobal);
            Some(s)
        })();
        let _ = CloseClipboard();
        res
    }
}

pub(crate) fn clear_clipboard_for_copy() {
    unsafe {
        if open_clipboard_with_retry().is_ok() {
            let _ = EmptyClipboard();
            let _ = CloseClipboard();
        }
    }
}

/// Dán văn bản vào cửa sổ đích; nếu `keep_clipboard = true` sẽ chờ 180ms rồi khôi phục clipboard gốc.
pub fn paste_into_target_preserving_clipboard(
    hwnd: isize,
    text: &str,
    keep_clipboard: bool,
) -> Result<(), String> {
    let saved = if keep_clipboard {
        Some(snapshot_clipboard())
    } else {
        None
    };
    let res = paste_bilingual_text(hwnd, text);
    if let Some(items) = saved {
        if res.is_ok() {
            std::thread::sleep(Duration::from_millis(180));
        }
        restore_clipboard(&items);
    }
    res
}

unsafe fn send_ctrl_combo(vk: VIRTUAL_KEY) {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_CONTROL,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_CONTROL,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        },
    ];
    let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}

unsafe fn focus_target_hwnd(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    let h = HWND(hwnd as *mut c_void);
    let fg_hwnd = GetForegroundWindow();
    let fg_root = if !fg_hwnd.0.is_null() {
        GetAncestor(fg_hwnd, GA_ROOT)
    } else {
        HWND::default()
    };
    if fg_hwnd == h || fg_root == h {
        return false;
    }

    let fg_tid = if !fg_hwnd.0.is_null() {
        GetWindowThreadProcessId(fg_hwnd, None)
    } else {
        0
    };
    let cur_tid = GetCurrentThreadId();
    let attached =
        fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();

    if IsIconic(h).as_bool() {
        let _ = ShowWindow(h, SW_RESTORE);
    }
    let _ = BringWindowToTop(h);
    let _ = SetForegroundWindow(h);
    if attached {
        let _ = AttachThreadInput(cur_tid, fg_tid, false);
    }
    true
}

/// Đưa cửa sổ đích bên ngoài lên foreground để nhận phím/dán chữ mà KHÔNG ép `HWND_TOPMOST`.
pub fn focus_external_window(hwnd: isize) {
    unsafe {
        let _ = focus_target_hwnd(hwnd);
    }
}

/// Restores a hidden or minimized HWND, positions it if requested, and brings it to foreground
/// using `AttachThreadInput` so Windows 11 permits focus handoff from background/worker threads.
pub fn wake_and_focus_window(hwnd: isize, pos_phys: Option<(i32, i32)>) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let h = HWND(hwnd as *mut c_void);
        let fg_hwnd = GetForegroundWindow();
        let fg_tid = if !fg_hwnd.0.is_null() {
            GetWindowThreadProcessId(fg_hwnd, None)
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        let attached =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();

        let show_cmd = if IsIconic(h).as_bool() {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        let _ = ShowWindow(h, show_cmd);

        if let Some((px, py)) = pos_phys {
            let _ = SetWindowPos(h, HWND_TOPMOST, px, py, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
        } else {
            let _ = SetWindowPos(
                h,
                HWND_TOPMOST,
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
    }
}

pub fn hide_window_win32(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let _ = ShowWindow(HWND(hwnd as *mut c_void), SW_HIDE);
    }
}

/// Returns `(win_left, win_top, win_right, win_bottom, frame_extra_h_phys)` in physical pixels.
pub fn window_rect_metrics(hwnd: isize) -> Option<(i32, i32, i32, i32, i32)> {
    if hwnd == 0 {
        return None;
    }
    unsafe {
        let h = HWND(hwnd as *mut c_void);
        let mut wr = RECT::default();
        let mut cr = RECT::default();
        if GetWindowRect(h, &mut wr).is_err() || GetClientRect(h, &mut cr).is_err() {
            return None;
        }
        let outer_h = (wr.bottom - wr.top).max(0);
        let client_h = (cr.bottom - cr.top).max(0);
        let frame_extra_h = if client_h > 0 && outer_h >= client_h {
            outer_h - client_h
        } else {
            0
        };
        Some((wr.left, wr.top, wr.right, wr.bottom, frame_extra_h))
    }
}

/// Shows and optionally positions a window without activating it or stealing keyboard focus.
pub fn wake_window_no_activate(hwnd: isize, pos_phys: Option<(i32, i32)>) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let h = HWND(hwnd as *mut c_void);
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        if let Some((px, py)) = pos_phys {
            let _ = SetWindowPos(
                h,
                HWND_TOPMOST,
                px,
                py,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        } else {
            let _ = SetWindowPos(
                h,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

/// Moves a hidden window offscreen and shows it without activation so `winit`/`eframe`
/// processes `WM_CLOSE` and `RedrawRequested` cleanly on exit without visible flicker.
pub fn wake_for_close_offscreen(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let h = HWND(hwnd as *mut c_void);
        let _ = SetWindowPos(
            h,
            HWND_BOTTOM,
            -32000,
            -32000,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Chờ nhả phím tắt, ghi văn bản song ngữ vào clipboard (và giữ nguyên trong clipboard),
/// sau đó đưa cửa sổ đích lên trước và gửi Ctrl+V nếu có cửa sổ đích.
pub fn paste_bilingual_text(hwnd: isize, text: &str) -> Result<(), String> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
    unsafe {
        wait_for_modifiers_release();
        write_clipboard(&[(CF_UNICODETEXT, bytes)])?;

        if hwnd != 0 {
            if focus_target_hwnd(hwnd) {
                std::thread::sleep(Duration::from_millis(75));
            } else {
                std::thread::sleep(Duration::from_millis(20));
            }
            send_ctrl_combo(VK_V);
        }
    }
    Ok(())
}

/// Thay thế toàn bộ nội dung ô nhập liệu đang focus trong `hwnd` (Ctrl+A rồi Ctrl+V).
/// Nếu `clipboard_after` được cung cấp và khác `paste_text`, sẽ ghi lại clipboard sau khi dán xong.
pub fn replace_target_text(
    hwnd: isize,
    paste_text: &str,
    clipboard_after: Option<&str>,
) -> Result<(), String> {
    let utf16: Vec<u16> = paste_text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
    unsafe {
        wait_for_modifiers_release();
        write_clipboard(&[(CF_UNICODETEXT, bytes)])?;

        if hwnd != 0 {
            if focus_target_hwnd(hwnd) {
                std::thread::sleep(Duration::from_millis(75));
            } else {
                std::thread::sleep(Duration::from_millis(20));
            }
            send_ctrl_combo(VK_A);
            std::thread::sleep(Duration::from_millis(40));
            send_ctrl_combo(VK_V);

            if let Some(after) = clipboard_after {
                if after != paste_text {
                    std::thread::sleep(Duration::from_millis(85));
                    copy_text_to_clipboard(after)?;
                }
            }
        }
    }
    Ok(())
}
