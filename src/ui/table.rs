//! The live resource table.

use egui::{Align, Layout, RichText, Sense};
use egui_extras::{Column as XCol, TableBuilder};

use super::theme::{p, tone_color};
use super::widgets;
use crate::app::App;
use crate::columns::{self, ColKind};
use crate::kinds::KindRef;
use crate::store::{Sort, display_cell};
use crate::timefmt::human_duration;

pub fn show(app: &mut App, ui: &mut egui::Ui, kind: &KindRef) {
    let pal = p(ui);
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(kind.title()).size(18.0).strong());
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
            .inner_margin(egui::Margin::symmetric(14, 6))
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

    let mut builder = TableBuilder::new(ui)
        .striped(true)
        .resizable(true)
        .sense(Sense::click())
        .cell_layout(Layout::left_to_right(Align::Center))
        .min_scrolled_height(0.0);
    for (n, &i) in visible.iter().enumerate() {
        let last = n + 1 == visible.len();
        let w = cols[i].width;
        builder = builder.column(if last {
            XCol::remainder().at_least(w.min(80.0)).clip(true)
        } else {
            XCol::initial(w).at_least(36.0).clip(true)
        });
    }
    builder
        .header(26.0, |mut header| {
            for &i in &visible {
                header.col(|ui| {
                    let arrow = if sort.col == i {
                        if sort.desc { " v" } else { " ^" }
                    } else {
                        ""
                    };
                    let text = RichText::new(format!("{}{arrow}", cols[i].title))
                        .strong()
                        .color(if sort.col == i { pal.accent } else { pal.muted });
                    if ui
                        .add(egui::Label::new(text).sense(Sense::click()))
                        .on_hover_text("Click to sort")
                        .clicked()
                    {
                        new_sort = Some(if sort.col == i {
                            Sort {
                                col: i,
                                desc: !sort.desc,
                            }
                        } else {
                            Sort {
                                col: i,
                                desc: false,
                            }
                        });
                    }
                });
            }
        })
        .body(|body| {
            body.rows(24.0, rows.len(), |mut row| {
                let r = rows[row.index()];
                row.set_selected(selected.as_deref() == Some(r.key.as_str()));
                for &i in &visible {
                    let cell = display_cell(kind, &cols, r, &app.metrics, i);
                    row.col(|ui| {
                        let text = if cell.age {
                            human_duration(now + cell.num.unwrap_or(0.0) as i64)
                        } else {
                            cell.text.clone()
                        };
                        let mut rt = RichText::new(text);
                        if cols[i].kind == ColKind::Name {
                            rt = rt.strong();
                            if let Some(c) = tone_color(r.tone, &pal) {
                                rt = rt.color(c);
                            }
                        } else if let Some(c) = tone_color(cell.tone, &pal) {
                            rt = rt.color(c);
                        }
                        ui.add(egui::Label::new(rt).truncate());
                    });
                }
                if row.response().clicked() {
                    clicked = Some(r.key.clone());
                }
            });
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
