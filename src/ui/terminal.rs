//! Shell tab: a `vt100` screen drawn inside egui, keyboard forwarded to the pod.

use egui::{Color32, Event, EventFilter, FontId, Pos2, Rect, RichText, Sense, TextStyle, vec2};

use super::theme::{Pal, p};
use crate::app::App;
use crate::term;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let pal = p(ui);
    if app.detail.shell.is_none() {
        start_screen(app, ui, &pal);
        return;
    }
    let mut stop = false;
    {
        let sh = app.detail.shell.as_ref().expect("checked");
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("container {}", sh.container)).strong());
            match &sh.ended {
                None => ui.label(RichText::new("connected").small().color(pal.ok)),
                Some(None) => ui.label(RichText::new("session ended").small().color(pal.muted)),
                Some(Some(e)) => ui.label(
                    RichText::new(crate::errors::headline(e))
                        .small()
                        .color(pal.bad),
                ),
            };
            if ui
                .button(if sh.ended.is_some() {
                    "Close"
                } else {
                    "Disconnect"
                })
                .clicked()
            {
                stop = true;
            }
        });
        if let Some(Some(e)) = &sh.ended {
            ui.add(
                egui::Label::new(RichText::new(e).small().color(pal.bad))
                    .wrap()
                    .selectable(true),
            );
        }
    }
    if stop {
        app.detail.shell = None;
        return;
    }
    ui.add_space(2.0);
    terminal_widget(app, ui, &pal);
}

fn start_screen(app: &mut App, ui: &mut egui::Ui, pal: &Pal) {
    let containers = app.pod_containers();
    ui.add_space(6.0);
    ui.label("Open an interactive shell inside the pod (like `kubectl exec -it`).");
    ui.label(
        RichText::new(
            "Uses bash when the image has it, otherwise sh. Distroless images have no shell.",
        )
        .small()
        .color(pal.muted),
    );
    ui.add_space(6.0);
    if containers.len() > 1 {
        let mut cur = if app.detail.log_container.is_empty() {
            containers[0].clone()
        } else {
            app.detail.log_container.clone()
        };
        egui::ComboBox::from_id_salt("shell_container")
            .selected_text(&cur)
            .show_ui(ui, |ui| {
                for c in &containers {
                    ui.selectable_value(&mut cur, c.clone(), c);
                }
            });
        app.detail.log_container = cur;
    }
    if ui.button("Start shell").clicked() {
        let c = (!app.detail.log_container.is_empty()).then(|| app.detail.log_container.clone());
        app.open_shell(c, 24, 100);
    }
}

fn terminal_widget(app: &mut App, ui: &mut egui::Ui, pal: &Pal) {
    let font = FontId::monospace(TextStyle::Monospace.resolve(ui.style()).size);
    let (cw, ch) = ui.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font)));
    let size = ui.available_size();
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let inner = rect.shrink(6.0);
    let cols = ((inner.width() / cw) as u16).clamp(20, 400);
    let rows = ((inner.height() / ch) as u16).clamp(5, 200);
    app.shell_resize(rows, cols);

    if resp.clicked() || resp.drag_started() {
        resp.request_focus();
    }
    let id = resp.id;
    if !ui.memory(|m| m.has_focus(id)) && ui.memory(|m| m.focused().is_none()) {
        resp.request_focus();
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if focused {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
        let (bracketed, app_cursor) = {
            let sh = app.detail.shell.as_ref().expect("shell");
            (sh.term.bracketed_paste(), sh.term.app_cursor())
        };
        let mut out: Vec<u8> = Vec::new();
        for ev in ui.input(|i| i.events.clone()) {
            match ev {
                Event::Text(t) => out.extend_from_slice(t.as_bytes()),
                Event::Paste(t) => out.extend(term::encode_paste(&t, bracketed)),
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if let Some(b) = term::encode_key(key, modifiers, app_cursor) {
                        out.extend(b);
                    }
                }
                _ => {}
            }
        }
        if !out.is_empty() {
            let sh = app.detail.shell.as_mut().expect("shell");
            sh.term.set_scrollback(0);
            app.shell_input(out);
        }
    }
    if resp.hovered() {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy != 0.0
            && let Some(sh) = app.detail.shell.as_mut()
            && !sh.term.screen().alternate_screen()
        {
            let step = (dy / ch).round() as i64;
            let cur = sh.term.scrollback() as i64;
            sh.term.set_scrollback((cur + step).max(0) as usize);
        }
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, pal.code_bg);
    let sh = app.detail.shell.as_ref().expect("shell");
    let screen = sh.term.screen();
    let (srows, scols) = sh.term.size();
    for r in 0..srows.min(rows) {
        let y = inner.top() + r as f32 * ch;
        let mut c = 0u16;
        while c < scols.min(cols) {
            // Group a run of cells with identical colors into one text draw.
            let first = screen.cell(r, c);
            let (fg0, bg0) = first.map(|x| colors(x, pal)).unwrap_or((pal.text, None));
            let start = c;
            let mut text = String::new();
            while c < scols.min(cols) {
                let cell = screen.cell(r, c);
                let (fg, bg) = cell.map(|x| colors(x, pal)).unwrap_or((pal.text, None));
                if (fg, bg) != (fg0, bg0) {
                    break;
                }
                match cell {
                    Some(x) if x.is_wide_continuation() => {}
                    Some(x) if x.has_contents() => text.push_str(x.contents()),
                    _ => text.push(' '),
                }
                c += 1;
            }
            let x0 = inner.left() + start as f32 * cw;
            if let Some(bg) = bg0 {
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(x0, y), vec2((c - start) as f32 * cw, ch)),
                    0.0,
                    bg,
                );
            }
            if text.trim().is_empty() {
                continue;
            }
            painter.text(
                Pos2::new(x0, y),
                egui::Align2::LEFT_TOP,
                text,
                font.clone(),
                fg0,
            );
        }
    }
    if focused && !screen.hide_cursor() && sh.term.scrollback() == 0 {
        let (cr, cc) = screen.cursor_position();
        let pos = Pos2::new(inner.left() + cc as f32 * cw, inner.top() + cr as f32 * ch);
        painter.rect_filled(
            Rect::from_min_size(pos, vec2(cw, ch)),
            1.0,
            pal.accent.linear_multiply(0.85),
        );
    } else if !focused {
        painter.text(
            rect.right_bottom() - vec2(8.0, 6.0),
            egui::Align2::RIGHT_BOTTOM,
            "click to type",
            FontId::proportional(11.0),
            pal.muted,
        );
    }
}

/// (foreground, background) of a cell; the background is `None` for the terminal default.
fn colors(cell: &vt100::Cell, pal: &Pal) -> (Color32, Option<Color32>) {
    let conv = |c: vt100::Color| -> Option<Color32> {
        match c {
            vt100::Color::Default => None,
            vt100::Color::Idx(n) => Some(xterm(n, pal)),
            vt100::Color::Rgb(r, g, b) => Some(Color32::from_rgb(r, g, b)),
        }
    };
    let mut fg = conv(cell.fgcolor());
    let mut bg = conv(cell.bgcolor());
    if cell.inverse() {
        let (f, b) = (fg.unwrap_or(pal.text), bg.unwrap_or(pal.code_bg));
        fg = Some(b);
        bg = Some(f);
    }
    let mut f = fg.unwrap_or(pal.text);
    if cell.dim() {
        f = f.linear_multiply(0.6);
    }
    (f, bg)
}

fn xterm(n: u8, pal: &Pal) -> Color32 {
    const BASE: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (205, 49, 49),
        (13, 188, 121),
        (229, 229, 16),
        (36, 114, 200),
        (188, 63, 188),
        (17, 168, 205),
        (204, 204, 204),
        (102, 102, 102),
        (241, 76, 76),
        (35, 209, 139),
        (245, 245, 67),
        (59, 142, 234),
        (214, 112, 214),
        (41, 184, 219),
        (255, 255, 255),
    ];
    match n {
        0 => pal.muted.linear_multiply(0.6),
        1..=15 => {
            let (r, g, b) = BASE[n as usize];
            Color32::from_rgb(r, g, b)
        }
        16..=231 => {
            let i = n - 16;
            let lvl = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(lvl(i / 36), lvl((i / 6) % 6), lvl(i % 6))
        }
        232..=255 => {
            let v = 8 + (n - 232) * 10;
            Color32::from_rgb(v, v, v)
        }
    }
}
