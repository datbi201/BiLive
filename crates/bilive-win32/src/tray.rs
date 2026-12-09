use crate::hook::{set_mouse_hook_enabled, shutdown_mouse_hook};
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, KillTimer, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    TrackPopupMenu, TranslateMessage, CREATESTRUCTW, CW_USEDEFAULT, GWLP_USERDATA, HICON,
    ICONINFO, MF_SEPARATOR, MF_STRING, MSG, SM_CXSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_NCCREATE, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};

const WM_APP_TRAY_ICON: u32 = WM_APP + 10;
const WM_APP_TRAY_QUIT: u32 = WM_APP + 11;

const CMD_OPEN: u32 = 1001;
const CMD_SETTINGS: u32 = 1002;
const CMD_TOGGLE: u32 = 1003;
const CMD_RESET_SIZE: u32 = 1004;
const CMD_QUIT: u32 = 1005;

/// Timer phân biệt 1 click (bật/tắt) với kích đúp (mở cửa sổ).
const TIMER_SINGLE_CLICK: usize = 1;

const TIP_ENABLED: &str = "BiLive — Đang bật (Ctrl+Shift+Click)\nClick: tắt · Kích đúp: mở cửa sổ";
const TIP_DISABLED: &str = "BiLive — Đang tạm tắt\nClick: bật · Kích đúp: mở cửa sổ";

// Icon in sẵn (RGBA, sinh từ crates/bilive-app/assets) cho các cỡ icon khay phổ biến.
const ICON_ON_16: &[u8] = include_bytes!("../../bilive-app/assets/icon_16.rgba");
const ICON_ON_24: &[u8] = include_bytes!("../../bilive-app/assets/icon_24.rgba");
const ICON_ON_32: &[u8] = include_bytes!("../../bilive-app/assets/icon_32.rgba");
const ICON_OFF_16: &[u8] = include_bytes!("../../bilive-app/assets/icon_disabled_16.rgba");
const ICON_OFF_24: &[u8] = include_bytes!("../../bilive-app/assets/icon_disabled_24.rgba");
const ICON_OFF_32: &[u8] = include_bytes!("../../bilive-app/assets/icon_disabled_32.rgba");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeTrayAction {
    OpenComposer,
    OpenSettings,
    ResetSize,
    /// Trạng thái Enable/Disable vừa đổi từ khay (để app lưu cấu hình).
    EnabledChanged,
    Quit,
}

pub type TrayWakeFn = Arc<dyn Fn(NativeTrayAction) + Send + Sync>;

struct TrayState {
    hwnd: HWND,
    icon_enabled: HICON,
    icon_disabled: HICON,
    enabled_flag: Arc<AtomicBool>,
    taskbar_restart_msg: u32,
    tx: Sender<NativeTrayAction>,
    on_action: TrayWakeFn,
    /// Bỏ qua WM_LBUTTONUP ngay sau WM_LBUTTONDBLCLK (lần nhả chuột thứ 2 của cú kích đúp).
    swallow_next_up: bool,
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Tạo `HICON` từ ảnh RGBA thẳng (không premultiply) cạnh `size` px.
unsafe fn create_icon_from_rgba(rgba: &[u8], size: i32) -> HICON {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut c_void = null_mut();
    let hdc = CreateCompatibleDC(None);
    let hbm_color = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0);
    let _ = DeleteDC(hdc);

    let Ok(hbm_color) = hbm_color else {
        return HICON::default();
    };

    let count = (size * size) as usize;
    if !bits_ptr.is_null() && rgba.len() >= count * 4 {
        let pixels = std::slice::from_raw_parts_mut(bits_ptr as *mut u32, count);
        for (i, px) in pixels.iter_mut().enumerate() {
            let r = rgba[i * 4] as u32;
            let g = rgba[i * 4 + 1] as u32;
            let b = rgba[i * 4 + 2] as u32;
            let a = rgba[i * 4 + 3] as u32;
            // BGRA premultiplied alpha.
            *px = (a << 24) | ((r * a / 255) << 16) | ((g * a / 255) << 8) | (b * a / 255);
        }
    }

    // Mặt nạ đơn sắc toàn 0: độ trong suốt lấy từ kênh alpha của ảnh màu.
    let mask_bits = vec![0u8; (size as usize).div_ceil(16) * 2 * size as usize];
    let hbm_mask = CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr() as *const c_void));
    let ii = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let hicon = CreateIconIndirect(&ii).unwrap_or_default();
    let _ = DeleteObject(hbm_color);
    let _ = DeleteObject(hbm_mask);
    hicon
}

/// Chọn ảnh icon khay hợp DPI hiện tại (16 px ở 100%, 24 px ở 150%, 32 px ở 200%).
unsafe fn load_tray_icons() -> (HICON, HICON) {
    let want = GetSystemMetrics(SM_CXSMICON);
    let (size, on, off) = if want <= 16 {
        (16, ICON_ON_16, ICON_OFF_16)
    } else if want <= 24 {
        (24, ICON_ON_24, ICON_OFF_24)
    } else {
        (32, ICON_ON_32, ICON_OFF_32)
    };
    (
        create_icon_from_rgba(on, size),
        create_icon_from_rgba(off, size),
    )
}

unsafe fn build_nid(hwnd: HWND, hicon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY_ICON,
        hIcon: hicon,
        ..Default::default()
    };
    let tip_wide: Vec<u16> = tip.encode_utf16().collect();
    let max_copy = tip_wide.len().min(nid.szTip.len().saturating_sub(1));
    nid.szTip[..max_copy].copy_from_slice(&tip_wide[..max_copy]);
    nid
}

unsafe fn current_icon_and_tip(st: &TrayState) -> (HICON, &'static str) {
    if st.enabled_flag.load(Ordering::Relaxed) {
        (st.icon_enabled, TIP_ENABLED)
    } else {
        (st.icon_disabled, TIP_DISABLED)
    }
}

unsafe fn toggle_enabled(st: &mut TrayState) {
    let next = !st.enabled_flag.load(Ordering::Relaxed);
    st.enabled_flag.store(next, Ordering::Relaxed);
    set_mouse_hook_enabled(next);
    let (hicon, tip) = current_icon_and_tip(st);
    let nid = build_nid(st.hwnd, hicon, tip);
    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    let _ = st.tx.send(NativeTrayAction::EnabledChanged);
    (st.on_action)(NativeTrayAction::EnabledChanged);
}

fn open_composer(st: &TrayState) {
    let _ = st.tx.send(NativeTrayAction::OpenComposer);
    (st.on_action)(NativeTrayAction::OpenComposer);
}

unsafe fn show_context_menu_and_handle(st: &mut TrayState) {
    let Ok(hmenu) = CreatePopupMenu() else {
        return;
    };

    let enabled = st.enabled_flag.load(Ordering::Relaxed);
    let lbl_open = to_wide_null("Mở cửa sổ dịch (kích đúp)");
    let lbl_settings = to_wide_null("Cài đặt lõi dịch...");
    let lbl_toggle = to_wide_null(if enabled {
        "Tạm tắt (Disable) — 1 click"
    } else {
        "Kích hoạt lại (Enable) — 1 click"
    });
    let lbl_reset = to_wide_null("Đặt lại kích thước cửa sổ");
    let lbl_quit = to_wide_null("Thoát BiLive");

    let _ = AppendMenuW(hmenu, MF_STRING, CMD_OPEN as usize, PCWSTR(lbl_open.as_ptr()));
    let _ = AppendMenuW(
        hmenu,
        MF_STRING,
        CMD_SETTINGS as usize,
        PCWSTR(lbl_settings.as_ptr()),
    );
    let _ = AppendMenuW(
        hmenu,
        MF_STRING,
        CMD_TOGGLE as usize,
        PCWSTR(lbl_toggle.as_ptr()),
    );
    let _ = AppendMenuW(
        hmenu,
        MF_STRING,
        CMD_RESET_SIZE as usize,
        PCWSTR(lbl_reset.as_ptr()),
    );
    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(hmenu, MF_STRING, CMD_QUIT as usize, PCWSTR(lbl_quit.as_ptr()));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(st.hwnd);

    // TPM_RETURNCMD runs the modal menu cleanly and returns the selected command ID synchronously.
    let cmd = TrackPopupMenu(
        hmenu,
        TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        st.hwnd,
        None,
    )
    .0 as u32;

    // Required by MSDN after TrackPopupMenu from a notification icon so subsequent clicks work cleanly.
    let _ = PostMessageW(st.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(hmenu);

    match cmd {
        CMD_OPEN => open_composer(st),
        CMD_SETTINGS => {
            let _ = st.tx.send(NativeTrayAction::OpenSettings);
            (st.on_action)(NativeTrayAction::OpenSettings);
        }
        CMD_TOGGLE => toggle_enabled(st),
        CMD_RESET_SIZE => {
            let _ = st.tx.send(NativeTrayAction::ResetSize);
            (st.on_action)(NativeTrayAction::ResetSize);
        }
        CMD_QUIT => {
            let nid = build_nid(st.hwnd, HICON::default(), "");
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            shutdown_mouse_hook();
            let _ = st.tx.send(NativeTrayAction::Quit);
            (st.on_action)(NativeTrayAction::Quit);
            let _ = PostMessageW(st.hwnd, WM_APP_TRAY_QUIT, WPARAM(0), LPARAM(0));
        }
        _ => {}
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        let ptr = cs.lpCreateParams as isize;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    if msg == st.taskbar_restart_msg && st.taskbar_restart_msg != 0 {
        let (hicon, tip) = current_icon_and_tip(st);
        let nid = build_nid(hwnd, hicon, tip);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        return LRESULT(0);
    }

    match msg {
        WM_APP_TRAY_ICON => {
            let mouse_msg = (lparam.0 as u32) & 0xFFFF;
            match mouse_msg {
                WM_LBUTTONUP => {
                    if st.swallow_next_up {
                        st.swallow_next_up = false;
                    } else {
                        // Chờ hết thời gian kích đúp: không có click thứ 2 thì mới bật/tắt.
                        SetTimer(hwnd, TIMER_SINGLE_CLICK, GetDoubleClickTime(), None);
                    }
                }
                WM_LBUTTONDBLCLK => {
                    let _ = KillTimer(hwnd, TIMER_SINGLE_CLICK);
                    st.swallow_next_up = true;
                    open_composer(st);
                }
                WM_RBUTTONUP => {
                    let _ = KillTimer(hwnd, TIMER_SINGLE_CLICK);
                    show_context_menu_and_handle(st);
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER_SINGLE_CLICK => {
            let _ = KillTimer(hwnd, TIMER_SINGLE_CLICK);
            toggle_enabled(st);
            return LRESULT(0);
        }
        WM_APP_TRAY_QUIT => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            let nid = build_nid(hwnd, HICON::default(), "");
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let _ = DestroyIcon(st.icon_enabled);
            let _ = DestroyIcon(st.icon_disabled);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub struct TrayHandle {
    hwnd: std::sync::atomic::AtomicIsize,
}

impl TrayHandle {
    pub fn shutdown(&self) {
        let raw = self.hwnd.swap(0, Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    HWND(raw as *mut c_void),
                    WM_APP_TRAY_QUIT,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

/// Spawns a dedicated Win32 message-pump thread for the System Tray icon, completely isolated
/// from the `eframe` GL thread and free of modal menu re-entrancy.
pub fn spawn_native_tray(
    enabled_flag: Arc<AtomicBool>,
    on_action: TrayWakeFn,
) -> (Receiver<NativeTrayAction>, Arc<TrayHandle>) {
    let (tx, rx) = mpsc::channel();
    let handle = Arc::new(TrayHandle {
        hwnd: std::sync::atomic::AtomicIsize::new(0),
    });
    let handle_bg = handle.clone();

    std::thread::spawn(move || unsafe {
        let class_name = to_wide_null("BiLiveNativeTrayClass");
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hInstance: hinstance.into(),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let taskbar_msg_name = to_wide_null("TaskbarCreated");
        let taskbar_restart_msg = RegisterWindowMessageW(PCWSTR(taskbar_msg_name.as_ptr()));

        let (icon_enabled, icon_disabled) = load_tray_icons();

        let state_box = Box::new(TrayState {
            hwnd: HWND::default(),
            icon_enabled,
            icon_disabled,
            enabled_flag: enabled_flag.clone(),
            taskbar_restart_msg,
            tx,
            on_action,
            swallow_next_up: false,
        });
        let state_ptr = Box::into_raw(state_box);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_OVERLAPPED,
            CW_USEDEFAULT,
            0,
            CW_USEDEFAULT,
            0,
            None,
            None,
            hinstance,
            Some(state_ptr as *const c_void),
        ) else {
            drop(Box::from_raw(state_ptr));
            return;
        };

        (*state_ptr).hwnd = hwnd;
        handle_bg.hwnd.store(hwnd.0 as isize, Ordering::SeqCst);

        let (init_icon, init_tip) = current_icon_and_tip(&*state_ptr);
        let nid = build_nid(hwnd, init_icon, init_tip);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        handle_bg.hwnd.store(0, Ordering::SeqCst);
    });

    (rx, handle)
}
