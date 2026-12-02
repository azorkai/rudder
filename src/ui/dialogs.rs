//! Modal dialogs: confirmations, scale, port-forward form, command palette, help.

use egui::{Key, RichText};

use super::theme::p;
use super::widgets::chip;
use crate::app::{App, Modal, View};
use crate::engine::{ForwardSpec, ForwardTarget};
use crate::kinds::{self, KindRef};
use crate::ops::Action;

enum Out {
    None,
    Close,
    Run(Action),
    Forward(ForwardSpec),
    Goto(Palette),
}

#[derive(Clone)]
enum Palette {
    Overview,
    Forwards,
    Kind(KindRef),
    Context(String),
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let Some(modal) = app.modal.take() else {
        return;
    };
    let ctx = ui.ctx().clone();
    let pal = p(ui);
    let mut modal = modal;
    let mut out = Out::None;
    let resp = egui::Modal::new(egui::Id::unique("rudder_modal")).show(&ctx, |ui| {
        ui.set_width(460.0);
        match &mut modal {
            Modal::Confirm(c) => {
                ui.heading(RichText::new(&c.title).strong());
                ui.add_space(6.0);
                ui.add(egui::Label::new(&c.body).wrap());
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let label = RichText::new(&c.button).strong().color(if c.danger {
                        pal.bad
                    } else {
                        pal.accent
                    });
                    if ui.button(label).clicked() {
                        out = Out::Run(c.action.clone());
                    }
                    if ui.button("Cancel").clicked() {
                        out = Out::Close;
                    }
                });
            }
            Modal::Scale {
                kind,
                ns,
                name,
                replicas,
            } => {
                ui.heading(RichText::new(format!("Scale {name}")).strong());
                ui.add_space(6.0);
                ui.label(RichText::new("Number of replicas").color(pal.muted));
                ui.add(egui::DragValue::new(replicas).range(0..=10_000).speed(0.2));
                if *replicas == 0 {
                    ui.label(
                        RichText::new("0 replicas stops every pod of this workload.")
                            .small()
                            .color(pal.warn),
                    );
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Scale").strong().color(pal.accent))
                        .clicked()
                    {
                        out = Out::Run(Action::Scale {
                            kind: kind.clone(),
                            ns: ns.clone(),
                            name: name.clone(),
                            replicas: *replicas,
                        });
                    }
                    if ui.button("Cancel").clicked() {
                        out = Out::Close;
                    }
                });
            }
            Modal::Forward(f) => {
                ui.heading(
                    RichText::new(format!(
                        "Port forward {}{}",
                        if f.target_is_service { "svc/" } else { "pod/" },
                        f.name
                    ))
                    .strong(),
                );
                ui.add_space(6.0);
                if !f.suggestions.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Known ports:").color(pal.muted));
                        for p in f.suggestions.clone() {
                            if ui.small_button(p.to_string()).clicked() {
                                f.remote = p.to_string();
                                f.local = p.to_string();
                            }
                        }
                    });
                }
                egui::Grid::new("fwd_form")
                    .num_columns(2)
                    .spacing([10.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Remote port");
                        ui.add(egui::TextEdit::singleline(&mut f.remote).desired_width(100.0));
                        ui.end_row();
                        ui.label("Local port");
                        ui.add(
                            egui::TextEdit::singleline(&mut f.local)
                                .hint_text("blank = pick a free port")
                                .desired_width(180.0),
                        );
                        ui.end_row();
                    });
                if let Some(e) = &f.error {
                    ui.label(RichText::new(e).color(pal.bad));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Start").strong().color(pal.accent))
                        .clicked()
                    {
                        match (
                            f.remote.trim().parse::<u16>(),
                            if f.local.trim().is_empty() {
                                Ok(0)
                            } else {
                                f.local.trim().parse::<u16>()
                            },
                        ) {
                            (Ok(r), Ok(l)) if r > 0 => {
                                out = Out::Forward(ForwardSpec {
                                    ns: f.ns.clone(),
                                    target: if f.target_is_service {
                                        ForwardTarget::Service {
                                            name: f.name.clone(),
                                        }
                                    } else {
                                        ForwardTarget::Pod {
                                            name: f.name.clone(),
                                        }
                                    },
                                    remote_port: r,
                                    local_port: l,
                                });
                            }
                            _ => f.error = Some("Ports are numbers between 1 and 65535.".into()),
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        out = Out::Close;
                    }
                });
            }
            Modal::Palette { input, selected } => {
                let items = palette_items(app, input);
                let r = ui.add(
                    egui::TextEdit::singleline(input)
                        .hint_text("Jump to: pods, deploy, svc, a context ...")
                        .desired_width(f32::INFINITY),
                );
                r.request_focus();
                let (down, up, enter) = ui.input(|i| {
                    (
                        i.key_pressed(Key::ArrowDown),
                        i.key_pressed(Key::ArrowUp),
                        i.key_pressed(Key::Enter),
                    )
                });
                if down {
                    *selected = (*selected + 1).min(items.len().saturating_sub(1));
                }
                if up {
                    *selected = selected.saturating_sub(1);
                }
                *selected = (*selected).min(items.len().saturating_sub(1));
                ui.add_space(6.0);
                for (i, (label, hint, target)) in items.iter().enumerate().take(12) {
                    let row = ui.horizontal(|ui| {
                        let r = ui.selectable_label(i == *selected, label);
                        chip(ui, hint, pal.muted);
                        r
                    });
                    if row.inner.clicked() {
                        out = Out::Goto(target.clone());
                    }
                }
                if items.is_empty() {
                    ui.label(RichText::new("No match").color(pal.muted));
                }
                if enter && let Some((_, _, t)) = items.get(*selected) {
                    out = Out::Goto(t.clone());
                }
            }
            Modal::Help => help(ui, &pal),
        }
    });
    if resp.should_close() {
        out = Out::Close;
    }
    match out {
        Out::None => app.modal = Some(modal),
        Out::Close => {}
        Out::Run(a) => app.run(a),
        Out::Forward(spec) => {
            app.start_forward(spec);
            app.set_view(View::Forwards);
        }
        Out::Goto(t) => match t {
            Palette::Overview => app.set_view(View::Overview),
            Palette::Forwards => app.set_view(View::Forwards),
            Palette::Kind(k) => app.set_view(View::Kind(k)),
            Palette::Context(c) => app.connect(&c),
        },
    }
}

fn palette_items(app: &App, q: &str) -> Vec<(String, String, Palette)> {
    let mut v: Vec<(String, String, Palette)> = Vec::new();
    let ql = q.trim().to_lowercase();
    if ql.is_empty() || "overview".contains(&ql) {
        v.push(("Overview".into(), "page".into(), Palette::Overview));
    }
    if ql.is_empty() || "port forwards".contains(&ql) {
        v.push(("Port forwards".into(), "page".into(), Palette::Forwards));
    }
    for k in kinds::suggest(&ql, &app.crds) {
        v.push((
            k.title(),
            if k.custom {
                k.group.clone()
            } else {
                "resource".into()
            },
            Palette::Kind(k),
        ));
    }
    if !ql.is_empty() {
        for c in app
            .kc
            .contexts
            .iter()
            .filter(|c| c.name.to_lowercase().contains(&ql))
        {
            v.push((
                format!("Switch to {}", c.name),
                "context".into(),
                Palette::Context(c.name.clone()),
            ));
        }
    }
    v
}

fn help(ui: &mut egui::Ui, pal: &super::theme::Pal) {
    ui.heading(RichText::new("Keyboard shortcuts").strong());
    ui.add_space(8.0);
    egui::Grid::new("help")
        .num_columns(2)
        .spacing([20.0, 5.0])
        .show(ui, |ui| {
            for (k, d) in [
                ("/", "Focus the filter"),
                ("Esc", "Clear filter, close panel or dialog"),
                ("j / k, Down / Up", "Move the selection in the table"),
                ("Ctrl+K", "Command palette: jump to a kind or context"),
                ("Ctrl+R", "Reconnect to the current context"),
                ("?", "This help"),
                (
                    "Filter syntax",
                    "words match name/status; !word excludes; key=value matches a label",
                ),
            ] {
                ui.label(RichText::new(k).monospace().color(pal.accent));
                ui.label(d);
                ui.end_row();
            }
        });
    ui.add_space(8.0);
    ui.label(
        RichText::new("Press Esc to close.")
            .small()
            .color(pal.muted),
    );
}
