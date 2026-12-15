use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin,
    RichText, Stroke, TextStyle, Ui, Vec2,
};

pub const BG: Color32 = Color32::from_rgb(7, 13, 24);
pub const SIDEBAR: Color32 = Color32::from_rgb(9, 18, 32);
pub const CARD: Color32 = Color32::from_rgb(15, 26, 43);
pub const CARD_ALT: Color32 = Color32::from_rgb(12, 22, 38);
pub const INPUT: Color32 = Color32::from_rgb(8, 17, 31);
pub const BORDER: Color32 = Color32::from_rgb(29, 45, 69);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(47, 69, 104);
pub const TEXT: Color32 = Color32::from_rgb(233, 240, 251);
pub const SOFT_TEXT: Color32 = Color32::from_rgb(191, 207, 232);
pub const MUTED: Color32 = Color32::from_rgb(139, 154, 179);
pub const FAINT: Color32 = Color32::from_rgb(96, 112, 138);
pub const ACCENT: Color32 = Color32::from_rgb(76, 139, 255);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(31, 58, 108);
pub const TEAL: Color32 = Color32::from_rgb(45, 212, 191);
pub const TEAL_SOFT: Color32 = Color32::from_rgb(16, 58, 57);
pub const GREEN: Color32 = Color32::from_rgb(52, 211, 153);
pub const GREEN_SOFT: Color32 = Color32::from_rgb(15, 55, 44);
pub const AMBER: Color32 = Color32::from_rgb(251, 191, 36);
pub const AMBER_SOFT: Color32 = Color32::from_rgb(60, 44, 14);
pub const RED: Color32 = Color32::from_rgb(248, 113, 113);
pub const RED_SOFT: Color32 = Color32::from_rgb(61, 24, 30);

pub fn configure(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "cjk_fallback".to_owned(),
        FontData::from_static(include_bytes!("../assets/DroidSansFallbackFull.ttf")).into(),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("cjk_fallback".to_owned());
    }
    ctx.set_fonts(fonts);

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = CARD;
    visuals.extreme_bg_color = INPUT;
    visuals.faint_bg_color = CARD_ALT;
    visuals.override_text_color = Some(TEXT);
    visuals.hyperlink_color = ACCENT;
    visuals.selection.bg_fill = ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.popup_shadow = egui::Shadow::NONE;
    visuals.window_shadow = egui::Shadow::NONE;

    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.bg_fill = CARD_ALT;
    visuals.widgets.inactive.weak_bg_fill = CARD_ALT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, MUTED);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(22, 38, 63);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(22, 38, 63);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.active.bg_fill = ACCENT_SOFT;
    visuals.widgets.active.weak_bg_fill = ACCENT_SOFT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.open.bg_fill = CARD_ALT;
    visuals.widgets.open.weak_bg_fill = CARD_ALT;
    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.spacing.item_spacing = Vec2::new(10.0, 10.0);
        style.spacing.button_padding = Vec2::new(14.0, 9.0);
        style.spacing.interact_size.y = 32.0;
        style.spacing.scroll.floating_width = 3.0;
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.handle_min_length = 24.0;
        style.interaction.selectable_labels = false;
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(26.0));
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(15.0));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.5));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(12.0));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(13.5));
    });
}

pub fn card() -> Frame {
    Frame::NONE
        .fill(CARD)
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::symmetric(22, 20))
        .stroke(Stroke::new(1.0_f32, BORDER))
}

pub fn inner_card() -> Frame {
    Frame::NONE
        .fill(CARD_ALT)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 12))
        .stroke(Stroke::new(1.0_f32, BORDER))
}

pub fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(text)
            .color(Color32::WHITE)
            .size(14.5)
            .strong(),
    )
    .fill(ACCENT)
    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(104, 158, 255)))
    .corner_radius(10)
    .min_size(Vec2::new(0.0, 38.0))
}

pub fn secondary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(TEXT).size(14.0))
        .fill(Color32::from_rgb(19, 33, 54))
        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
        .corner_radius(10)
        .min_size(Vec2::new(0.0, 36.0))
}

pub fn ghost_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(MUTED).size(13.0))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .corner_radius(8)
        .min_size(Vec2::new(0.0, 30.0))
}

pub fn danger_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(RED).size(13.5))
        .fill(RED_SOFT)
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(92, 36, 43)))
        .corner_radius(10)
        .min_size(Vec2::new(0.0, 36.0))
}

pub fn chip(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::symmetric(10, 4))
        .stroke(Stroke::new(1.0_f32, fg.gamma_multiply(0.25)))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(fg).strong());
        });
}

pub fn field(ui: &mut Ui, value: &mut String, hint: &str) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(RichText::new(hint).color(FAINT))
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(12, 10))
            .font(TextStyle::Body),
    )
}

pub fn field_sized(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> egui::Response {
    ui.add_sized(
        [width, 38.0],
        egui::TextEdit::singleline(value)
            .hint_text(RichText::new(hint).color(FAINT))
            .desired_width(width)
            .margin(Margin::symmetric(12, 10))
            .font(TextStyle::Body),
    )
}

pub fn password_field(ui: &mut Ui, value: &mut String, hint: &str) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(RichText::new(hint).color(FAINT))
            .password(true)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(12, 10))
            .font(TextStyle::Body),
    )
}

pub fn section_label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(FAINT).strong());
}

pub fn divider(ui: &mut Ui) {
    ui.add_space(2.0);
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, BORDER);
    ui.add_space(2.0);
}

pub fn pill_dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, color);
}
