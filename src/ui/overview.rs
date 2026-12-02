//! Cluster overview: health at a glance, node usage, problem pods, recent warnings.

use egui::{Color32, RichText};

use super::theme::{Pal, p};
use super::widgets::{self, card, chip};
use crate::app::App;
use crate::columns::{self, Tone, s};
use crate::kinds::builtin;
use crate::quantity::{fmt_bytes, fmt_cpu, parse_bytes, parse_cpu_milli};
use crate::timefmt::{human_duration, parse_rfc3339};

struct Stat {
    value: String,
    label: &'static str,
    color: Option<Color32>,
    sub: String,
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let pal = p(ui);
    let nodes_kind = builtin("nodes").expect("builtin");
    let pods_kind = builtin("pods").expect("builtin");
    let events_kind = builtin("events").expect("builtin");

    // ---- numbers
    let (mut ready_nodes, mut total_nodes, mut cordoned) = (0, 0, 0);
    if let Some(t) = app.table(&nodes_kind) {
        for r in t.rows.values() {
            total_nodes += 1;
            if r.cells.get(1).is_some_and(|c| c.text.starts_with("Ready")) {
                ready_nodes += 1;
            }
            if r.cells
                .get(1)
                .is_some_and(|c| c.text.contains("SchedulingDisabled"))
            {
                cordoned += 1;
            }
        }
    }
    let (mut total_pods, mut healthy, mut progress, mut failing, mut done) = (0, 0, 0, 0, 0);
    if let Some(t) = app.table(&pods_kind) {
        for r in t.rows.values() {
            total_pods += 1;
            match r.cells.get(3).map(|c| c.tone) {
                Some(Tone::Ok) => healthy += 1,
                Some(Tone::Bad) => failing += 1,
                Some(Tone::Muted) => done += 1,
                _ => progress += 1,
            }
        }
    }
    let problems = app
        .problem_pods()
        .into_iter()
        .map(|r| {
            (
                r.ns.clone(),
                r.name.clone(),
                r.cells.get(3).map(|c| c.text.clone()).unwrap_or_default(),
                r.cells.get(4).map(|c| c.text.clone()).unwrap_or_default(),
                r.tone,
            )
        })
        .collect::<Vec<_>>();
    let ns_count = app.namespace_names().len();
    let loaded = app.table(&pods_kind).is_some_and(|t| t.loaded);

    let stats = [
        Stat {
            value: format!("{ready_nodes}/{total_nodes}"),
            label: "nodes ready",
            color: Some(if total_nodes > 0 && ready_nodes == total_nodes {
                pal.ok
            } else {
                pal.bad
            }),
            sub: if cordoned > 0 {
                format!("{cordoned} cordoned")
            } else {
                "all schedulable".into()
            },
        },
        Stat {
            value: total_pods.to_string(),
            label: "pods",
            color: None,
            sub: format!("{healthy} running, {done} completed"),
        },
        Stat {
            value: failing.to_string(),
            label: "failing pods",
            color: Some(if failing == 0 { pal.ok } else { pal.bad }),
            sub: format!("{progress} starting or pending"),
        },
        Stat {
            value: ns_count.to_string(),
            label: "namespaces",
            color: None,
            sub: app
                .namespace
                .clone()
                .unwrap_or_else(|| "showing all".into()),
        },
    ];

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(10.0);
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(16, 0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(app.context.clone().unwrap_or_default())
                                .size(22.0)
                                .strong(),
                        );
                        if !app.info.version.is_empty() {
                            chip(ui, &format!("Kubernetes {}", app.info.version), pal.info);
                        }
                        if !app.info.platform.is_empty() {
                            chip(ui, &app.info.platform, pal.muted);
                        }
                    });
                    ui.label(RichText::new(&app.info.server).color(pal.muted));
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        for st in &stats {
                            card(ui, |ui| {
                                ui.set_width(190.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    let mut v = RichText::new(&st.value).size(30.0).strong();
                                    if let Some(c) = st.color {
                                        v = v.color(c);
                                    }
                                    ui.label(v);
                                    ui.label(RichText::new(st.label).strong());
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&st.sub).small().color(pal.muted),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        }
                    });
                    ui.add_space(14.0);

                    // ---- nodes
                    widgets::heading(ui, "Nodes");
                    nodes_block(app, ui, &pal);
                    ui.add_space(10.0);

                    // ---- problem pods
                    widgets::heading(
                        ui,
                        &format!("Pods that need attention ({})", problems.len()),
                    );
                    if !loaded {
                        ui.label(RichText::new("Loading pods ...").color(pal.muted));
                    } else if problems.is_empty() {
                        ui.label(
                            RichText::new(
                                "No problem pods. Everything that should run is running.",
                            )
                            .color(pal.ok),
                        );
                    }
                    let mut open: Option<(String, String)> = None;
                    for (ns, name, status, restarts, tone) in problems.iter().take(12) {
                        ui.horizontal(|ui| {
                            let c = super::theme::tone_color(*tone, &pal).unwrap_or(pal.warn);
                            chip(ui, status, c);
                            if ui
                                .link(RichText::new(format!("{ns}/{name}")).monospace())
                                .clicked()
                            {
                                open = Some((ns.clone(), name.clone()));
                            }
                            if restarts != "0" && !restarts.is_empty() {
                                ui.label(
                                    RichText::new(format!("{restarts} restarts"))
                                        .small()
                                        .color(pal.muted),
                                );
                            }
                        });
                    }
                    if problems.len() > 12 {
                        ui.label(
                            RichText::new(format!(
                                "... and {} more (open Pods and sort by Status)",
                                problems.len() - 12
                            ))
                            .small()
                            .color(pal.muted),
                        );
                    }
                    if let Some((ns, name)) = open {
                        app.open_object(&pods_kind, &ns, &name);
                    }
                    ui.add_space(10.0);

                    // ---- warnings
                    widgets::heading(ui, "Recent warnings");
                    warnings(app, ui, &pal, &events_kind);
                    ui.add_space(20.0);
                });
        });
}

fn nodes_block(app: &App, ui: &mut egui::Ui, pal: &Pal) {
    let kind = builtin("nodes").expect("builtin");
    let Some(table) = app.table(&kind) else {
        ui.label(RichText::new("Loading nodes ...").color(pal.muted));
        return;
    };
    let mut rows: Vec<_> = table.rows.values().collect();
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    egui::Grid::new("overview_nodes")
        .num_columns(6)
        .spacing([18.0, 6.0])
        .show(ui, |ui| {
            for r in rows {
                let status = r.cells.get(1).cloned().unwrap_or_default();
                ui.label(RichText::new(&r.name).strong());
                ui.label(columns_text(&status.text, status.tone, pal));
                ui.label(
                    RichText::new(r.cells.get(2).map(|c| c.text.as_str()).unwrap_or(""))
                        .color(pal.muted),
                );
                ui.label(
                    RichText::new(r.cells.get(3).map(|c| c.text.as_str()).unwrap_or(""))
                        .color(pal.muted),
                );
                let usage = app.metrics.nodes.get(&r.name).copied();
                let cap_cpu = parse_cpu_milli(s(&r.obj, "status.allocatable.cpu")).unwrap_or(0.0);
                let cap_mem = parse_bytes(s(&r.obj, "status.allocatable.memory")).unwrap_or(0.0);
                match (usage, app.metrics.usable()) {
                    (Some(u), true) => {
                        usage_bar(ui, "CPU", u.cpu_milli, cap_cpu, &fmt_cpu(u.cpu_milli), pal);
                        usage_bar(
                            ui,
                            "MEM",
                            u.mem_bytes,
                            cap_mem,
                            &fmt_bytes(u.mem_bytes),
                            pal,
                        );
                    }
                    _ => {
                        ui.label("");
                        ui.label("");
                    }
                }
                ui.end_row();
            }
        });
}

fn columns_text(text: &str, tone: Tone, pal: &Pal) -> RichText {
    widgets::tone_text(text, tone, pal)
}

fn usage_bar(ui: &mut egui::Ui, label: &str, used: f64, cap: f64, text: &str, pal: &Pal) {
    let frac = if cap > 0.0 {
        (used / cap).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let color = if frac > 0.9 {
        pal.bad
    } else if frac > 0.75 {
        pal.warn
    } else {
        pal.accent
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).small().color(pal.muted));
        ui.add(
            egui::ProgressBar::new(frac)
                .desired_width(110.0)
                .desired_height(10.0)
                .fill(color),
        );
        ui.label(RichText::new(text).small().monospace());
    });
}

fn warnings(app: &App, ui: &mut egui::Ui, pal: &Pal, kind: &crate::kinds::KindRef) {
    let Some(table) = app.table(kind) else {
        ui.label(RichText::new("Loading events ...").color(pal.muted));
        return;
    };
    let mut ev: Vec<_> = table
        .rows
        .values()
        .filter(|r| s(&r.obj, "type") == "Warning")
        .collect();
    ev.sort_by_key(|r| {
        std::cmp::Reverse(
            columns::created(&r.obj)
                .unwrap_or(0)
                .max(parse_rfc3339(s(&r.obj, "lastTimestamp")).unwrap_or(0)),
        )
    });
    if ev.is_empty() {
        ui.label(RichText::new("No warning events.").color(pal.ok));
        return;
    }
    for r in ev.into_iter().take(8) {
        let last = parse_rfc3339(s(&r.obj, "lastTimestamp"))
            .or_else(|| columns::created(&r.obj))
            .unwrap_or(0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(human_duration(app.now - last))
                    .small()
                    .color(pal.muted),
            );
            chip(ui, s(&r.obj, "reason"), pal.warn);
            ui.label(
                RichText::new(format!(
                    "{}/{}",
                    s(&r.obj, "involvedObject.kind").to_lowercase(),
                    s(&r.obj, "involvedObject.name")
                ))
                .monospace(),
            );
            ui.label(
                RichText::new(r.cells.get(4).map(|c| c.text.as_str()).unwrap_or(""))
                    .color(pal.muted),
            );
        });
    }
}
