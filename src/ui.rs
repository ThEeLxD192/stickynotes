//! The editor window: note list on the left, the open note on the right.

use crate::editor::Editor;
use crate::fonts;
use crate::store::NoteMeta;
use crate::store::Store;
use crate::theme::ThemeWatcher;
use egui::FontFamily;
use egui::FontId;
use egui::Key;
use egui::RichText;
use egui::TextStyle;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

/// Time without typing before the note is written to disk.
const AUTOSAVE_AFTER: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Notes,
    FontLab,
}

pub struct NotesApp {
    store: Option<Store>,
    error: Option<String>,
    notes: Vec<NoteMeta>,
    editor: Option<Editor>,
    dirty_since: Option<Instant>,
    view: View,
    theme: ThemeWatcher,
    fonts_loaded: bool,
}

impl NotesApp {
    pub fn new(view: View) -> Self {
        let mut app = Self {
            store: None,
            error: None,
            notes: Vec::new(),
            editor: None,
            dirty_since: None,
            view,
            theme: ThemeWatcher::new(),
            fonts_loaded: false,
        };
        match Store::open() {
            Ok(store) => app.store = Some(store),
            Err(e) => app.error = Some(format!("No se pudo abrir la carpeta de notas: {e}")),
        }
        app.reload_list();
        if let Some(first) = app.notes.first().map(|n| n.id.clone()) {
            app.open(&first);
        }
        app
    }

    fn current_id(&self) -> Option<String> {
        self.editor.as_ref().map(|e| e.note_id().to_owned())
    }

    fn reload_list(&mut self) {
        let Some(store) = &self.store else { return };
        match store.list() {
            Ok(notes) => self.notes = notes,
            Err(e) => self.error = Some(format!("No se pudieron leer las notas: {e}")),
        }
    }

    /// Writes the open note if it has unsaved changes.
    pub fn save_now(&mut self) {
        if self.dirty_since.is_none() {
            return;
        }
        let (Some(store), Some(editor)) = (&self.store, &self.editor) else {
            return;
        };
        let id = editor.note_id();
        match store.save(id, &editor.doc.to_markdown()) {
            Ok(()) => {
                self.dirty_since = None;
                if let Some(meta) = self.notes.iter_mut().find(|n| n.id == id) {
                    meta.title = editor.title();
                    meta.modified = SystemTime::now();
                }
            }
            Err(e) => self.error = Some(format!("No se pudo guardar: {e}")),
        }
    }

    fn open(&mut self, id: &str) {
        self.save_now();
        let Some(store) = &self.store else { return };
        match store.load(id) {
            Ok(text) => {
                self.editor = Some(Editor::new(id, &text));
                self.dirty_since = None;
            }
            Err(e) => self.error = Some(format!("No se pudo abrir la nota: {e}")),
        }
    }

    /// A command from the command line or another invocation.
    pub fn apply(&mut self, command: crate::ipc::Command) {
        use crate::ipc::Command;
        match command {
            Command::Show => {}
            Command::New => self.create(),
            Command::Open(id) => {
                self.save_now();
                self.reload_list();
                if self.notes.iter().any(|n| n.id == id) {
                    self.open(&id);
                    self.view = View::Notes;
                } else {
                    self.error = Some(format!("No existe la nota {id}"));
                }
            }
        }
    }

    fn create(&mut self) {
        self.save_now();
        let Some(store) = &self.store else { return };
        match store.create() {
            Ok(id) => {
                self.reload_list();
                self.open(&id);
                self.view = View::Notes;
            }
            Err(e) => self.error = Some(format!("No se pudo crear la nota: {e}")),
        }
    }

    fn trash_current(&mut self) {
        let (Some(store), Some(id)) = (&self.store, self.current_id()) else {
            return;
        };
        if let Err(e) = store.trash(&id) {
            self.error = Some(format!("No se pudo borrar la nota: {e}"));
            return;
        }
        self.editor = None;
        self.dirty_since = None;
        self.reload_list();
        if let Some(first) = self.notes.first().map(|n| n.id.clone()) {
            self.open(&first);
        }
    }

    fn setup_context(&mut self, ctx: &egui::Context) {
        if self.fonts_loaded {
            return;
        }
        self.fonts_loaded = true;
        ctx.set_fonts(fonts::definitions());
        ctx.global_style_mut(|style| {
            use FontFamily::Monospace;
            use FontFamily::Proportional;
            style.text_styles = [
                (TextStyle::Small, FontId::new(11.0, Proportional)),
                (TextStyle::Body, FontId::new(14.0, Proportional)),
                (TextStyle::Button, FontId::new(14.0, Proportional)),
                (TextStyle::Heading, FontId::new(20.0, FontFamily::Name(fonts::BOLD.into()))),
                (TextStyle::Monospace, FontId::new(13.0, Monospace)),
            ]
            .into();
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
        });
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (new, save) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, Key::N),
                i.consume_key(egui::Modifiers::COMMAND, Key::S),
            )
        });
        if new {
            self.create();
        }
        if save {
            self.save_now();
        }
    }

    fn autosave(&mut self, ctx: &egui::Context) {
        if let Some(since) = self.dirty_since {
            let elapsed = since.elapsed();
            if elapsed >= AUTOSAVE_AFTER {
                self.save_now();
            } else {
                ctx.request_repaint_after(AUTOSAVE_AFTER - elapsed);
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.setup_context(&ctx);
        self.theme.poll(&ctx);
        self.handle_shortcuts(&ctx);
        self.autosave(&ctx);

        self.toolbar(ui);
        self.note_list(ui);
        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(ui.style()).inner_margin(16))
            .show(ui, |ui| match self.view {
                View::Notes => self.editor(ui),
                View::FontLab => font_lab(ui),
            });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("toolbar")
            .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(12, 8)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("+ Nueva").on_hover_text("Ctrl+N").clicked() {
                        self.create();
                    }
                    let can_delete = self.editor.is_some() && self.view == View::Notes;
                    if ui
                        .add_enabled(can_delete, egui::Button::new("Borrar"))
                        .on_hover_text("La nota se mueve a la papelera (notes/.trash)")
                        .clicked()
                    {
                        self.trash_current();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let lab = self.view == View::FontLab;
                        if ui.selectable_label(lab, "Prueba de fuentes").clicked() {
                            self.view = if lab { View::Notes } else { View::FontLab };
                        }
                        let status = if self.dirty_since.is_some() { "Guardando…" } else { "Guardado" };
                        if self.editor.is_some() && self.view == View::Notes {
                            ui.label(RichText::new(status).color(self.theme.colors.text_weak).small());
                        }
                    });
                });
                if let Some(error) = self.error.clone() {
                    ui.horizontal(|ui| {
                        ui.colored_label(self.theme.colors.danger, error);
                        if ui.small_button("Cerrar").clicked() {
                            self.error = None;
                        }
                    });
                }
            });
    }

    fn note_list(&mut self, ui: &mut egui::Ui) {
        let colors = self.theme.colors;
        let mut clicked = None;
        egui::Panel::left("notes")
            .resizable(true)
            .default_size(240.0)
            .size_range(160.0..=420.0)
            .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(8))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    if self.notes.is_empty() {
                        ui.add_space(8.0);
                        ui.label(RichText::new("Todavía no hay notas.").color(colors.text_weak));
                    }
                    let open = self.editor.as_ref().map(|e| (e.note_id(), e.title()));
                    for note in &self.notes {
                        // The open note shows its live title, before it is saved.
                        let (selected, title) = match &open {
                            Some((id, title)) if *id == note.id => (true, title.clone()),
                            _ => (false, note.title.clone()),
                        };
                        let fill = if selected { colors.card_active } else { colors.card };
                        let response = egui::Frame::new()
                            .fill(fill)
                            .stroke(egui::Stroke::new(
                                1.0,
                                if selected { colors.accent } else { colors.outline },
                            ))
                            .corner_radius(crate::theme::RADIUS)
                            .inner_margin(egui::Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(title).color(colors.text));
                                ui.label(
                                    RichText::new(relative_time(note.modified))
                                        .small()
                                        .color(colors.text_weak),
                                );
                            })
                            .response
                            .interact(egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            clicked = Some(note.id.clone());
                        }
                        ui.add_space(2.0);
                    }
                });
            });
        if let Some(id) = clicked {
            self.open(&id);
            self.view = View::Notes;
        }
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        let (Some(editor), Some(store)) = (&mut self.editor, &self.store) else {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new("Crea una nota con + Nueva (Ctrl+N)").color(self.theme.colors.text_weak),
                );
            });
            return;
        };
        let colors = self.theme.colors;
        let out = egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| editor.ui(ui, store, &colors))
            .inner;
        if out.changed {
            self.dirty_since = Some(Instant::now());
        }
        if out.error.is_some() {
            self.error = out.error;
        }
    }
}

fn relative_time(t: SystemTime) -> String {
    let secs = SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..60 => "hace un momento".to_owned(),
        60..3600 => format!("hace {} min", secs / 60),
        3600..86400 => format!("hace {} h", secs / 3600),
        _ => {
            let dt: chrono::DateTime<chrono::Local> = t.into();
            dt.format("%d/%m/%Y").to_string()
        }
    }
}

const LAB_SAMPLE: &str = "El veloz murciélago hindú comía feliz cardillo y kiwi. \
La cigüeña tocaba el saxofón detrás del palenque de paja. 0123456789 — ¿Qué tal? ¡Ñandú!";

fn font_lab(ui: &mut egui::Ui) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.heading("Prueba de fuentes");
        ui.label(
            "El mismo texto (Noto Sans) con distintos ajustes de hinting. \
             Compáralo con la barra y elige la letra que se vea mejor en tu monitor.",
        );
        ui.add_space(12.0);
        for variant in fonts::lab_variants() {
            let family = FontFamily::Name(variant.family.into());
            ui.label(RichText::new(variant.label).heading().size(16.0));
            ui.label(RichText::new(variant.detail).small().weak());
            for size in [12.0, 13.0, 14.0, 16.0, 20.0] {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [36.0, 0.0],
                        egui::Label::new(RichText::new(format!("{size:.0}px")).small().weak()),
                    );
                    ui.add(
                        egui::Label::new(RichText::new(LAB_SAMPLE).font(FontId::new(size, family.clone())))
                            .truncate(),
                    );
                });
            }
            ui.add_space(14.0);
        }
    });
}
