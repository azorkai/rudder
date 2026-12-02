//! Small reusable pieces.

use egui::{Color32, RichText};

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
