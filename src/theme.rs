//! Colors from the wallpaper: `set-wallpaper.sh` (Quickshell config) writes a
//! matugen palette to `$XDG_STATE_HOME/wallpaper-theme/colors.json`. The app
//! applies it to egui and re-applies it when the file changes.

use egui::Color32;
use egui::CornerRadius;
use egui::Stroke;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

#[derive(Clone, Debug, Deserialize)]
pub struct Palette {
    pub surface_container_lowest: String,
    pub surface_container_low: String,
    pub surface_container: String,
    pub surface_container_high: String,
    pub surface_container_highest: String,
    pub outline_variant: String,
    pub outline_variant_light: String,
    pub on_surface: String,
    pub on_surface_variant: String,
    pub primary: String,
    pub red: String,
}

impl Default for Palette {
    /// Used when the wallpaper palette is missing or unreadable.
    fn default() -> Self {
        let s = |v: &str| v.to_owned();
        Self {
            surface_container_lowest: s("#0f0d13"),
            surface_container_low: s("#1d1b20"),
            surface_container: s("#211f26"),
            surface_container_high: s("#2b2930"),
            surface_container_highest: s("#36343b"),
            outline_variant: s("#49454f"),
            outline_variant_light: s("#5f5a66"),
            on_surface: s("#e6e0e9"),
            on_surface_variant: s("#cac4d0"),
            primary: s("#d0bcff"),
            red: s("#ffb4ab"),
        }
    }
}

/// `#rrggbb` to a color; magenta makes a bad value easy to spot.
fn hex(value: &str) -> Color32 {
    let v = value.trim().trim_start_matches('#');
    let parse = |i: usize| v.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok());
    match (v.len(), parse(0), parse(2), parse(4)) {
        (6, Some(r), Some(g), Some(b)) => Color32::from_rgb(r, g, b),
        _ => Color32::from_rgb(255, 0, 255),
    }
}

/// The resolved colors the UI paints with.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub base: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub card_active: Color32,
    pub outline: Color32,
    pub outline_strong: Color32,
    pub text: Color32,
    pub text_weak: Color32,
    pub accent: Color32,
    pub danger: Color32,
}

impl From<&Palette> for Colors {
    fn from(p: &Palette) -> Self {
        Self {
            base: hex(&p.surface_container_lowest),
            panel: hex(&p.surface_container_low),
            card: hex(&p.surface_container),
            card_hover: hex(&p.surface_container_high),
            card_active: hex(&p.surface_container_highest),
            outline: hex(&p.outline_variant),
            outline_strong: hex(&p.outline_variant_light),
            text: hex(&p.on_surface),
            text_weak: hex(&p.on_surface_variant),
            accent: hex(&p.primary),
            danger: hex(&p.red),
        }
    }
}

pub const RADIUS: u8 = 10;

pub fn apply(ctx: &egui::Context, c: &Colors) {
    let mut v = egui::Visuals::dark();
    let radius = CornerRadius::same(RADIUS);

    v.panel_fill = c.panel;
    v.window_fill = c.card;
    v.window_stroke = Stroke::new(1.0, c.outline);
    v.window_corner_radius = CornerRadius::same(RADIUS + 4);
    v.menu_corner_radius = radius;
    v.extreme_bg_color = c.base;
    v.faint_bg_color = c.card;
    v.text_edit_bg_color = Some(c.base);
    v.hyperlink_color = c.accent;
    v.warn_fg_color = c.accent;
    v.error_fg_color = c.danger;
    v.override_text_color = None;
    v.selection.bg_fill = c.accent.linear_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, c.accent);
    v.text_cursor.stroke = Stroke::new(2.0, c.accent);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = c.panel;
    w.noninteractive.weak_bg_fill = c.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, c.outline);
    w.noninteractive.fg_stroke = Stroke::new(1.0, c.text);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = c.card;
    w.inactive.weak_bg_fill = c.card;
    w.inactive.bg_stroke = Stroke::new(1.0, c.outline);
    w.inactive.fg_stroke = Stroke::new(1.0, c.text_weak);
    w.inactive.corner_radius = radius;

    w.hovered.bg_fill = c.card_hover;
    w.hovered.weak_bg_fill = c.card_hover;
    w.hovered.bg_stroke = Stroke::new(1.0, c.outline_strong);
    w.hovered.fg_stroke = Stroke::new(1.5, c.text);
    w.hovered.corner_radius = radius;

    w.active.bg_fill = c.card_active;
    w.active.weak_bg_fill = c.card_active;
    w.active.bg_stroke = Stroke::new(1.0, c.accent);
    w.active.fg_stroke = Stroke::new(1.5, c.text);
    w.active.corner_radius = radius;

    w.open = w.active;

    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.set_theme(egui::Theme::Dark);
}

fn palette_path() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .map(|state| state.join("wallpaper-theme").join("colors.json"))
}

/// Keeps the UI in step with the wallpaper palette.
pub struct ThemeWatcher {
    path: Option<PathBuf>,
    loaded_mtime: Option<SystemTime>,
    last_check: Option<Instant>,
    pub colors: Colors,
}

const CHECK_EVERY: Duration = Duration::from_secs(3);

impl ThemeWatcher {
    pub fn new() -> Self {
        Self {
            path: palette_path(),
            loaded_mtime: None,
            last_check: None,
            colors: Colors::from(&Palette::default()),
        }
    }

    /// Applies the palette the first time and whenever the file changes.
    /// Checking is one `stat` every few seconds.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let due = self.last_check.is_none_or(|t| t.elapsed() >= CHECK_EVERY);
        if due {
            let first = self.last_check.is_none();
            self.last_check = Some(Instant::now());
            let mtime = self
                .path
                .as_ref()
                .and_then(|p| std::fs::metadata(p).ok())
                .and_then(|m| m.modified().ok());
            if first || mtime != self.loaded_mtime {
                self.loaded_mtime = mtime;
                let palette = self
                    .path
                    .as_ref()
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .and_then(|s| serde_json::from_str::<Palette>(&s).ok())
                    .unwrap_or_default();
                self.colors = Colors::from(&palette);
                apply(ctx, &self.colors);
            }
        }
        ctx.request_repaint_after(CHECK_EVERY);
    }
}
