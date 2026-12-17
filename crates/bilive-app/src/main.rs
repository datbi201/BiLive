#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icons;
mod secure;
mod theme;
mod tray;
mod ui;
mod voice_bridge;

use bilive_win32::{
    centered_pos_on_cursor_monitor, wake_and_focus_window, wake_for_close_offscreen,
    wake_window_no_activate, RepaintWakeCallback, TriggerWakeCallback,
};
use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tray::{start_native_tray, NativeTrayAction};
use ui::{
    compute_popup_outer_height_hint, compute_popup_position_from_metrics, BiLiveApp,
};

fn extract_win32_hwnd(cc: &eframe::CreationContext<'_>) -> isize {
    if let Ok(handle) = cc.window_handle() {
        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
            return win32.hwnd.get();
        }
    }
    0
}

fn app_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../assets/icon_64.rgba").to_vec(),
        width: 64,
        height: 64,
    }
}

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt::init();

    let mut config = secure::load_config();
    if voice_bridge::import_from_voicetoapp_if_needed(&mut config.voice) {
        let _ = secure::save_config(&config);
    }
    // Mở cửa sổ khi khởi động nếu: chưa có key (cần vào Cài đặt) hoặc người dùng tắt
    // "Chạy thẳng xuống system tray".
    let initial_visible = !config.has_valid_credentials() || !config.start_in_tray;
    let enabled_flag = Arc::new(AtomicBool::new(config.enabled));
    let visible_flag = Arc::new(AtomicBool::new(initial_visible));
    let hide_vi_flag = Arc::new(AtomicBool::new(config.hide_vi_input));
    let allow_quit = Arc::new(AtomicBool::new(false));
    let popup_size = Arc::new(Mutex::new((config.popup_width, config.popup_height)));
    let (trigger_tx, trigger_rx) = std::sync::mpsc::channel();
    let (target_text_tx, target_text_rx) = std::sync::mpsc::channel();
    let (export_hotkey_tx, export_hotkey_rx) = std::sync::mpsc::channel();
    let (voice_hotkey_tx, voice_hotkey_rx) = std::sync::mpsc::channel();

    // Ứng dụng chỉ làm vài request mạng song song: 2 worker là đủ (mặc định = số nhân CPU).
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("bilive-rt")
        .enable_all()
        .build()
        .expect("Khởi tạo Tokio runtime thất bại");
    let handle = rt.handle().clone();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("BiLive — Soạn thảo Song ngữ")
        .with_inner_size([config.popup_width, config.popup_height])
        .with_min_inner_size([340.0, 175.0])
        .with_resizable(true)
        .with_minimize_button(false)
        .with_maximize_button(false)
        .with_always_on_top()
        .with_icon(app_icon())
        .with_visible(initial_visible);

    if !initial_visible {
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
            let wake_hide_vi = hide_vi_flag.clone();
            let wake_on_trigger: TriggerWakeCallback = Arc::new(move |target| {
                let (w, h) = wake_size.lock().map(|g| *g).unwrap_or((480.0, 360.0));
                let hide_vi = wake_hide_vi.load(Ordering::Relaxed);
                let h_hint = if hide_vi { 228.0 } else { h };
                let outer_h_hint =
                    compute_popup_outer_height_hint(bilive_hwnd, h_hint, target.monitor_dpi);
                let (phys_x, phys_y, _, _) =
                    compute_popup_position_from_metrics(target, w, outer_h_hint);
                if hide_vi {
                    wake_window_no_activate(bilive_hwnd, Some((phys_x, phys_y)));
                } else {
                    wake_and_focus_window(bilive_hwnd, Some((phys_x, phys_y)));
                }
                wake_ctx.request_repaint();
            });
            let repaint_ctx = egui_ctx.clone();
            let repaint_wake: RepaintWakeCallback = Arc::new(move || {
                repaint_ctx.request_repaint();
            });

            let target_sync = bilive_win32::start_ctrl_shift_click_listener(
                enabled_flag.clone(),
                trigger_tx,
                target_text_tx,
                export_hotkey_tx,
                voice_hotkey_tx,
                wake_on_trigger,
                repaint_wake,
            );

            let tray_ctx = egui_ctx;
            let tray_vis = visible_flag.clone();
            let tray_size = popup_size.clone();
            let tray_quit = allow_quit.clone();
            let (tray_rx, tray_handle) = start_native_tray(
                enabled_flag.clone(),
                Arc::new(move |action| match action {
                    NativeTrayAction::OpenComposer
                    | NativeTrayAction::OpenSettings
                    | NativeTrayAction::ResetSize => {
                        if !tray_vis.load(Ordering::Relaxed) {
                            let (w, h) = tray_size.lock().map(|g| *g).unwrap_or((480.0, 360.0));
                            let (px, py, _, _) = centered_pos_on_cursor_monitor(w, h);
                            wake_and_focus_window(bilive_hwnd, Some((px, py)));
                        } else {
                            wake_and_focus_window(bilive_hwnd, None);
                        }
                        tray_ctx.request_repaint();
                    }
                    NativeTrayAction::EnabledChanged => {
                        tray_ctx.request_repaint();
                    }
                    NativeTrayAction::Quit => {
                        tray_quit.store(true, Ordering::SeqCst);
                        wake_for_close_offscreen(bilive_hwnd);
                        tray_ctx.request_repaint();
                    }
                }),
            );

            Ok(Box::new(BiLiveApp::new(
                cc,
                config,
                enabled_flag,
                visible_flag,
                hide_vi_flag,
                allow_quit,
                popup_size,
                trigger_rx,
                target_text_rx,
                export_hotkey_rx,
                voice_hotkey_rx,
                target_sync,
                tray_rx,
                tray_handle,
                handle,
                bilive_hwnd,
                initial_visible,
            )))
        }),
    )
}
