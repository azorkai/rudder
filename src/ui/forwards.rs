//! Port-forward manager.

use egui::{Align, Layout, RichText};

use super::theme::p;
use super::widgets::{self, card, chip};
use crate::app::App;
use crate::engine::ForwardState;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let pal = p(ui);
    egui::Frame::new().inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.label(RichText::new("Port forwards").size(18.0).strong());
        ui.label(RichText::new("Local ports that tunnel to a pod or service. They stop when you stop them here, switch cluster, or quit rudder.").color(pal.muted));
        ui.add_space(8.0);
        if app.forwards.is_empty() {
            ui.add_space(30.0);
            widgets::empty_state(ui, "No active forwards", "Open a pod or service and press Port forward in its detail panel.", None);
            return;
        }
        let mut stop = None;
        let mut open: Option<String> = None;
        for f in &app.forwards {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&f.label).strong());
                    match &f.state {
                        ForwardState::Starting => chip(ui, "starting", pal.warn),
                        ForwardState::Listening { .. } => chip(ui, "listening", pal.ok),
                        ForwardState::Error(_) => chip(ui, "failed", pal.bad),
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Stop").clicked() {
                            stop = Some(f.id);
                        }
                        if let ForwardState::Listening { local_port } = &f.state {
                            if ui.button("Open in browser").clicked() {
                                open = Some(format!("http://127.0.0.1:{local_port}"));
                            }
                            if ui.button("Copy address").clicked() {
                                ui.ctx().copy_text(format!("127.0.0.1:{local_port}"));
                            }
                        }
                    });
                });
                match &f.state {
                    ForwardState::Listening { local_port } => {
                        ui.label(RichText::new(format!("127.0.0.1:{local_port}  ->  {}:{}   ({} connections served)", f.label, f.spec.remote_port, f.connections)).monospace());
                    }
                    ForwardState::Error(e) => {
                        ui.add(egui::Label::new(RichText::new(e).color(pal.bad)).wrap().selectable(true));
                    }
                    ForwardState::Starting => {
                        ui.label(RichText::new("opening the local port ...").color(pal.muted));
                    }
                }
            });
            ui.add_space(4.0);
        }
        if let Some(id) = stop {
            app.stop_forward(id);
        }
        if let Some(u) = open {
            ui.ctx().open_url(egui::OpenUrl::new_tab(u));
        }
    });
}
