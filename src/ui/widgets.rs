//! Small reusable pieces.

use egui::{Color32, RichText};

use super::icons::{self, Icon};
use super::theme::{Pal, p, tone_color};
use crate::columns::Tone;

pub fn empty_state(ui: &mut egui::Ui, title: &str, body: &str, button: Option<&str>) -> bool {
    let pal = p(ui);
    let mut clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.28).max(30.0));
        ui.label(RichText::new(title).size(20.0).strong());
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(body).color(pal.muted)).wrap());
        if let Some(b) = button {
            ui.add_space(10.0);
            clicked = ui.button(b).clicked();
        }
    });
    clicked
}

/// A friendly error card with a retry button; `true` when the button was pressed.
pub fn error_state(ui: &mut egui::Ui, title: &str, detail: &str, button: &str) -> bool {
    let pal = p(ui);
    let mut clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.22).max(24.0));
        egui::Frame::new()
            .fill(pal.card)
            .stroke(egui::Stroke::new(1.0, pal.bad.linear_multiply(0.7)))
            .corner_radius(8.0)
            .inner_margin(egui::Margin::same(18))
            .show(ui, |ui| {
                ui.set_max_width(640.0);
                ui.label(RichText::new(title).size(18.0).strong().color(pal.bad));
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(RichText::new(detail).color(pal.text))
                        .wrap()
                        .selectable(true),
                );
                ui.add_space(10.0);
                clicked = ui.button(button).clicked();
            });
    });
    clicked
}

pub fn chip(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.linear_multiply(0.16))
        .stroke(egui::Stroke::new(1.0, color.linear_multiply(0.5)))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().color(color));
        });
}

pub fn tone_chip(ui: &mut egui::Ui, text: &str, tone: Tone) {
    let pal = p(ui);
    chip(ui, text, tone_color(tone, &pal).unwrap_or(pal.muted));
}

pub fn heading(ui: &mut egui::Ui, text: &str) {
    let pal = p(ui);
    ui.add_space(8.0);
    ui.label(
        RichText::new(text.to_uppercase())
            .small()
            .strong()
            .color(pal.muted),
    );
    ui.add_space(2.0);
}

pub fn tone_text(text: &str, tone: Tone, pal: &Pal) -> RichText {
    let t = RichText::new(text);
    match tone_color(tone, pal) {
        Some(c) => t.color(c),
        None => t,
    }
}

/// `key  value` rows in a two-column grid.
pub fn facts(ui: &mut egui::Ui, id: &str, rows: &[(String, String)]) {
    let pal = p(ui);
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for (k, v) in rows {
                ui.label(RichText::new(k).color(pal.muted));
                ui.add(egui::Label::new(v.as_str()).wrap().selectable(true));
                ui.end_row();
            }
        });
}

pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let pal = p(ui);
    egui::Frame::new()
        .fill(pal.card)
        .stroke(egui::Stroke::new(1.0, pal.line))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::same(12))
        .show(ui, add)
        .inner
}

pub fn mono(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).monospace()
}

pub fn copy_button(ui: &mut egui::Ui, text: &str) {
    if ui
        .small_button("copy")
        .on_hover_text("Copy to clipboard")
        .clicked()
    {
        ui.ctx().copy_text(text.to_string());
    }
}

/// A square, frameless icon button that gets a soft fill on hover.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, tip: &str) -> egui::Response {
    let pal = p(ui);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(rect, 6.0, pal.hover);
    }
    let color = if resp.hovered() { pal.text } else { pal.muted };
    icons::paint(ui.painter(), rect.center(), 15.0, icon, color);
    resp.on_hover_text(tip)
}

/// Width of a status badge whose text is `text_w` wide.
pub fn badge_width(text_w: f32) -> f32 {
    text_w + 6.0 + 6.0 + 20.0
}

/// A rounded status pill with a leading dot, e.g. `* Running`.
pub fn status_badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let size = egui::vec2(badge_width(galley.size().x), 19.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 9.5, color.linear_multiply(0.15));
    painter.circle_filled(egui::pos2(rect.left() + 10.0, rect.center().y), 3.0, color);
    let pos = egui::pos2(rect.left() + 20.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(pos, galley, color);
}

/// A tab with an accent underline when active.
pub fn tab(ui: &mut egui::Ui, active: bool, label: &str) -> egui::Response {
    let pal = p(ui);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let color = if active { pal.text } else { pal.muted };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, color);
    let size = egui::vec2(galley.size().x + 20.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let color = if active || resp.hovered() {
        pal.text
    } else {
        pal.muted
    };
    let pos = egui::pos2(
        rect.center().x - galley.size().x / 2.0,
        rect.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(pos, galley, color);
    if active {
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 6.0, rect.bottom() - 2.0),
            egui::pos2(rect.right() - 6.0, rect.bottom()),
        );
        ui.painter().rect_filled(bar, 1.0, pal.accent);
    }
    resp
}
