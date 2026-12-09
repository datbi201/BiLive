use bilive_win32::{centered_pos_on_cursor_monitor, wake_and_focus_window, wake_for_close_offscreen};
use eframe::egui;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone)]
pub enum TrayAction {
    OpenComposer(Option<(f32, f32)>),
    OpenSettings(Option<(f32, f32)>),
    ResetSize(Option<(f32, f32)>),
    Quit,
}

struct TrayController {
    _tray: TrayIcon,
    id_open: MenuId,
    id_settings: MenuId,
    id_toggle: MenuId,
    id_reset_size: MenuId,
    id_quit: MenuId,
    toggle_item: MenuItem,
}

thread_local! {
    static TRAY_INSTANCE: RefCell<Option<TrayController>> = const { RefCell::new(None) };
}

fn build_rgba_icon(enabled: bool) -> Icon {
    let (r, g, b) = if enabled {
        (16u8, 185u8, 129u8)
    } else {
        (100u8, 116u8, 139u8)
    };
    let mut rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32i32 {
        for x in 0..32i32 {
            let dx = x - 16;
            let dy = y - 16;
            let inside = dx * dx + dy * dy <= 14 * 14;
            if inside {
                rgba.extend_from_slice(&[r, g, b, 255]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    Icon::from_rgba(rgba, 32, 32).expect("valid 32x32 icon")
}

impl TrayController {
    fn set_enabled(&self, enabled: bool) {
        let label = if enabled {
            "Tạm tắt (Disable)"
        } else {
            "Kích hoạt lại (Enable)"
        };
        self.toggle_item.set_text(label);
        let _ = self._tray.set_icon(Some(build_rgba_icon(enabled)));
    }
}

fn compute_wake_target(
    visible_flag: &AtomicBool,
    popup_size: &Mutex<(f32, f32)>,
) -> (Option<(i32, i32)>, Option<(f32, f32)>) {
    if visible_flag.load(Ordering::Relaxed) {
        return (None, None);
    }
    let (w, h) = popup_size
        .lock()
        .map(|g| *g)
        .unwrap_or((480.0, 360.0));
    let (px, py, lx, ly) = centered_pos_on_cursor_monitor(w, h);
    (Some((px, py)), Some((lx, ly)))
}

/// Initializes the System Tray icon on the main GUI thread and registers non-blocking handlers
/// that directly wake/restore or cleanly exit the hidden Win32 HWND.
pub fn init_tray(
    enabled: bool,
    enabled_flag: Arc<AtomicBool>,
    visible_flag: Arc<AtomicBool>,
    allow_quit: Arc<AtomicBool>,
    popup_size: Arc<Mutex<(f32, f32)>>,
    bilive_hwnd: isize,
    egui_ctx: egui::Context,
) -> Result<Receiver<TrayAction>, String> {
    let menu = Menu::new();

    let open_item = MenuItem::new("Mở cửa sổ dịch", true, None);
    let settings_item = MenuItem::new("Cài đặt lõi dịch (BYOK / Local)...", true, None);
    let toggle_label = if enabled {
        "Tạm tắt (Disable)"
    } else {
        "Kích hoạt lại (Enable)"
    };
    let toggle_item = MenuItem::new(toggle_label, true, None);
    let reset_item = MenuItem::new("Đặt lại kích thước cửa sổ", true, None);
    let quit_item = MenuItem::new("Thoát BiLive", true, None);

    let id_open = open_item.id().clone();
    let id_settings = settings_item.id().clone();
    let id_toggle = toggle_item.id().clone();
    let id_reset_size = reset_item.id().clone();
    let id_quit = quit_item.id().clone();

    menu.append(&open_item).map_err(|e| e.to_string())?;
    menu.append(&settings_item).map_err(|e| e.to_string())?;
    menu.append(&toggle_item).map_err(|e| e.to_string())?;
    menu.append(&reset_item).map_err(|e| e.to_string())?;
    menu.append(&PredefinedMenuItem::separator())
        .map_err(|e| e.to_string())?;
    menu.append(&quit_item).map_err(|e| e.to_string())?;

    let (action_tx, action_rx) = mpsc::channel();

    let tx_menu = action_tx.clone();
    let ctx_menu = egui_ctx.clone();
    let vis_menu = visible_flag.clone();
    let size_menu = popup_size.clone();
    let id_open_c = id_open.clone();
    let id_settings_c = id_settings.clone();
    let id_toggle_c = id_toggle.clone();
    let id_reset_c = id_reset_size.clone();
    let id_quit_c = id_quit.clone();

    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if event.id == id_toggle_c {
            let prev = enabled_flag.load(Ordering::Relaxed);
            let next = !prev;
            enabled_flag.store(next, Ordering::Relaxed);
            TRAY_INSTANCE.with(|cell| {
                if let Some(ctrl) = cell.borrow().as_ref() {
                    ctrl.set_enabled(next);
                }
            });
            return;
        }

        if event.id == id_quit_c {
            allow_quit.store(true, Ordering::SeqCst);
            cleanup_tray();
            let _ = tx_menu.send(TrayAction::Quit);
            wake_for_close_offscreen(bilive_hwnd);
            ctx_menu.request_repaint();
            return;
        }

        let (phys, logical) = compute_wake_target(&vis_menu, &size_menu);
        let action = if event.id == id_open_c {
            TrayAction::OpenComposer(logical)
        } else if event.id == id_settings_c {
            TrayAction::OpenSettings(logical)
        } else if event.id == id_reset_c {
            TrayAction::ResetSize(logical)
        } else {
            return;
        };

        if tx_menu.send(action).is_ok() {
            wake_and_focus_window(bilive_hwnd, phys);
            ctx_menu.request_repaint();
        }
    }));

    let tx_icon = action_tx;
    let ctx_icon = egui_ctx;
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let (phys, logical) = compute_wake_target(&visible_flag, &popup_size);
            if tx_icon.send(TrayAction::OpenComposer(logical)).is_ok() {
                wake_and_focus_window(bilive_hwnd, phys);
                ctx_icon.request_repaint();
            }
        }
    }));

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("BiLive — Ctrl+Shift+Click vào ô nhập liệu")
        .with_icon(build_rgba_icon(enabled))
        .build()
        .map_err(|e| e.to_string())?;

    let controller = TrayController {
        _tray: tray,
        id_open,
        id_settings,
        id_toggle,
        id_reset_size,
        id_quit,
        toggle_item,
    };

    TRAY_INSTANCE.with(|cell| {
        *cell.borrow_mut() = Some(controller);
    });

    Ok(action_rx)
}

/// Drops the thread-local `TrayIcon` immediately so Windows removes the tray icon with no ghosting.
pub fn cleanup_tray() {
    TRAY_INSTANCE.with(|cell| {
        cell.borrow_mut().take();
    });
}
