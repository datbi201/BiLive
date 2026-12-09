use bilive_win32::WakeCallback;
use std::sync::mpsc::{self, Receiver};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub struct TrayController {
    _tray: TrayIcon,
    menu_rx: Receiver<MenuEvent>,
    pub id_toggle: MenuId,
    pub id_settings: MenuId,
    pub id_reset_size: MenuId,
    pub id_quit: MenuId,
    toggle_item: MenuItem,
}

pub enum TrayAction {
    ToggleEnabled,
    OpenSettings,
    ResetSize,
    Quit,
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
    pub fn new(enabled: bool, wake: WakeCallback) -> Result<Self, String> {
        let menu = Menu::new();
        let toggle_label = if enabled {
            "Tạm tắt (Disable)"
        } else {
            "Kích hoạt lại (Enable)"
        };
        let toggle_item = MenuItem::new(toggle_label, true, None);
        let settings_item = MenuItem::new("Cài đặt lõi dịch (BYOK / Local)...", true, None);
        let reset_item = MenuItem::new("Đặt lại kích thước cửa sổ", true, None);
        let quit_item = MenuItem::new("Thoát BiLive", true, None);

        let id_toggle = toggle_item.id().clone();
        let id_settings = settings_item.id().clone();
        let id_reset_size = reset_item.id().clone();
        let id_quit = quit_item.id().clone();

        menu.append(&toggle_item).map_err(|e| e.to_string())?;
        menu.append(&settings_item).map_err(|e| e.to_string())?;
        menu.append(&reset_item).map_err(|e| e.to_string())?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| e.to_string())?;
        menu.append(&quit_item).map_err(|e| e.to_string())?;

        let (menu_tx, menu_rx) = mpsc::channel();
        MenuEvent::set_event_handler(Some(move |event| {
            if menu_tx.send(event).is_ok() {
                wake();
            }
        }));

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("BiLive — Ctrl+Shift+Click vào ô nhập liệu")
            .with_icon(build_rgba_icon(enabled))
            .build()
            .map_err(|e| e.to_string())?;

        Ok(Self {
            _tray: tray,
            menu_rx,
            id_toggle,
            id_settings,
            id_reset_size,
            id_quit,
            toggle_item,
        })
    }

    pub fn set_enabled(&self, enabled: bool) {
        let label = if enabled {
            "Tạm tắt (Disable)"
        } else {
            "Kích hoạt lại (Enable)"
        };
        self.toggle_item.set_text(label);
        let _ = self._tray.set_icon(Some(build_rgba_icon(enabled)));
    }

    pub fn poll_action(&self) -> Option<TrayAction> {
        if let Ok(event) = self.menu_rx.try_recv() {
            if event.id == self.id_toggle {
                return Some(TrayAction::ToggleEnabled);
            }
            if event.id == self.id_settings {
                return Some(TrayAction::OpenSettings);
            }
            if event.id == self.id_reset_size {
                return Some(TrayAction::ResetSize);
            }
            if event.id == self.id_quit {
                return Some(TrayAction::Quit);
            }
        }
        None
    }
}
