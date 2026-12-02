//! The right-hand detail panel: summary, YAML, events, logs and shell of the selected object.

use egui::{Align, Layout, RichText};
use serde_json::Value;

use super::icons::Icon;
use super::theme::{Pal, p, tone_color};
use super::widgets::{self, card, chip, copy_button, facts, heading, mono, tone_chip};
use crate::app::{App, DetailTab};
use crate::columns::{self, Tone, s};
use crate::kinds::KindRef;
use crate::summary::{self, MASK};
use crate::timefmt::{human_duration, parse_rfc3339};

pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    let pal = p(ui);
    egui::Panel::right("detail")
        .resizable(true)
        .default_size(500.0)
        .size_range(380.0..=1100.0)
        .frame(
            egui::Frame::new()
                .fill(pal.panel)
                .inner_margin(egui::Margin::symmetric(16, 12)),
        )
        .show(ui, |ui| {
            let Some(sel) = app.selected.clone() else {
                return;
            };
            let Some(row) = app.selected_row().cloned() else {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&sel.key).strong());
                    if ui.button("Close").clicked() {
                        app.deselect();
                    }
                });
                ui.add_space(8.0);
                ui.label(
                    RichText::new("This object no longer exists (or is not in the loaded list).")
                        .color(pal.muted),
                );
                return;
            };
            header(app, ui, &sel.kind, &row, &pal);
            tabs(app, ui, &sel.kind, &pal);
            ui.add_space(2.0);
            match app.detail.tab {
                DetailTab::Summary => {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| summary_tab(app, ui, &sel.kind, &row, &pal));
                }
                DetailTab::Yaml => super::yaml::show(app, ui, &sel.kind, &row),
                DetailTab::Events => {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| events_tab(app, ui, &pal));
                }
                DetailTab::Logs => super::logs::show(app, ui),
                DetailTab::Shell => super::terminal::show(app, ui),
            }
        });
}

fn header(app: &mut App, ui: &mut egui::Ui, kind: &KindRef, row: &crate::store::Row, pal: &Pal) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        chip(ui, &kind.kind, pal.accent);
        // Leave room for the close button on the right.
        let w = (ui.available_width() - 36.0).max(40.0);
        ui.allocate_ui_with_layout(
            egui::vec2(w, 24.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(RichText::new(&row.name).size(17.0).strong())
                        .truncate()
                        .selectable(true),
                );
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::icon_button(ui, Icon::Close, "Close (Esc)").clicked() {
                app.deselect();
            }
        });
    });
    if !row.ns.is_empty() {
        ui.label(
            RichText::new(format!("namespace {}", row.ns))
                .small()
                .color(pal.muted),
        );
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        let plural = kind.plural.as_str();
        let core = !kind.custom;
        if core && matches!(plural, "deployments" | "statefulsets") && ui.button("Scale").clicked()
        {
            app.ask_scale();
        }
        if core
            && matches!(plural, "deployments" | "statefulsets" | "daemonsets")
            && ui.button("Restart").clicked()
        {
            app.ask_restart();
        }
        if core && plural == "nodes" {
            let cordoned = columns::at(&row.obj, "spec.unschedulable").as_bool() == Some(true);
            if ui
                .button(if cordoned { "Uncordon" } else { "Cordon" })
                .clicked()
            {
                app.ask_cordon(!cordoned);
            }
        }
        if core
            && plural == "cronjobs"
            && ui
                .button("Run now")
                .on_hover_text("Create a Job from this CronJob")
                .clicked()
        {
            app.ask_trigger();
        }
        if core && matches!(plural, "pods" | "services") && ui.button("Port forward").clicked() {
            app.ask_forward();
        }
        let del = egui::Button::new(RichText::new("Delete").color(pal.bad))
            .stroke(egui::Stroke::new(1.0, pal.bad.linear_multiply(0.5)));
        if ui.add(del).clicked() {
            app.ask_delete();
        }
    });
    ui.add_space(6.0);
}

fn tabs(app: &mut App, ui: &mut egui::Ui, kind: &KindRef, pal: &Pal) {
    let is_pod = !kind.custom && kind.plural == "pods";
    let mut set = None;
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut tab = |ui: &mut egui::Ui, t: DetailTab, label: &str| {
            if widgets::tab(ui, app.detail.tab == t, label).clicked() {
                set = Some(t);
            }
        };
        tab(ui, DetailTab::Summary, "Summary");
        tab(ui, DetailTab::Yaml, "YAML");
        tab(ui, DetailTab::Events, "Events");
        if is_pod {
            tab(ui, DetailTab::Logs, "Logs");
            tab(ui, DetailTab::Shell, "Shell");
        }
    });
    // Hairline under the whole tab row; the active tab's accent bar sits on top of it.
    let y = row.response.rect.bottom() - 0.5;
    let x = row.response.rect.x_range();
    let full = ui.available_rect_before_wrap().x_range();
    ui.painter().hline(
        x.min..=full.max.max(x.max),
        y,
        egui::Stroke::new(1.0, pal.line),
    );
    if let Some(t) = set {
        app.detail.tab = t;
        if t == DetailTab::Logs && app.detail.logs.is_none() {
            app.open_logs(None, false, false);
        }
    }
}

// ---------------------------------------------------------------- summary

fn summary_tab(
    app: &mut App,
    ui: &mut egui::Ui,
    kind: &KindRef,
    row: &crate::store::Row,
    pal: &Pal,
) {
    let sm = summary::summarize(kind, &row.obj, app.now);
    ui.add_space(4.0);
    facts(ui, "facts", &sm.facts);

    if !sm.containers.is_empty() {
        heading(ui, "Containers");
        for c in &sm.containers {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&c.name).strong());
                    if c.init {
                        chip(ui, "init", pal.muted);
                    }
                    tone_chip(ui, &c.state, c.tone);
                    if c.restarts > 0 {
                        ui.label(
                            RichText::new(format!("{} restarts", c.restarts))
                                .small()
                                .color(if c.restarts > 5 { pal.warn } else { pal.muted }),
                        );
                    }
                });
                ui.label(RichText::new(&c.image).monospace().small().color(pal.muted));
                if !c.ports.is_empty() {
                    ui.label(RichText::new(c.ports.join("  ")).small().color(pal.muted));
                }
            });
            ui.add_space(3.0);
        }
    }

    if !sm.conditions.is_empty() {
        heading(ui, "Conditions");
        egui::Grid::new("conds")
            .num_columns(4)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                for c in &sm.conditions {
                    ui.label(&c.kind);
                    let good =
                        matches!(c.status.as_str(), "True") != is_negative_condition(&c.kind);
                    tone_chip(ui, &c.status, if good { Tone::Ok } else { Tone::Bad });
                    ui.label(RichText::new(&c.since).small().color(pal.muted));
                    ui.add(
                        egui::Label::new(
                            RichText::new(if c.message.is_empty() {
                                &c.reason
                            } else {
                                &c.message
                            })
                            .small()
                            .color(pal.muted),
                        )
                        .wrap(),
                    );
                    ui.end_row();
                }
            });
    }

    if !sm.owners.is_empty() {
        heading(ui, "Owned by");
        for o in &sm.owners {
            let target = app.kind_for_owner(&o.api_version, &o.kind);
            ui.horizontal(|ui| {
                chip(ui, &o.kind, pal.info);
                match target {
                    Some(k) => {
                        if ui.link(&o.name).clicked() {
                            app.open_object(&k, &row.ns, &o.name);
                        }
                    }
                    None => {
                        ui.label(&o.name);
                    }
                }
            });
        }
    }

    if !kind.custom && kind.plural == "secrets" {
        secret_data(app, ui, row, pal);
    }

    related_pods(app, ui, kind, pal);
    recent_events(app, ui, pal);

    if !sm.labels.is_empty() {
        heading(ui, "Labels");
        ui.horizontal_wrapped(|ui| {
            for (k, v) in &sm.labels {
                chip(ui, &format!("{k}={v}"), pal.muted);
            }
        });
    }
    if !sm.annotations.is_empty() {
        egui::CollapsingHeader::new(
            RichText::new(format!("ANNOTATIONS ({})", sm.annotations.len()))
                .small()
                .strong()
                .color(pal.muted),
        )
        .id_salt("annotations")
        .show(ui, |ui| {
            for (k, v) in &sm.annotations {
                ui.label(RichText::new(k).small().color(pal.muted));
                let v = if v.len() > 400 {
                    format!(
                        "{}...",
                        &v[..v.char_indices().nth(400).map(|(i, _)| i).unwrap_or(v.len())]
                    )
                } else {
                    v.clone()
                };
                ui.add(egui::Label::new(mono(v).small()).wrap().selectable(true));
            }
        });
    }
    ui.add_space(20.0);
}

fn is_negative_condition(kind: &str) -> bool {
    matches!(
        kind,
        "MemoryPressure"
            | "DiskPressure"
            | "PIDPressure"
            | "NetworkUnavailable"
            | "ReplicaFailure"
            | "Failed"
            | "Stalled"
            | "Suspended"
    )
}

fn secret_data(app: &mut App, ui: &mut egui::Ui, row: &crate::store::Row, pal: &Pal) {
    let entries = summary::secret_entries(&row.obj);
    heading(ui, &format!("Data ({})", entries.len()));
    if entries.is_empty() {
        ui.label(RichText::new("This secret has no data.").color(pal.muted));
        return;
    }
    ui.label(
        RichText::new("Values stay masked until you reveal them. Nothing is written to disk.")
            .small()
            .color(pal.muted),
    );
    for e in entries {
        let shown = app.detail.revealed.contains(&e.key);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&e.key).strong());
                ui.label(
                    RichText::new(format!("{} bytes", e.bytes))
                        .small()
                        .color(pal.muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(if shown { "Hide" } else { "Reveal" }).clicked() {
                        if shown {
                            app.detail.revealed.remove(&e.key);
                        } else {
                            app.detail.revealed.insert(e.key.clone());
                        }
                    }
                    if shown && let Some(t) = &e.text {
                        copy_button(ui, t);
                    }
                });
            });
            let text = if !shown {
                MASK.to_string()
            } else {
                e.text
                    .clone()
                    .unwrap_or_else(|| "(binary data, not valid UTF-8)".into())
            };
            ui.add(egui::Label::new(mono(text)).wrap().selectable(shown));
        });
        ui.add_space(3.0);
    }
}

fn related_pods(app: &mut App, ui: &mut egui::Ui, kind: &KindRef, pal: &Pal) {
    if kind.custom
        || !matches!(
            kind.plural.as_str(),
            "deployments"
                | "statefulsets"
                | "daemonsets"
                | "replicasets"
                | "jobs"
                | "services"
                | "nodes"
        )
    {
        return;
    }
    heading(ui, &format!("Pods ({})", app.detail.pods.items.len()));
    if app.detail.pods.loading && app.detail.pods.items.is_empty() {
        ui.label(RichText::new("Loading ...").color(pal.muted));
    } else if let Some(e) = &app.detail.pods.error {
        ui.label(RichText::new(crate::errors::headline(e)).color(pal.bad));
    } else if app.detail.pods.items.is_empty() {
        ui.label(RichText::new("No pods.").color(pal.muted));
    }
    let pods = builtin_pods();
    let mut open: Option<(String, String)> = None;
    for v in app.detail.pods.items.iter().take(30) {
        let st = columns::pod_status(v);
        ui.horizontal(|ui| {
            tone_chip(ui, &st.text, st.tone);
            if ui
                .link(RichText::new(columns::obj_name(v)).monospace())
                .clicked()
            {
                open = Some((
                    columns::obj_ns(v).to_string(),
                    columns::obj_name(v).to_string(),
                ));
            }
            ui.label(
                RichText::new(format!("{}/{}", st.ready, st.total))
                    .small()
                    .color(pal.muted),
            );
        });
    }
    if let Some((ns, name)) = open {
        app.open_object(&pods, &ns, &name);
    }
}

fn builtin_pods() -> KindRef {
    crate::kinds::builtin("pods").expect("builtin")
}

fn event_time(v: &Value) -> i64 {
    [
        s(v, "lastTimestamp"),
        s(v, "eventTime"),
        s(v, "series.lastObservedTime"),
        s(v, "firstTimestamp"),
        s(v, "metadata.creationTimestamp"),
    ]
    .iter()
    .find_map(|t| parse_rfc3339(t))
    .unwrap_or(0)
}

fn sorted_events(items: &[Value]) -> Vec<&Value> {
    let mut v: Vec<&Value> = items.iter().collect();
    v.sort_by_key(|e| std::cmp::Reverse(event_time(e)));
    v
}

fn recent_events(app: &App, ui: &mut egui::Ui, pal: &Pal) {
    let q = &app.detail.events;
    heading(ui, "Recent events");
    if q.loading && q.items.is_empty() {
        ui.label(RichText::new("Loading ...").color(pal.muted));
        return;
    }
    if let Some(e) = &q.error {
        ui.label(RichText::new(crate::errors::headline(e)).color(pal.bad));
        return;
    }
    if q.items.is_empty() {
        ui.label(RichText::new("No events (they expire after about an hour).").color(pal.muted));
        return;
    }
    for e in sorted_events(&q.items).into_iter().take(5) {
        event_line(ui, e, app.now, pal);
    }
}

fn event_line(ui: &mut egui::Ui, e: &Value, now: i64, pal: &Pal) {
    let warn = s(e, "type") == "Warning";
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(human_duration(now - event_time(e)))
                .small()
                .color(pal.muted),
        );
        chip(ui, s(e, "reason"), if warn { pal.warn } else { pal.muted });
        let n = columns::n(e, "count");
        if n > 1 {
            ui.label(RichText::new(format!("x{n}")).small().color(pal.muted));
        }
        let msg = if s(e, "message").is_empty() {
            s(e, "note")
        } else {
            s(e, "message")
        };
        ui.add(
            egui::Label::new(RichText::new(msg).color(if warn {
                tone_color(Tone::Warn, pal).unwrap_or(pal.text)
            } else {
                pal.text
            }))
            .wrap()
            .selectable(true),
        );
    });
}

fn events_tab(app: &mut App, ui: &mut egui::Ui, pal: &Pal) {
    ui.add_space(4.0);
    let q = &app.detail.events;
    if let Some(e) = &q.error {
        widgets::error_state(ui, "Cannot read events", e, "Reload");
        return;
    }
    if q.loading && q.items.is_empty() {
        ui.label(RichText::new("Loading ...").color(pal.muted));
        return;
    }
    if q.items.is_empty() {
        ui.label(
            RichText::new("No events for this object (the cluster keeps them for about an hour).")
                .color(pal.muted),
        );
        return;
    }
    for e in sorted_events(&q.items) {
        event_line(ui, e, app.now, pal);
        ui.separator();
    }
}
