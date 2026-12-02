//! Left navigation: resource kinds grouped like Lens/Freelens, plus custom resources.

use egui::RichText;

use super::theme::p;
use crate::app::{App, Conn, View};
use crate::kinds::builtin;

const GROUPS: &[(&str, &[&str])] = &[
    ("Cluster", &["nodes", "namespaces", "events"]),
    (
        "Workloads",
        &[
            "pods",
            "deployments",
            "statefulsets",
            "daemonsets",
            "replicasets",
            "jobs",
            "cronjobs",
        ],
    ),
    ("Network", &["services", "ingresses"]),
    (
        "Config and storage",
        &[
            "configmaps",
            "secrets",
            "persistentvolumeclaims",
            "persistentvolumes",
        ],
    ),
];

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let pal = p(ui);
    egui::Panel::left("sidebar")
        .resizable(false)
        .exact_size(196.0)
        .frame(
            egui::Frame::new()
                .fill(pal.panel)
                .inner_margin(egui::Margin::symmetric(8, 8)),
        )
        .show(ui, |ui| {
            let enabled = app.conn == Conn::Connected;
            ui.add_enabled_ui(enabled, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut next: Option<View> = None;
                        nav_item(ui, &app.view, View::Overview, "Overview", &mut next);
                        for (title, kinds) in GROUPS {
                            section(ui, title);
                            for plural in *kinds {
                                let Some(k) = builtin(plural) else { continue };
                                nav_item(
                                    ui,
                                    &app.view,
                                    View::Kind(k.clone()),
                                    &k.title(),
                                    &mut next,
                                );
                            }
                        }
                        section(ui, "Port forwards");
                        let label = if app.forwards.is_empty() {
                            "Port forwards".to_string()
                        } else {
                            format!("Port forwards ({})", app.forwards.len())
                        };
                        nav_item(ui, &app.view, View::Forwards, &label, &mut next);
                        if !app.crds.is_empty() {
                            section(ui, "Custom resources");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.crd_filter)
                                    .hint_text("find a kind")
                                    .desired_width(f32::INFINITY),
                            );
                            let f = app.crd_filter.to_lowercase();
                            let matching = app.crds.iter().filter(|k| {
                                f.is_empty()
                                    || k.kind.to_lowercase().contains(&f)
                                    || k.group.contains(&f)
                            });
                            for (shown, k) in matching.enumerate() {
                                if shown >= 60 && f.is_empty() {
                                    ui.label(
                                        RichText::new("type to search the rest")
                                            .small()
                                            .color(pal.muted),
                                    );
                                    break;
                                }
                                nav_item(ui, &app.view, View::Kind(k.clone()), &k.kind, &mut next)
                                    .on_hover_text(format!("{} ({})", k.kind, k.group));
                            }
                        }
                        if let Some(v) = next {
                            app.set_view(v);
                        }
                    });
            });
        });
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(
        RichText::new(title.to_uppercase())
            .size(10.5)
            .strong()
            .color(p(ui).muted),
    );
    ui.add_space(2.0);
}

fn nav_item(
    ui: &mut egui::Ui,
    current: &View,
    view: View,
    label: &str,
    next: &mut Option<View>,
) -> egui::Response {
    let pal = p(ui);
    let active = *current == view;
    let text = if active {
        RichText::new(label).strong().color(pal.accent)
    } else {
        RichText::new(label)
    };
    let r = ui.add_sized(
        [ui.available_width(), 24.0],
        egui::Button::selectable(active, text).frame_when_inactive(false),
    );
    if r.clicked() {
        *next = Some(view);
    }
    r
}
