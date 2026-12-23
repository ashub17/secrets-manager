//! Shared widgets, styling and small text helpers.

use eframe::egui::{
    self, Button, Color32, CornerRadius, FontId, Frame, Key, Margin, Response, RichText, Sense,
    Stroke, TextEdit, TextStyle, TextWrapMode, Theme, Ui, WidgetInfo, WidgetText, WidgetType, vec2,
};

use super::Secret;
use crate::date;
use crate::model::{Entry, Kind};

const FIELD_MARGIN: egui::Vec2 = vec2(8.0, 6.0);
/// Days before expiry at which items start to stand out.
const EXPIRY_NOTICE: i64 = 30;

/// A full-width, two-line list row. `warn` colors the second line.
pub fn row(ui: &mut Ui, selected: bool, title: &str, subtitle: &str, warn: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, enabled, selected, title)
    });

    let visuals = ui.style().interact_selectable(&response, selected);
    if selected || response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
    }
    let (title_color, subtitle_color) = if selected {
        (visuals.text_color(), visuals.text_color())
    } else if warn {
        (ui.visuals().strong_text_color(), ui.visuals().warn_fg_color)
    } else {
        (
            ui.visuals().strong_text_color(),
            ui.visuals().weak_text_color(),
        )
    };
    let width = rect.width() - 20.0;
    let line = |text: &str, style: TextStyle| {
        WidgetText::from(text).into_galley(ui, Some(TextWrapMode::Truncate), width, style)
    };
    let origin = rect.min + vec2(10.0, 5.0);
    ui.painter()
        .galley(origin, line(title, TextStyle::Body), title_color);
    ui.painter().galley(
        origin + vec2(0.0, 20.0),
        line(subtitle, TextStyle::Small),
        subtitle_color,
    );
    response
}

pub fn labelled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> Response) -> Response {
    let label = ui.label(label);
    let response = add(ui).labelled_by(label.id);
    ui.add_space(6.0);
    response
}

pub fn text_field(ui: &mut Ui, label: &str, hint: &str, text: &mut String) -> Response {
    labelled(ui, label, |ui| ui.add(single_line(text).hint_text(hint)))
}

pub fn secret_input(ui: &mut Ui, label: &str, text: &mut Secret) -> Response {
    labelled(ui, label, |ui| ui.add(single_line(text).password(true)))
}

pub fn single_line(text: &mut String) -> TextEdit<'_> {
    TextEdit::singleline(text)
        .margin(FIELD_MARGIN)
        .desired_width(f32::INFINITY)
}

pub fn multi_line(text: &mut String, rows: usize) -> TextEdit<'_> {
    TextEdit::multiline(text)
        .margin(FIELD_MARGIN)
        .desired_rows(rows)
        .desired_width(f32::INFINITY)
}

/// Whether Enter was just pressed in this field.
pub fn submitted(ui: &Ui, response: &Response) -> bool {
    response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

pub fn primary_button(ui: &Ui, text: &str) -> Button<'static> {
    let selection = ui.visuals().selection;
    Button::new(RichText::new(text).color(selection.stroke.color)).fill(selection.bg_fill)
}

pub fn danger_button(text: &str) -> Button<'static> {
    Button::new(RichText::new(text).color(Color32::WHITE)).fill(Color32::from_rgb(176, 42, 42))
}

pub fn panel_frame(ctx: &egui::Context) -> Frame {
    Frame::new()
        .fill(ctx.style().visuals.window_fill)
        .inner_margin(Margin::same(12))
}

pub fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Password => "Login",
        Kind::Secret => "Secret",
    }
}

pub fn secret_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Password => "Password",
        Kind::Secret => "Value",
    }
}

pub fn time_ago(seconds: u64) -> String {
    let (n, unit) = match seconds {
        0..60 => return "just now".into(),
        60..3_600 => (seconds / 60, "minute"),
        3_600..86_400 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{} ago", plural(n as usize, unit))
}

pub fn plural(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// Describes when an item expires, and whether that needs attention.
pub fn expiry(entry: &Entry) -> Option<(String, bool)> {
    let expires = entry.expires?;
    let left = expires - date::today();
    Some(match left {
        ..0 => (
            format!("Expired {} ago", plural(-left as usize, "day")),
            true,
        ),
        0 => ("Expires today".into(), true),
        1..=EXPIRY_NOTICE => (format!("Expires in {}", plural(left as usize, "day")), true),
        _ => (format!("Expires {}", date::format(expires)), false),
    })
}

pub fn apply_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::proportional(22.0)),
            (TextStyle::Body, FontId::proportional(14.5)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Monospace, FontId::monospace(14.0)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        let widgets = &mut style.visuals.widgets;
        for widget in [
            &mut widgets.noninteractive,
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
            &mut widgets.open,
        ] {
            widget.corner_radius = CornerRadius::same(6);
        }
    });
    ctx.style_mut_of(Theme::Dark, |style| {
        let visuals = &mut style.visuals;
        visuals.panel_fill = Color32::from_rgb(24, 27, 28);
        visuals.window_fill = Color32::from_rgb(31, 35, 36);
        visuals.widgets.noninteractive.fg_stroke.color = Color32::from_gray(205);
        visuals.weak_text_color = Some(Color32::from_gray(160));
        visuals.hyperlink_color = Color32::from_rgb(94, 200, 188);
        visuals.selection.bg_fill = Color32::from_rgb(20, 104, 98);
        visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    });
    ctx.style_mut_of(Theme::Light, |style| {
        let visuals = &mut style.visuals;
        visuals.panel_fill = Color32::WHITE;
        visuals.extreme_bg_color = Color32::from_rgb(226, 232, 231);
        visuals.window_fill = Color32::from_rgb(243, 246, 245);
        visuals.widgets.noninteractive.fg_stroke.color = Color32::from_gray(45);
        visuals.weak_text_color = Some(Color32::from_gray(95));
        visuals.warn_fg_color = Color32::from_rgb(158, 74, 0);
        visuals.hyperlink_color = Color32::from_rgb(15, 105, 98);
        visuals.selection.bg_fill = Color32::from_rgb(15, 105, 98);
        visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    });
}
