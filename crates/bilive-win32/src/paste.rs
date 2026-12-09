use std::ffi::c_void;
use std::ptr::copy_nonoverlapping;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_SHOW};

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

unsafe fn read_clipboard_unicode() -> Option<Vec<u16>> {
    if open_clipboard_with_retry().is_err() {
        return None;
    }
    let result = (|| {
        let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
        let ptr = GlobalLock(HGLOBAL(handle.0)) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len + 1);
        let data = slice.to_vec();
        let _ = GlobalUnlock(HGLOBAL(handle.0));
        Some(data)
    })();
    let _ = CloseClipboard();
    result
}

unsafe fn write_clipboard_unicode(utf16_nul: &[u16]) -> Result<(), String> {
    open_clipboard_with_retry()?;
    let res = (|| {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard thất bại: {e}"))?;
        let bytes = utf16_nul.len() * std::mem::size_of::<u16>();
        let hmem =
            GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|e| format!("GlobalAlloc thất bại: {e}"))?;
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(hmem);
            return Err("GlobalLock trả về null".to_string());
        }
        copy_nonoverlapping(utf16_nul.as_ptr(), ptr, utf16_nul.len());
        let _ = GlobalUnlock(hmem);
        if let Err(e) = SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0)) {
            let _ = GlobalFree(hmem);
            return Err(format!("SetClipboardData thất bại: {e}"));
        }
        Ok(())
    })();
    let _ = CloseClipboard();
    res
}

unsafe fn send_ctrl_v() {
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
                    wVk: VK_V,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_V,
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

pub fn show_and_focus_hwnd(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let h = HWND(hwnd as *mut c_void);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
    }
}

/// Waits for modifier keys to release, backs up Unicode clipboard, writes bilingual UTF-16 text,
/// focuses target HWND, sends Ctrl+V, and restores the previous Unicode clipboard.
pub fn paste_bilingual_text(hwnd: isize, text: &str) -> Result<(), String> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        wait_for_modifiers_release();
        let backup = read_clipboard_unicode();
        write_clipboard_unicode(&utf16)?;

        if hwnd != 0 {
            let _ = SetForegroundWindow(HWND(hwnd as *mut c_void));
            std::thread::sleep(Duration::from_millis(45));
        }

        send_ctrl_v();
        std::thread::sleep(Duration::from_millis(120));

        if let Some(prev) = backup {
            let _ = write_clipboard_unicode(&prev);
        }
    }
    Ok(())
}
