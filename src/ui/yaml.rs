//! YAML tab: read-only highlighted view, editor, diff review and apply.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, RichText, TextStyle};

use super::theme::{Pal, p};
use super::widgets::{self, copy_button};
use crate::app::App;
use crate::kinds::KindRef;
use crate::store::Row;
use crate::summary;
use crate::yamlutil::{self, Tag};

pub fn show(app: &mut App, ui: &mut egui::Ui, kind: &KindRef, row: &Row) {
    let pal = p(ui);
    let is_secret = !kind.custom && kind.plural == "secrets";
    let editing = app.detail.yaml.editing;
    let review = app.detail.yaml.review;
    let applying = app.detail.yaml.applying.is_some();

    ui.horizontal_wrapped(|ui| {
        if !editing {
            let can_edit = !is_secret || app.detail.yaml.reveal_secret;
            let b = ui.add_enabled(can_edit, egui::Button::new("Edit"));
            if b.clicked() {
                app.begin_edit();
            }
            if !can_edit {
                b.on_disabled_hover_text(
                    "Reveal the secret values first: editing needs the real content",
                );
            }
            if is_secret {
                let mut r = app.detail.yaml.reveal_secret;
                if ui.checkbox(&mut r, "Reveal values").changed() {
                    app.detail.yaml.reveal_secret = r;
                }
            }
            if ui.button("Copy").clicked() {
                let text = displayed(app, row, is_secret);
                ui.ctx().copy_text(text);
            }
        } else if !review {
            if ui
                .button("Review changes")
                .on_hover_text("Check the YAML and show a diff before anything is sent")
                .clicked()
            {
                app.review_edit();
            }
            if ui.button("Cancel").clicked() {
                app.cancel_edit();
            }
            ui.label(
                RichText::new("Editing a live object. Nothing is sent until you apply.")
                    .small()
                    .color(pal.muted),
            );
        } else {
            let changed = yamlutil::has_changes(&app.detail.yaml.diff);
            let apply = ui.add_enabled(
                changed && !applying,
                egui::Button::new(RichText::new("Apply to cluster").strong().color(pal.accent)),
            );
            if apply
                .on_hover_text("Server-side apply, field manager 'rudder'")
                .clicked()
            {
                app.apply_edit();
            }
            if ui
                .add_enabled(!applying, egui::Button::new("Back to editing"))
                .clicked()
            {
                app.detail.yaml.review = false;
            }
            if ui
                .add_enabled(!applying, egui::Button::new("Cancel"))
                .clicked()
            {
                app.cancel_edit();
            }
            if applying {
                ui.spinner();
            }
            if !changed {
                ui.label(RichText::new("No changes").color(pal.muted));
            }
        }
    });
    if let Some(e) = app.detail.yaml.error.clone() {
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
    ui.add_space(4.0);

    if !editing {
        let text = displayed(app, row, is_secret);
        read_only(ui, &text, &pal);
    } else if !review {
        let h = ui.available_height();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height(h)
            .show(ui, |ui| {
                let font = TextStyle::Monospace.resolve(ui.style());
                let rows = ((h / font.size / 1.25) as usize).max(10);
                ui.add(
                    egui::TextEdit::multiline(&mut app.detail.yaml.buffer)
                        .font(TextStyle::Monospace)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(rows)
                        .lock_focus(true),
                );
            });
    } else {
        diff_view(ui, &app.detail.yaml.diff, &pal);
    }
}

/// YAML of the object as shown (secrets masked unless revealed), cached per resourceVersion.
fn displayed(app: &mut App, row: &Row, is_secret: bool) -> String {
    let reveal = app.detail.yaml.reveal_secret;
    let key = format!(
        "{}|{}",
        row.key,
        crate::columns::s(&row.obj, "metadata.resourceVersion")
    );
    if let Some((k, r, t)) = &app.detail.yaml.cache
        && *k == key
        && *r == reveal
    {
        return t.clone();
    }
    let obj = if is_secret && !reveal {
        summary::mask_secret(&row.obj)
    } else {
        row.obj.clone()
    };
    let text = yamlutil::to_yaml(&yamlutil::editable(&obj));
    app.detail.yaml.cache = Some((key, reveal, text.clone()));
    text
}

fn read_only(ui: &mut egui::Ui, text: &str, pal: &Pal) {
    let font = TextStyle::Monospace.resolve(ui.style());
    let row_h = ui.fonts_mut(|f| f.row_height(&font));
    let lines: Vec<&str> = text.lines().collect();
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show_rows(ui, row_h, lines.len(), |ui, range| {
            for i in range {
                ui.add(
                    egui::Label::new(highlight(lines[i], &font, pal))
                        .extend()
                        .selectable(true),
                );
            }
        });
}

/// Colors keys, numbers/booleans and comments. Good enough, and cheap per line.
fn highlight(line: &str, font: &FontId, pal: &Pal) -> LayoutJob {
    let mut job = LayoutJob::default();
    let fmt = |c: Color32| TextFormat {
        font_id: font.clone(),
        color: c,
        ..Default::default()
    };
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    job.append(indent, 0.0, fmt(pal.text));
    if trimmed.starts_with('#') {
        job.append(trimmed, 0.0, fmt(pal.muted));
        return job;
    }
    let (dash, rest) = match trimmed.strip_prefix("- ") {
        Some(r) => ("- ", r),
        None => ("", trimmed),
    };
    job.append(dash, 0.0, fmt(pal.muted));
    let key_end = rest
        .find(": ")
        .or_else(|| rest.strip_suffix(':').map(|r| r.len()));
    match key_end {
        Some(i) if !rest.starts_with(['"', '\'']) || rest[..i].ends_with(['"', '\'']) => {
            job.append(&rest[..i], 0.0, fmt(pal.accent));
            job.append(":", 0.0, fmt(pal.muted));
            let val = &rest[(i + 1).min(rest.len())..];
            job.append(
                &val[..val.len() - val.trim_start().len()],
                0.0,
                fmt(pal.text),
            );
            append_value(&mut job, val.trim_start(), &fmt, pal);
        }
        _ => append_value(&mut job, rest, &fmt, pal),
    }
    job
}

fn append_value(job: &mut LayoutJob, v: &str, fmt: &dyn Fn(Color32) -> TextFormat, pal: &Pal) {
    let color = if v.parse::<f64>().is_ok() {
        pal.info
    } else if matches!(v, "true" | "false" | "null" | "~") {
        pal.warn
    } else if v.starts_with('"') || v.starts_with('\'') {
        pal.ok
    } else {
        pal.text
    };
    job.append(v, 0.0, fmt(color));
}

fn diff_view(ui: &mut egui::Ui, diff: &[yamlutil::DiffLine], pal: &Pal) {
    let folded = yamlutil::fold_context(diff, 3);
    let adds = diff.iter().filter(|l| l.tag == Tag::Insert).count();
    let dels = diff.iter().filter(|l| l.tag == Tag::Delete).count();
    ui.horizontal(|ui| {
        widgets::chip(ui, &format!("+{adds}"), pal.ok);
        widgets::chip(ui, &format!("-{dels}"), pal.bad);
        copy_button(
            ui,
            &diff
                .iter()
                .filter(|l| l.tag != Tag::Equal)
                .map(|l| format!("{}{}", if l.tag == Tag::Insert { '+' } else { '-' }, l.text))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    });
    ui.add_space(4.0);
    let font = TextStyle::Monospace.resolve(ui.style());
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for item in folded {
                match item {
                    None => {
                        ui.label(RichText::new("  ...").font(font.clone()).color(pal.muted));
                    }
                    Some(l) => {
                        let (prefix, color, bg) = match l.tag {
                            Tag::Insert => ("+ ", pal.ok, pal.ok.linear_multiply(0.12)),
                            Tag::Delete => ("- ", pal.bad, pal.bad.linear_multiply(0.12)),
                            Tag::Equal => ("  ", pal.muted, Color32::TRANSPARENT),
                        };
                        let no = l
                            .new_no
                            .or(l.old_no)
                            .map(|n| format!("{n:>4} "))
                            .unwrap_or_else(|| "     ".into());
                        egui::Frame::new().fill(bg).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{no}{prefix}{}", l.text))
                                        .font(font.clone())
                                        .color(color),
                                )
                                .extend(),
                            );
                        });
                    }
                }
            }
        });
}
