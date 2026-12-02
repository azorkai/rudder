//! Logs tab: container select, follow, previous container, timestamps, search.

use egui::{Color32, RichText, TextStyle};

use super::theme::{Pal, p};
use crate::app::App;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let pal = p(ui);
    if app.detail.logs.is_none() {
        if ui.button("Open logs").clicked() {
            app.open_logs(None, false, false);
        }
        return;
    }
    let mut reopen: Option<(Option<String>, bool, bool)> = None;
    {
        let lv = app.detail.logs.as_mut().expect("checked");
        ui.horizontal_wrapped(|ui| {
            if lv.containers.len() > 1 {
                let mut cur = lv.spec.container.clone();
                egui::ComboBox::from_id_salt("log_container")
                    .selected_text(&cur)
                    .show_ui(ui, |ui| {
                        for c in &lv.containers {
                            ui.selectable_value(&mut cur, c.clone(), c);
                        }
                    });
                if cur != lv.spec.container {
                    reopen = Some((Some(cur), lv.spec.previous, lv.spec.timestamps));
                }
            } else {
                ui.label(RichText::new(&lv.spec.container).strong());
            }
            let mut prev = lv.spec.previous;
            if ui
                .checkbox(&mut prev, "Previous")
                .on_hover_text("Logs of the last terminated instance of the container")
                .changed()
            {
                reopen = Some((None, prev, lv.spec.timestamps));
            }
            let mut ts = lv.spec.timestamps;
            if ui.checkbox(&mut ts, "Timestamps").changed() {
                reopen = Some((None, lv.spec.previous, ts));
            }
            ui.checkbox(&mut lv.follow, "Follow");
            if ui.button("Clear").clicked() {
                lv.buffer.clear();
            }
            if ui
                .button("Copy")
                .on_hover_text("Copy the shown lines")
                .clicked()
            {
                let text = if lv.search.is_empty() || !lv.only_matches {
                    lv.buffer.text()
                } else {
                    lv.buffer
                        .matching(&lv.search)
                        .into_iter()
                        .filter_map(|i| lv.buffer.get(i))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                ui.ctx().copy_text(text);
            }
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut lv.search)
                    .hint_text("Search in logs")
                    .desired_width(220.0),
            );
            ui.checkbox(&mut lv.only_matches, "Only matching lines");
            let n = if lv.search.is_empty() {
                0
            } else {
                lv.buffer.matching(&lv.search).len()
            };
            if !lv.search.is_empty() {
                ui.label(
                    RichText::new(format!("{n} matches"))
                        .small()
                        .color(pal.muted),
                );
            }
        });
        ui.horizontal(|ui| {
            let mut status = format!("{} lines", lv.buffer.len());
            if lv.buffer.dropped > 0 {
                status.push_str(&format!(
                    ", {} older lines dropped (memory cap)",
                    lv.buffer.dropped
                ));
            }
            ui.label(RichText::new(status).small().color(pal.muted));
            match &lv.ended {
                Some(None) => ui.label(RichText::new("stream ended").small().color(pal.muted)),
                Some(Some(e)) => ui.label(
                    RichText::new(crate::errors::headline(e))
                        .small()
                        .color(pal.bad),
                ),
                None if lv.spec.follow => ui.label(RichText::new("live").small().color(pal.ok)),
                None => ui.label(RichText::new("loading").small().color(pal.muted)),
            };
        });
        if let Some(Some(e)) = &lv.ended
            && lv.buffer.is_empty()
        {
            egui::Frame::new()
                .fill(pal.bad.linear_multiply(0.14))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(e).color(pal.bad))
                            .wrap()
                            .selectable(true),
                    );
                });
        }
        ui.add_space(2.0);
        body(ui, lv, &pal);
    }
    if let Some((c, prev, ts)) = reopen {
        app.open_logs(c, prev, ts);
    }
}

fn body(ui: &mut egui::Ui, lv: &mut crate::app::LogView, pal: &Pal) {
    let font = TextStyle::Monospace.resolve(ui.style());
    let row_h = ui.fonts_mut(|f| f.row_height(&font)) + 1.0;
    let needle = lv.search.to_lowercase();
    let idx: Option<Vec<usize>> = if lv.only_matches && !needle.is_empty() {
        Some(lv.buffer.matching(&lv.search))
    } else {
        None
    };
    let total = idx
        .as_ref()
        .map(Vec::len)
        .unwrap_or_else(|| lv.buffer.len());
    egui::Frame::new()
        .fill(pal.code_bg)
        .corner_radius(6.0)
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .stick_to_bottom(lv.follow)
                .show_rows(ui, row_h, total, |ui, range| {
                    for r in range {
                        let i = idx.as_ref().map(|v| v[r]).unwrap_or(r);
                        let Some(line) = lv.buffer.get(i) else {
                            continue;
                        };
                        let hit = !needle.is_empty() && line.to_lowercase().contains(&needle);
                        let mut t = RichText::new(line)
                            .font(font.clone())
                            .color(level_color(line, pal));
                        if hit {
                            t = t.background_color(pal.warn.linear_multiply(0.28));
                        }
                        ui.add(egui::Label::new(t).extend().selectable(true));
                    }
                });
        });
}

fn level_color(line: &str, pal: &Pal) -> Color32 {
    // Look at the first part of the line only: a message may mention "error" anywhere.
    let head: String = line.chars().take(60).collect::<String>().to_uppercase();
    if head.contains("ERROR") || head.contains("FATAL") || head.contains("PANIC") {
        pal.bad
    } else if head.contains("WARN") {
        pal.warn
    } else if head.contains("DEBUG") || head.contains("TRACE") {
        pal.muted
    } else {
        pal.text
    }
}
