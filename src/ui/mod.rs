//! egui views. `root` draws one frame; every cluster interaction goes through `App`.

mod detail;
mod dialogs;
mod forwards;
mod logs;
mod overview;
mod sidebar;
mod table;
mod terminal;
pub mod theme;
mod widgets;
mod yaml;

use egui::{Align, Key, Layout, Modifiers, RichText};

use crate::app::{App, Conn, Modal, View};
use theme::p;

pub fn root(app: &mut App, ui: &mut egui::Ui) {
    handle_keys(app, ui);
    top_bar(app, ui);
    status_bar(app, ui);
    sidebar::show(app, ui);
    app.refresh_queries();
    if app.selected.is_some() && matches!(app.view, View::Kind(_)) {
        detail::panel(app, ui);
    }
    let pal = p(ui);
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(pal.bg))
        .show(ui, |ui| central(app, ui));
    dialogs::show(app, ui);
    toasts(app, ui);
}

fn central(app: &mut App, ui: &mut egui::Ui) {
    match app.conn.clone() {
        Conn::Idle => {
            widgets::empty_state(ui, "No cluster selected", &no_cluster_hint(app), None);
        }
        Conn::Connecting(ctx) => {
            ui.centered_and_justified(|ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Connecting to {ctx} ..."));
                });
            });
        }
        Conn::Failed(err) => {
            if widgets::error_state(ui, "Could not reach the cluster", &err, "Retry") {
                app.reconnect();
            }
        }
        Conn::Connected => match app.view.clone() {
            View::Overview => overview::show(app, ui),
            View::Kind(kind) => table::show(app, ui, &kind),
            View::Forwards => forwards::show(app, ui),
        },
    }
}

fn no_cluster_hint(app: &App) -> String {
    if app.kc.contexts.is_empty() {
        let mut s = String::from(
            "No contexts found. rudder reads the standard kubeconfig (KUBECONFIG, or ~/.kube/config) and never writes to it.",
        );
        for w in &app.kc.warnings {
            s.push_str(&format!("\n{w}"));
        }
        s
    } else {
        "Pick a context in the top bar.".into()
    }
}

// ---------------------------------------------------------------- top bar

fn top_bar(app: &mut App, ui: &mut egui::Ui) {
    let pal = p(ui);
    egui::Panel::top("top_bar")
        .frame(
            egui::Frame::new()
                .fill(pal.panel)
                .inner_margin(egui::Margin::symmetric(12, 7)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("rudder")
                        .size(18.0)
                        .strong()
                        .color(pal.accent),
                );
                ui.add_space(10.0);
                context_picker(app, ui);
                namespace_picker(app, ui);
                ui.add_space(6.0);
                filter_box(app, ui);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let icon = if app.dark() { "Light" } else { "Dark" };
                    if ui.button(icon).on_hover_text("Switch theme").clicked() {
                        app.toggle_theme();
                    }
                    if ui
                        .button("Ctrl+K")
                        .on_hover_text("Command palette: jump to any resource kind")
                        .clicked()
                    {
                        app.modal = Some(Modal::Palette {
                            input: String::new(),
                            selected: 0,
                        });
                    }
                    if ui.button("?").on_hover_text("Keyboard shortcuts").clicked() {
                        app.modal = Some(Modal::Help);
                    }
                });
            });
        });
}

fn context_picker(app: &mut App, ui: &mut egui::Ui) {
    let current = app.context.clone().unwrap_or_else(|| "no context".into());
    let mut pick = None;
    egui::ComboBox::from_id_salt("ctx_picker")
        .selected_text(RichText::new(format!("ctx: {current}")).strong())
        .width(200.0)
        .show_ui(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.ctx_filter)
                    .hint_text("filter")
                    .desired_width(220.0),
            );
            let f = app.ctx_filter.to_lowercase();
            for c in app
                .kc
                .contexts
                .iter()
                .filter(|c| f.is_empty() || c.name.to_lowercase().contains(&f))
            {
                let sel = app.context.as_deref() == Some(c.name.as_str());
                let r = ui
                    .selectable_label(sel, &c.name)
                    .on_hover_text(format!("{}\n{}", c.cluster, c.server));
                if r.clicked() {
                    pick = Some(c.name.clone());
                }
            }
            if app.kc.contexts.is_empty() {
                ui.label(RichText::new("no contexts in kubeconfig").color(p(ui).muted));
            }
        });
    if let Some(c) = pick {
        app.connect(&c);
    }
}

fn namespace_picker(app: &mut App, ui: &mut egui::Ui) {
    let text = match &app.namespace {
        Some(n) => format!("ns: {n}"),
        None => "ns: all".to_string(),
    };
    let names = app.namespace_names();
    let mut pick: Option<Option<String>> = None;
    ui.add_enabled_ui(app.conn == Conn::Connected, |ui| {
        egui::ComboBox::from_id_salt("ns_picker")
            .selected_text(RichText::new(text).strong())
            .width(170.0)
            .show_ui(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.ns_filter)
                        .hint_text("filter")
                        .desired_width(190.0),
                );
                let f = app.ns_filter.to_lowercase();
                if f.is_empty()
                    && ui
                        .selectable_label(app.namespace.is_none(), "All namespaces")
                        .clicked()
                {
                    pick = Some(None);
                }
                for n in names
                    .iter()
                    .filter(|n| f.is_empty() || n.to_lowercase().contains(&f))
                {
                    if ui
                        .selectable_label(app.namespace.as_deref() == Some(n.as_str()), n)
                        .clicked()
                    {
                        pick = Some(Some(n.clone()));
                    }
                }
            });
    });
    if let Some(ns) = pick {
        app.set_namespace(ns);
    }
}

pub const FILTER_ID: &str = "rudder_filter";

fn filter_box(app: &mut App, ui: &mut egui::Ui) {
    let id = egui::Id::unique(FILTER_ID);
    let resp = ui.add(
        egui::TextEdit::singleline(&mut app.filter)
            .id(id)
            .hint_text("Filter   (press / to focus, !term excludes, key=value matches labels)")
            .desired_width(430.0),
    );
    if app.focus_filter {
        resp.request_focus();
        app.focus_filter = false;
    }
    if !app.filter.is_empty() && ui.small_button("x").on_hover_text("Clear filter").clicked() {
        app.filter.clear();
    }
}

// ---------------------------------------------------------------- status bar

fn status_bar(app: &mut App, ui: &mut egui::Ui) {
    let pal = p(ui);
    egui::Panel::bottom("status_bar")
        .frame(
            egui::Frame::new()
                .fill(pal.panel)
                .inner_margin(egui::Margin::symmetric(12, 4)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot, text) = match &app.conn {
                    Conn::Connected => (pal.ok, format!("Connected  {}", app.info.server)),
                    Conn::Connecting(c) => (pal.warn, format!("Connecting to {c}")),
                    Conn::Failed(_) => (pal.bad, "Disconnected".to_string()),
                    Conn::Idle => (pal.muted, "No cluster".to_string()),
                };
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, dot);
                ui.label(RichText::new(text).small().color(pal.muted));
                if !app.info.version.is_empty() {
                    ui.label(
                        RichText::new(format!("Kubernetes {}", app.info.version))
                            .small()
                            .color(pal.muted),
                    );
                }
                if app.demo {
                    ui.label(RichText::new("DEMO DATA").small().strong().color(pal.warn));
                }
                if let View::Kind(k) = &app.view {
                    let total = app.table(k).map(|t| t.len()).unwrap_or(0);
                    let shown = app.visible_rows(k).len();
                    let t = if shown == total {
                        format!("{total} {}", k.plural)
                    } else {
                        format!("{shown} of {total} {}", k.plural)
                    };
                    ui.label(RichText::new(t).small().color(pal.muted));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(b) = crate::sysinfo::working_set_bytes()
                        && matches!(
                            app.conn,
                            Conn::Connected | Conn::Idle | Conn::Failed(_) | Conn::Connecting(_)
                        )
                        && app.show_memory
                    {
                        ui.label(
                            RichText::new(format!("RAM {:.0} MB", b as f64 / 1_048_576.0))
                                .small()
                                .color(pal.muted),
                        )
                        .on_hover_text("Memory used by rudder itself (working set)");
                    }
                    if !app.metrics.usable()
                        && app.conn == Conn::Connected
                        && app.metrics.available == Some(false)
                    {
                        ui.label(
                            RichText::new("metrics-server not available")
                                .small()
                                .color(pal.muted),
                        );
                    }
                });
            });
        });
}

// ---------------------------------------------------------------- toasts

fn toasts(app: &mut App, ui: &mut egui::Ui) {
    if app.toasts.is_empty() {
        return;
    }
    let pal = p(ui);
    let ctx = ui.ctx().clone();
    egui::Area::new(egui::Id::unique("toasts"))
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .order(egui::Order::Foreground)
        .show(&ctx, |ui| {
            ui.set_max_width(420.0);
            let mut dismiss = None;
            for (i, t) in app.toasts.iter().enumerate().rev().take(4) {
                let edge = if t.error { pal.bad } else { pal.ok };
                egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(egui::Stroke::new(1.0, edge))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(&t.text).color(if t.error {
                                pal.bad
                            } else {
                                pal.text
                            }));
                            if ui.small_button("x").clicked() {
                                dismiss = Some(i);
                            }
                        });
                    });
                ui.add_space(4.0);
            }
            if let Some(i) = dismiss {
                app.toasts.remove(i);
            }
        });
}

// ---------------------------------------------------------------- keys

fn handle_keys(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    // A modal owns the keyboard; the shell tab owns it too (keys go to the remote terminal).
    if let Some(m) = &app.modal {
        if ctx.input(|i| i.key_pressed(Key::Escape)) && !matches!(m, Modal::Palette { .. }) {
            app.modal = None;
        }
        return;
    }
    let typing = ctx.egui_wants_keyboard_input();
    let (slash, esc, down, up, k_palette, help, reload) = ctx.input(|i| {
        (
            i.key_pressed(Key::Slash) && !i.modifiers.shift && !i.modifiers.command,
            i.key_pressed(Key::Escape),
            i.key_pressed(Key::ArrowDown)
                || (i.key_pressed(Key::J) && i.modifiers == Modifiers::NONE),
            i.key_pressed(Key::ArrowUp)
                || (i.key_pressed(Key::K) && i.modifiers == Modifiers::NONE),
            i.key_pressed(Key::K) && i.modifiers.command,
            i.key_pressed(Key::Questionmark) || (i.key_pressed(Key::Slash) && i.modifiers.shift),
            i.key_pressed(Key::R) && i.modifiers.command,
        )
    });
    if k_palette {
        app.modal = Some(Modal::Palette {
            input: String::new(),
            selected: 0,
        });
        return;
    }
    if reload {
        app.reconnect();
        return;
    }
    if typing {
        if esc {
            ctx.memory_mut(|m| m.stop_text_input());
            if !app.filter.is_empty() {
                app.filter.clear();
            }
        }
        return;
    }
    if slash {
        app.focus_filter = true;
    } else if help {
        app.modal = Some(Modal::Help);
    } else if esc {
        if !app.filter.is_empty() {
            app.filter.clear();
        } else if app.selected.is_some() {
            app.deselect();
        }
    } else if down {
        app.move_selection(1);
    } else if up {
        app.move_selection(-1);
    }
}
