use std::ffi::c_void;
use std::ptr::copy_nonoverlapping;
use std::time::Duration;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

const CF_UNICODETEXT: u32 = 13;

unsafe fn read_clipboard_unicode() -> Option<Vec<u16>> {
    if OpenClipboard(None).is_err() {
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
    OpenClipboard(None).map_err(|e| format!("OpenClipboard thất bại: {e}"))?;
    let res = (|| {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard thất bại: {e}"))?;
        let bytes = utf16_nul.len() * std::mem::size_of::<u16>();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|e| format!("GlobalAlloc thất bại: {e}"))?;
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            return Err("GlobalLock trả về null".to_string());
        }
        copy_nonoverlapping(utf16_nul.as_ptr(), ptr, utf16_nul.len());
        let _ = GlobalUnlock(hmem);
        SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0))
            .map_err(|e| format!("SetClipboardData thất bại: {e}"))?;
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
                ki: KEYBDINPUT { wVk: VK_CONTROL, ..Default::default() },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: VK_V, ..Default::default() },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: VK_V, dwFlags: KEYEVENTF_KEYUP, ..Default::default() },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: VK_CONTROL, dwFlags: KEYEVENTF_KEYUP, ..Default::default() },
            },
        },
    ];
    let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}

/// Backs up clipboard, writes bilingual UTF-16 text, focuses target HWND, sends Ctrl+V, and restores clipboard.
pub fn paste_bilingual_text(hwnd: isize, text: &str) -> Result<(), String> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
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
