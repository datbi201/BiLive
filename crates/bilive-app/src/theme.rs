use eframe::egui::{self, Color32, Margin, Pos2, Rect, Rounding, Stroke, Vec2};

pub const BG_CANVAS: Color32 = Color32::from_rgb(0xF4, 0xF7, 0xFB);
pub const BG_CARD: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
pub const BG_CARD_ALT: Color32 = Color32::from_rgb(0xF8, 0xFA, 0xFC);
pub const BG_SUBTLE: Color32 = Color32::from_rgb(0xEE, 0xF2, 0xF7);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(0xE2, 0xE8, 0xF0);
pub const BORDER_INPUT: Color32 = Color32::from_rgb(0xCB, 0xD5, 0xE1);

pub const ACCENT: Color32 = Color32::from_rgb(0x02, 0x84, 0xC7);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x03, 0x69, 0xA1);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0xE0, 0xF2, 0xFE);
pub const REWRITE_ACCENT: Color32 = Color32::from_rgb(0x7C, 0x3A, 0xED);
pub const REWRITE_SOFT: Color32 = Color32::from_rgb(0xF3, 0xEE, 0xFF);
pub const MIC_REC_FILL: Color32 = Color32::from_rgb(0xE5, 0x39, 0x35);
pub const MIC_REC_DIM: Color32 = Color32::from_rgb(0x99, 0x1B, 0x1B);
pub const MIC_REC_STROKE: Color32 = Color32::from_rgb(0xB9, 0x1C, 0x1C);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0x0F, 0x17, 0x2A);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x47, 0x55, 0x69);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x64, 0x74, 0x8B);

pub const STATUS_OK: Color32 = Color32::from_rgb(0x05, 0x96, 0x69);
pub const STATUS_WARN: Color32 = Color32::from_rgb(0xD9, 0x77, 0x06);
pub const STATUS_ERR: Color32 = Color32::from_rgb(0xDC, 0x26, 0x26);
pub const STATUS_BUSY: Color32 = ACCENT;

/// Configures a crisp Windows 11-inspired light modern palette across `egui`.
pub fn apply_modern_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = BG_CANVAS;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_CARD;
    visuals.faint_bg_color = BG_CARD_ALT;
    visuals.code_bg_color = BG_SUBTLE;
    visuals.override_text_color = Some(TEXT_PRIMARY);

    visuals.window_rounding = Rounding::same(8.0);
    visuals.menu_rounding = Rounding::same(8.0);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);

    visuals.selection.bg_fill = ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.5_f32, ACCENT);

    visuals.widgets.noninteractive.bg_fill = BG_SUBTLE;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD_ALT;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.rounding = Rounding::same(6.0);

    visuals.widgets.inactive.bg_fill = BG_CARD;
    visuals.widgets.inactive.weak_bg_fill = BG_SUBTLE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_INPUT);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.rounding = Rounding::same(6.0);

    visuals.widgets.hovered.bg_fill = BG_CARD_ALT;
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xE2, 0xE8, 0xF0);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.rounding = Rounding::same(6.0);

    visuals.widgets.active.bg_fill = ACCENT_SOFT;
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(0xBA, 0xE6, 0xFD);
    visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, ACCENT_HOVER);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, ACCENT_HOVER);
    visuals.widgets.active.rounding = Rounding::same(6.0);

    visuals.widgets.open.bg_fill = ACCENT_SOFT;
    visuals.widgets.open.weak_bg_fill = ACCENT_SOFT;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, ACCENT_HOVER);
    visuals.widgets.open.rounding = Rounding::same(6.0);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(6.0, 6.0);
    style.spacing.button_padding = Vec2::new(8.0, 4.0);
    style.spacing.window_margin = Margin::same(10.0);
    style.spacing.interact_size = Vec2::new(26.0, 24.0);
    ctx.set_style(style);
}

pub fn section_card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(10.0, 8.0))
}

pub fn editor_card_frame(is_output: bool, active_focus: bool) -> egui::Frame {
    let fill = if is_output { BG_CARD_ALT } else { BG_CARD };
    let stroke = if active_focus {
        Stroke::new(1.4_f32, ACCENT)
    } else {
        Stroke::new(1.0_f32, BORDER_INPUT)
    };
    egui::Frame::none()
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(8.0, 6.0))
}

pub fn primary_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(label.to_string())
            .color(Color32::WHITE)
            .strong(),
    )
    .fill(ACCENT)
    .stroke(Stroke::new(1.0_f32, ACCENT_HOVER))
    .rounding(Rounding::same(6.0))
}

pub fn status_color(status: &str) -> Color32 {
    if status.contains("dự phòng") || status.contains("Cooldown") {
        STATUS_WARN
    } else if status.contains('✓') {
        STATUS_OK
    } else if status.starts_with("Lỗi") {
        STATUS_ERR
    } else if status.starts_with("Đang") || status.starts_with("Chờ ngừng") {
        STATUS_BUSY
    } else {
        TEXT_MUTED
    }
}

/// Draws a crisp AI magic-wand + sparkles vector icon for the Vietnamese rewrite button.
pub fn draw_rewrite_wand_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let r = rect.shrink(2.5);
    let w = r.width();
    let h = r.height();

    // Diagonal magic wand shaft from bottom-left to upper-center
    let p0 = Pos2::new(r.left() + w * 0.14, r.bottom() - h * 0.12);
    let p1 = Pos2::new(r.left() + w * 0.64, r.top() + h * 0.38);
    painter.line_segment([p0, p1], Stroke::new(2.0_f32, color));

    // Bright tip highlight dot
    painter.circle_filled(p1, 1.5, color);

    // 4-point primary AI sparkle at top-right
    let c1 = Pos2::new(r.right() - w * 0.22, r.top() + h * 0.24);
    let arm1 = w * 0.22;
    painter.line_segment(
        [Pos2::new(c1.x - arm1, c1.y), Pos2::new(c1.x + arm1, c1.y)],
        Stroke::new(1.4_f32, color),
    );
    painter.line_segment(
        [Pos2::new(c1.x, c1.y - arm1), Pos2::new(c1.x, c1.y + arm1)],
        Stroke::new(1.4_f32, color),
    );

    // Smaller secondary sparkle at upper-left
    let c2 = Pos2::new(r.left() + w * 0.28, r.top() + h * 0.22);
    let arm2 = w * 0.13;
    painter.line_segment(
        [Pos2::new(c2.x - arm2, c2.y), Pos2::new(c2.x + arm2, c2.y)],
        Stroke::new(1.2_f32, color),
    );
    painter.line_segment(
        [Pos2::new(c2.x, c2.y - arm2), Pos2::new(c2.x, c2.y + arm2)],
        Stroke::new(1.2_f32, color),
    );
}

/// Draws a crisp vector microphone icon for the toolbar Voice-to-App toggle button.
pub fn draw_mic_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let r = rect.shrink(2.0);
    let cx = r.center().x;
    let w = r.width();
    let h = r.height();

    // Capsule body of microphone
    let cap_w = (w * 0.34).max(4.5);
    let cap_h = (h * 0.50).max(6.5);
    let cap_top = r.top() + h * 0.06;
    let cap_rect = Rect::from_min_size(
        Pos2::new(cx - cap_w * 0.5, cap_top),
        Vec2::new(cap_w, cap_h),
    );
    painter.rect_filled(cap_rect, Rounding::same(cap_w * 0.5), color);

    // U-shaped cradle arc around lower half of capsule
    let arc_cy = cap_top + cap_h * 0.62;
    let arc_rx = cap_w * 0.88;
    let arc_ry = h * 0.27;
    let mut arc_pts = Vec::with_capacity(13);
    for i in 0..=12 {
        let theta = std::f32::consts::PI * (i as f32 / 12.0); // 0 -> PI (right down through bottom to left)
        let x = cx + arc_rx * theta.cos();
        let y = arc_cy + arc_ry * theta.sin();
        arc_pts.push(Pos2::new(x, y));
    }
    painter.add(egui::Shape::line(arc_pts, Stroke::new(1.5_f32, color)));

    // Stem and base stand
    let arc_bottom = arc_cy + arc_ry;
    let base_y = r.bottom() - h * 0.06;
    painter.line_segment(
        [Pos2::new(cx, arc_bottom), Pos2::new(cx, base_y)],
        Stroke::new(1.5_f32, color),
    );
    let base_half = (w * 0.24).max(3.5);
    painter.line_segment(
        [Pos2::new(cx - base_half, base_y), Pos2::new(cx + base_half, base_y)],
        Stroke::new(1.5_f32, color),
    );
}
