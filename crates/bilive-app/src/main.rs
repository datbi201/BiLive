#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod tray;
mod ui;

use bilive_core::config::AppConfig;
use eframe::egui;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use ui::BiLiveApp;

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt::init();

    let config = AppConfig::load();
    let enabled_flag = Arc::new(AtomicBool::new(config.enabled));
    let (trigger_tx, trigger_rx) = std::sync::mpsc::channel();

    bilive_win32::start_ctrl_shift_click_listener(enabled_flag.clone(), trigger_tx);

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
            .with_always_on_top(),
        ..Default::default()
    };

    eframe::run_native(
        "BiLive",
        options,
        Box::new(move |cc| {
            Ok(Box::new(BiLiveApp::new(
                cc,
                config,
                enabled_flag,
                trigger_rx,
                handle,
            )))
        }),
    )
}
