//! The panel: note list (or the trash) on the left, the open note on the
//! right.

use crate::fonts;
use crate::markdown;
use crate::panel::Drag;
use crate::request::Request;
use crate::session::DiskChange;
use crate::session::Resolution;
use crate::session::Session;
use crate::store::NoteMeta;
use crate::store::Store;
use crate::store::TrashedNote;
use crate::store::fold;
use crate::theme::Colors;
use crate::theme::ThemeWatcher;
use crate::watch::DiskWatch;
use egui::FontFamily;
use egui::FontId;
use egui::Key;
use egui::RichText;
use egui::TextStyle;
use serde::Deserialize;
use serde::Serialize;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

/// Corner radius of the panel, and how far the content stays from its edge.
const PANEL_RADIUS: u8 = 14;
const PANEL_INSET: f32 = 4.0;

/// How often the notes folder is checked for notes added or changed
/// elsewhere.
/// How long "Deshacer" stays offered after moving a note to the trash.
const UNDO_TRASH_FOR: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Modified,
    Created,
    Title,
}

/// How the list is shown, kept between runs in
/// `$XDG_STATE_HOME/stickynotes/list.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ListPrefs {
    /// Notes pinned to the top of the list, first pinned first.
    #[serde(default)]
    pinned: Vec<String>,
    #[serde(default)]
    sort: Sort,
}

impl ListPrefs {
    fn load() -> Self {
        crate::store::state_file("list.json")
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        crate::store::write_state("list.json", &serde_json::to_vec_pretty(self).unwrap_or_default());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Notes,
    Trash,
}

pub struct NotesApp {
    store: Option<Store>,
    error: Option<String>,
    notes: Vec<NoteMeta>,
    session: Option<Session>,
    theme: ThemeWatcher,
    disk: DiskWatch,
    fonts_loaded: bool,
    /// Esc, the close button or `stickynotes toggle`: save and leave.
    close_requested: bool,
    /// The toolbar's rect last frame: dragging its empty space moves the panel.
    toolbar_rect: Option<egui::Rect>,
    /// Its buttons last frame: a drag that starts on one doesn't move it.
    toolbar_buttons: Vec<egui::Rect>,
    /// A move or resize in progress (the main loop applies the motion).
    panel_drag: Option<Drag>,
    panel_drag_ended: bool,

    search: String,
    prefs: ListPrefs,
    view: View,
    trash: Vec<TrashedNote>,
    /// The note shown from the trash.
    trash_selected: Option<String>,
    /// "Eliminar" or "Vaciar" was clicked once: the next click confirms.
    confirm_delete: Option<String>,
    confirm_empty: bool,
    /// The last note moved to the trash (its name there), for "Deshacer".
    last_trashed: Option<(String, Instant)>,
    dir_stamp: Option<SystemTime>,
    /// Notes shown on the desktop (the main loop keeps this up to date).
    desktop: Vec<String>,
    requests: Vec<Request>,
}

impl NotesApp {
    pub fn new() -> Self {
        Self::with_store(Store::open())
    }

    fn with_store(store: std::io::Result<Store>) -> Self {
        let mut app = Self {
            store: None,
            error: None,
            notes: Vec::new(),
            session: None,
            theme: ThemeWatcher::new(),
            disk: DiskWatch::new(),
            fonts_loaded: false,
            close_requested: false,
            toolbar_rect: None,
            toolbar_buttons: Vec::new(),
            panel_drag: None,
            panel_drag_ended: false,
            search: String::new(),
            prefs: ListPrefs::load(),
            view: View::Notes,
            trash: Vec::new(),
            trash_selected: None,
            confirm_delete: None,
            confirm_empty: false,
            last_trashed: None,
            dir_stamp: None,
            desktop: Vec::new(),
            requests: Vec::new(),
        };
        match store {
            Ok(store) => app.store = Some(store),
            Err(e) => app.error = Some(format!("No se pudo abrir la carpeta de notas: {e}")),
        }
        app.reload_list();
        if let Some(first) = app.sorted_notes().first().map(|n| n.id.clone()) {
            app.open(&first);
        }
        app
    }

    fn current_id(&self) -> Option<String> {
        self.session.as_ref().map(|s| s.id().to_owned())
    }

    fn reload_list(&mut self) {
        let Some(store) = &self.store else { return };
        self.dir_stamp = store.dir_stamp();
        match store.list_reusing(&self.notes) {
            Ok(notes) => self.notes = notes,
            Err(e) => self.error = Some(format!("No se pudieron leer las notas: {e}")),
        }
        // Pins of notes that no longer exist go away.
        let before = self.prefs.pinned.len();
        let notes = &self.notes;
        self.prefs.pinned.retain(|id| notes.iter().any(|n| &n.id == id));
        if self.prefs.pinned.len() != before {
            self.prefs.save();
        }
    }

    fn reload_trash(&mut self) {
        let Some(store) = &self.store else { return };
        match store.list_trash() {
            Ok(trash) => self.trash = trash,
            Err(e) => self.error = Some(format!("No se pudo leer la papelera: {e}")),
        }
        if self.trash_selected.as_ref().is_some_and(|s| !self.trash.iter().any(|t| &t.name == s)) {
            self.trash_selected = None;
        }
    }

    /// Writes the open note if it has unsaved changes.
    pub fn save_now(&mut self) {
        let (Some(store), Some(session)) = (&self.store, &mut self.session) else {
            return;
        };
        if let Some(e) = session.finish_pastes(store) {
            self.error = Some(e);
        }
        match session.save(store) {
            Ok(true) => self.saved(),
            Ok(false) => {}
            Err(e) => self.error = Some(e),
        }
    }

    /// Saves before the panel closes; edits a conflict keeps off the file
    /// go to a note of their own (see [`Session::set_aside`]).
    pub fn close_now(&mut self) {
        self.save_now();
        let (Some(store), Some(session)) = (&self.store, &mut self.session) else { return };
        match session.set_aside(store) {
            Ok(Some(id)) => log::warn!("versión en conflicto guardada aparte en la nota {id}"),
            Ok(None) => {}
            Err(e) => log::error!("{e}"),
        }
    }

    /// The open note was written: the list and other views follow.
    fn saved(&mut self) {
        let Some(session) = &self.session else { return };
        let id = session.id().to_owned();
        if let Some(meta) = self.notes.iter_mut().find(|n| n.id == id) {
            meta.title = session.editor.title();
            meta.modified = SystemTime::now();
            meta.text = session.editor.doc.to_markdown();
            meta.refold();
        }
        if let Some(store) = &self.store {
            self.dir_stamp = store.dir_stamp();
        }
        self.requests.push(Request::Saved(id));
    }

    /// Saves the open note; false if it still has unsaved edits (the file
    /// changed elsewhere meanwhile, or the disk refused it): opening another
    /// note now would throw them away.
    fn save_to_leave(&mut self) -> bool {
        self.save_now();
        if self.session.as_ref().is_some_and(Session::is_dirty) {
            self.error.get_or_insert_with(|| {
                "Esta nota tiene cambios sin guardar: elige qué versión quedarte antes de abrir otra.".to_owned()
            });
            return false;
        }
        true
    }

    fn open(&mut self, id: &str) {
        if self.current_id().as_deref() == Some(id) {
            // Open already: kept as it is, with its undo history.
            self.view = View::Notes;
            return;
        }
        if !self.save_to_leave() {
            return;
        }
        let Some(store) = &self.store else { return };
        match Session::open(store, id) {
            Ok(session) => {
                self.session = Some(session);
                self.view = View::Notes;
            }
            Err(e) => self.error = Some(format!("No se pudo abrir la nota: {e}")),
        }
    }

    /// A command from the command line or another invocation.
    pub fn apply(&mut self, command: crate::ipc::Command) {
        use crate::ipc::Command;
        match command {
            Command::Show | Command::Desktop | Command::Quit => {}
            Command::Toggle => self.close_requested = true,
            Command::New => self.create(),
            Command::Open(id) => self.open_by_id(&id),
        }
    }

    /// Opens a note named from outside (the command line, a desktop note).
    pub fn open_by_id(&mut self, id: &str) {
        self.save_now();
        self.reload_list();
        if self.notes.iter().any(|n| n.id == id) {
            self.open(id);
        } else {
            self.error = Some(format!("No existe la nota {id}"));
        }
    }

    /// Another view wrote this note: if it is open here, reread it.
    pub fn note_saved_elsewhere(&mut self, id: &str) {
        if let (Some(store), Some(session)) = (&self.store, &mut self.session)
            && session.id() == id
        {
            session.check(store);
        }
        self.reload_list();
    }

    /// The notes on the desktop, for the list's menus.
    pub fn set_desktop(&mut self, ids: Vec<String>) {
        self.desktop = ids;
    }

    /// What this view asks of the main loop since the last call.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    fn create(&mut self) {
        if !self.save_to_leave() {
            return;
        }
        let Some(store) = &self.store else { return };
        match store.create() {
            Ok(id) => {
                self.search.clear();
                self.reload_list();
                self.open(&id);
            }
            Err(e) => self.error = Some(format!("No se pudo crear la nota: {e}")),
        }
    }

    fn trash_note(&mut self, id: &str) {
        if self.current_id().as_deref() == Some(id) {
            self.save_now();
        }
        let Some(store) = &self.store else { return };
        match store.trash(id) {
            Ok(name) => self.last_trashed = Some((name, Instant::now())),
            Err(e) => {
                self.error = Some(format!("No se pudo borrar la nota: {e}"));
                return;
            }
        }
        self.requests.push(Request::Trashed(id.to_owned()));
        self.reload_list();
        if self.current_id().as_deref() == Some(id) {
            self.session = None;
            if let Some(first) = self.sorted_notes().first().map(|n| n.id.clone()) {
                self.open(&first);
            }
        }
    }

    fn restore(&mut self, name: &str) {
        let Some(store) = &self.store else { return };
        match store.restore(name) {
            Ok(id) => {
                self.reload_list();
                self.reload_trash();
                self.open(&id);
            }
            Err(e) => self.error = Some(format!("No se pudo restaurar la nota: {e}")),
        }
    }

    fn toggle_pin(&mut self, id: &str) {
        if let Some(i) = self.prefs.pinned.iter().position(|p| p == id) {
            self.prefs.pinned.remove(i);
        } else {
            self.prefs.pinned.push(id.to_owned());
        }
        self.prefs.save();
    }

    fn toggle_desktop(&mut self, id: &str) {
        let request = if self.desktop.iter().any(|d| d == id) {
            Request::UnpinFromDesktop(id.to_owned())
        } else {
            self.save_now();
            Request::PinToDesktop(id.to_owned())
        };
        self.requests.push(request);
    }

    /// The list as shown: search applied, pinned first, then by the chosen
    /// order.
    fn sorted_notes(&self) -> Vec<&NoteMeta> {
        let query = fold(self.search.trim());
        let mut notes: Vec<&NoteMeta> = self
            .notes
            .iter()
            .filter(|n| query.is_empty() || n.folded_title.contains(&query) || n.folded_text.contains(&query))
            .collect();
        match self.prefs.sort {
            Sort::Modified => notes.sort_by_key(|n| std::cmp::Reverse(n.modified)),
            Sort::Created => notes.sort_by_key(|n| std::cmp::Reverse(n.created)),
            Sort::Title => notes.sort_by(|a, b| a.folded_title.cmp(&b.folded_title)),
        }
        let pin_rank = |n: &NoteMeta| self.prefs.pinned.iter().position(|p| *p == n.id).unwrap_or(usize::MAX);
        notes.sort_by_key(|n| pin_rank(n));
        notes
    }

    fn setup_context(&mut self, ctx: &egui::Context) {
        if self.fonts_loaded {
            return;
        }
        self.fonts_loaded = true;
        setup_context(ctx);
    }

    pub fn panel_drag(&self) -> Option<Drag> {
        self.panel_drag
    }

    /// True once after a move or resize ends.
    pub fn take_panel_drag_ended(&mut self) -> bool {
        std::mem::take(&mut self.panel_drag_ended)
    }

    pub fn close_requested(&self) -> bool {
        self.close_requested
    }

    fn search_id() -> egui::Id {
        egui::Id::unique("stickynotes-search")
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Esc first deselects an image (the editor handles that) or leaves
        // the search box.
        let image_selected = self.session.as_ref().is_some_and(|s| s.editor.has_selected_image());
        let search_focused = ctx.memory(|m| m.has_focus(Self::search_id()));
        let (new, save, find, escape) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, Key::N),
                i.consume_key(egui::Modifiers::COMMAND, Key::S),
                i.consume_key(egui::Modifiers::COMMAND, Key::F),
                !image_selected && i.consume_key(egui::Modifiers::NONE, Key::Escape),
            )
        });
        if escape {
            if search_focused || !self.search.is_empty() {
                self.search.clear();
                ctx.memory_mut(|m| m.surrender_focus(Self::search_id()));
            } else {
                self.close_requested = true;
            }
        }
        if new {
            self.create();
        }
        if save {
            self.save_now();
        }
        if find {
            self.view = View::Notes;
            ctx.memory_mut(|m| m.request_focus(Self::search_id()));
        }
    }

    /// Saving, and noticing changes made outside the app.
    fn sync_with_disk(&mut self, ctx: &egui::Context, disk_changed: bool) {
        let Some(store) = &self.store else { return };
        let mut saved = false;
        let mut deleted = false;
        if let Some(session) = &mut self.session {
            match session.autosave(store, ctx) {
                Ok(wrote) => saved = wrote,
                Err(e) => self.error = Some(e),
            }
            if disk_changed {
                store.forget_lookups();
                session.editor.files_changed(ctx);
                if session.check(store) == DiskChange::Deleted {
                    deleted = true;
                }
            }
        }
        if saved {
            self.saved();
        }
        if deleted {
            self.session = None;
            self.reload_list();
            if let Some(first) = self.sorted_notes().first().map(|n| n.id.clone()) {
                self.open(&first);
            }
        }
        if disk_changed {
            // Cheap: a `stat` per note, and only changed notes are read.
            // It also catches notes edited in place, which leave the
            // folder's own stamp alone.
            let folder_changed = self.store.as_ref().and_then(Store::dir_stamp) != self.dir_stamp;
            self.reload_list();
            if folder_changed && self.view == View::Trash {
                self.reload_trash();
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.setup_context(&ctx);
        let disk_changed = self.disk.changed(&ctx);
        self.theme.poll(&ctx, disk_changed);
        self.handle_shortcuts(&ctx);
        self.sync_with_disk(&ctx, disk_changed);

        // The surface is transparent: the panel is a rounded card on it.
        let colors = self.theme.colors;
        let rect = ui.max_rect();
        ui.painter().rect(
            rect.shrink(0.5),
            PANEL_RADIUS,
            colors.panel,
            egui::Stroke::new(1.0, colors.outline_strong),
            egui::StrokeKind::Inside,
        );
        // Keep the content off the rounded corners.
        let inner = rect.shrink(PANEL_INSET);
        let mut handles = Vec::new();
        {
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            let ui = &mut ui;

            // Before the toolbar, so its buttons sit on top of the handle.
            if let Some(toolbar) = self.toolbar_rect {
                let response = ui
                    .interact(toolbar, egui::Id::unique("panel-move"), egui::Sense::drag())
                    .on_hover_cursor(egui::CursorIcon::Grab);
                handles.push((Drag::Move, response));
            }
            self.toolbar(ui);
            self.side_list(ui);
            egui::CentralPanel::default()
                .frame(egui::Frame::central_panel(ui.style()).fill(egui::Color32::TRANSPARENT).inner_margin(16))
                .show(ui, |ui| match self.view {
                    View::Notes => self.note_area(ui),
                    View::Trash => self.trash_area(ui),
                });
        }
        // After everything, so the edges win over what is under them.
        handles.extend(resize_handles(ui, rect, colors.text_weak));

        let on_button = ctx
            .input(|i| i.pointer.press_origin())
            .is_some_and(|origin| self.toolbar_buttons.iter().any(|b| b.contains(origin)));
        let dragging = handles
            .iter()
            .find(|(drag, r)| r.dragged() && !(*drag == Drag::Move && on_button))
            .map(|(drag, _)| *drag);
        if dragging == Some(Drag::Move) {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if self.panel_drag.is_some() && dragging.is_none() {
            self.panel_drag_ended = true;
        }
        self.panel_drag = dragging;
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let colors = self.theme.colors;
        let response = egui::Panel::top("toolbar")
            .frame(
                egui::Frame::side_top_panel(ui.style())
                    .fill(egui::Color32::TRANSPARENT)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                let mut buttons = Vec::new();
                ui.horizontal(|ui| {
                    let new = ui.button("+ Nueva").on_hover_text("Ctrl+N");
                    buttons.push(new.rect);
                    if new.clicked() {
                        self.create();
                    }
                    let current = self.current_id().filter(|_| self.view == View::Notes);
                    let delete = ui
                        .add_enabled(current.is_some(), egui::Button::new("Borrar"))
                        .on_hover_text("La nota se mueve a la papelera");
                    buttons.push(delete.rect);
                    if delete.clicked()
                        && let Some(id) = &current
                    {
                        self.trash_note(id);
                    }
                    let on_desktop = current.as_ref().is_some_and(|id| self.desktop.contains(id));
                    let desktop = ui
                        .add_enabled(
                            current.is_some(),
                            egui::Button::new("En el escritorio").selected(on_desktop),
                        )
                        .on_hover_text(if on_desktop {
                            "Quitar la nota del escritorio"
                        } else {
                            "Pegar la nota en el escritorio, debajo de las ventanas"
                        });
                    buttons.push(desktop.rect);
                    if desktop.clicked()
                        && let Some(id) = &current
                    {
                        self.toggle_desktop(id);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let close = ui.button("Cerrar").on_hover_text("Esc");
                        buttons.push(close.rect);
                        if close.clicked() {
                            self.close_requested = true;
                        }
                        if let Some(session) = &self.session
                            && self.view == View::Notes
                        {
                            let (status, color) = if session.conflict.is_some() {
                                ("Sin guardar", colors.danger)
                            } else if session.is_dirty() {
                                ("Guardando…", colors.text_weak)
                            } else {
                                ("Guardado", colors.text_weak)
                            };
                            ui.label(RichText::new(status).color(color).small());
                        }
                    });
                });
                // "Deshacer" for a moment after moving a note to the trash. On its
                // own row: on the first one it ran into "Guardado" in a narrow panel.
                if let Some((name, at)) = self.last_trashed.clone() {
                    if at.elapsed() < UNDO_TRASH_FOR {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Nota en la papelera").color(colors.text_weak).small());
                            let undo = ui.small_button("Deshacer");
                            buttons.push(undo.rect);
                            if undo.clicked() {
                                self.last_trashed = None;
                                self.restore(&name);
                            }
                        });
                        ui.ctx().request_repaint_after(UNDO_TRASH_FOR - at.elapsed());
                    } else {
                        self.last_trashed = None;
                    }
                }
                if let Some(error) = self.error.clone() {
                    ui.horizontal(|ui| {
                        ui.colored_label(colors.danger, error);
                        let dismiss = ui.small_button("Cerrar");
                        buttons.push(dismiss.rect);
                        if dismiss.clicked() {
                            self.error = None;
                        }
                    });
                }
                self.toolbar_buttons = buttons;
            });
        self.toolbar_rect = Some(response.response.rect);
    }

    fn side_list(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("notes")
            .resizable(true)
            .default_size(250.0)
            .size_range(180.0..=420.0)
            .frame(egui::Frame::side_top_panel(ui.style()).fill(egui::Color32::TRANSPARENT).inner_margin(8))
            .show(ui, |ui| {
                // The trash button sits at the bottom.
                egui::Panel::bottom("list-footer")
                    .frame(egui::Frame::new().inner_margin(egui::Margin { top: 6, ..Default::default() }))
                    .show(ui, |ui| self.list_footer(ui));
                egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| match self.view {
                    View::Notes => self.note_list(ui),
                    View::Trash => self.trash_list(ui),
                });
            });
    }

    fn list_footer(&mut self, ui: &mut egui::Ui) {
        let colors = self.theme.colors;
        match self.view {
            View::Notes => {
                let label = RichText::new("      Papelera").color(colors.text_weak);
                let response = ui.add(egui::Button::new(label).frame(false));
                let icon = egui::Rect::from_min_size(response.rect.left_top(), egui::vec2(24.0, response.rect.height()));
                crate::icons::paint(ui.painter(), icon, crate::icons::Icon::Trash, colors.text_weak);
                if response.clicked() {
                    self.save_now();
                    self.view = View::Trash;
                    self.confirm_empty = false;
                    self.confirm_delete = None;
                    self.reload_trash();
                    self.trash_selected = self.trash.first().map(|t| t.name.clone());
                }
            }
            View::Trash => {
                ui.horizontal(|ui| {
                    // Drawn, like the trash icon: the font has no "←".
                    let label = RichText::new("      Notas").color(colors.text_weak);
                    let response = ui.add(egui::Button::new(label).frame(false));
                    let icon = egui::Rect::from_min_size(response.rect.left_top(), egui::vec2(24.0, response.rect.height()));
                    crate::icons::paint(ui.painter(), icon, crate::icons::Icon::Back, colors.text_weak);
                    if response.clicked() {
                        self.view = View::Notes;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if self.confirm_empty { "¿Seguro? Vaciar" } else { "Vaciar" };
                        let button = egui::Button::new(RichText::new(label).color(colors.danger));
                        let response = ui
                            .add_enabled(!self.trash.is_empty(), button)
                            .on_hover_text("Borra para siempre las notas de la papelera y sus imágenes");
                        if response.clicked() {
                            if self.confirm_empty {
                                self.confirm_empty = false;
                                if let Some(store) = &self.store
                                    && let Err(e) = store.empty_trash()
                                {
                                    self.error = Some(format!("No se pudo vaciar la papelera: {e}"));
                                }
                                self.reload_trash();
                            } else {
                                self.confirm_empty = true;
                            }
                        }
                    });
                });
            }
        }
    }

    fn note_list(&mut self, ui: &mut egui::Ui) {
        let colors = self.theme.colors;
        ui.horizontal(|ui| {
            let sort_width = 30.0;
            let search = egui::TextEdit::singleline(&mut self.search)
                .id(Self::search_id())
                .hint_text("Buscar…  Ctrl+F")
                .desired_width(ui.available_width() - sort_width - ui.spacing().item_spacing.x);
            ui.add(search);
            let sort = self.prefs.sort;
            crate::icons::menu(ui, crate::icons::Icon::Sort, "Ordenar", |ui| {
                ui.label(RichText::new("Ordenar por").small().color(colors.text_weak));
                for (value, name) in
                    [(Sort::Modified, "Última edición"), (Sort::Created, "Creación"), (Sort::Title, "Título")]
                {
                    if ui.radio(sort == value, name).clicked() {
                        self.prefs.sort = value;
                        self.prefs.save();
                        ui.close();
                    }
                }
            });
        });
        ui.add_space(4.0);

        let query = fold(self.search.trim());
        let open = self.session.as_ref().map(|s| (s.id().to_owned(), s.editor.title()));
        let mut clicked = None;
        let mut menu_action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let notes = self.sorted_notes();
            if notes.is_empty() {
                ui.add_space(8.0);
                let empty = if self.notes.is_empty() { "Todavía no hay notas." } else { "Ninguna nota coincide." };
                ui.label(RichText::new(empty).color(colors.text_weak));
            }
            for note in notes {
                // The open note shows its live title, before it is saved.
                let (selected, title) = match &open {
                    Some((id, title)) if *id == note.id => (true, title.clone()),
                    _ => (false, note.title.clone()),
                };
                let pinned = self.prefs.pinned.contains(&note.id);
                let on_desktop = self.desktop.contains(&note.id);
                let snippet = (!query.is_empty() && !fold(&title).contains(&query))
                    .then(|| snippet(&note.text, &note.folded_text, &query))
                    .flatten();
                let fill = if selected { colors.card_active } else { colors.card };
                let response = egui::Frame::new()
                    .fill(fill)
                    .stroke(egui::Stroke::new(1.0, if selected { colors.accent } else { colors.outline }))
                    .corner_radius(crate::theme::RADIUS)
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            if pinned {
                                let (rect, response) = ui.allocate_exact_size(egui::vec2(12.0, 16.0), egui::Sense::hover());
                                crate::icons::paint(ui.painter(), rect, crate::icons::Icon::Pin, colors.accent);
                                response.on_hover_text("Fijada arriba");
                            }
                            ui.add(egui::Label::new(RichText::new(title).color(colors.text)).truncate());
                        });
                        if let Some(snippet) = snippet {
                            ui.add(
                                egui::Label::new(RichText::new(snippet).small().color(colors.text_weak).italics())
                                    .truncate(),
                            );
                        }
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(relative_time(ui.ctx(), note.modified)).small().color(colors.text_weak));
                            if on_desktop {
                                ui.label(RichText::new("· en el escritorio").small().color(colors.accent));
                            }
                        });
                    })
                    .response
                    .interact(egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    clicked = Some(note.id.clone());
                }
                response.context_menu(|ui| {
                    let pin = if pinned { "Desfijar" } else { "Fijar arriba" };
                    if ui.button(pin).clicked() {
                        menu_action = Some(ListAction::Pin(note.id.clone()));
                    }
                    let desktop = if on_desktop { "Quitar del escritorio" } else { "Poner en el escritorio" };
                    if ui.button(desktop).clicked() {
                        menu_action = Some(ListAction::Desktop(note.id.clone()));
                    }
                    let has_versions = self.store.as_ref().is_some_and(|s| s.history_dir(&note.id).is_dir());
                    let versions = ui
                        .add_enabled(has_versions, egui::Button::new("Versiones anteriores…"))
                        .on_hover_text("Abre la carpeta con las versiones guardadas de esta nota")
                        .on_disabled_hover_text("Todavía no hay versiones anteriores de esta nota");
                    if versions.clicked() {
                        menu_action = Some(ListAction::History(note.id.clone()));
                    }
                    ui.separator();
                    if ui.button(RichText::new("Mover a la papelera").color(colors.danger)).clicked() {
                        menu_action = Some(ListAction::Trash(note.id.clone()));
                    }
                });
                ui.add_space(2.0);
            }
        });
        if let Some(id) = clicked {
            self.open(&id);
        }
        match menu_action {
            Some(ListAction::Pin(id)) => self.toggle_pin(&id),
            Some(ListAction::Desktop(id)) => self.toggle_desktop(&id),
            Some(ListAction::Trash(id)) => self.trash_note(&id),
            Some(ListAction::History(id)) => {
                if let Some(store) = &self.store
                    && let Err(e) = crate::clipboard::open_externally(&store.history_dir(&id))
                {
                    self.error = Some(format!("No se pudo abrir la carpeta de versiones: {e}"));
                }
            }
            None => {}
        }
    }

    fn trash_list(&mut self, ui: &mut egui::Ui) {
        let colors = self.theme.colors;
        ui.label(RichText::new("Papelera").strong().color(colors.text));
        ui.add_space(4.0);
        let mut clicked = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if self.trash.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("La papelera está vacía.").color(colors.text_weak));
            }
            for note in &self.trash {
                let selected = self.trash_selected.as_deref() == Some(&note.name);
                let response = egui::Frame::new()
                    .fill(if selected { colors.card_active } else { colors.card })
                    .stroke(egui::Stroke::new(1.0, if selected { colors.accent } else { colors.outline }))
                    .corner_radius(crate::theme::RADIUS)
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(&note.title).color(colors.text_weak)).truncate());
                        ui.label(
                            RichText::new(format!("borrada {}", relative_time(ui.ctx(), note.trashed)))
                                .small()
                                .color(colors.text_weak),
                        );
                    })
                    .response
                    .interact(egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    clicked = Some(note.name.clone());
                }
                ui.add_space(2.0);
            }
        });
        if let Some(name) = clicked {
            self.trash_selected = Some(name);
            self.confirm_delete = None;
        }
    }

    /// The open note: format bar, conflict banner and editor.
    fn note_area(&mut self, ui: &mut egui::Ui) {
        let colors = self.theme.colors;
        let (Some(session), Some(store)) = (&mut self.session, &self.store) else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Crea una nota con + Nueva (Ctrl+N)").color(colors.text_weak));
            });
            return;
        };
        ui.horizontal(|ui| session.editor.format_bar(ui, &colors, false));
        ui.add_space(2.0);
        let line = ui.available_rect_before_wrap();
        ui.painter().hline(line.x_range(), line.top(), egui::Stroke::new(1.0, colors.outline));
        ui.add_space(8.0);

        let mut resolution = None;
        if let Some(conflict) = &session.conflict {
            resolution = crate::session::conflict_banner(ui, conflict, &colors, false);
            ui.add_space(6.0);
        }
        let out = egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| session.editor.ui(ui, store, &colors))
            .inner;
        if out.changed {
            session.changed();
        }
        if out.error.is_some() {
            self.error = out.error;
        }
        match resolution {
            Some(Resolution::KeepMine) => match session.keep_mine(store) {
                Ok(()) => self.saved(),
                Err(e) => self.error = Some(e),
            },
            // Deleted elsewhere: let it go.
            Some(Resolution::TakeTheirs) if !session.take_theirs(store) => {
                self.session = None;
                self.reload_list();
                if let Some(first) = self.sorted_notes().first().map(|n| n.id.clone()) {
                    self.open(&first);
                }
            }
            Some(Resolution::TakeTheirs) | None => {}
        }
    }

    /// A note in the trash: what it said, and restoring or deleting it.
    fn trash_area(&mut self, ui: &mut egui::Ui) {
        let colors = self.theme.colors;
        let Some(note) = self.trash_selected.as_ref().and_then(|s| self.trash.iter().find(|t| &t.name == s)).cloned()
        else {
            ui.centered_and_justified(|ui| {
                let text = if self.trash.is_empty() {
                    "Las notas borradas aparecen aquí."
                } else {
                    "Elige una nota para verla o restaurarla."
                };
                ui.label(RichText::new(text).color(colors.text_weak));
            });
            return;
        };
        ui.horizontal(|ui| {
            if ui.button("Restaurar").on_hover_text("Vuelve a la lista de notas").clicked() {
                self.restore(&note.name);
            }
            let confirming = self.confirm_delete.as_deref() == Some(&note.name);
            let label = if confirming { "¿Seguro? Eliminar" } else { "Eliminar para siempre" };
            if ui.button(RichText::new(label).color(colors.danger)).clicked() {
                if confirming {
                    self.confirm_delete = None;
                    if let Some(store) = &self.store
                        && let Err(e) = store.delete_trashed(&note.name)
                    {
                        self.error = Some(format!("No se pudo eliminar la nota: {e}"));
                    }
                    self.reload_trash();
                    self.trash_selected = self.trash.first().map(|t| t.name.clone());
                } else {
                    self.confirm_delete = Some(note.name.clone());
                }
            }
        });
        ui.add_space(10.0);
        let style = md_style(&colors);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut job = markdown::layout_job(&note.text, &style);
            job.wrap.max_width = ui.available_width();
            ui.add(egui::Label::new(job).selectable(true));
        });
    }
}

enum ListAction {
    Pin(String),
    Desktop(String),
    Trash(String),
    /// Open the folder of its earlier versions.
    History(String),
}

/// Fonts and text sizes; once per egui context.
pub fn setup_context(ctx: &egui::Context) {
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

pub fn md_style(colors: &Colors) -> markdown::MdStyle {
    markdown::MdStyle {
        size: 15.0,
        text: colors.text,
        weak: colors.text_weak,
        marker: colors.outline_strong,
        accent: colors.accent,
        code_bg: colors.base,
        highlight: colors.accent.gamma_multiply(0.3),
        cursor: None,
    }
}

/// The first line of `text` that has `query` (already folded), shortened.
/// `folded` is `text` folded: it has the same lines.
fn snippet(text: &str, folded: &str, query: &str) -> Option<String> {
    let index = folded.lines().position(|l| l.contains(query))?;
    let line = text.lines().nth(index)?.trim();
    let mut out: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        out.push('…');
    }
    Some(out)
}

/// "hace 3 min"... Asks `ctx` for a frame when the text will change: the
/// list has no timer of its own, and would keep saying "hace un momento".
pub fn relative_time(ctx: &egui::Context, t: SystemTime) -> String {
    let secs = SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
    let next_change = match secs {
        0..60 => Some(60),
        60..3600 => Some((secs / 60 + 1) * 60),
        3600..86400 => Some((secs / 3600 + 1) * 3600),
        _ => None,
    };
    if let Some(next) = next_change {
        ctx.request_repaint_after(Duration::from_secs(next - secs));
    }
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

/// Right edge, bottom edge and bottom-right corner: dragging them resizes
/// the panel. The corner shows a small grip.
pub fn resize_handles(ui: &egui::Ui, rect: egui::Rect, grip: egui::Color32) -> Vec<(Drag, egui::Response)> {
    const EDGE: f32 = 6.0;
    const CORNER: f32 = 18.0;
    let right = egui::Rect::from_min_max(egui::pos2(rect.right() - EDGE, rect.top() + PANEL_RADIUS as f32), rect.right_bottom());
    let bottom = egui::Rect::from_min_max(egui::pos2(rect.left() + PANEL_RADIUS as f32, rect.bottom() - EDGE), rect.right_bottom());
    let corner = egui::Rect::from_min_max(rect.right_bottom() - egui::vec2(CORNER, CORNER), rect.right_bottom());
    let handles = [
        (Drag::Resize { width: true, height: false }, right, egui::CursorIcon::ResizeHorizontal, "panel-resize-right"),
        (Drag::Resize { width: false, height: true }, bottom, egui::CursorIcon::ResizeVertical, "panel-resize-bottom"),
        (Drag::Resize { width: true, height: true }, corner, egui::CursorIcon::ResizeNwSe, "panel-resize-corner"),
    ];
    let responses: Vec<_> = handles
        .into_iter()
        .map(|(drag, rect, cursor, id)| {
            let response = ui.interact(rect, egui::Id::unique(id), egui::Sense::drag()).on_hover_cursor(cursor);
            if response.dragged() {
                ui.ctx().set_cursor_icon(cursor);
            }
            (drag, response)
        })
        .collect();

    // Grip: three short diagonal strokes in the corner.
    let painter = ui.painter();
    let tip = rect.right_bottom() - egui::vec2(5.0, 5.0);
    for i in 1..=3 {
        let d = i as f32 * 4.0;
        painter.line_segment([tip - egui::vec2(d, 0.0), tip - egui::vec2(0.0, d)], egui::Stroke::new(1.0, grip));
    }
    responses
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Event;
    use egui::PointerButton;
    use egui::Pos2;

    const SIZE: egui::Vec2 = egui::vec2(960.0, 640.0);

    struct Harness {
        ctx: egui::Context,
        app: NotesApp,
        dir: std::path::PathBuf,
    }

    impl Harness {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("stickynotes-ui-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self::at(dir)
        }

        fn at(dir: std::path::PathBuf) -> Self {
            let mut app = NotesApp::with_store(Store::at(dir.clone()));
            // Tests don't touch the user's list settings.
            app.prefs = ListPrefs::default();
            let mut h = Harness { ctx: egui::Context::default(), app, dir };
            h.frame(vec![]);
            h.frame(vec![]);
            h
        }

        fn frame(&mut self, events: Vec<Event>) {
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, SIZE)),
                ..Default::default()
            };
            let mut out = self.ctx.run_ui(input, |ui| self.app.ui(ui));
            out.textures_delta.clear();
        }

        /// Presses at `from`, moves to `to` and releases; returns the drag seen
        /// while moving and whether the end was reported.
        fn drag(&mut self, from: Pos2, to: Pos2) -> (Option<Drag>, bool) {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![Event::PointerMoved(from)]);
            self.frame(vec![button(from, true)]);
            self.frame(vec![Event::PointerMoved(from + egui::vec2(10.0, 10.0))]);
            self.frame(vec![Event::PointerMoved(to)]);
            let during = self.app.panel_drag();
            self.frame(vec![button(to, false)]);
            self.frame(vec![]);
            (during, self.app.take_panel_drag_ended() && self.app.panel_drag().is_none())
        }

        fn ids(&self) -> Vec<String> {
            self.app.sorted_notes().iter().map(|n| n.id.clone()).collect()
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn toolbar_and_edges_move_and_resize_the_panel() {
        let mut h = Harness::new("drag");
        let toolbar = h.app.toolbar_rect.expect("toolbar laid out");
        // Empty toolbar space, between the buttons on the left and the right.
        let empty = egui::pos2(toolbar.center().x + 80.0, toolbar.center().y);
        assert_eq!(h.drag(empty, empty + egui::vec2(80.0, 40.0)), (Some(Drag::Move), true));
        assert_eq!(
            h.drag(egui::pos2(SIZE.x - 2.0, 300.0), egui::pos2(SIZE.x + 50.0, 300.0)),
            (Some(Drag::Resize { width: true, height: false }), true)
        );
        assert_eq!(
            h.drag(egui::pos2(400.0, SIZE.y - 2.0), egui::pos2(400.0, SIZE.y + 50.0)),
            (Some(Drag::Resize { width: false, height: true }), true)
        );
        assert_eq!(
            h.drag(SIZE.to_pos2() - egui::vec2(4.0, 4.0), SIZE.to_pos2() + egui::vec2(30.0, 30.0)),
            (Some(Drag::Resize { width: true, height: true }), true)
        );
        // A toolbar button still clicks instead of moving the panel.
        let close = egui::pos2(toolbar.right() - 30.0, toolbar.center().y);
        assert_eq!(h.drag(close, close + egui::vec2(60.0, 0.0)).0, None);
    }

    #[test]
    fn search_ignores_case_and_accents_and_pins_go_first() {
        let dir = std::env::temp_dir().join(format!("stickynotes-ui-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::at(dir.clone()).unwrap();
        store.save("a", "# Compras\nleche y pan").unwrap();
        store.save("b", "# Canción\nla letra").unwrap();
        store.save("c", "# Viaje\nllevar la cámara").unwrap();
        let mut h = Harness::at(dir);

        h.app.search = "CANCION".into();
        assert_eq!(h.ids(), vec!["b"]);
        h.app.search = "camara".into();
        assert_eq!(h.ids(), vec!["c"], "the text is searched too");
        let text = "# Viaje\nllevar la cámara";
        assert_eq!(snippet(text, &fold(text), "camara").as_deref(), Some("llevar la cámara"));
        h.app.search.clear();

        h.app.prefs.sort = Sort::Title;
        assert_eq!(h.ids(), vec!["b", "a", "c"]);
        h.app.prefs.pinned = vec!["c".into()];
        assert_eq!(h.ids(), vec!["c", "b", "a"]);
    }

    #[test]
    fn trash_and_restore_from_the_panel() {
        let mut h = Harness::new("trash");
        h.app.create();
        let id = h.app.current_id().unwrap();
        h.app.trash_note(&id);
        assert!(h.app.notes.is_empty());
        assert_eq!(h.app.take_requests(), vec![Request::Trashed(id.clone())]);
        let (name, _) = h.app.last_trashed.clone().expect("undo is offered");
        h.app.restore(&name);
        assert_eq!(h.app.current_id(), Some(id));
        assert_eq!(h.app.notes.len(), 1);
    }
}
