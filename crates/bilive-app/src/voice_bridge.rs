use bilive_core::config::{
    VoiceAppKind, VoiceAppProfile, VoiceConfig, VoiceControlMode, VoiceCoordProfile,
};
use bilive_win32::{
    display_signature, ImportedAppIni, ImportedVoiceIniData, WinVoiceApp, WinVoiceCalibResult,
    WinVoiceCalibTarget, WinVoiceCoordLayout, WinVoiceMode,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceUiState {
    Idle,
    Starting,
    Recording,
    Fetching,
}

pub enum VoiceBgEvent {
    Started,
    StartFailed(String),
    TextReady(String),
    FetchFailed { message: String, still_recording: bool },
    CalibDone(WinVoiceCalibResult),
    CalibFailed(String),
}

pub fn to_win_app(app: VoiceAppKind) -> WinVoiceApp {
    match app {
        VoiceAppKind::Agy => WinVoiceApp::Agy,
        VoiceAppKind::Claude => WinVoiceApp::Claude,
        VoiceAppKind::Gemini => WinVoiceApp::Gemini,
        VoiceAppKind::Gpt => WinVoiceApp::Gpt,
    }
}

pub fn to_win_mode(mode: VoiceControlMode) -> WinVoiceMode {
    match mode {
        VoiceControlMode::Hotkey => WinVoiceMode::Hotkey,
        VoiceControlMode::Coord => WinVoiceMode::Coord,
    }
}

pub fn to_win_layout(p: &VoiceCoordProfile) -> WinVoiceCoordLayout {
    WinVoiceCoordLayout {
        win_x: p.win_x,
        win_y: p.win_y,
        win_w: p.win_w,
        win_h: p.win_h,
        win_maximized: p.win_maximized,
        has_win_rect: p.has_win_rect,
        mic: p.mic,
        input: p.input,
        stop: p.stop,
    }
}

pub fn current_coord_profile(app_prof: &VoiceAppProfile) -> Option<VoiceCoordProfile> {
    let sig = display_signature();
    if let Some(p) = app_prof.coord_profiles.get(&sig) {
        return Some(p.clone());
    }
    app_prof.coord_profiles.get("default").cloned()
}

pub fn calib_target_label(t: WinVoiceCalibTarget) -> &'static str {
    match t {
        WinVoiceCalibTarget::Mic => "Nút MIC (bật ghi âm)",
        WinVoiceCalibTarget::Input => "Ô NHẬP CHỮ",
        WinVoiceCalibTarget::Stop => "Nút DỪNG (nếu có)",
    }
}

fn apply_imported_app(dst: &mut VoiceAppProfile, src: &ImportedAppIni) {
    if let Some(mode) = src.mode {
        dst.control_mode = match mode {
            WinVoiceMode::Hotkey => VoiceControlMode::Hotkey,
            WinVoiceMode::Coord => VoiceControlMode::Coord,
        };
    }
    if let Some(ref mk) = src.mic_key {
        if !mk.trim().is_empty() {
            dst.mic_key = mk.clone();
        }
    }
    if let Some(ref ik) = src.input_key {
        if !ik.trim().is_empty() {
            dst.input_key = ik.clone();
        }
    }
    for (k, lay) in &src.coord_profiles {
        dst.coord_profiles.insert(
            k.clone(),
            VoiceCoordProfile {
                win_x: lay.win_x,
                win_y: lay.win_y,
                win_w: lay.win_w,
                win_h: lay.win_h,
                win_maximized: lay.win_maximized,
                has_win_rect: lay.has_win_rect,
                mic: lay.mic,
                input: lay.input,
                stop: lay.stop,
            },
        );
    }
}

pub fn apply_imported_ini(cfg: &mut VoiceConfig, data: &ImportedVoiceIniData) {
    if let Some(app) = data.last_app {
        cfg.active_app = match app {
            WinVoiceApp::Agy => VoiceAppKind::Agy,
            WinVoiceApp::Claude => VoiceAppKind::Claude,
            WinVoiceApp::Gemini => VoiceAppKind::Gemini,
            WinVoiceApp::Gpt => VoiceAppKind::Gpt,
        };
    }
    if let Some(kc) = data.keep_clipboard {
        cfg.keep_clipboard = kc;
    }
    if let Some(al) = data.auto_layout {
        cfg.auto_layout = al;
    }
    if let Some(bp) = data.beep {
        cfg.beep = bp;
    }
    if let Some(ref hk) = data.hotkey {
        cfg.hotkey = hk.clone();
    }
    apply_imported_app(&mut cfg.apps.agy, &data.agy);
    apply_imported_app(&mut cfg.apps.claude, &data.claude);
    apply_imported_app(&mut cfg.apps.gemini, &data.gemini);
    apply_imported_app(&mut cfg.apps.gpt, &data.gpt);
    cfg.imported_from_voicetoapp = true;
}

pub fn import_from_voicetoapp_if_needed(cfg: &mut VoiceConfig) -> bool {
    if cfg.imported_from_voicetoapp {
        return false;
    }
    if let Some(data) = bilive_win32::import_voicetoapp_inis() {
        apply_imported_ini(cfg, &data);
        return true;
    }
    cfg.imported_from_voicetoapp = true;
    true
}
