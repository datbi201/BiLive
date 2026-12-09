use crate::uia::inspect_input_at_point;
use crate::{TargetInputContext, TriggerWakeCallback};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONDOWN,
};

struct HookState {
    enabled: Arc<AtomicBool>,
    click_tx: Sender<(i32, i32)>,
}

static HOOK_STATE: OnceLock<HookState> = OnceLock::new();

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
    // Always forward click so the target control receives focus and caret placement.
    CallNextHookEx(None, code, wparam, lparam)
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

    let _ = HOOK_STATE.set(HookState { enabled, click_tx });

    std::thread::spawn(move || unsafe {
        let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), None, 0) else {
            tracing::error!("Không thể đăng ký WH_MOUSE_LL hook.");
            return;
        };
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWindowsHookEx(hook);
    });
}
