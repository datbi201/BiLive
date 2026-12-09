use std::ffi::c_void;
use std::ptr::copy_nonoverlapping;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, WPARAM};
use windows::core::PCWSTR;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, PostMessageW,
    SetForegroundWindow, SetWindowPos, ShowWindow, HWND_BOTTOM, HWND_TOPMOST, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, SW_SHOW, WM_CLOSE,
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

/// Một bản chụp clipboard: mọi định dạng dạng HGLOBAL (văn bản, RTF, HTML, ảnh DIB, danh sách
/// file CF_HDROP...). Trước đây chỉ sao lưu CF_UNICODETEXT nên ảnh/file đang copy bị mất.
struct ClipboardSnapshot {
    items: Vec<(u32, Vec<u8>)>,
}

/// Không chụp quá chừng này byte (ví dụ ảnh chụp màn hình 4K rất lớn) để thao tác dán không bị treo.
const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;
/// Chờ ứng dụng đích đọc xong clipboard rồi mới khôi phục. App Electron (Zalo, Teams, Slack)
/// đọc clipboard bất đồng bộ: khôi phục quá sớm (trước đây 120 ms) có thể dán nhầm nội dung cũ.
const RESTORE_DELAY: Duration = Duration::from_millis(600);

/// Handle của các định dạng này không phải bộ nhớ HGLOBAL (GDI, metafile, owner-display,
/// private), không sao chép được bằng `GlobalLock`. Ảnh vẫn được giữ vì Windows tự tổng hợp
/// CF_DIB/CF_DIBV5 từ CF_BITMAP.
fn is_hglobal_format(fmt: u32) -> bool {
    const CF_BITMAP: u32 = 2;
    const CF_METAFILEPICT: u32 = 3;
    const CF_PALETTE: u32 = 9;
    const CF_ENHMETAFILE: u32 = 14;
    const CF_OWNERDISPLAY: u32 = 0x80;
    const CF_DSPBITMAP: u32 = 0x82;
    const CF_DSPMETAFILEPICT: u32 = 0x83;
    const CF_DSPENHMETAFILE: u32 = 0x8E;
    !matches!(
        fmt,
        CF_BITMAP
            | CF_METAFILEPICT
            | CF_PALETTE
            | CF_ENHMETAFILE
            | CF_OWNERDISPLAY
            | CF_DSPBITMAP
            | CF_DSPMETAFILEPICT
            | CF_DSPENHMETAFILE
    ) && !(0x200..=0x3FF).contains(&fmt)
}

/// Định dạng OLE chứa con trỏ/handle tới đối tượng của tiến trình nguồn: sao chép thô sẽ thành
/// dữ liệu hỏng, nên bỏ qua.
unsafe fn is_ole_private_format(fmt: u32) -> bool {
    if fmt < 0xC000 {
        return false;
    }
    let mut buf = [0u16; 128];
    let n = GetClipboardFormatNameW(fmt, &mut buf);
    if n <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&buf[..n as usize]);
    matches!(name.as_str(), "DataObject" | "Ole Private Data" | "OlePrivateData")
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn register_format(name: &str) -> u32 {
    let w = wide_null(name);
    RegisterClipboardFormatW(PCWSTR(w.as_ptr()))
}

unsafe fn snapshot_clipboard() -> Option<ClipboardSnapshot> {
    open_clipboard_with_retry().ok()?;
    let mut items = Vec::new();
    let mut total = 0usize;
    let mut too_big = false;
    let mut fmt = EnumClipboardFormats(0);
    while fmt != 0 {
        if is_hglobal_format(fmt) && !is_ole_private_format(fmt) {
            if let Ok(handle) = GetClipboardData(fmt) {
                let hg = HGLOBAL(handle.0);
                let size = GlobalSize(hg);
                if size > 0 {
                    total += size;
                    if total > MAX_SNAPSHOT_BYTES {
                        too_big = true;
                        break;
                    }
                    let ptr = GlobalLock(hg) as *const u8;
                    if !ptr.is_null() {
                        items.push((fmt, std::slice::from_raw_parts(ptr, size).to_vec()));
                        let _ = GlobalUnlock(hg);
                    }
                }
            }
        }
        fmt = EnumClipboardFormats(fmt);
    }
    let _ = CloseClipboard();
    if too_big {
        tracing::warn!("Clipboard quá lớn để sao lưu (> {MAX_SNAPSHOT_BYTES} byte); sẽ không khôi phục");
        return None;
    }
    Some(ClipboardSnapshot { items })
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

/// Đánh dấu nội dung tạm của BiLive để không lọt vào Lịch sử clipboard (Win+V), không đồng bộ
/// lên cloud và các trình quản lý clipboard bỏ qua.
unsafe fn mark_private_content() {
    let zero = 0u32.to_le_bytes();
    for name in [
        "ExcludeClipboardContentFromMonitorProcessing",
        "CanIncludeInClipboardHistory",
        "CanUploadToCloudClipboard",
    ] {
        let fmt = register_format(name);
        if fmt != 0 {
            let _ = set_global(fmt, &zero);
        }
    }
}

/// Thay toàn bộ clipboard bằng `items`. `private` = không ghi vào lịch sử Win+V.
unsafe fn write_clipboard(items: &[(u32, Vec<u8>)], private: bool) -> Result<(), String> {
    open_clipboard_with_retry()?;
    let res = (|| {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard thất bại: {e}"))?;
        let mut first_err = None;
        for (fmt, bytes) in items {
            if let Err(e) = set_global(*fmt, bytes) {
                first_err.get_or_insert(e);
            }
        }
        if private && !items.is_empty() {
            mark_private_content();
        }
        match first_err {
            Some(e) if items.len() == 1 => Err(e),
            _ => Ok(()),
        }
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

/// Chờ nhả phím tắt, chụp lại clipboard hiện có (mọi định dạng), ghi văn bản song ngữ dưới dạng
/// nội dung riêng tư (không vào lịch sử Win+V), đưa cửa sổ đích lên trước và gửi Ctrl+V.
/// Clipboard cũ được khôi phục trên luồng nền sau `RESTORE_DELAY`, và chỉ khi trong lúc đó không
/// ai copy nội dung khác (so `GetClipboardSequenceNumber`). Hàm trả về ngay, không chặn giao diện.
pub fn paste_bilingual_text(hwnd: isize, text: &str) -> Result<(), String> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
    let (backup, our_seq) = unsafe {
        wait_for_modifiers_release();
        let backup = snapshot_clipboard();
        write_clipboard(&[(CF_UNICODETEXT, bytes)], true)?;
        let our_seq = GetClipboardSequenceNumber();

        if hwnd != 0 {
            let h = HWND(hwnd as *mut c_void);
            let fg_hwnd = GetForegroundWindow();
            let fg_tid = if !fg_hwnd.0.is_null() {
                GetWindowThreadProcessId(fg_hwnd, None)
            } else {
                0
            };
            let cur_tid = GetCurrentThreadId();
            let attached = fg_tid != 0
                && fg_tid != cur_tid
                && AttachThreadInput(cur_tid, fg_tid, true).as_bool();

            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = BringWindowToTop(h);
            let _ = SetForegroundWindow(h);
            if attached {
                let _ = AttachThreadInput(cur_tid, fg_tid, false);
            }
            std::thread::sleep(Duration::from_millis(75));
        }

        send_ctrl_v();
        (backup, our_seq)
    };

    if let Some(snap) = backup {
        std::thread::spawn(move || {
            std::thread::sleep(RESTORE_DELAY);
            unsafe {
                if GetClipboardSequenceNumber() != our_seq {
                    // Người dùng hoặc app khác vừa copy nội dung mới: không ghi đè.
                    return;
                }
                if let Err(e) = write_clipboard(&snap.items, true) {
                    tracing::warn!("Khôi phục clipboard thất bại: {e}");
                }
            }
        });
    }
    Ok(())
}
