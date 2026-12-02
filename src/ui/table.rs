//! The live resource table.

use egui::{Align, Color32, FontId, Layout, RichText, Sense, TextStyle};
use egui_extras::{Column as XCol, TableBuilder};

use super::theme::{Pal, p, tone_color};
use super::widgets;
use crate::app::App;
use crate::columns::{self, Cell, ColKind, Column};
use crate::kinds::KindRef;
use crate::store::{Metrics, Row, Sort, display_cell};
use crate::timefmt::human_duration;

const ROW_H: f32 = 30.0;
const HEADER_H: f32 = 32.0;
/// Room next to a header title for the sort triangle.
const SORT_ROOM: f32 = 16.0;

pub fn show(app: &mut App, ui: &mut egui::Ui, kind: &KindRef) {
    let pal = p(ui);
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 18,
            right: 18,
            top: 14,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(kind.title()).size(20.0).strong());
                if kind.custom {
                    widgets::chip(ui, &kind.group, pal.info);
                }
                if kind.namespaced && app.namespace.is_none() {
                    ui.label(RichText::new("all namespaces").color(pal.muted));
                } else if let Some(n) = &app.namespace
                    && kind.namespaced
                {
                    ui.label(RichText::new(format!("namespace {n}")).color(pal.muted));
                }
            });
        });

    let Some(table) = app.table(kind) else {
        loading(ui);
        return;
    };
    if !table.loaded {
        if let Some(e) = table.error.clone() {
            if widgets::error_state(
                ui,
                &format!("Cannot list {}", kind.title().to_lowercase()),
                &e,
                "Retry",
            ) {
                app.reconnect();
            }
        } else {
            loading(ui);
        }
        return;
    }
    if let Some(e) = table.error.clone() {
        egui::Frame::new()
            .fill(pal.bad.linear_multiply(0.14))
            .inner_margin(egui::Margin::symmetric(18, 6))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Watch interrupted, retrying: {}",
                        crate::errors::headline(&e)
                    ))
                    .color(pal.bad),
                );
            });
    }

    let cols = columns::columns(kind);
    let visible: Vec<usize> = (0..cols.len())
        .filter(|&i| match cols[i].kind {
            ColKind::Namespace => app.namespace.is_none(),
            ColKind::Cpu | ColKind::Mem => app.metrics.usable(),
            _ => true,
        })
        .collect();
    let sort = app.sort_for(kind);
    let rows = app.visible_rows(kind);
    if rows.is_empty() {
        let (title, body) = if app.filter.is_empty() {
            (
                format!("No {} here", kind.title().to_lowercase()),
                "Nothing to show in this namespace.".to_string(),
            )
        } else {
            (
                "Nothing matches the filter".to_string(),
                format!("Filter: {}", app.filter),
            )
        };
        widgets::empty_state(ui, &title, &body, None);
        app.visible_keys.clear();
        return;
    }
    let keys: Vec<String> = rows.iter().map(|r| r.key.clone()).collect();
    let now = app.now;
    let selected = app
        .selected
        .as_ref()
        .filter(|s| &s.kind == kind)
        .map(|s| s.key.clone());
    let mut clicked: Option<String> = None;
    let mut new_sort: Option<Sort> = None;

    // Column widths follow the content. When they do not fit next to the detail panel the whole
    // table scrolls sideways instead of cutting the right-hand columns off.
    let mut widths = fit_widths(ui, kind, &cols, &visible, &rows, &app.metrics, now);
    let margin = ui.visuals().table.cell_margin.sum().x + 1.0;
    let side_pad = 18.0;
    let avail = ui.available_width() - side_pad * 2.0;
    let needed: f32 = widths.iter().map(|w| w + margin).sum();
    let scrolls = needed > avail;
    if !scrolls && let Some(last) = widths.last_mut() {
        *last += avail - needed - 1.0;
    }

    let mut draw = |ui: &mut egui::Ui| {
        let mut builder = TableBuilder::new(ui)
            .striped(false)
            .resizable(false)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .min_scrolled_height(0.0);
        for &w in &widths {
            builder = builder.column(XCol::exact(w).clip(true));
        }
        builder
            .header(HEADER_H, |mut header| {
                for &i in &visible {
                    header.col(|ui| {
                        let sorted = (sort.col == i).then_some(sort.desc);
                        if header_cell(ui, &cols[i].title, sorted, &pal).clicked() {
                            new_sort = Some(Sort {
                                col: i,
                                desc: sort.col == i && !sort.desc,
                            });
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(ROW_H, rows.len(), |mut row| {
                    let r = rows[row.index()];
                    row.set_selected(selected.as_deref() == Some(r.key.as_str()));
                    for &i in &visible {
                        let cell = display_cell(kind, &cols, r, &app.metrics, i);
                        row.col(|ui| body_cell(ui, &cols[i], &cell, now, &pal));
                    }
                    if row.response().clicked() {
                        clicked = Some(r.key.clone());
                    }
                });
            });
    };
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(side_pad as i8, 0))
        .show(ui, |ui| {
            if scrolls {
                egui::ScrollArea::horizontal()
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .show(ui, |ui| {
                        ui.set_width(needed);
                        draw(ui);
                    });
            } else {
                draw(ui);
            }
        });

    app.visible_keys = keys;
    if let Some(s) = new_sort {
        app.sorts.insert(kind.id(), s);
    }
    if let Some(k) = clicked {
        app.select(kind, &k);
    }
}

fn loading(ui: &mut egui::Ui) {
    ui.add_space(30.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        ui.spinner();
        ui.label("Loading ...");
    });
}

fn is_status(col: &Column) -> bool {
    col.title == "Status"
}

fn cell_text(cell: &Cell, now: i64) -> String {
    if cell.age {
        human_duration(now + cell.num.unwrap_or(0.0) as i64)
    } else {
        cell.text.clone()
    }
}

fn text_width(ui: &egui::Ui, text: &str, font: &FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE)
        .size()
        .x
}

/// Content width of every visible column (header and the first rows), clamped to a sane range.
fn fit_widths(
    ui: &egui::Ui,
    kind: &KindRef,
    cols: &[Column],
    visible: &[usize],
    rows: &[&Row],
    metrics: &Metrics,
    now: i64,
) -> Vec<f32> {
    let body = TextStyle::Body.resolve(ui.style());
    let small = TextStyle::Small.resolve(ui.style());
    visible
        .iter()
        .map(|&i| {
            let col = &cols[i];
            let mut w = text_width(ui, &col.title.to_uppercase(), &small) + SORT_ROOM;
            for r in rows.iter().take(300) {
                let cell = display_cell(kind, cols, r, metrics, i);
                let text = cell_text(&cell, now);
                let cw = if is_status(col) {
                    widgets::badge_width(text_width(ui, &text, &small))
                } else {
                    text_width(ui, &text, &body)
                };
                w = w.max(cw);
            }
            let max = if col.kind == ColKind::Name {
                380.0
            } else {
                300.0
            };
            w.clamp(44.0, max).ceil() + 2.0
        })
        .collect()
}

fn header_cell(ui: &mut egui::Ui, title: &str, sorted: Option<bool>, pal: &Pal) -> egui::Response {
    let color = if sorted.is_some() {
        pal.accent
    } else {
        pal.muted
    };
    let r = ui
        .add(
            egui::Label::new(
                RichText::new(title.to_uppercase())
                    .small()
                    .strong()
                    .color(color),
            )
            .sense(Sense::click()),
        )
        .on_hover_text("Click to sort");
    if let Some(desc) = sorted {
        let c = egui::pos2(r.rect.right() + 8.0, r.rect.center().y);
        let (a, b) = if desc { (-1.0, 1.0) } else { (1.0, -1.0) };
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                c + egui::vec2(-3.5, a * 2.0),
                c + egui::vec2(3.5, a * 2.0),
                c + egui::vec2(0.0, b * 2.0),
            ],
            color,
            egui::Stroke::NONE,
        ));
    }
    r
}

fn body_cell(ui: &mut egui::Ui, col: &Column, cell: &Cell, now: i64, pal: &Pal) {
    let text = cell_text(cell, now);
    if is_status(col) {
        let color = tone_color(cell.tone, pal).unwrap_or(pal.muted);
        widgets::status_badge(ui, &text, color);
        return;
    }
    let mut rt = RichText::new(text);
    if col.kind == ColKind::Name {
        rt = rt.strong();
    } else if let Some(c) = tone_color(cell.tone, pal) {
        rt = rt.color(c);
    }
    ui.add(egui::Label::new(rt).truncate());
}
