//! Notes on the desktop: each one is its own layer-shell surface on the
//! bottom layer (over the wallpaper, under the windows), editable in place.
//!
//! Which notes are there, where, on which monitor and in which color is
//! kept in `$XDG_STATE_HOME/stickynotes/desktop.json`: it is about this
//! computer's screens, not the notes, so it stays out of the notes folder.

use crate::icons;
use crate::icons::Icon;
use crate::panel::Drag;
use crate::panel::Geometry;
use crate::panel::Sizes;
use crate::request::Request;
use crate::session::DiskChange;
use crate::session::Resolution;
use crate::session::Session;
use crate::store::Store;
use crate::theme::Colors;
use crate::theme::ThemeWatcher;
use crate::watch::DiskWatch;
use egui::Color32;
use egui::RichText;
use serde::Deserialize;
use serde::Serialize;

pub const SIZES: Sizes = Sizes { default: (320, 280), min: (200, 140) };
/// Layer-shell namespace of the desktop notes.
pub const NAMESPACE: &str = "stickynotes-desktop";

const RADIUS: u8 = 12;
const HEADER_HEIGHT: f32 = 30.0;

/// The paper color of a note on the desktop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tint {
    /// The wallpaper theme's own card color.
    Theme,
    #[default]
    Yellow,
    Pink,
    Green,
    Blue,
    Purple,
}

impl Tint {
    pub const ALL: [Tint; 6] = [Tint::Yellow, Tint::Pink, Tint::Green, Tint::Blue, Tint::Purple, Tint::Theme];

    pub fn name(self) -> &'static str {
        match self {
            Tint::Theme => "Tema",
            Tint::Yellow => "Amarillo",
            Tint::Pink => "Rosa",
            Tint::Green => "Verde",
            Tint::Blue => "Azul",
            Tint::Purple => "Morado",
        }
    }

    /// The hue mixed into the theme's panel color.
    fn hue(self, colors: &Colors) -> Color32 {
        match self {
            Tint::Theme => colors.accent,
            Tint::Yellow => Color32::from_rgb(0xf9, 0xd8, 0x6b),
            Tint::Pink => Color32::from_rgb(0xf3, 0x8b, 0xb8),
            Tint::Green => Color32::from_rgb(0x8f, 0xd6, 0x9a),
            Tint::Blue => Color32::from_rgb(0x7f, 0xb2, 0xf5),
            Tint::Purple => Color32::from_rgb(0xc3, 0x9b, 0xf5),
        }
    }

    /// The note's background: the theme's dark panel with a wash of the hue,
    /// so the theme's text stays readable on it.
    pub fn paper(self, colors: &Colors) -> Color32 {
        if self == Tint::Theme {
            return colors.card;
        }
        mix(colors.panel, self.hue(colors), 0.2)
    }

    /// A dot of the color, for menus.
    pub fn swatch(self, colors: &Colors) -> Color32 {
        mix(colors.panel, self.hue(colors), 0.75)
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    /// Where on its monitor; `None` until it is first placed.
    #[serde(default)]
    pub geometry: Option<Geometry>,
    /// The monitor's name (`DP-1`); `None`: the focused one.
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub tint: Tint,
}

/// The notes on the desktop.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DesktopState {
    #[serde(default)]
    pub notes: Vec<Entry>,
    /// Notes taken off the desktop: their place, monitor and color, so they
    /// come back as they were when put on it again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub off: Vec<Entry>,
}

impl DesktopState {
    pub fn load() -> Self {
        crate::store::state_file("desktop.json")
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        crate::store::write_state("desktop.json", &serde_json::to_vec_pretty(self).unwrap_or_default());
    }

    pub fn ids(&self) -> Vec<String> {
        self.notes.iter().map(|n| n.id.clone()).collect()
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.notes.iter().find(|n| n.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Entry> {
        self.notes.iter_mut().find(|n| n.id == id)
    }

    /// Adds a note, where and how it was if it was there before; false if
    /// it is already there.
    pub fn add(&mut self, id: &str) -> bool {
        if self.get(id).is_some() {
            return false;
        }
        let entry = match self.off.iter().position(|n| n.id == id) {
            Some(index) => self.off.remove(index),
            None => Entry { id: id.to_owned(), geometry: None, output: None, tint: Tint::default() },
        };
        self.notes.push(entry);
        true
    }

    /// Takes a note off, remembering its place and color; false if it
    /// wasn't there.
    pub fn remove(&mut self, id: &str) -> bool {
        let Some(index) = self.notes.iter().position(|n| n.id == id) else { return false };
        let entry = self.notes.remove(index);
        self.off.retain(|n| n.id != id);
        self.off.push(entry);
        true
    }

    /// The note is gone: takes it off and forgets it; false if it wasn't
    /// on the desktop or remembered.
    pub fn forget(&mut self, id: &str) -> bool {
        let before = self.notes.len() + self.off.len();
        self.notes.retain(|n| n.id != id);
        self.off.retain(|n| n.id != id);
        self.notes.len() + self.off.len() != before
    }
}

/// What a desktop note shows and does; the main loop owns its surface.
pub struct DesktopNote {
    id: String,
    store: Option<Store>,
    session: Option<Session>,
    /// The note's file is gone (deleted elsewhere).
    missing: bool,
    error: Option<String>,
    theme: ThemeWatcher,
    disk: DiskWatch,
    fonts_loaded: bool,
    tint: Tint,
    tint_changed: bool,
    header_rect: Option<egui::Rect>,
    header_buttons: Vec<egui::Rect>,
    drag: Option<Drag>,
    drag_ended: bool,
    requests: Vec<Request>,
}

impl DesktopNote {
    pub fn new(id: &str, tint: Tint) -> Self {
        let mut note = Self {
            id: id.to_owned(),
            store: None,
            session: None,
            missing: false,
            error: None,
            theme: ThemeWatcher::new(),
            disk: DiskWatch::new(),
            fonts_loaded: false,
            tint,
            tint_changed: false,
            header_rect: None,
            header_buttons: Vec::new(),
            drag: None,
            drag_ended: false,
            requests: Vec::new(),
        };
        match Store::open() {
            Ok(store) => {
                match Session::open(&store, id) {
                    Ok(session) => note.session = Some(session),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => note.missing = true,
                    Err(e) => note.error = Some(format!("No se pudo abrir la nota: {e}")),
                }
                note.store = Some(store);
            }
            Err(e) => note.error = Some(format!("No se pudo abrir la carpeta de notas: {e}")),
        }
        note
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn panel_drag(&self) -> Option<Drag> {
        self.drag
    }

    pub fn take_panel_drag_ended(&mut self) -> bool {
        std::mem::take(&mut self.drag_ended)
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// The color picked in the note's menu, once.
    pub fn take_tint_change(&mut self) -> Option<Tint> {
        std::mem::take(&mut self.tint_changed).then_some(self.tint)
    }

    pub fn save_now(&mut self) {
        let (Some(store), Some(session)) = (&self.store, &mut self.session) else { return };
        if let Some(e) = session.finish_pastes(store) {
            self.error = Some(e);
        }
        match session.save(store) {
            Ok(true) => self.requests.push(Request::Saved(self.id.clone())),
            Ok(false) => {}
            Err(e) => self.error = Some(e),
        }
    }

    /// Saves before the note's surface goes; edits a conflict keeps off the
    /// file go to a note of their own (see [`Session::set_aside`]).
    pub fn close_now(&mut self) {
        self.save_now();
        let (Some(store), Some(session)) = (&self.store, &mut self.session) else { return };
        match session.set_aside(store) {
            Ok(Some(id)) => log::warn!("versión en conflicto guardada aparte en la nota {id}"),
            Ok(None) => {}
            Err(e) => log::error!("{e}"),
        }
    }

    /// Another view wrote this note: reread it.
    pub fn note_saved_elsewhere(&mut self) {
        if let (Some(store), Some(session)) = (&self.store, &mut self.session) {
            session.check(store);
        } else if self.missing
            && let Some(store) = &self.store
            && let Ok(session) = Session::open(store, &self.id)
        {
            self.session = Some(session);
            self.missing = false;
        }
    }

    fn sync_with_disk(&mut self, ctx: &egui::Context, disk_changed: bool) {
        if self.missing && disk_changed {
            // Back (restored, or synced again): shown again.
            self.note_saved_elsewhere();
        }
        let (Some(store), Some(session)) = (&self.store, &mut self.session) else { return };
        match session.autosave(store, ctx) {
            Ok(true) => self.requests.push(Request::Saved(self.id.clone())),
            Ok(false) => {}
            Err(e) => self.error = Some(e),
        }
        if disk_changed {
            store.forget_lookups();
            session.editor.files_changed(ctx);
        }
        if disk_changed && session.check(store) == DiskChange::Deleted {
            self.session = None;
            self.missing = true;
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if !self.fonts_loaded {
            self.fonts_loaded = true;
            crate::ui::setup_context(&ctx);
        }
        let disk_changed = self.disk.changed(&ctx);
        self.theme.poll(&ctx, disk_changed);
        self.sync_with_disk(&ctx, disk_changed);
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            self.save_now();
        }

        let colors = self.theme.colors;
        let paper = self.tint.paper(&colors);
        let rect = ui.max_rect();
        ui.painter().rect(
            rect.shrink(0.5),
            RADIUS,
            paper,
            egui::Stroke::new(1.0, mix(paper, colors.outline_strong, 0.7)),
            egui::StrokeKind::Inside,
        );

        let mut handles = Vec::new();
        let inner = rect.shrink2(egui::vec2(10.0, 6.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut ui;
        if let Some(header) = self.header_rect {
            let response = ui
                .interact(header, egui::Id::unique("desktop-note-move"), egui::Sense::drag())
                .on_hover_cursor(egui::CursorIcon::Grab);
            handles.push((Drag::Move, response));
        }
        self.header(ui, &colors);
        self.body(ui, &colors);

        handles.extend(crate::ui::resize_handles(ui, rect, colors.text_weak.gamma_multiply(0.6)));
        let on_button = ctx
            .input(|i| i.pointer.press_origin())
            .is_some_and(|origin| self.header_buttons.iter().any(|b| b.contains(origin)));
        let dragging = handles
            .iter()
            .find(|(drag, r)| r.dragged() && !(*drag == Drag::Move && on_button))
            .map(|(drag, _)| *drag);
        if dragging == Some(Drag::Move) {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if self.drag.is_some() && dragging.is_none() {
            self.drag_ended = true;
        }
        self.drag = dragging;
    }

    /// Title (or the format bar while typing) and the note's buttons.
    fn header(&mut self, ui: &mut egui::Ui, colors: &Colors) {
        let mut buttons = Vec::new();
        // While the note has the keyboard: clicking a bar button takes the
        // focus off the text but leaves it on the note, so the bar stays.
        let typing = self.session.is_some() && ui.ctx().input(|i| i.focused);
        let response = ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), HEADER_HEIGHT),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let close = icons::button(ui, Icon::Close, "Quitar del escritorio (la nota sigue en la lista)", true);
                buttons.push(close.rect);
                if close.clicked() {
                    self.save_now();
                    if self.session.as_ref().is_some_and(Session::is_dirty) {
                        // Closed now, its unsaved edits would be lost.
                        self.error = Some("Tiene cambios sin guardar: elige qué versión quedarte antes de quitarla.".to_owned());
                    } else {
                        self.requests.push(Request::UnpinFromDesktop(self.id.clone()));
                    }
                }
                let open = icons::button(ui, Icon::Open, "Abrir en el panel", true);
                buttons.push(open.rect);
                if open.clicked() {
                    self.save_now();
                    self.requests.push(Request::OpenInPanel(self.id.clone()));
                }
                let tint = self.tint;
                let menu = icons::text_menu(ui, " ", "Color de la nota", |ui| {
                    ui.set_min_width(130.0);
                    for option in Tint::ALL {
                        let size = egui::vec2(ui.available_width().max(120.0), 24.0);
                        let (row, response) = ui.allocate_exact_size(size, egui::Sense::click());
                        if response.hovered() || option == tint {
                            ui.painter().rect_filled(row, 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
                        }
                        ui.painter().circle_filled(egui::pos2(row.left() + 14.0, row.center().y), 6.0, option.swatch(colors));
                        ui.painter().text(
                            egui::pos2(row.left() + 28.0, row.center().y),
                            egui::Align2::LEFT_CENTER,
                            option.name(),
                            egui::FontId::proportional(14.0),
                            colors.text,
                        );
                        if response.clicked() {
                            self.tint = option;
                            self.tint_changed = true;
                            ui.close();
                        }
                    }
                });
                ui.painter().circle(
                    menu.rect.center(),
                    6.0,
                    self.tint.swatch(colors),
                    egui::Stroke::new(1.0, colors.outline_strong),
                );
                buttons.push(menu.rect);

                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if typing && let Some(session) = &mut self.session {
                        // Format bar buttons are buttons too: they don't drag.
                        let before = ui.cursor().left();
                        session.editor.format_bar(ui, colors, true);
                        let bar = egui::Rect::from_x_y_ranges(before..=ui.cursor().left(), ui.max_rect().y_range());
                        buttons.push(bar);
                    } else {
                        let title = self.session.as_ref().map_or_else(|| "Nota".to_owned(), |s| s.editor.title());
                        ui.add(
                            egui::Label::new(RichText::new(title).small().strong().color(colors.text_weak))
                                .truncate()
                                .selectable(false),
                        );
                    }
                });
            },
        );
        self.header_rect = Some(response.response.rect);
        self.header_buttons = buttons;
        let y = response.response.rect.bottom();
        let x = ui.max_rect().x_range();
        ui.painter().hline(x, y, egui::Stroke::new(1.0, colors.outline.gamma_multiply(0.6)));
        ui.add_space(4.0);
    }

    fn body(&mut self, ui: &mut egui::Ui, colors: &Colors) {
        if let Some(error) = self.error.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(colors.danger, RichText::new(error).small());
                if ui.small_button("Cerrar").clicked() {
                    self.error = None;
                }
            });
        }
        if self.missing {
            ui.add_space(8.0);
            ui.label(RichText::new("Esta nota ya no existe.").color(colors.text_weak));
            if ui.button("Quitar del escritorio").clicked() {
                self.requests.push(Request::UnpinFromDesktop(self.id.clone()));
            }
            return;
        }
        let (Some(session), Some(store)) = (&mut self.session, &self.store) else { return };
        let mut resolution = None;
        if let Some(conflict) = &session.conflict {
            resolution = crate::session::conflict_banner(ui, conflict, colors, true);
        }
        // Leave room for the resize grip at the bottom.
        let height = (ui.available_height() - 8.0).max(20.0);
        let out = egui::ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| session.editor.ui(ui, store, colors))
            .inner;
        if out.changed {
            session.changed();
        }
        if out.error.is_some() {
            self.error = out.error;
        }
        match resolution {
            Some(Resolution::KeepMine) => match session.keep_mine(store) {
                Ok(()) => self.requests.push(Request::Saved(self.id.clone())),
                Err(e) => self.error = Some(e),
            },
            Some(Resolution::TakeTheirs) if !session.take_theirs(store) => {
                self.session = None;
                self.missing = true;
            }
            Some(Resolution::TakeTheirs) | None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_adds_once_and_round_trips() {
        let mut state = DesktopState::default();
        assert!(state.add("a"));
        assert!(!state.add("a"));
        state.get_mut("a").unwrap().tint = Tint::Blue;
        let json = serde_json::to_string(&state).unwrap();
        let back: DesktopState = serde_json::from_str(&json).unwrap();
        assert_eq!(back.notes, state.notes);
        // Old or hand-written files without the optional fields still load.
        let back: DesktopState = serde_json::from_str(r#"{"notes":[{"id":"x"}]}"#).unwrap();
        assert_eq!(back.notes[0].tint, Tint::Yellow);
        assert!(state.remove("a"));
        assert!(state.ids().is_empty());
    }

    #[test]
    fn notes_put_back_come_back_as_they_were() {
        let mut state = DesktopState::default();
        state.add("a");
        let entry = state.get_mut("a").unwrap();
        entry.tint = Tint::Purple;
        entry.geometry = Some(Geometry { x: 10, y: 20, width: 400, height: 300 });
        entry.output = Some("HDMI-A-1".into());
        let before = entry.clone();
        assert!(state.remove("a"));
        assert!(!state.remove("a"));
        // Remembered across restarts.
        let json = serde_json::to_string(&state).unwrap();
        let mut state: DesktopState = serde_json::from_str(&json).unwrap();
        assert!(state.add("a"));
        assert_eq!(state.get("a"), Some(&before));
        assert!(state.off.is_empty());
        // A trashed note is forgotten for good.
        assert!(state.forget("a"));
        assert!(state.add("a"));
        assert_eq!(state.get("a").unwrap().tint, Tint::default());
    }

    #[test]
    fn papers_keep_the_theme_text_readable() {
        let colors = Colors::from(&crate::theme::Palette::default());
        for tint in Tint::ALL {
            let paper = tint.paper(&colors);
            let luminance = |c: Color32| 0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32;
            assert!(luminance(colors.text) - luminance(paper) > 120.0, "{tint:?} is too light");
        }
    }
}
