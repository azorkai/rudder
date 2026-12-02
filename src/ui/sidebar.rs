//! Left navigation: resource kinds grouped like Lens/Freelens, plus custom resources.

use egui::{Color32, RichText, Sense, TextStyle, pos2, vec2};

use super::icons::{self, Icon};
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
        .exact_size(204.0)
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
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let mut next: Option<View> = None;
                        nav_item(
                            ui,
                            &app.view,
                            View::Overview,
                            Icon::Overview,
                            "Overview",
                            None,
                            &mut next,
                        );
                        for (title, kinds) in GROUPS {
                            section(ui, title);
                            for plural in *kinds {
                                let Some(k) = builtin(plural) else { continue };
                                nav_item(
                                    ui,
                                    &app.view,
                                    View::Kind(k.clone()),
                                    icons::for_kind(plural),
                                    &k.title(),
                                    None,
                                    &mut next,
                                );
                            }
                        }
                        section(ui, "Port forwards");
                        let badge = (!app.forwards.is_empty()).then_some(app.forwards.len());
                        nav_item(
                            ui,
                            &app.view,
                            View::Forwards,
                            Icon::Forwards,
                            "Port forwards",
                            badge,
                            &mut next,
                        );
                        if !app.crds.is_empty() {
                            section(ui, "Custom resources");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.crd_filter)
                                    .hint_text("Find a kind")
                                    .margin(egui::Margin::symmetric(8, 5))
                                    .desired_width(f32::INFINITY),
                            );
                            ui.add_space(3.0);
                            let f = app.crd_filter.to_lowercase();
                            let matching = app.crds.iter().filter(|k| {
                                f.is_empty()
                                    || k.kind.to_lowercase().contains(&f)
                                    || k.group.contains(&f)
                            });
                            for (shown, k) in matching.enumerate() {
                                if shown >= 60 && f.is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new("type to search the rest")
                                            .small()
                                            .color(pal.muted),
                                    );
                                    break;
                                }
                                nav_item(
                                    ui,
                                    &app.view,
                                    View::Kind(k.clone()),
                                    Icon::Custom,
                                    &k.kind,
                                    None,
                                    &mut next,
                                )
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
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(
            RichText::new(title.to_uppercase())
                .size(10.5)
                .strong()
                .color(p(ui).muted),
        );
    });
    ui.add_space(3.0);
}

/// One left-aligned navigation row: icon, label and an optional count badge. The active row gets
/// a tinted fill, an accent bar on its left edge and accent-colored icon and text.
fn nav_item(
    ui: &mut egui::Ui,
    current: &View,
    view: View,
    icon: Icon,
    label: &str,
    badge: Option<usize>,
    next: &mut Option<View>,
) -> egui::Response {
    let pal = p(ui);
    let active = *current == view;
    let enabled = ui.is_enabled();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 6.0, pal.accent.linear_multiply(0.16));
        let bar = egui::Rect::from_min_max(
            pos2(rect.left(), rect.top() + 6.0),
            pos2(rect.left() + 3.0, rect.bottom() - 6.0),
        );
        painter.rect_filled(bar, 1.5, pal.accent);
    } else if r.hovered() && enabled {
        painter.rect_filled(rect, 6.0, pal.hover);
    }
    let dim = |c: Color32| if enabled { c } else { c.linear_multiply(0.5) };
    let (icon_color, text_color) = if active {
        (pal.accent, pal.accent)
    } else if r.hovered() {
        (pal.text, pal.text)
    } else {
        (pal.muted, pal.text)
    };
    icons::paint(
        painter,
        pos2(rect.left() + 19.0, rect.center().y),
        16.0,
        icon,
        dim(icon_color),
    );
    let font = TextStyle::Body.resolve(ui.style());
    let right_pad = if badge.is_some() { 38.0 } else { 8.0 };
    let max_w = (rect.width() - 36.0 - right_pad).max(20.0);
    let mut job =
        egui::text::LayoutJob::simple_singleline(label.to_string(), font, dim(text_color));
    job.wrap.max_width = max_w;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(rect.left() + 36.0, rect.center().y - galley.size().y / 2.0),
        galley,
        dim(text_color),
    );
    if let Some(n) = badge {
        let font = TextStyle::Small.resolve(ui.style());
        let g = painter.layout_no_wrap(n.to_string(), font, dim(pal.accent));
        let w = (g.size().x + 12.0).max(20.0);
        let pill = egui::Rect::from_center_size(
            pos2(rect.right() - 8.0 - w / 2.0, rect.center().y),
            vec2(w, 17.0),
        );
        painter.rect_filled(pill, 8.5, pal.accent.linear_multiply(0.2));
        painter.galley(
            pos2(
                pill.center().x - g.size().x / 2.0,
                pill.center().y - g.size().y / 2.0,
            ),
            g,
            dim(pal.accent),
        );
    }
    if r.clicked() {
        *next = Some(view);
    }
    r
}
