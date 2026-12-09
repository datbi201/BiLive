use crate::TargetInputContext;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, UIA_ComboBoxControlTypeId,
    UIA_CustomControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_GroupControlTypeId, UIA_IsTextPatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId, UIA_PaneControlTypeId, UIA_ValueIsReadOnlyPropertyId,
    UIA_CONTROLTYPE_ID, UIA_PROPERTY_ID,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorInfo, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo,
    GetWindowThreadProcessId, LoadCursorW, WindowFromPoint, CURSORINFO, CURSOR_SHOWING, GA_ROOT,
    GUITHREADINFO, IDC_IBEAM,
};

struct UiaProbeInfo {
    control_type: UIA_CONTROLTYPE_ID,
    enabled: bool,
    focusable: bool,
    is_password: bool,
    has_value: bool,
    has_text: bool,
    is_readonly: bool,
    aria_role: String,
    framework_id: String,
    rect: Option<RECT>,
    name: String,
}

unsafe fn bool_prop(el: &IUIAutomationElement, prop_id: UIA_PROPERTY_ID) -> bool {
    el.GetCurrentPropertyValue(prop_id)
        .ok()
        .and_then(|v| bool::try_from(&v).ok())
        .unwrap_or(false)
}

unsafe fn probe_element(el: &IUIAutomationElement) -> Option<UiaProbeInfo> {
    let control_type = el.CurrentControlType().ok()?;
    let enabled = el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(false);
    let focusable = el
        .CurrentIsKeyboardFocusable()
        .map(|b| b.as_bool())
        .unwrap_or(false);
    let is_password = el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false);
    let has_value = bool_prop(el, UIA_IsValuePatternAvailablePropertyId);
    let has_text = bool_prop(el, UIA_IsTextPatternAvailablePropertyId);
    let is_readonly = bool_prop(el, UIA_ValueIsReadOnlyPropertyId);
    let aria_role = el
        .CurrentAriaRole()
        .map(|b| b.to_string())
        .unwrap_or_default();
    let framework_id = el
        .CurrentFrameworkId()
        .map(|b| b.to_string())
        .unwrap_or_default();
    let rect = el.CurrentBoundingRectangle().ok();
    let name = el
        .CurrentName()
        .map(|b| b.to_string())
        .unwrap_or_else(|_| "Ô nhập liệu".to_string());

    Some(UiaProbeInfo {
        control_type,
        enabled,
        focusable,
        is_password,
        has_value,
        has_text,
        is_readonly,
        aria_role,
        framework_id,
        rect,
        name,
    })
}

fn classify_probe(info: &UiaProbeInfo, x: i32, y: i32, check_edit_bounds: bool) -> bool {
    if !info.enabled || info.is_password || !info.focusable {
        return false;
    }

    let role = info.aria_role.trim().to_ascii_lowercase();
    if role == "textbox" || role == "searchbox" {
        return !info.is_readonly;
    }

    let ct = info.control_type;
    if ct == UIA_EditControlTypeId || ct == UIA_ComboBoxControlTypeId {
        if info.is_readonly {
            return false;
        }
        if check_edit_bounds && ct == UIA_EditControlTypeId {
            if let Some(r) = info.rect {
                if r.right > r.left
                    && (x < r.left - 24 || x > r.right + 24 || y < r.top - 24 || y > r.bottom + 24)
                {
                    return false;
                }
            }
        }
        return true;
    }

    if ct == UIA_DocumentControlTypeId {
        return (info.has_value || info.has_text) && !info.is_readonly;
    }

    if ct == UIA_GroupControlTypeId
        || ct == UIA_CustomControlTypeId
        || ct == UIA_PaneControlTypeId
    {
        return (info.has_value || info.has_text) && !info.is_readonly;
    }

    false
}

unsafe fn has_system_caret(hwnd: windows::Win32::Foundation::HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let tid = GetWindowThreadProcessId(hwnd, None);
    if tid == 0 {
        return false;
    }
    let mut gti = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if GetGUIThreadInfo(tid, &mut gti).is_err() {
        return false;
    }
    !gti.hwndCaret.0.is_null()
}

unsafe fn is_ibeam_cursor() -> bool {
    let mut ci = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if GetCursorInfo(&mut ci).is_err() || ci.flags != CURSOR_SHOWING {
        return false;
    }
    let Ok(ibeam) = LoadCursorW(None, IDC_IBEAM) else {
        return false;
    };
    ci.hCursor == ibeam
}

unsafe fn query_monitor_metrics(hmonitor: HMONITOR) -> (i32, i32, i32, i32, u32) {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (work_left, work_top, work_right, work_bottom) =
        if GetMonitorInfoW(hmonitor, &mut mi).as_bool() {
            (
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
            )
        } else {
            (0, 0, 1920, 1080)
        };

    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    if GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_err() || dpi_x == 0
    {
        dpi_x = 96;
    }

    (work_left, work_top, work_right, work_bottom, dpi_x)
}

/// Returns `(phys_x, phys_y, logical_x, logical_y)` centered on the monitor containing the cursor.
pub fn centered_pos_on_cursor_monitor(popup_w: f32, popup_h: f32) -> (i32, i32, f32, f32) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmonitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let (wl, wt, wr, wb, dpi) = query_monitor_metrics(hmonitor);
        let scale = (dpi.max(96) as f32) / 96.0;
        let phys_w = (popup_w * scale) as i32;
        let phys_h = (popup_h * scale) as i32;
        let phys_x = wl + ((wr - wl - phys_w) / 2).max(16);
        let phys_y = wt + ((wb - wt - phys_h) / 2).max(16);
        let log_x = phys_x as f32 / scale;
        let log_y = phys_y as f32 / scale;
        (phys_x, phys_y, log_x, log_y)
    }
}

unsafe fn try_uia_once(
    uia: &IUIAutomation,
    pt: POINT,
) -> (Option<UiaProbeInfo>, bool, bool) {
    let mut saw_chrome = false;
    let mut saw_password = false;

    if let Ok(focused) = uia.GetFocusedElement() {
        if let Some(info) = probe_element(&focused) {
            if info.framework_id.contains("Chrome") {
                saw_chrome = true;
            }
            if info.is_password {
                saw_password = true;
            }
            if classify_probe(&info, pt.x, pt.y, true) {
                return (Some(info), saw_chrome, saw_password);
            }
        }
    }

    if let Ok(at_pt) = uia.ElementFromPoint(pt) {
        if let Some(info) = probe_element(&at_pt) {
            if info.framework_id.contains("Chrome") {
                saw_chrome = true;
            }
            if info.is_password {
                saw_password = true;
            }
            if classify_probe(&info, pt.x, pt.y, false) {
                return (Some(info), saw_chrome, saw_password);
            }
        }
    }

    (None, saw_chrome, saw_password)
}

/// Verifies that the clicked point / active focus is an editable text input, supporting:
/// - Electron / Chromium apps (Zalo PC, Teams, Slack, Chrome/Edge) via `GetFocusedElement` +
///   accessibility tree warm-up retry (140ms settle + 350ms Chrome retry), `AriaRole`, and
///   writable `Group`/`Custom`/`Pane`/`Document` controls.
/// - Legacy Win32 / Office controls via system caret (`GetGUIThreadInfo`) + `IDC_IBEAM` cursor.
/// - Explicit `Ctrl + Shift + Click` `IDC_IBEAM` fallback if Electron blocks UIA completely.
pub fn inspect_input_at_point(x: i32, y: i32) -> Option<TargetInputContext> {
    unsafe {
        // Wait for mouse click focus to settle in target Electron / Chromium / Win32 window.
        std::thread::sleep(std::time::Duration::from_millis(140));

        let pt = POINT { x, y };
        let fg_hwnd = GetForegroundWindow();
        let raw_hwnd = WindowFromPoint(pt);
        let root_hwnd = GetAncestor(raw_hwnd, GA_ROOT);
        let target_hwnd = if !root_hwnd.0.is_null() {
            root_hwnd
        } else if !raw_hwnd.0.is_null() {
            raw_hwnd
        } else {
            fg_hwnd
        };

        // Ignore clicks on BiLive's own window process.
        if !target_hwnd.0.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(target_hwnd, Some(&mut pid));
            if pid == std::process::id() {
                return None;
            }
        }

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let uia_opt: Option<IUIAutomation> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();

        let mut matched_info: Option<UiaProbeInfo> = None;
        let mut saw_password = false;

        if let Some(uia) = &uia_opt {
            let (first, saw_chrome, pwd1) = try_uia_once(uia, pt);
            saw_password |= pwd1;
            if first.is_some() {
                matched_info = first;
            } else if saw_chrome || is_ibeam_cursor() {
                // Chromium / Electron (Zalo, Teams...) often builds its accessibility tree lazily
                // after the first UIA query/click: retry once after 350ms.
                std::thread::sleep(std::time::Duration::from_millis(350));
                let (second, _, pwd2) = try_uia_once(uia, pt);
                saw_password |= pwd2;
                matched_info = second;
            }
        }

        if saw_password {
            return None;
        }

        let ibeam = is_ibeam_cursor();
        let caret = has_system_caret(fg_hwnd);

        let (anchor_left, anchor_top, anchor_right, anchor_bottom, control_name) =
            if let Some(info) = matched_info {
                let (l, t, r, b) = match info.rect {
                    Some(rc) if rc.right > rc.left && rc.bottom > rc.top => {
                        (rc.left, rc.top, rc.right, rc.bottom)
                    }
                    _ => (x - 20, y - 16, x + 220, y + 20),
                };
                let label = if info.name.trim().is_empty() {
                    "Ô nhập liệu".to_string()
                } else {
                    info.name
                };
                (l, t, r, b, label)
            } else if (caret && ibeam) || ibeam {
                // Fallback for legacy apps (caret + I-beam) or Electron apps with restricted UIA
                // when the user explicitly triggers Ctrl+Shift+Click over a text I-beam cursor.
                (
                    x - 20,
                    y - 16,
                    x + 220,
                    y + 20,
                    "Ô nhập liệu".to_string(),
                )
            } else {
                return None;
            };

        let hmonitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let (work_left, work_top, work_right, work_bottom, dpi_x) =
            query_monitor_metrics(hmonitor);

        Some(TargetInputContext {
            hwnd: target_hwnd.0 as isize,
            anchor_left,
            anchor_top,
            anchor_right,
            anchor_bottom,
            work_left,
            work_top,
            work_right,
            work_bottom,
            monitor_dpi: dpi_x,
            control_name,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_probe() -> UiaProbeInfo {
        UiaProbeInfo {
            control_type: UIA_GroupControlTypeId,
            enabled: true,
            focusable: true,
            is_password: false,
            has_value: false,
            has_text: false,
            is_readonly: false,
            aria_role: String::new(),
            framework_id: "Chrome".to_string(),
            rect: None,
            name: "Chat".to_string(),
        }
    }

    #[test]
    fn accepts_zalo_electron_textbox_by_aria_role_or_writable_group() {
        let mut zalo_aria = base_probe();
        zalo_aria.aria_role = "textbox".to_string();
        assert!(classify_probe(&zalo_aria, 100, 100, true));

        let mut zalo_group = base_probe();
        zalo_group.control_type = UIA_PaneControlTypeId;
        zalo_group.has_value = true;
        assert!(classify_probe(&zalo_group, 100, 100, true));
    }

    #[test]
    fn rejects_password_and_readonly_controls() {
        let mut pwd = base_probe();
        pwd.control_type = UIA_EditControlTypeId;
        pwd.is_password = true;
        assert!(!classify_probe(&pwd, 100, 100, false));

        let mut ro = base_probe();
        ro.aria_role = "textbox".to_string();
        ro.is_readonly = true;
        assert!(!classify_probe(&ro, 100, 100, false));
    }
}
