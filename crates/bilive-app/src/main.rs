#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod tray;
mod ui;

use bilive_core::config::AppConfig;
use bilive_win32::WakeCallback;
use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use ui::BiLiveApp;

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
    let (trigger_tx, trigger_rx) = std::sync::mpsc::channel();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Khởi tạo Tokio runtime thất bại");
    let handle = rt.handle().clone();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("BiLive — Soạn thảo Song ngữ")
            .with_inner_size([config.popup_width, config.popup_height])
            .with_min_inner_size([340.0, 260.0])
            .with_resizable(true)
            .with_always_on_top()
            .with_visible(initial_visible),
        ..Default::default()
    };

    eframe::run_native(
        "BiLive",
        options,
        Box::new(move |cc| {
            let egui_ctx = cc.egui_ctx.clone();
            let wake: WakeCallback = Arc::new(move || {
                egui_ctx.request_repaint();
            });
            bilive_win32::start_ctrl_shift_click_listener(
                enabled_flag.clone(),
                trigger_tx,
                wake.clone(),
            );
            let bilive_hwnd = extract_win32_hwnd(cc);
            Ok(Box::new(BiLiveApp::new(
                cc,
                config,
                enabled_flag,
                trigger_rx,
                handle,
                wake,
                bilive_hwnd,
                initial_visible,
            )))
        }),
    )
}
