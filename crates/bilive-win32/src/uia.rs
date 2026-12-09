use crate::TargetInputContext;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, WindowFromPoint, GA_ROOT,
};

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

/// Verifies via Windows UI Automation that the clicked point is an editable text input,
/// and returns its bounding rectangle alongside target monitor work area and DPI.
pub fn inspect_input_at_point(x: i32, y: i32) -> Option<TargetInputContext> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let pt = POINT { x, y };
        let element = uia.ElementFromPoint(pt).ok()?;

        if !element.CurrentIsEnabled().ok()?.as_bool() {
            return None;
        }

        let control_type = element.CurrentControlType().ok()?;
        let is_edit_type =
            control_type == UIA_EditControlTypeId || control_type == UIA_DocumentControlTypeId;
        let has_value_pattern = element.GetCurrentPattern(UIA_ValuePatternId).is_ok();
        let has_text_pattern = element.GetCurrentPattern(UIA_TextPatternId).is_ok();

        if !(is_edit_type || has_value_pattern || has_text_pattern) {
            return None;
        }

        let rect = element.CurrentBoundingRectangle().ok();
        let (anchor_left, anchor_top, anchor_right, anchor_bottom) = match rect {
            Some(r) if r.right > r.left && r.bottom > r.top => (r.left, r.top, r.right, r.bottom),
            _ => (x, y, x, y),
        };

        let hmonitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let (work_left, work_top, work_right, work_bottom, dpi_x) =
            query_monitor_metrics(hmonitor);

        let raw_hwnd = WindowFromPoint(pt);
        let root_hwnd = GetAncestor(raw_hwnd, GA_ROOT);
        let hwnd = if root_hwnd.0.is_null() {
            raw_hwnd.0 as isize
        } else {
            root_hwnd.0 as isize
        };
        let control_name = element
            .CurrentName()
            .map(|b| b.to_string())
            .unwrap_or_else(|_| "Ô nhập liệu".to_string());

        Some(TargetInputContext {
            hwnd,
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
