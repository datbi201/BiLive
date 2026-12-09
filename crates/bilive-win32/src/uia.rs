use crate::TargetInputContext;
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT};

/// Verifies via Windows UI Automation that the clicked point is an editable text input.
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
        let is_edit_type = control_type == UIA_EditControlTypeId || control_type == UIA_DocumentControlTypeId;
        let has_value_pattern = element.GetCurrentPattern(UIA_ValuePatternId).is_ok();
        let has_text_pattern = element.GetCurrentPattern(UIA_TextPatternId).is_ok();

        if !(is_edit_type || has_value_pattern || has_text_pattern) {
            return None;
        }

        let rect = element.CurrentBoundingRectangle().ok();
        let (anchor_x, anchor_y) = match rect {
            Some(r) if r.right > r.left => (r.left, r.top),
            _ => (x, y),
        };

        let raw_hwnd = WindowFromPoint(pt);
        let root_hwnd = GetAncestor(raw_hwnd, GA_ROOT);
        let hwnd = if root_hwnd.0.is_null() { raw_hwnd.0 as isize } else { root_hwnd.0 as isize };
        let control_name = element
            .CurrentName()
            .map(|b| b.to_string())
            .unwrap_or_else(|_| "Ô nhập liệu".to_string());

        Some(TargetInputContext {
            hwnd,
            anchor_x,
            anchor_y,
            control_name,
        })
    }
}
