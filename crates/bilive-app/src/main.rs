#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod tray;
mod ui;

use bilive_core::config::AppConfig;
use bilive_win32::{wake_and_focus_window, TriggerWakeCallback};
use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use ui::{compute_popup_position_from_metrics, BiLiveApp};

fn extract_win32_hwnd(cc: &eframe::CreationContext<'_>) -> isize {
    if let Ok(handle) = cc.window_handle() {
        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
            return win32.hwnd.get();
        }
    }
    0
}

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt::init();

    let config = AppConfig::load();
    let initial_visible = !config.has_valid_credentials();
    let enabled_flag = Arc::new(AtomicBool::new(config.enabled));
    let visible_flag = Arc::new(AtomicBool::new(initial_visible));
    let allow_quit = Arc::new(AtomicBool::new(false));
    let popup_size = Arc::new(Mutex::new((config.popup_width, config.popup_height)));
    let (trigger_tx, trigger_rx) = std::sync::mpsc::channel();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Khởi tạo Tokio runtime thất bại");
    let handle = rt.handle().clone();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("BiLive — Soạn thảo Song ngữ")
        .with_inner_size([config.popup_width, config.popup_height])
        .with_min_inner_size([340.0, 260.0])
        .with_resizable(true)
        .with_minimize_button(false)
        .with_maximize_button(false)
        .with_always_on_top()
        .with_visible(initial_visible);

    if !initial_visible {
        // Place offscreen during frame 0 because eframe 0.29 forces set_visible(true) on first frame.
        viewport = viewport.with_position([-32000.0, -32000.0]);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "BiLive",
        options,
        Box::new(move |cc| {
            let egui_ctx = cc.egui_ctx.clone();
            let bilive_hwnd = extract_win32_hwnd(cc);

            let wake_ctx = egui_ctx.clone();
            let wake_size = popup_size.clone();
            let wake_on_trigger: TriggerWakeCallback = Arc::new(move |target| {
                let (w, h) = wake_size
                    .lock()
                    .map(|g| *g)
                    .unwrap_or((480.0, 360.0));
                let (phys_x, phys_y, _, _) = compute_popup_position_from_metrics(target, w, h);
                wake_and_focus_window(bilive_hwnd, Some((phys_x, phys_y)));
                wake_ctx.request_repaint();
            });

            bilive_win32::start_ctrl_shift_click_listener(
                enabled_flag.clone(),
                trigger_tx,
                wake_on_trigger,
            );

            let tray_rx = tray::init_tray(
                config.enabled,
                enabled_flag.clone(),
                visible_flag.clone(),
                allow_quit.clone(),
                popup_size.clone(),
                bilive_hwnd,
                egui_ctx,
            )
            .ok();

            Ok(Box::new(BiLiveApp::new(
                cc,
                config,
                enabled_flag,
                visible_flag,
                allow_quit,
                popup_size,
                trigger_rx,
                tray_rx,
                handle,
                bilive_hwnd,
                initial_visible,
            )))
        }),
    )
}
