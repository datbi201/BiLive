use crate::TargetInputContext;
use windows::core::Interface;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationTreeWalker, IUIAutomationValuePattern, UIA_ComboBoxControlTypeId,
    UIA_CustomControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_GroupControlTypeId, UIA_IsReadOnlyAttributeId, UIA_IsTextPatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId, UIA_PaneControlTypeId, UIA_TextControlTypeId,
    UIA_TextPatternId, UIA_ValueIsReadOnlyPropertyId, UIA_ValuePatternId, UIA_CONTROLTYPE_ID,
    UIA_PROPERTY_ID,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorInfo, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo,
    GetWindowThreadProcessId, IsWindow, LoadCursorW, WindowFromPoint, CURSORINFO, CURSOR_SHOWING,
    GA_ROOT, GUITHREADINFO, IDC_IBEAM,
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
    automation_id: String,
    class_name: String,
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
    // Một số ứng dụng như Microsoft Word (_WwG) không hỗ trợ ValuePattern (has_value=false)
    // nhưng vẫn trả ValueIsReadOnly=true; chỉ kiểm tra thuộc tính đó khi có ValuePattern
    // hoặc khi không có TextPattern, còn lại dựa vào TextPattern IsReadOnlyAttribute.
    let is_readonly = if has_value {
        bool_prop(el, UIA_ValueIsReadOnlyPropertyId)
    } else if has_text {
        text_pattern_is_readonly(el).unwrap_or(false)
    } else {
        bool_prop(el, UIA_ValueIsReadOnlyPropertyId)
    };
    let aria_role = el
        .CurrentAriaRole()
        .map(|b| b.to_string())
        .unwrap_or_default();
    let framework_id = el
        .CurrentFrameworkId()
        .map(|b| b.to_string())
        .unwrap_or_default();
    let automation_id = el
        .CurrentAutomationId()
        .map(|b| b.to_string())
        .unwrap_or_default();
    let class_name = el
        .CurrentClassName()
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
        automation_id,
        class_name,
        rect,
        name,
    })
}

fn is_rich_input_info(info: &UiaProbeInfo) -> bool {
    info.automation_id == "richInput"
        || info
            .class_name
            .split_whitespace()
            .any(|cls| cls == "rich-input")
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
        if is_rich_input_info(info) && !info.has_value {
            return true;
        }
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

pub fn normalize_uia_text(raw: &str, strip_trailing_eod_cr: bool) -> String {
    let trimmed_eod = if strip_trailing_eod_cr {
        raw.strip_suffix("\r\n")
            .or_else(|| raw.strip_suffix('\r'))
            .unwrap_or(raw)
    } else {
        raw
    };
    trimmed_eod.replace("\r\n", "\n").replace('\r', "\n")
}

unsafe fn collect_text_leaves(
    walker: &IUIAutomationTreeWalker,
    node: &IUIAutomationElement,
    depth: u8,
    out: &mut String,
) {
    let ct = node.CurrentControlType().unwrap_or(UIA_CONTROLTYPE_ID(0));
    if ct == UIA_TextControlTypeId {
        if let Ok(unk) = node.GetCurrentPattern(UIA_TextPatternId) {
            if let Ok(tp) = unk.cast::<IUIAutomationTextPattern>() {
                if let Ok(range) = tp.DocumentRange() {
                    if let Ok(val) = range.GetText(-1) {
                        out.push_str(&normalize_uia_text(&val.to_string(), false));
                        return;
                    }
                }
            }
        }
        if let Ok(name) = node.CurrentName() {
            out.push_str(&normalize_uia_text(&name.to_string(), false));
        }
        return;
    }

    if depth >= 5 {
        return;
    }
    let Ok(mut child) = walker.GetFirstChildElement(node) else {
        return;
    };
    loop {
        collect_text_leaves(walker, &child, depth + 1, out);
        match walker.GetNextSiblingElement(&child) {
            Ok(next) => child = next,
            Err(_) => break,
        }
    }
}

unsafe fn read_rich_input_text(
    uia: &IUIAutomation,
    el: &IUIAutomationElement,
) -> Option<String> {
    let aid = el.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default();
    let cls = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
    let is_rich = aid == "richInput" || cls.split_whitespace().any(|c| c == "rich-input");
    if !is_rich {
        return None;
    }
    if cls.split_whitespace().any(|c| c == "empty") {
        return Some(String::new());
    }

    let walker = uia.ControlViewWalker().ok()?;
    let Ok(mut child) = walker.GetFirstChildElement(el) else {
        return Some(String::new());
    };

    let mut lines: Vec<String> = Vec::new();
    let mut inline_buf = String::new();
    loop {
        let ct = child.CurrentControlType().unwrap_or(UIA_CONTROLTYPE_ID(0));
        if ct == UIA_TextControlTypeId {
            let mut seg = String::new();
            collect_text_leaves(&walker, &child, 0, &mut seg);
            // Ignore Chromium's trailing sentinel "\n" text node.
            if seg != "\n" {
                inline_buf.push_str(seg.trim_end_matches('\n'));
            }
        } else {
            if !inline_buf.is_empty() {
                lines.push(std::mem::take(&mut inline_buf));
            }
            let mut line = String::new();
            collect_text_leaves(&walker, &child, 1, &mut line);
            let cleaned = line.trim_end_matches('\n').to_string();
            lines.push(cleaned);
        }
        match walker.GetNextSiblingElement(&child) {
            Ok(next) => child = next,
            Err(_) => break,
        }
    }
    if !inline_buf.is_empty() {
        lines.push(inline_buf);
    }

    // Trim a single trailing empty line if Chromium left a sentinel <br> line.
    while lines.last().map(|s| s.is_empty()).unwrap_or(false) && lines.len() > 1 {
        lines.pop();
    }
    Some(lines.join("\n"))
}

unsafe fn read_direct_element_text(
    uia: &IUIAutomation,
    el: &IUIAutomationElement,
) -> Option<String> {
    let has_value = bool_prop(el, UIA_IsValuePatternAvailablePropertyId);
    let has_text = bool_prop(el, UIA_IsTextPatternAvailablePropertyId);

    let mut value_was_empty = false;
    if has_value {
        if let Ok(unk) = el.GetCurrentPattern(UIA_ValuePatternId) {
            if let Ok(vp) = unk.cast::<IUIAutomationValuePattern>() {
                if let Ok(val) = vp.CurrentValue() {
                    let s = normalize_uia_text(&val.to_string(), false);
                    if !s.is_empty() || !has_text {
                        return Some(s);
                    }
                    value_was_empty = true;
                }
            }
        }
    }

    if has_text {
        if let Ok(unk) = el.GetCurrentPattern(UIA_TextPatternId) {
            if let Ok(tp) = unk.cast::<IUIAutomationTextPattern>() {
                if let Ok(range) = tp.DocumentRange() {
                    if let Ok(val) = range.GetText(-1) {
                        let txt = normalize_uia_text(&val.to_string(), true);
                        // Một số ô nhập Chromium/Lexical (như "Message input" của Antigravity)
                        // trả về chính nhãn placeholder trong TextPattern khi ValuePattern đang rỗng.
                        if value_was_empty && !txt.is_empty() {
                            if let Ok(el_name) = el.CurrentName() {
                                if txt.trim() == el_name.to_string().trim() {
                                    return Some(String::new());
                                }
                            }
                        }
                        return Some(txt);
                    }
                }
            }
        }
    }

    read_rich_input_text(uia, el)
}

unsafe fn read_element_or_ancestor_text(
    uia: &IUIAutomation,
    el: &IUIAutomationElement,
) -> Option<(IUIAutomationElement, String)> {
    if let Some(txt) = read_direct_element_text(uia, el) {
        return Some((el.clone(), txt));
    }
    let walker = uia.ControlViewWalker().ok()?;
    let mut current = el.clone();
    for _ in 0..4 {
        let Ok(parent) = walker.GetParentElement(&current) else {
            break;
        };
        let Some(info) = probe_element(&parent) else {
            break;
        };
        if info.is_password || (info.is_readonly && !is_rich_input_info(&info)) {
            break;
        }
        if let Some(txt) = read_direct_element_text(uia, &parent) {
            return Some((parent, txt));
        }
        current = parent;
    }
    None
}

unsafe fn text_pattern_is_readonly(el: &IUIAutomationElement) -> Option<bool> {
    let unk = el.GetCurrentPattern(UIA_TextPatternId).ok()?;
    let tp = unk.cast::<IUIAutomationTextPattern>().ok()?;
    let range = tp.DocumentRange().ok()?;
    let val = range.GetAttributeValue(UIA_IsReadOnlyAttributeId).ok()?;
    bool::try_from(&val).ok()
}

/// Kiểm tra phần tử đang focus có phải ô nhập chữ ghi được hay không.
pub(crate) unsafe fn is_focused_editable(uia: &IUIAutomation) -> bool {
    let Ok(focused) = uia.GetFocusedElement() else {
        return false;
    };
    let Some(info) = probe_element(&focused) else {
        return false;
    };
    if !classify_probe(&info, 0, 0, false) {
        return false;
    }
    if info.has_text && text_pattern_is_readonly(&focused) == Some(true) {
        return false;
    }
    true
}

/// Đọc chữ từ phần tử đang focus (ưu tiên ValuePattern, sau đó TextPattern).
pub(crate) unsafe fn read_focused_editable_text(uia: &IUIAutomation) -> Option<String> {
    let focused = uia.GetFocusedElement().ok()?;
    let info = probe_element(&focused)?;
    if !classify_probe(&info, 0, 0, false) {
        return None;
    }
    if info.has_text && text_pattern_is_readonly(&focused) == Some(true) && !info.has_value {
        return None;
    }
    read_direct_element_text(uia, &focused)
        .map(|s| s.trim_end_matches(&['\r', '\n'][..]).to_string())
}

unsafe fn try_uia_once(
    uia: &IUIAutomation,
    pt: POINT,
) -> (Option<(UiaProbeInfo, IUIAutomationElement)>, bool, bool) {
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
                return (Some((info, focused)), saw_chrome, saw_password);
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
                return (Some((info, at_pt)), saw_chrome, saw_password);
            }
        }
        if let Ok(walker) = uia.ControlViewWalker() {
            let mut cur = at_pt;
            for _ in 0..3 {
                let Ok(parent) = walker.GetParentElement(&cur) else {
                    break;
                };
                if let Some(info) = probe_element(&parent) {
                    if info.framework_id.contains("Chrome") {
                        saw_chrome = true;
                    }
                    if info.is_password {
                        saw_password = true;
                    }
                    if classify_probe(&info, pt.x, pt.y, false) {
                        return (Some((info, parent)), saw_chrome, saw_password);
                    }
                }
                cur = parent;
            }
        }
    }

    (None, saw_chrome, saw_password)
}

pub(crate) struct ActiveTargetHandle {
    pub target_hwnd: isize,
    pub anchor_pt: POINT,
    pub element: Option<IUIAutomationElement>,
    pub anchor_bounds_el: Option<IUIAutomationElement>,
}

unsafe fn find_zalo_composer_container(
    uia: &IUIAutomation,
    rich_el: &IUIAutomationElement,
) -> Option<IUIAutomationElement> {
    let walker = uia.ControlViewWalker().ok()?;
    let mut cur = rich_el.clone();
    for _ in 0..4 {
        let parent = walker.GetParentElement(&cur).ok()?;
        let aid = parent
            .CurrentAutomationId()
            .map(|b| b.to_string())
            .unwrap_or_default();
        if aid == "chat-box-input-container-id" {
            return Some(parent);
        }
        cur = parent;
    }
    None
}

unsafe fn read_element_top(el: &IUIAutomationElement) -> Option<i32> {
    let rc = el.CurrentBoundingRectangle().ok()?;
    if rc.right > rc.left && rc.bottom > rc.top {
        Some(rc.top)
    } else {
        None
    }
}

impl ActiveTargetHandle {
    pub unsafe fn current_anchor_top(&self) -> Option<i32> {
        if let Some(container) = &self.anchor_bounds_el {
            if let Some(top) = read_element_top(container) {
                return Some(top);
            }
        }
        self.element.as_ref().and_then(|el| read_element_top(el))
    }

    pub unsafe fn read_text(&mut self, uia: &IUIAutomation) -> TargetPollOutcome {
        if self.target_hwnd == 0 || !IsWindow(HWND(self.target_hwnd as *mut std::ffi::c_void)).as_bool()
        {
            return TargetPollOutcome::TargetClosed;
        }

        if let Some(el) = &self.element {
            if let Some(txt) = read_direct_element_text(uia, el) {
                return TargetPollOutcome::Text(txt);
            }
        }

        // Fallback re-acquire if DOM node / control re-rendered (e.g. React/Electron).
        let fg = GetForegroundWindow();
        let fg_root = if !fg.0.is_null() {
            GetAncestor(fg, GA_ROOT)
        } else {
            HWND::default()
        };
        if fg.0 as isize == self.target_hwnd || fg_root.0 as isize == self.target_hwnd {
            if let Ok(focused) = uia.GetFocusedElement() {
                if let Some(info) = probe_element(&focused) {
                    if classify_probe(&info, self.anchor_pt.x, self.anchor_pt.y, false) {
                        if let Some((resolved_el, txt)) = read_element_or_ancestor_text(uia, &focused)
                        {
                            self.element = Some(resolved_el);
                            return TargetPollOutcome::Text(txt);
                        }
                    }
                }
            }
        }

        if let Ok(at_pt) = uia.ElementFromPoint(self.anchor_pt) {
            if let Some(info) = probe_element(&at_pt) {
                if classify_probe(&info, self.anchor_pt.x, self.anchor_pt.y, false) {
                    if let Some((resolved_el, txt)) = read_element_or_ancestor_text(uia, &at_pt) {
                        self.element = Some(resolved_el);
                        return TargetPollOutcome::Text(txt);
                    }
                }
            }
        }

        TargetPollOutcome::Unreadable
    }
}

pub(crate) enum TargetPollOutcome {
    Text(String),
    Unreadable,
    TargetClosed,
}

/// Verifies that the clicked point / active focus is an editable text input, supporting:
/// - Electron / Chromium apps (Zalo PC, Teams, Slack, Chrome/Edge) via `GetFocusedElement` +
///   accessibility tree warm-up retry (140ms settle + 350ms Chrome retry), `AriaRole`, and
///   writable `Group`/`Custom`/`Pane`/`Document` controls.
/// - Legacy Win32 / Office controls via system caret (`GetGUIThreadInfo`) + `IDC_IBEAM` cursor.
/// - Explicit `Ctrl + Shift + Click` `IDC_IBEAM` fallback if Electron blocks UIA completely.
pub fn inspect_input_at_point(x: i32, y: i32) -> Option<TargetInputContext> {
    inspect_input_with_handle(x, y, None).map(|(ctx, _)| ctx)
}

pub(crate) fn inspect_input_with_handle(
    x: i32,
    y: i32,
    existing_uia: Option<&IUIAutomation>,
) -> Option<(TargetInputContext, ActiveTargetHandle)> {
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
        let owned_uia: Option<IUIAutomation> = if existing_uia.is_some() {
            None
        } else {
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
        };
        let uia_opt = existing_uia.or(owned_uia.as_ref());

        let mut matched_info: Option<(UiaProbeInfo, IUIAutomationElement)> = None;
        let mut saw_password = false;

        if let Some(uia) = uia_opt {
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

        let (
            anchor_left,
            anchor_top,
            anchor_right,
            anchor_bottom,
            control_name,
            active_el,
            anchor_bounds_el,
            initial_text,
        ) = if let Some((info, el)) = matched_info {
            let bounds_container = if is_rich_input_info(&info) {
                uia_opt.and_then(|uia| find_zalo_composer_container(uia, &el))
            } else {
                None
            };
            let container_rect = bounds_container
                .as_ref()
                .and_then(|c| c.CurrentBoundingRectangle().ok());
            let effective_rect = match (container_rect, info.rect) {
                (Some(cr), Some(ir)) if cr.right > cr.left && cr.bottom > cr.top => Some(RECT {
                    left: ir.left,
                    top: cr.top.min(ir.top),
                    right: ir.right,
                    bottom: cr.bottom.max(ir.bottom),
                }),
                (Some(cr), None) if cr.right > cr.left && cr.bottom > cr.top => Some(cr),
                _ => info.rect,
            };
            let (l, t, r, b) = match effective_rect {
                Some(rc) if rc.right > rc.left && rc.bottom > rc.top => {
                    (rc.left, rc.top, rc.right, rc.bottom)
                }
                _ => (x - 20, y - 16, x + 220, y + 20),
            };
            let label = if info.name.trim().is_empty() {
                if is_rich_input_info(&info) {
                    "Ô chat Zalo".to_string()
                } else {
                    "Ô nhập liệu".to_string()
                }
            } else {
                info.name
            };
            let (resolved_el, initial_txt) = if let Some(uia) = uia_opt {
                match read_element_or_ancestor_text(uia, &el) {
                    Some((rel, txt)) => (Some(rel), Some(txt)),
                    None => (Some(el), None),
                }
            } else {
                (Some(el), None)
            };
            (l, t, r, b, label, resolved_el, bounds_container, initial_txt)
        } else if (caret && ibeam) || ibeam {
            // Fallback for legacy apps (caret + I-beam) or Electron apps with restricted UIA
            // when the user explicitly triggers Ctrl+Shift+Click over a text I-beam cursor.
            (
                x - 20,
                y - 16,
                x + 220,
                y + 20,
                "Ô nhập liệu".to_string(),
                None,
                None,
                None,
            )
        } else {
            return None;
        };

        let hmonitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let (work_left, work_top, work_right, work_bottom, dpi_x) =
            query_monitor_metrics(hmonitor);

        let can_read_text = initial_text.is_some();
        let hwnd_val = target_hwnd.0 as isize;
        let ctx = TargetInputContext {
            hwnd: hwnd_val,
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
            initial_text,
            can_read_text,
        };
        let handle = ActiveTargetHandle {
            target_hwnd: hwnd_val,
            anchor_pt: pt,
            element: active_el,
            anchor_bounds_el,
        };
        Some((ctx, handle))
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
            automation_id: String::new(),
            class_name: String::new(),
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

        let mut zalo_rich = base_probe();
        zalo_rich.automation_id = "richInput".to_string();
        zalo_rich.class_name = "rich-input".to_string();
        zalo_rich.is_readonly = true;
        assert!(classify_probe(&zalo_rich, 100, 100, true));

        // Microsoft Word (_WwG): ControlType.Document, has_value=false, has_text=true, writable
        let mut word_doc = base_probe();
        word_doc.control_type = UIA_DocumentControlTypeId;
        word_doc.class_name = "_WwG".to_string();
        word_doc.has_value = false;
        word_doc.has_text = true;
        word_doc.is_readonly = false;
        assert!(classify_probe(&word_doc, 100, 100, true));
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

    #[test]
    fn normalizes_uia_line_endings_and_eod_cr() {
        assert_eq!(normalize_uia_text("Xin chào\r", true), "Xin chào");
        assert_eq!(normalize_uia_text("Dòng 1\rDòng 2\r", true), "Dòng 1\nDòng 2");
        assert_eq!(normalize_uia_text("A\r\nB\r\n", true), "A\nB");
        assert_eq!(normalize_uia_text("A\r\nB", false), "A\nB");
    }
}
