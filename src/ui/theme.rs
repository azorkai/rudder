//! Colors and style. One accent, status colors with fixed meaning, graphite surfaces.

use egui::{Color32, FontFamily, FontId, TextStyle};

use crate::columns::Tone;
use crate::config::ThemeChoice;

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub hover: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub info: Color32,
    pub line: Color32,
    pub code_bg: Color32,
}

pub fn pal(dark: bool) -> Pal {
    if dark {
        Pal {
            bg: Color32::from_rgb(17, 19, 22),
            panel: Color32::from_rgb(23, 26, 30),
            card: Color32::from_rgb(29, 33, 38),
            hover: Color32::from_rgb(38, 43, 50),
            text: Color32::from_rgb(216, 220, 226),
            muted: Color32::from_rgb(132, 140, 152),
            accent: Color32::from_rgb(54, 196, 176),
            ok: Color32::from_rgb(88, 190, 135),
            warn: Color32::from_rgb(230, 170, 62),
            bad: Color32::from_rgb(235, 84, 88),
            info: Color32::from_rgb(98, 164, 236),
            line: Color32::from_rgb(44, 49, 56),
            code_bg: Color32::from_rgb(14, 16, 19),
        }
    } else {
        Pal {
            bg: Color32::from_rgb(244, 246, 248),
            panel: Color32::from_rgb(255, 255, 255),
            card: Color32::from_rgb(249, 250, 252),
            hover: Color32::from_rgb(234, 238, 243),
            text: Color32::from_rgb(28, 34, 46),
            muted: Color32::from_rgb(100, 110, 126),
            accent: Color32::from_rgb(10, 134, 120),
            ok: Color32::from_rgb(28, 135, 80),
            warn: Color32::from_rgb(176, 112, 0),
            bad: Color32::from_rgb(200, 40, 48),
            info: Color32::from_rgb(30, 100, 190),
            line: Color32::from_rgb(222, 227, 234),
            code_bg: Color32::from_rgb(246, 248, 250),
        }
    }
}

pub fn is_dark(ui: &egui::Ui) -> bool {
    ui.visuals().dark_mode
}

pub fn p(ui: &egui::Ui) -> Pal {
    pal(is_dark(ui))
}

/// Text color of a status tone; `None` keeps the default text color.
pub fn tone_color(tone: Tone, pal: &Pal) -> Option<Color32> {
    match tone {
        Tone::Normal => None,
        Tone::Ok => Some(pal.ok),
        Tone::Warn => Some(pal.warn),
        Tone::Bad => Some(pal.bad),
        Tone::Info => Some(pal.info),
        Tone::Muted => Some(pal.muted),
    }
}

pub fn apply(ctx: &egui::Context, choice: ThemeChoice) {
    let dark = choice == ThemeChoice::Dark;
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let pal = pal(dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = pal.bg;
        v.window_fill = pal.panel;
        v.extreme_bg_color = pal.code_bg;
        v.faint_bg_color = if dark {
            Color32::from_rgb(21, 24, 28)
        } else {
            Color32::from_rgb(248, 249, 251)
        };
        v.override_text_color = Some(pal.text);
        v.hyperlink_color = pal.accent;
        v.selection.bg_fill = pal.accent.linear_multiply(if dark { 0.30 } else { 0.22 });
        v.selection.stroke.color = pal.accent;
        v.widgets.hovered.bg_stroke.color = pal.accent.linear_multiply(0.6);
        v.widgets.noninteractive.bg_stroke.color = pal.line;
        v.widgets.inactive.weak_bg_fill = pal.card;
        v.widgets.inactive.bg_fill = pal.card;
        v.widgets.hovered.weak_bg_fill = pal.hover;
        v.widgets.active.weak_bg_fill = pal.hover;
        v.window_stroke.color = pal.line;
        let radius = egui::CornerRadius::same(6);
        v.widgets.noninteractive.corner_radius = radius;
        v.widgets.inactive.corner_radius = radius;
        v.widgets.hovered.corner_radius = radius;
        v.widgets.active.corner_radius = radius;
        v.widgets.open.corner_radius = radius;
        v.window_corner_radius = egui::CornerRadius::same(10);
        v.menu_corner_radius = egui::CornerRadius::same(8);
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, pal.line);
        v.widgets.hovered.weak_bg_fill = pal.hover;
        v.widgets.hovered.bg_fill = pal.hover;
        // Tables: hairline row separators, soft hover and a tinted selection.
        v.table.striped = false;
        v.table.row_stroke = egui::Stroke::new(1.0, pal.line.linear_multiply(0.6));
        v.table.header_stroke = egui::Stroke::new(1.0, pal.line);
        v.table.hovered_row_fill = Some(pal.hover.linear_multiply(0.7));
        v.table.selected_row_fill =
            Some(pal.accent.linear_multiply(if dark { 0.20 } else { 0.14 }));
        v.table.cell_margin = egui::Margin::symmetric(7, 2);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(13.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(12.5, FontFamily::Monospace),
        );
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(18.0, FontFamily::Proportional),
        );
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(11.0, 4.0);
        style.spacing.interact_size.y = 26.0;
        style.spacing.combo_height = 360.0;
    });
}
