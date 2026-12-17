use crate::uia::{inspect_input_with_handle, ActiveTargetHandle, TargetPollOutcome};
use crate::{TargetInputContext, TargetTextEvent, TriggerWakeCallback};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetAncestor, GetForegroundWindow, GetMessageW,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, GA_ROOT,
    GA_ROOTOWNER, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

const WM_APP_SET_HOOK: u32 = WM_APP + 1;
const WM_APP_QUIT_HOOK: u32 = WM_APP + 2;
const WM_APP_SET_KB_HOOK: u32 = WM_APP + 3;

pub(crate) enum WorkerMsg {
    Click(i32, i32),
    SetWatching(bool),
    ResetLastText(Option<String>),
    ClearTarget,
    Shutdown,
}

struct HookState {
    enabled: Arc<AtomicBool>,
    active_target_hwnd: Arc<AtomicIsize>,
    voice_hotkey_spec: Arc<AtomicU32>,
    worker_tx: Sender<WorkerMsg>,
    export_tx: Sender<()>,
    voice_hotkey_tx: Sender<()>,
    export_wake: Arc<dyn Fn() + Send + Sync>,
}

static HOOK_STATE: OnceLock<HookState> = OnceLock::new();
static WORKER_TX: OnceLock<Sender<WorkerMsg>> = OnceLock::new();
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static SWALLOW_NEXT_RETURN_UP: AtomicBool = AtomicBool::new(false);
static SWALLOW_NEXT_VOICE_VK: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn low_level_mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_LBUTTONDOWN {
        if let Some(st) = HOOK_STATE.get() {
            if st.enabled.load(Ordering::Relaxed) {
                let ctrl = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                let shift = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                if ctrl && shift {
                    let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
                    let _ = st.worker_tx.send(WorkerMsg::Click(info.pt.x, info.pt.y));
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn low_level_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let is_injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;
        let msg = wparam.0 as u32;
        if !is_injected {
            let vk = kb.vkCode as u16;
            if let Some(st) = HOOK_STATE.get() {
                let spec = st.voice_hotkey_spec.load(Ordering::Relaxed);
                if spec != 0 && st.enabled.load(Ordering::Relaxed) {
                    let want_vk = (spec & 0xFFFF) as u16;
                    let want_mods = ((spec >> 16) & 0xFF) as u8;
                    if vk == want_vk {
                        if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                            if SWALLOW_NEXT_VOICE_VK.load(Ordering::SeqCst) == vk as u32 {
                                SWALLOW_NEXT_VOICE_VK.store(0, Ordering::SeqCst);
                                return LRESULT(1);
                            }
                        } else if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                            let ctrl = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                            let alt = (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
                            let shift = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                            let win = ((GetAsyncKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0)
                                || ((GetAsyncKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0);
                            let cur_mods = (ctrl as u8)
                                | ((alt as u8) << 1)
                                | ((shift as u8) << 2)
                                | ((win as u8) << 3);
                            if cur_mods == want_mods {
                                SWALLOW_NEXT_VOICE_VK.store(vk as u32, Ordering::SeqCst);
                                let _ = st.voice_hotkey_tx.send(());
                                (st.export_wake)();
                                return LRESULT(1);
                            }
                        }
                    }
                }
            }
        }
        if !is_injected && kb.vkCode as u16 == VK_RETURN.0 {
            if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                if SWALLOW_NEXT_RETURN_UP.swap(false, Ordering::SeqCst) {
                    return LRESULT(1);
                }
            } else if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                if let Some(st) = HOOK_STATE.get() {
                    let target_hwnd = st.active_target_hwnd.load(Ordering::Relaxed);
                    if target_hwnd != 0 && st.enabled.load(Ordering::Relaxed) {
                        let ctrl = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                        let shift = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                        let alt = (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
                        if ctrl && !shift && !alt {
                            let fg = GetForegroundWindow();
                            let root = GetAncestor(fg, GA_ROOT);
                            let root_owner = GetAncestor(fg, GA_ROOTOWNER);
                            if fg.0 as isize == target_hwnd
                                || root.0 as isize == target_hwnd
                                || root_owner.0 as isize == target_hwnd
                            {
                                SWALLOW_NEXT_RETURN_UP.store(true, Ordering::SeqCst);
                                let _ = st.export_tx.send(());
                                (st.export_wake)();
                                return LRESULT(1);
                            }
                        }
                    }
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

/// Dynamically installs or uninstalls `WH_KEYBOARD_LL` for `Ctrl+Enter` interception in
/// direct target-sync mode so zero keyboard hook overhead exists otherwise.
pub fn set_keyboard_hook_enabled(enabled: bool) {
    let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_APP_SET_KB_HOOK, WPARAM(enabled as usize), LPARAM(0));
        }
    }
}

pub fn shutdown_mouse_hook() {
    if let Some(tx) = WORKER_TX.get() {
        let _ = tx.send(WorkerMsg::Shutdown);
    }
    let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_APP_QUIT_HOOK, WPARAM(0), LPARAM(0));
        }
    }
}

#[derive(Clone)]
pub struct TargetSyncController {
    worker_tx: Sender<WorkerMsg>,
    active_target_hwnd: Arc<AtomicIsize>,
    voice_hotkey_spec: Arc<AtomicU32>,
}

impl TargetSyncController {
    pub fn set_watching(&self, watching: bool) {
        let _ = self.worker_tx.send(WorkerMsg::SetWatching(watching));
    }

    pub fn reset_last_text(&self, text: Option<String>) {
        let _ = self.worker_tx.send(WorkerMsg::ResetLastText(text));
    }

    pub fn clear_target(&self) {
        self.set_intercept_ctrl_enter_hwnd(0);
        let _ = self.worker_tx.send(WorkerMsg::ClearTarget);
    }

    pub fn set_intercept_ctrl_enter_hwnd(&self, hwnd: isize) {
        let prev = self.active_target_hwnd.swap(hwnd, Ordering::SeqCst);
        let voice_on = self.voice_hotkey_spec.load(Ordering::SeqCst) != 0;
        let prev_want = (prev != 0) || voice_on;
        let next_want = (hwnd != 0) || voice_on;
        if prev_want != next_want {
            set_keyboard_hook_enabled(next_want);
        }
    }

    pub fn set_voice_hotkey(&self, spec: u32) {
        let prev = self.voice_hotkey_spec.swap(spec, Ordering::SeqCst);
        let target_on = self.active_target_hwnd.load(Ordering::SeqCst) != 0;
        let prev_want = target_on || (prev != 0);
        let next_want = target_on || (spec != 0);
        if prev_want != next_want {
            set_keyboard_hook_enabled(next_want);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_hook_thread(
    enabled: Arc<AtomicBool>,
    out_tx: Sender<TargetInputContext>,
    text_tx: Sender<TargetTextEvent>,
    export_tx: Sender<()>,
    voice_hotkey_tx: Sender<()>,
    wake: TriggerWakeCallback,
    repaint_wake: Arc<dyn Fn() + Send + Sync>,
) -> TargetSyncController {
    let (worker_tx, worker_rx) = mpsc::channel::<WorkerMsg>();
    let _ = WORKER_TX.set(worker_tx.clone());
    let active_target_hwnd = Arc::new(AtomicIsize::new(0));
    let voice_hotkey_spec = Arc::new(AtomicU32::new(0));

    // Separate STA worker thread runs UI Automation inspection + optional target text polling
    // so WH_MOUSE_LL / WH_KEYBOARD_LL never block OS input and COM objects remain thread-affine.
    let worker_repaint = repaint_wake.clone();
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let uia: Option<IUIAutomation> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();

        let mut watching = false;
        let mut active_target: Option<ActiveTargetHandle> = None;
        let mut last_sent: Option<String> = None;
        let mut last_anchor_top: Option<i32> = None;
        let mut unreadable_streak: u8 = 0;
        let mut unreadable_notified = false;

        loop {
            let first = if watching && active_target.is_some() {
                match worker_rx.recv_timeout(Duration::from_millis(120)) {
                    Ok(m) => Some(m),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match worker_rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                }
            };

            let mut pending = Vec::new();
            if let Some(m) = first {
                pending.push(m);
            }
            while let Ok(m) = worker_rx.try_recv() {
                pending.push(m);
            }

            let mut should_quit = false;
            for msg in pending {
                match msg {
                    WorkerMsg::Click(x, y) => {
                        if let Some((ctx, handle)) = inspect_input_with_handle(x, y, uia.as_ref()) {
                            last_sent = ctx.initial_text.clone();
                            last_anchor_top = Some(ctx.anchor_top);
                            unreadable_streak = 0;
                            unreadable_notified = false;
                            active_target = Some(handle);
                            let ctx_copy = ctx.clone();
                            if out_tx.send(ctx).is_ok() {
                                wake(&ctx_copy);
                            }
                        }
                    }
                    WorkerMsg::SetWatching(w) => {
                        watching = w;
                        if w {
                            unreadable_streak = 0;
                            unreadable_notified = false;
                        }
                    }
                    WorkerMsg::ResetLastText(txt) => {
                        last_sent = txt;
                        unreadable_streak = 0;
                    }
                    WorkerMsg::ClearTarget => {
                        active_target = None;
                        last_sent = None;
                        last_anchor_top = None;
                        watching = false;
                        unreadable_streak = 0;
                        unreadable_notified = false;
                    }
                    WorkerMsg::Shutdown => {
                        should_quit = true;
                        break;
                    }
                }
            }
            if should_quit {
                break;
            }

            if watching {
                if let (Some(target), Some(uia_ref)) = (active_target.as_mut(), uia.as_ref()) {
                    let poll_res = target.read_text(uia_ref);
                    if !matches!(poll_res, TargetPollOutcome::TargetClosed) {
                        if let Some(cur_top) = target.current_anchor_top() {
                            let changed = match last_anchor_top {
                                Some(prev) => (cur_top - prev).abs() >= 4,
                                None => true,
                            };
                            if changed {
                                last_anchor_top = Some(cur_top);
                                let _ = text_tx.send(TargetTextEvent::BoundsChanged(cur_top));
                                worker_repaint();
                            }
                        }
                    }
                    match poll_res {
                        TargetPollOutcome::Text(txt) => {
                            unreadable_streak = 0;
                            unreadable_notified = false;
                            if last_sent.as_ref() != Some(&txt) {
                                last_sent = Some(txt.clone());
                                let _ = text_tx.send(TargetTextEvent::Text(txt));
                                worker_repaint();
                            }
                        }
                        TargetPollOutcome::Unreadable => {
                            unreadable_streak = unreadable_streak.saturating_add(1);
                            if unreadable_streak >= 3 && !unreadable_notified {
                                unreadable_notified = true;
                                let _ = text_tx.send(TargetTextEvent::Unreadable);
                                worker_repaint();
                            }
                        }
                        TargetPollOutcome::TargetClosed => {
                            active_target = None;
                            last_anchor_top = None;
                            watching = false;
                            let _ = text_tx.send(TargetTextEvent::TargetClosed);
                            worker_repaint();
                        }
                    }
                }
            }
        }
    });

    let initial_enabled = enabled.load(Ordering::Relaxed);
    let _ = HOOK_STATE.set(HookState {
        enabled,
        active_target_hwnd: active_target_hwnd.clone(),
        voice_hotkey_spec: voice_hotkey_spec.clone(),
        worker_tx: worker_tx.clone(),
        export_tx,
        voice_hotkey_tx,
        export_wake: repaint_wake,
    });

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
        let mut current_kb_hook: Option<HHOOK> = None;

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
            if msg.message == WM_APP_SET_KB_HOOK {
                let want_kb = msg.wParam.0 != 0;
                if want_kb && current_kb_hook.is_none() {
                    match SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), None, 0)
                    {
                        Ok(h) => current_kb_hook = Some(h),
                        Err(e) => tracing::warn!("Không thể đăng ký WH_KEYBOARD_LL hook: {e}"),
                    }
                } else if !want_kb {
                    SWALLOW_NEXT_RETURN_UP.store(false, Ordering::SeqCst);
                    SWALLOW_NEXT_VOICE_VK.store(0, Ordering::SeqCst);
                    if let Some(h) = current_kb_hook.take() {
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
        if let Some(h) = current_kb_hook.take() {
            let _ = UnhookWindowsHookEx(h);
        }
        HOOK_THREAD_ID.store(0, Ordering::SeqCst);
    });

    TargetSyncController {
        worker_tx,
        active_target_hwnd,
        voice_hotkey_spec,
    }
}
