use crate::uia::inspect_input_at_point;
use crate::{TargetInputContext, TriggerWakeCallback};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, HHOOK, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_APP,
    WM_LBUTTONDOWN,
};

const WM_APP_SET_HOOK: u32 = WM_APP + 1;
const WM_APP_QUIT_HOOK: u32 = WM_APP + 2;

struct HookState {
    enabled: Arc<AtomicBool>,
    click_tx: Sender<(i32, i32)>,
}

static HOOK_STATE: OnceLock<HookState> = OnceLock::new();
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn low_level_mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_LBUTTONDOWN {
        if let Some(st) = HOOK_STATE.get() {
            if st.enabled.load(Ordering::Relaxed) {
                let ctrl = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                let shift = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                if ctrl && shift {
                    let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
                    let _ = st.click_tx.send((info.pt.x, info.pt.y));
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// Dynamically installs or uninstalls the global `WH_MOUSE_LL` hook so Disabled state
/// imposes zero mouse hook overhead across Windows.
pub fn set_mouse_hook_enabled(enabled: bool) {
    let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_APP_SET_HOOK, WPARAM(enabled as usize), LPARAM(0));
        }
    }
}

pub fn shutdown_mouse_hook() {
    let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_APP_QUIT_HOOK, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn spawn_hook_thread(
    enabled: Arc<AtomicBool>,
    out_tx: Sender<TargetInputContext>,
    wake: TriggerWakeCallback,
) {
    let (click_tx, click_rx) = std::sync::mpsc::channel::<(i32, i32)>();

    // Separate STA worker thread runs UI Automation inspection so WH_MOUSE_LL never blocks OS input.
    std::thread::spawn(move || {
        while let Ok((x, y)) = click_rx.recv() {
            if let Some(ctx) = inspect_input_at_point(x, y) {
                let ctx_copy = ctx.clone();
                if out_tx.send(ctx).is_ok() {
                    wake(&ctx_copy);
                }
            }
        }
    });

    let initial_enabled = enabled.load(Ordering::Relaxed);
    let _ = HOOK_STATE.set(HookState { enabled, click_tx });

    std::thread::spawn(move || unsafe {
        let tid = GetCurrentThreadId();
        HOOK_THREAD_ID.store(tid, Ordering::SeqCst);

        let mut current_hook: Option<HHOOK> = if initial_enabled {
            match SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), None, 0) {
                Ok(h) => Some(h),
                Err(e) => {
                    tracing::error!("Không thể đăng ký WH_MOUSE_LL hook: {e}");
                    None
                }
            }
        } else {
            None
        };

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_APP_SET_HOOK {
                let want_enabled = msg.wParam.0 != 0;
                if want_enabled && current_hook.is_none() {
                    if let Ok(h) = SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), None, 0)
                    {
                        current_hook = Some(h);
                    }
                } else if !want_enabled {
                    if let Some(h) = current_hook.take() {
                        let _ = UnhookWindowsHookEx(h);
                    }
                }
                continue;
            }
            if msg.message == WM_APP_QUIT_HOOK {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if let Some(h) = current_hook.take() {
            let _ = UnhookWindowsHookEx(h);
        }
        HOOK_THREAD_ID.store(0, Ordering::SeqCst);
    });
}
