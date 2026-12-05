//! The block editor: text blocks (live-styled markdown) and image blocks,
//! with the cursor moving between them as if they were one document.

use crate::clipboard;
use crate::clipboard::ImagePaste;
use crate::doc::Block;
use crate::doc::Doc;
use crate::format;
use crate::format::BarAction;
use crate::format::Format;
use crate::history::Caret;
use crate::history::History;
use crate::history::Snapshot;
use crate::images::Entry;
use crate::images::ImageCache;
use crate::markdown;
use crate::store::Store;
use crate::store::title_of;
use crate::theme::Colors;
use egui::Event;
use egui::Galley;
use egui::Id;
use egui::Key;
use egui::Modifiers;
use egui::text::CCursor;
use egui::text::CCursorRange;
use egui::widgets::text_edit::TextEditState;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::TryRecvError;

/// An image's data from the clipboard, with its MIME type.
type PastedData = std::io::Result<(String, Vec<u8>)>;

/// Tallest an image is shown in a note, in points.
const MAX_IMAGE_HEIGHT: f32 = 520.0;

#[derive(Default)]
pub struct EditorOutput {
    pub changed: bool,
    pub error: Option<String>,
}

/// Where the cursor goes on the next frame: a text block and a character
/// (`usize::MAX` = the end), maybe selecting from `anchor`.
#[derive(Clone, Copy)]
struct FocusRequest {
    uid: u64,
    at: usize,
    anchor: Option<usize>,
}

pub struct Editor {
    pub doc: Doc,
    note_id: String,
    selected_image: Option<u64>,
    focus_request: Option<FocusRequest>,
    /// The text block with the cursor, and the cursor, as of last frame.
    focused_text: Option<(u64, CCursorRange)>,
    /// Where each block was drawn last frame: to know which row the cursor
    /// is on before egui moves it, and where a dragged file would land.
    layouts: HashMap<u64, BlockLayout>,
    images: ImageCache,
    /// The image being moved with the mouse.
    dragging_image: Option<u64>,
    history: History,
    /// Where the text cursor was last, even after the text lost focus (to
    /// a button of the format bar): formatting applies there.
    caret: Option<Caret>,
    /// Asked from outside (the format bar) for the next frame.
    pending: Vec<BarAction>,
    /// Replaced from outside (the file changed on disk).
    replaced: bool,
    /// Pasted images still coming from the program that copied them.
    pasting: Vec<Pasting>,
}

/// An image pasted with Ctrl+V whose data is still on its way.
struct Pasting {
    data: Receiver<PastedData>,
    /// Where the cursor was at Ctrl+V: a text block and a character.
    spot: Option<(u64, usize)>,
}

enum BlockLayout {
    Text { galley: Arc<Galley>, pos: egui::Pos2 },
    Image { rect: egui::Rect },
}

enum Action {
    RemoveImage(usize),
    /// The image at this index was dragged and released.
    MoveImage(usize),
    SetWidth(u64, Option<u32>),
    CopyImage(std::path::PathBuf),
    OpenImage(std::path::PathBuf),
    FocusEnd,
}

impl Editor {
    pub fn new(note_id: &str, markdown: &str) -> Self {
        let doc = Doc::parse(markdown);
        let first = doc.blocks.first().map(Block::uid);
        let history = History::new(Snapshot { blocks: doc.blocks.clone(), caret: None, selected_image: None });
        Self {
            doc,
            note_id: note_id.to_owned(),
            selected_image: None,
            focus_request: first.map(|uid| FocusRequest { uid, at: usize::MAX, anchor: None }),
            focused_text: None,
            layouts: HashMap::new(),
            images: ImageCache::default(),
            dragging_image: None,
            history,
            caret: None,
            pending: Vec::new(),
            replaced: false,
            pasting: Vec::new(),
        }
    }

    /// Formats the text at the cursor on the next frame.
    #[cfg(test)]
    pub fn format(&mut self, format: Format) {
        self.pending.push(BarAction::Format(format));
    }

    #[cfg(test)]
    pub fn undo(&mut self) {
        self.pending.push(BarAction::Undo);
    }


    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// The format bar, wired to this editor.
    pub fn format_bar(&mut self, ui: &mut egui::Ui, colors: &Colors, compact: bool) {
        if let Some(action) = format::bar(ui, colors, compact, self.can_undo(), self.can_redo()) {
            self.pending.push(action);
        }
    }


    /// Shows `markdown` instead (the file changed on disk). The cursor stays
    /// in the same block and place, as far as they still exist, and the
    /// change can be undone like any other.
    pub fn replace(&mut self, markdown: &str) {
        let index = self.caret.and_then(|c| self.doc.index_of(c.uid).map(|i| (i, c.at)));
        // The text blocks get new ids: the one being typed in loses its
        // focus unless it is asked for again.
        let had_focus = self.focused_text.is_some();
        self.doc.reparse(markdown);
        self.selected_image = None;
        self.dragging_image = None;
        self.focused_text = None;
        let text_blocks: Vec<u64> =
            self.doc.blocks.iter().filter(|b| matches!(b, Block::Text { .. })).map(Block::uid).collect();
        self.caret = index.and_then(|(index, at)| {
            let uid = match self.doc.blocks.get(index) {
                Some(Block::Text { uid, .. }) => *uid,
                _ => *text_blocks.last()?,
            };
            Some(Caret { uid, anchor: at, at })
        });
        if had_focus && let Some(caret) = self.caret {
            self.focus(caret.uid, caret.at);
        }
        self.replaced = true;
    }

    /// An image is selected (Esc deselects it rather than closing the panel).
    pub fn has_selected_image(&self) -> bool {
        self.selected_image.is_some()
    }


    pub fn title(&self) -> String {
        match self.doc.blocks.first() {
            Some(Block::Text { text, .. }) if !text.trim().is_empty() => title_of(text),
            _ => title_of(""),
        }
    }

    fn text_id(&self, uid: u64) -> Id {
        Id::unique(("stickynotes-text", &self.note_id, uid))
    }

    /// Files in the notes folder changed: images edited elsewhere are
    /// shown anew.
    pub fn files_changed(&mut self, ctx: &egui::Context) {
        self.images.refresh(ctx);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, store: &Store, colors: &Colors) -> EditorOutput {
        let mut out = EditorOutput::default();
        let ctx = ui.ctx().clone();

        // A focused block may have been removed or the window lost focus.
        if let Some((uid, _)) = self.focused_text
            && !ctx.memory(|m| m.has_focus(self.text_id(uid)))
        {
            self.focused_text = None;
        }

        // What changed this frame, for the undo history: an edit of its own
        // (`structural`), or typing grouped by block (`group`).
        // Replaced from disk: a step in the history, but nothing to save
        // (the file already says it).
        let replaced = std::mem::take(&mut self.replaced);
        let mut structural = replaced;
        let mut restored = false;
        let shortcuts_for_us = self.focused_text.is_some()
            || self.selected_image.is_some()
            || ctx.memory(|m| m.focused()).is_none();
        if shortcuts_for_us {
            let (redo, undo) = ctx.input_mut(|i| {
                let redo = i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                    || i.consume_key(Modifiers::COMMAND, Key::Y);
                (redo, i.consume_key(Modifiers::COMMAND, Key::Z))
            });
            if undo {
                self.pending.push(BarAction::Undo);
            }
            if redo {
                self.pending.push(BarAction::Redo);
            }
        }
        if self.focused_text.is_some()
            && let Some(f) = format::shortcut(&ctx)
        {
            self.pending.push(BarAction::Format(f));
        }
        for action in std::mem::take(&mut self.pending) {
            match action {
                BarAction::Undo | BarAction::Redo => {
                    let undo = action == BarAction::Undo;
                    let step = if undo { self.history.undo() } else { self.history.redo() };
                    if let Some((snapshot, external)) = step.map(|(s, e)| (s.clone(), e)) {
                        self.restore(&ctx, snapshot);
                        out.changed = true;
                        restored = true;
                        if external && undo {
                            // Saved over the file: say so, it may surprise.
                            out.error = Some(
                                "Deshiciste un cambio que llegó de fuera de la app; Ctrl+Shift+Z lo rehace.".to_owned(),
                            );
                        }
                    }
                }
                BarAction::Format(f) => {
                    if self.apply_format(f) {
                        out.changed = true;
                        structural = true;
                    }
                }
            }
        }

        let changed_before = out.changed;
        self.handle_paste(&ctx, store, &mut out);
        self.handle_drop(&ctx, store, &mut out);
        self.handle_image_keys(&ctx, store, &mut out);
        self.handle_text_keys(&ctx);
        structural |= out.changed && !changed_before;
        // Typing in one block (or resizing one image) groups into one step.
        let mut group: Option<u64> = None;

        let md_style = crate::ui::md_style(colors);

        let empty_doc = self.doc.blocks.len() == 1
            && matches!(&self.doc.blocks[0], Block::Text { text, .. } if text.is_empty());
        let mut action = None;
        let full_width = ui.available_width() as u32;
        ui.spacing_mut().item_spacing.y = 6.0;

        for index in 0..self.doc.blocks.len() {
            let uid = self.doc.blocks[index].uid();
            let id = self.text_id(uid);
            match &mut self.doc.blocks[index] {
                Block::Text { text, .. } => {
                    let requested = self.focus_request.filter(|r| r.uid == uid);
                    if let Some(request) = requested {
                        let mut state = TextEditState::load(&ctx, id).unwrap_or_default();
                        let len = text.chars().count();
                        let at = request.at.min(len);
                        let range = match request.anchor {
                            Some(anchor) => CCursorRange {
                                primary: CCursor::new(at),
                                secondary: CCursor::new(anchor.min(len)),
                                h_pos: None,
                            },
                            None => CCursorRange::one(CCursor::new(at)),
                        };
                        state.cursor.set_char_range(Some(range));
                        state.store(&ctx, id);
                        ctx.memory_mut(|m| m.request_focus(id));
                        self.focus_request = None;
                    }
                    // Markup never shows (see hidden.rs), but a link's
                    // address does while the cursor (as of last frame) is
                    // in it, to type it.
                    let cursor_before = self.focused_text.filter(|(u, _)| *u == uid).map(|(_, r)| r);
                    let cursor = cursor_before.filter(|r| r.is_empty()).map(|r| r.primary.index.0);
                    let block_style = markdown::MdStyle { cursor, ..md_style };
                    let text_before = text.clone();
                    let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
                        let mut job = markdown::layout_job(buf.as_str(), &block_style);
                        job.wrap.max_width = wrap_width;
                        ui.fonts_mut(|f| f.layout_job(job))
                    };
                    let mut edit = egui::TextEdit::multiline(text)
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY)
                        .desired_rows(1)
                        .lock_focus(true)
                        .layouter(&mut layouter);
                    if empty_doc {
                        edit = edit.hint_text(
                            "Escribe aquí… La primera línea es el título.\n\
                             Pega imágenes con Ctrl+V.",
                        );
                    }
                    let mut shown = edit.show(ui);
                    // Hidden markup takes no room: a click can land inside
                    // it (between the `**`). Move it next to the text.
                    let mut fixed_cursor = None;
                    if shown.response.clicked()
                        && let Some(range) = shown.cursor_range
                        && range.is_empty()
                    {
                        fixed_cursor = markdown::snap(text, &block_style, range.primary.index.0);
                    } else if shown.response.changed() {
                        // Deleting must not leave half of some markup.
                        let at = cursor_before.filter(|r| r.is_empty()).map(|r| r.primary.index.0);
                        if let Some((fixed, at)) = crate::hidden::fix_edit(&text_before, text, at) {
                            *text = fixed;
                            fixed_cursor = Some(at);
                        }
                    } else if shown.response.has_focus()
                        && let (Some(old), Some(new)) = (cursor_before, shown.cursor_range)
                        && old.is_empty()
                        && new.is_empty()
                    {
                        // Arrows: over hidden markup as if it weren't there.
                        fixed_cursor = crate::hidden::fix_cursor(text, old.primary.index.0, new.primary.index.0);
                    }
                    if let Some(at) = fixed_cursor {
                        let range = CCursorRange::one(CCursor::new(at));
                        shown.state.cursor.set_char_range(Some(range));
                        shown.state.clone().store(&ctx, id);
                        shown.cursor_range = Some(range);
                        ctx.request_repaint();
                    }
                    if requested.is_some() {
                        shown.response.scroll_to_me(None);
                    }
                    if shown.response.changed() && *text != text_before {
                        out.changed = true;
                        if group.is_some_and(|g| g != uid) {
                            structural = true;
                        }
                        group = Some(uid);
                    }
                    if shown.response.has_focus() {
                        self.selected_image = None;
                        if let Some(range) = shown.cursor_range {
                            self.focused_text = Some((uid, range));
                            self.caret = Some(Caret {
                                uid,
                                anchor: range.secondary.index.0,
                                at: range.primary.index.0,
                            });
                        }
                    }
                    self.layouts.insert(
                        uid,
                        BlockLayout::Text {
                            galley: shown.galley,
                            pos: shown.galley_pos,
                        },
                    );
                }
                Block::Image { path, alt, size, raw, .. } => {
                    let file = store.resolve(path);
                    let selected = self.selected_image == Some(uid);
                    let width = crate::doc::size_width(size);
                    let shown = image_block(ui, &mut self.images, &file, path, alt, width, selected, colors);
                    let response = shown.response;
                    self.layouts.insert(uid, BlockLayout::Image { rect: response.rect });
                    if let Some(width) = shown.resized_to {
                        *size = Some(width.to_string());
                        // Changed: written anew (see `doc.rs`).
                        *raw = None;
                        out.changed = true;
                        group = Some(uid);
                        self.select_image(&ctx, uid);
                    }
                    if response.clicked() || response.drag_started() {
                        self.select_image(&ctx, uid);
                    }
                    if response.drag_started() {
                        self.dragging_image = Some(uid);
                    }
                    if response.drag_stopped() && self.dragging_image == Some(uid) {
                        self.dragging_image = None;
                        action = Some(Action::MoveImage(index));
                    }
                    if self.dragging_image == Some(uid) {
                        // Dim it while it is being moved.
                        ui.painter().rect_filled(response.rect, 8, colors.base.gamma_multiply(0.55));
                    }
                    response.context_menu(|ui| {
                        if ui.button("Tamaño original").clicked() {
                            action = Some(Action::SetWidth(uid, None));
                        }
                        if ui.button("Ancho completo").clicked() {
                            action = Some(Action::SetWidth(uid, Some(full_width)));
                        }
                        ui.separator();
                        if ui.button("Copiar imagen").clicked() {
                            action = Some(Action::CopyImage(file.clone()));
                        }
                        if ui.button("Abrir con la app predeterminada").clicked() {
                            action = Some(Action::OpenImage(file.clone()));
                        }
                        ui.separator();
                        if ui.button("Quitar de la nota").clicked() {
                            action = Some(Action::RemoveImage(index));
                        }
                    });
                }
            }
        }

        self.paint_drop_target(ui, colors);

        // Clicking below the last block puts the cursor at the end.
        let rest = ui.available_size_before_wrap();
        if rest.y > 0.0 {
            let (_, response) = ui.allocate_exact_size(
                egui::vec2(rest.x.max(1.0), rest.y.max(40.0)),
                egui::Sense::click(),
            );
            if response.clicked() {
                action = Some(Action::FocusEnd);
            }
        }

        if matches!(action, Some(Action::RemoveImage(_) | Action::MoveImage(_) | Action::SetWidth(..))) {
            structural = true;
        }
        match action {
            Some(Action::RemoveImage(index)) => {
                self.remove_image(index);
                out.changed = true;
            }
            Some(Action::MoveImage(index)) => {
                if let Some(pointer) = ctx.input(|i| i.pointer.latest_pos()) {
                    let (target, at) = self.drop_point(pointer);
                    let target = self.doc.blocks[target].uid();
                    if let Some(after) = self.doc.move_image(index, target, at)
                        && let Some(image) = self.doc.index_of(after).and_then(|i| i.checked_sub(1))
                    {
                        // Keep the moved image selected.
                        let uid = self.doc.blocks[image].uid();
                        self.select_image(&ctx, uid);
                        out.changed = true;
                    }
                }
            }
            Some(Action::SetWidth(uid, width)) => {
                self.doc.set_image_width(uid, width);
                out.changed = true;
            }
            Some(Action::CopyImage(file)) => {
                if let Err(e) = clipboard::copy_image(&file) {
                    out.error = Some(format!("No se pudo copiar la imagen: {e}"));
                }
            }
            Some(Action::OpenImage(file)) => {
                if let Err(e) = clipboard::open_externally(&file) {
                    out.error = Some(format!("No se pudo abrir la imagen: {e}"));
                }
            }
            Some(Action::FocusEnd) => {
                if let Some(Block::Text { uid, .. }) = self.doc.blocks.last() {
                    self.focus_request = Some(FocusRequest { uid: *uid, at: usize::MAX, anchor: None });
                    self.selected_image = None;
                    ctx.request_repaint();
                }
            }
            None => {}
        }
        if self.focus_request.is_some() {
            ctx.request_repaint();
        }
        self.layouts.retain(|uid, _| self.doc.index_of(*uid).is_some());
        if self.caret.is_some_and(|c| self.doc.index_of(c.uid).is_none()) {
            self.caret = None;
        }

        let snapshot_caret = if self.selected_image.is_some() { None } else { self.caret };
        if (out.changed || replaced) && !restored {
            let now = Snapshot {
                blocks: self.doc.blocks.clone(),
                caret: snapshot_caret,
                selected_image: self.selected_image,
            };
            if replaced && !out.changed {
                self.history.record_external(now);
            } else {
                self.history.record(now, if structural { None } else { group });
            }
        } else {
            self.history.moved(snapshot_caret, self.selected_image);
        }
        out
    }

    /// Shows a state from the undo history.
    fn restore(&mut self, ctx: &egui::Context, snapshot: Snapshot) {
        self.doc.blocks = snapshot.blocks;
        self.dragging_image = None;
        self.selected_image = None;
        let exists = |uid: u64| self.doc.index_of(uid).is_some();
        if let Some(image) = snapshot.selected_image.filter(|&u| exists(u)) {
            self.select_image(ctx, image);
        } else if let Some(caret) = snapshot.caret.filter(|c| exists(c.uid)) {
            self.caret = Some(caret);
            self.focus_request = Some(FocusRequest { uid: caret.uid, at: caret.at, anchor: Some(caret.anchor) });
        } else if let Some(Block::Text { uid, .. }) = self.doc.blocks.last() {
            self.focus(*uid, usize::MAX);
        }
    }

    /// Applies a format where the cursor was last; false if nothing changed.
    fn apply_format(&mut self, f: Format) -> bool {
        let caret = self.caret.or_else(|| {
            // Nothing typed yet: the first block, at its end.
            let uid = self.doc.blocks.first()?.uid();
            let at = match &self.doc.blocks[0] {
                Block::Text { text, .. } => text.chars().count(),
                Block::Image { .. } => return None,
            };
            Some(Caret { uid, anchor: at, at })
        });
        let Some(caret) = caret else { return false };
        let Some(index) = self.doc.index_of(caret.uid) else { return false };
        let Block::Text { text, .. } = &mut self.doc.blocks[index] else {
            return false;
        };
        let edit = format::apply(text, caret.anchor, caret.at, f);
        let changed = edit.text != *text;
        *text = edit.text;
        self.selected_image = None;
        self.caret = Some(Caret { uid: caret.uid, anchor: edit.anchor, at: edit.at });
        self.focus_request = Some(FocusRequest { uid: caret.uid, at: edit.at, anchor: Some(edit.anchor) });
        changed
    }

    fn select_image(&mut self, ctx: &egui::Context, uid: u64) {
        self.selected_image = Some(uid);
        self.focused_text = None;
        ctx.memory_mut(|m| {
            if let Some(focused) = m.focused() {
                m.surrender_focus(focused);
            }
        });
    }

    fn focus(&mut self, uid: u64, at: usize) {
        self.selected_image = None;
        self.focus_request = Some(FocusRequest { uid, at, anchor: None });
    }

    fn remove_image(&mut self, index: usize) {
        if let Some((uid, at)) = self.doc.remove_image(index) {
            self.focus(uid, at);
        }
    }

    /// Ctrl+V with an image (or image files) in the clipboard inserts it at
    /// the cursor instead of pasting text.
    fn handle_paste(&mut self, ctx: &egui::Context, store: &Store, out: &mut EditorOutput) {
        self.finish_pastes(store, out);
        let pasted = ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Paste(_))));
        if !pasted {
            return;
        }
        // What else the clipboard holds came with the text (see wayland).
        let Some(paste) = crate::wayland::take_pasted(ctx)
            .filter(|p| !p.plain)
            .and_then(|p| clipboard::image_paste(&p.types, p.uri_list.as_deref()))
        else {
            return;
        };
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Paste(_))));

        let mut images = Vec::new();
        let result: std::io::Result<()> = (|| {
            match paste {
                ImagePaste::Data(mime) => {
                    // The program that copied it sends the data, which may
                    // take a while (a big photo from a browser): read it off
                    // this thread, and insert it when it is here.
                    let (tx, rx) = std::sync::mpsc::channel();
                    let ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(clipboard::read(&mime).map(|bytes| (mime, bytes)));
                        ctx.request_repaint();
                    });
                    let (index, at) = self.insertion_point();
                    let spot = match &self.doc.blocks[index] {
                        Block::Text { uid, .. } => Some((*uid, at)),
                        Block::Image { .. } => None,
                    };
                    self.pasting.push(Pasting { data: rx, spot });
                }
                ImagePaste::Files(files) => {
                    for file in files {
                        images.push((String::new(), store.import_attachment(&self.note_id, &file)?));
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            out.error = Some(format!("No se pudo pegar la imagen: {e}"));
        }
        self.insert_pasted(images, None, out);
    }

    /// Inserts the pasted images whose data arrived.
    fn finish_pastes(&mut self, store: &Store, out: &mut EditorOutput) {
        let mut arrived = Vec::new();
        self.pasting.retain(|pasting| match pasting.data.try_recv() {
            Ok(result) => {
                arrived.push((result, pasting.spot));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                arrived.push((Err(std::io::Error::other("se cortó la lectura del portapapeles")), pasting.spot));
                false
            }
        });
        for (result, spot) in arrived {
            self.save_pasted(store, result, spot, out);
        }
    }

    /// Waits (up to `limit` in all) for the pasted images still coming, and
    /// inserts them: before the note is saved for the last time.
    pub fn wait_for_pastes(&mut self, store: &Store, limit: std::time::Duration) -> EditorOutput {
        let mut out = EditorOutput::default();
        let deadline = std::time::Instant::now() + limit;
        for pasting in std::mem::take(&mut self.pasting) {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let result = pasting
                .data
                .recv_timeout(left)
                .unwrap_or_else(|_| Err(std::io::Error::other("la imagen no llegó a tiempo")));
            self.save_pasted(store, result, pasting.spot, &mut out);
        }
        out
    }

    /// Saves a pasted image's data and puts it where Ctrl+V was pressed.
    fn save_pasted(&mut self, store: &Store, result: PastedData, spot: Option<(u64, usize)>, out: &mut EditorOutput) {
        let saved = result.and_then(|(mime, bytes)| {
            let stem = chrono::Local::now().format("pegado-%Y%m%d-%H%M%S").to_string();
            store.add_attachment(&self.note_id, &stem, clipboard::extension_for(&mime), &bytes)
        });
        match saved {
            Ok(path) => self.insert_pasted(vec![(String::new(), path)], spot, out),
            Err(e) => out.error = Some(format!("No se pudo pegar la imagen: {e}")),
        }
    }

    /// Puts pasted images at `spot` (a text block and a character), if that
    /// block is still there, else at the cursor.
    fn insert_pasted(&mut self, images: Vec<(String, String)>, spot: Option<(u64, usize)>, out: &mut EditorOutput) {
        if images.is_empty() {
            return;
        }
        let in_place = spot.and_then(|(uid, at)| {
            let index = self.doc.index_of(uid)?;
            match &self.doc.blocks[index] {
                Block::Text { text, .. } => Some((index, at.min(text.chars().count()))),
                Block::Image { .. } => None,
            }
        });
        let (index, at) = in_place.unwrap_or_else(|| self.insertion_point());
        let after = self.doc.insert_images(index, at, images);
        self.focus(after, 0);
        out.changed = true;
    }

    /// Image files dropped on the window go where they were dropped.
    fn handle_drop(&mut self, ctx: &egui::Context, store: &Store, out: &mut EditorOutput) {
        let Some(uri_list) = crate::wayland::take_dropped_uri_list(ctx) else {
            return;
        };
        let files = clipboard::image_files_in_uri_list(&uri_list);
        if files.is_empty() {
            out.error = Some("Solo se pueden soltar imágenes (png, jpg, webp, gif o bmp).".to_owned());
            return;
        }
        let mut images = Vec::new();
        for file in files {
            match store.import_attachment(&self.note_id, &file) {
                Ok(path) => images.push((String::new(), path)),
                Err(e) => out.error = Some(format!("No se pudo agregar {}: {e}", file.display())),
            }
        }
        if images.is_empty() {
            return;
        }
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let (index, at) = pointer.map_or_else(|| self.insertion_point(), |p| self.drop_point(p));
        let after = self.doc.insert_images(index, at, images);
        self.focus(after, 0);
        out.changed = true;
    }

    /// The text block and character under `pointer`, for a drop.
    fn drop_point(&self, pointer: egui::Pos2) -> (usize, usize) {
        for (index, block) in self.doc.blocks.iter().enumerate() {
            match self.layouts.get(&block.uid()) {
                Some(BlockLayout::Text { galley, pos }) => {
                    let bottom = pos.y + galley.size().y;
                    if pointer.y <= bottom + 3.0 {
                        let cursor = galley.cursor_from_pos(pointer - *pos);
                        return (index, cursor.index.0);
                    }
                }
                Some(BlockLayout::Image { rect }) => {
                    if pointer.y < rect.center().y {
                        return (index - 1, usize::MAX);
                    }
                    if pointer.y <= rect.max.y {
                        return (index + 1, 0);
                    }
                }
                None => {}
            }
        }
        self.insertion_point()
    }

    /// While files are dragged over the window or an image is being moved:
    /// a caret where they would land (and an outline, for files).
    fn paint_drop_target(&self, ui: &egui::Ui, colors: &Colors) {
        let files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        if !files && self.dragging_image.is_none() {
            return;
        }
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            Id::unique("stickynotes-drop-target"),
        ));
        if files {
            let area = ui.clip_rect().shrink(4.0);
            painter.rect_stroke(area, 10, egui::Stroke::new(2.0, colors.accent), egui::StrokeKind::Inside);
            painter.text(
                area.center_top() + egui::vec2(0.0, 16.0),
                egui::Align2::CENTER_TOP,
                "Suelta para agregar las imágenes aquí",
                egui::FontId::proportional(13.0),
                colors.accent,
            );
        }
        let Some(pointer) = ui.ctx().input(|i| i.pointer.latest_pos()) else {
            return;
        };
        let (index, at) = self.drop_point(pointer);
        if let Some(BlockLayout::Text { galley, pos }) =
            self.doc.blocks.get(index).and_then(|b| self.layouts.get(&b.uid()))
        {
            let at = at.min(galley.text().chars().count());
            let caret = galley.pos_from_cursor(CCursor::new(at)).translate(pos.to_vec2());
            painter.line_segment(
                [caret.center_top(), caret.center_bottom()],
                egui::Stroke::new(2.5, colors.accent),
            );
        }
    }

    /// The text block and character where pasted content goes.
    fn insertion_point(&self) -> (usize, usize) {
        if let Some((uid, range)) = self.focused_text
            && let Some(index) = self.doc.index_of(uid)
        {
            return (index, range.primary.index.0);
        }
        if let Some(index) = self.selected_image.and_then(|uid| self.doc.index_of(uid)) {
            return (index + 1, 0);
        }
        let last = self.doc.blocks.len() - 1;
        let len = match &self.doc.blocks[last] {
            Block::Text { text, .. } => text.chars().count(),
            Block::Image { .. } => 0,
        };
        (last, len)
    }

    /// Keys while an image is selected.
    fn handle_image_keys(&mut self, ctx: &egui::Context, store: &Store, out: &mut EditorOutput) {
        let Some(uid) = self.selected_image else { return };
        let Some(index) = self.doc.index_of(uid) else {
            self.selected_image = None;
            return;
        };
        let pressed = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if pressed(Key::Delete) || pressed(Key::Backspace) {
            self.remove_image(index);
            out.changed = true;
        } else if pressed(Key::ArrowUp) || pressed(Key::ArrowLeft) {
            self.focus(self.doc.blocks[index - 1].uid(), usize::MAX);
        } else if pressed(Key::ArrowDown) || pressed(Key::ArrowRight) || pressed(Key::Enter) {
            self.focus(self.doc.blocks[index + 1].uid(), 0);
        } else if pressed(Key::Escape) {
            self.selected_image = None;
        } else if ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy)))
            && let Block::Image { path, .. } = &self.doc.blocks[index]
        {
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Copy)));
            if let Err(e) = clipboard::copy_image(&store.resolve(path)) {
                out.error = Some(format!("No se pudo copiar la imagen: {e}"));
            }
        }
    }

    /// Arrow keys, Backspace and Delete at the edges of a text block move to
    /// the image next to it.
    fn handle_text_keys(&mut self, ctx: &egui::Context) {
        let Some((uid, range)) = self.focused_text else { return };
        let Some(index) = self.doc.index_of(uid) else { return };
        let Some(BlockLayout::Text { galley, .. }) = self.layouts.get(&uid) else {
            return;
        };
        let cursor = range.primary;
        let collapsed = range.primary.index == range.secondary.index;
        let row = galley.layout_from_cursor(cursor).row;
        let last_row = galley.rows.len().saturating_sub(1);
        let at_start = collapsed && cursor.index.0 == 0;
        let at_end = collapsed && cursor.index.0 >= galley.text().chars().count();
        let prev_image = index
            .checked_sub(1)
            .and_then(|i| self.doc.blocks.get(i))
            .filter(|b| matches!(b, Block::Image { .. }))
            .map(Block::uid);
        let next_image = self
            .doc
            .blocks
            .get(index + 1)
            .filter(|b| matches!(b, Block::Image { .. }))
            .map(Block::uid);

        let consume = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let target = if let Some(image) = prev_image
            && ((row == 0 && consume(Key::ArrowUp)) || (at_start && consume(Key::Backspace)))
        {
            Some(image)
        } else if let Some(image) = next_image
            && ((row == last_row && consume(Key::ArrowDown)) || (at_end && consume(Key::Delete)))
        {
            Some(image)
        } else {
            None
        };
        if let Some(image) = target {
            self.select_image(ctx, image);
        }
    }
}

/// What happened to an image block this frame.
struct ImageBlockResponse {
    /// Click to select, drag to move, right click for the menu.
    response: egui::Response,
    /// The resize handle was dragged to this width.
    resized_to: Option<u32>,
}

/// Narrowest an image can be made, in points.
const MIN_IMAGE_WIDTH: f32 = 64.0;

/// One image in the note, with a resize handle at its bottom-right corner
/// while hovered or selected.
#[allow(clippy::too_many_arguments)]
fn image_block(
    ui: &mut egui::Ui,
    cache: &mut ImageCache,
    file: &std::path::Path,
    path_in_note: &str,
    alt: &str,
    width: Option<u32>,
    selected: bool,
    colors: &Colors,
) -> ImageBlockResponse {
    let mut resized_to = None;
    let response = match cache.get(ui.ctx(), file) {
        Entry::Ready(texture) => {
            let natural = texture.resolution_vec2();
            let available = ui.available_width();
            let scale = match width {
                Some(w) => (w as f32).min(available) / natural.x,
                None => (available / natural.x).min(MAX_IMAGE_HEIGHT / natural.y).min(1.0),
            };
            let image = egui::Image::new((texture.id(), natural * scale))
                .corner_radius(8)
                .sense(egui::Sense::click_and_drag());
            let response = ui.add(image);

            // Added after the image, so it wins the pointer over it.
            let handle_rect =
                egui::Rect::from_center_size(response.rect.right_bottom() - egui::vec2(9.0, 9.0), egui::vec2(18.0, 18.0));
            let handle = ui.interact(handle_rect, response.id.with("resize"), egui::Sense::drag());
            if handle.dragged() {
                let new_width = (response.rect.width() + handle.drag_delta().x).clamp(MIN_IMAGE_WIDTH, available);
                resized_to = Some(new_width.round() as u32);
            }
            let pointer_near = response.hovered() || handle.hovered() || handle.dragged();
            if selected || pointer_near {
                let painter = ui.painter();
                painter.circle(
                    handle_rect.center(),
                    if handle.hovered() || handle.dragged() { 7.0 } else { 5.5 },
                    colors.accent,
                    egui::Stroke::new(2.0, colors.base),
                );
            }
            handle.on_hover_cursor(egui::CursorIcon::ResizeNwSe);
            if !alt.is_empty() { response.on_hover_text(alt) } else { response }
        }
        Entry::Loading => {
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(ui.available_width().min(320.0), 120.0), egui::Sense::click());
            ui.painter().rect_filled(rect, 8, colors.card);
            egui::Spinner::new().paint_at(ui, egui::Rect::from_center_size(rect.center(), egui::vec2(20.0, 20.0)));
            response
        }
        Entry::Failed(error) => {
            let text = format!("No se pudo cargar {path_in_note}\n{error}");
            egui::Frame::new()
                .fill(colors.card)
                .stroke(egui::Stroke::new(1.0, colors.danger))
                .corner_radius(8)
                .inner_margin(10)
                .show(ui, |ui| ui.colored_label(colors.danger, text))
                .response
                .interact(egui::Sense::click())
        }
    };
    if selected {
        ui.painter().rect_stroke(
            response.rect.expand(3.0),
            10,
            egui::Stroke::new(2.0, colors.accent),
            egui::StrokeKind::Outside,
        );
    }
    let cursor = if response.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab };
    ImageBlockResponse {
        response: response.on_hover_cursor(cursor),
        resized_to,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Palette;

    struct Harness {
        ctx: egui::Context,
        store: Store,
        dir: std::path::PathBuf,
        editor: Editor,
    }

    impl Harness {
        fn new(name: &str, markdown: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("stickynotes-editor-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::fonts::definitions());
            let mut harness = Self {
                ctx,
                store: Store::at(dir.clone()).unwrap(),
                dir,
                editor: Editor::new("nota", markdown),
            };
            // Fonts apply on the next frame; the first frames also place the
            // cursor at the end of the first block.
            harness.frame(vec![]);
            harness.frame(vec![]);
            harness
        }

        fn frame(&mut self, events: Vec<Event>) -> EditorOutput {
            let colors = Colors::from(&Palette::default());
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                ..Default::default()
            };
            let mut out = EditorOutput::default();
            let (editor, store) = (&mut self.editor, &self.store);
            let mut full_output = self.ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let o = editor.ui(ui, store, &colors);
                    out.changed |= o.changed;
                    if o.error.is_some() {
                        out.error = o.error;
                    }
                });
            });
            full_output.textures_delta.clear(); // nothing renders in tests
            out
        }

        fn key(&mut self, key: Key) -> EditorOutput {
            self.key_with(Modifiers::NONE, key)
        }

        fn key_with(&mut self, modifiers: Modifiers, key: Key) -> EditorOutput {
            let press = |pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            let out = self.frame(vec![press(true), press(false)]);
            self.frame(vec![]); // apply focus requests
            out
        }

        fn markdown(&self) -> String {
            self.editor.doc.to_markdown()
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Harness {
        /// A note whose single image (200×100) has finished loading.
        fn with_loaded_image(name: &str, markdown_with_img: &str) -> Self {
            let mut h = Harness::new(name, markdown_with_img);
            let file = h.store.resolve("img.png");
            image::RgbaImage::from_pixel(200, 100, image::Rgba([10, 120, 200, 255])).save(&file).unwrap();
            // The first frames ran before the file existed: start over.
            h.editor = Editor::new("nota", markdown_with_img);
            for _ in 0..200 {
                h.frame(vec![]);
                if h.image_rect().is_some_and(|r| (r.width() - 200.0).abs() < 0.5) {
                    return h;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("the image never loaded");
        }

        fn image_rect(&self) -> Option<egui::Rect> {
            self.layouts_of_kind(|l| match l {
                BlockLayout::Image { rect } => Some(*rect),
                _ => None,
            })
        }

        fn layouts_of_kind<T>(&self, f: impl Fn(&BlockLayout) -> Option<T>) -> Option<T> {
            self.editor.doc.blocks.iter().find_map(|b| self.editor.layouts.get(&b.uid()).and_then(&f))
        }

        /// Presses at `from`, drags to `to` over a few frames, releases.
        fn drag(&mut self, from: egui::Pos2, to: egui::Pos2) {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(from)]);
            self.frame(vec![button(from, true)]);
            for step in 1..=5 {
                let pos = from + (to - from) * (step as f32 / 5.0);
                self.frame(vec![Event::PointerMoved(pos)]);
            }
            self.frame(vec![button(to, false)]);
            self.frame(vec![]);
        }
    }

    #[test]
    fn dragging_an_image_moves_it() {
        let mut h = Harness::with_loaded_image("move", "uno\n![](img.png)\ndos\ntres");
        let image = h.image_rect().unwrap();
        // The end of the last text block ("dos\ntres").
        let last = h.editor.doc.blocks.last().unwrap().uid();
        let Some(BlockLayout::Text { galley, pos }) = h.editor.layouts.get(&last) else {
            panic!("no layout for the last block");
        };
        let target = *pos + galley.size() - egui::vec2(1.0, 4.0);
        h.drag(image.center(), target);
        assert_eq!(h.markdown(), "uno\ndos\ntres\n![](img.png)");
        assert!(h.editor.selected_image.is_some(), "the moved image stays selected");
    }

    #[test]
    fn the_corner_handle_resizes_and_saves_the_width() {
        let mut h = Harness::with_loaded_image("resize", "![](img.png)");
        let image = h.image_rect().unwrap();
        let handle = image.right_bottom() - egui::vec2(9.0, 9.0);
        h.drag(handle, handle - egui::vec2(80.0, 0.0));
        assert_eq!(h.markdown(), "![|120](img.png)");
        assert!((h.image_rect().unwrap().width() - 120.0).abs() < 0.5);
    }

    #[test]
    fn typing_goes_to_the_end_of_the_first_block() {
        let mut h = Harness::new("typing", "hola");
        let out = h.frame(vec![Event::Text(" mundo".into())]);
        assert!(out.changed);
        assert_eq!(h.markdown(), "hola mundo");
    }

    #[test]
    fn arrow_down_selects_the_image_and_backspace_removes_it() {
        let mut h = Harness::new("arrows", "arriba\n![](x.png)\nabajo");
        h.key(Key::ArrowDown);
        let image_uid = h.editor.doc.blocks[1].uid();
        assert_eq!(h.editor.selected_image, Some(image_uid), "down from the last row selects the image");

        let out = h.key(Key::Backspace);
        assert!(out.changed);
        assert_eq!(h.markdown(), "arriba\nabajo");

        // The cursor is back in the joined text, where the image was.
        h.frame(vec![Event::Text("!".into())]);
        assert_eq!(h.markdown(), "arriba!\nabajo");
    }

    #[test]
    fn backspace_at_the_start_of_text_selects_the_image_before() {
        let mut h = Harness::new("backspace", "![](x.png)\ntexto");
        // Put the cursor at the start of "texto".
        let text_uid = h.editor.doc.blocks[2].uid();
        h.editor.focus(text_uid, 0);
        h.frame(vec![]);
        h.key(Key::Backspace);
        assert_eq!(h.editor.selected_image, Some(h.editor.doc.blocks[1].uid()));
        assert_eq!(h.markdown(), "![](x.png)\ntexto", "first Backspace only selects");
        h.key(Key::Escape);
        assert_eq!(h.editor.selected_image, None);
    }

    #[test]
    fn ctrl_z_undoes_typing_and_image_removal() {
        let mut h = Harness::new("undo", "arriba\n![](x.png)\nabajo");
        let image_uid = h.editor.doc.blocks[1].uid();
        h.frame(vec![Event::Text("!".into())]);
        assert_eq!(h.markdown(), "arriba!\n![](x.png)\nabajo");
        h.key(Key::ArrowDown);
        assert_eq!(h.editor.selected_image, Some(image_uid));
        h.key(Key::Delete);
        assert_eq!(h.markdown(), "arriba!\nabajo");

        let out = h.key_with(Modifiers::COMMAND, Key::Z);
        assert!(out.changed, "undo marks the note for saving");
        assert_eq!(h.markdown(), "arriba!\n![](x.png)\nabajo");
        assert_eq!(h.editor.selected_image, Some(image_uid), "the image is selected again");
        h.key_with(Modifiers::COMMAND, Key::Z);
        assert_eq!(h.markdown(), "arriba\n![](x.png)\nabajo");
        h.key_with(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        assert_eq!(h.markdown(), "arriba!\n![](x.png)\nabajo");
    }

    /// The bar's buttons one after another on the word at the cursor, as
    /// clicked (each click takes the focus off the text): color, another
    /// color, highlight on and off. No markup piles up, and the cursor
    /// stays in the word.
    #[test]
    fn color_then_highlight_from_the_bar() {
        let a = Format::Color(Some("#f38ba8"));
        let b = Format::Color(Some("#fab387"));
        let span = |hex: &str, inner: &str| format!("Gatito\n<span style=\"color:{hex}\">{inner}</span>");
        for (seq, expected) in [
            (vec![a, b, Format::Highlight, Format::Highlight], span("#fab387", "Hola")),
            (vec![Format::Highlight, a, b, Format::Highlight], "Gatito\n<span style=\"color:#fab387\">Hola</span>".to_owned()),
            (vec![a, Format::Highlight, b, Format::Highlight, Format::Highlight], span("#fab387", "==Hola==")),
        ] {
            let mut h = Harness::new("color-highlight", "Gatito\nHola");
            let uid = h.editor.doc.blocks[0].uid();
            h.editor.focus_request = Some(FocusRequest { uid, at: 9, anchor: None });
            for _ in 0..3 {
                h.frame(vec![]);
            }
            for f in &seq {
                h.ctx.memory_mut(|m| m.stop_text_input());
                h.frame(vec![]);
                h.editor.format(*f);
                h.frame(vec![]);
                h.frame(vec![]);
                let md = h.markdown();
                let caret = h.editor.caret.unwrap().at;
                let hola = md[..md.find("Hola").unwrap()].chars().count();
                assert!((hola..=hola + 4).contains(&caret), "{seq:?}: cursor {caret} out of the word in {md:?}");
            }
            assert_eq!(h.markdown(), expected, "{seq:?}");
        }
    }

    #[test]
    fn ctrl_b_bolds_the_word_and_the_bar_works_without_focus() {
        let mut h = Harness::new("format", "hola mundo");
        h.key_with(Modifiers::COMMAND, Key::B);
        assert_eq!(h.markdown(), "hola **mundo**");
        // Typing goes on where the cursor was: inside the word.
        h.frame(vec![Event::Text("s".into())]);
        assert_eq!(h.markdown(), "hola **mundos**");

        // The bar's buttons take the focus: the format still lands.
        h.ctx.memory_mut(|m| m.stop_text_input());
        h.frame(vec![]);
        h.editor.format(Format::Heading(1));
        h.frame(vec![]);
        assert_eq!(h.markdown(), "# hola **mundos**");
        h.editor.undo();
        h.frame(vec![]);
        assert_eq!(h.markdown(), "hola **mundos**");
    }

    #[test]
    fn a_click_never_lands_inside_hidden_markup() {
        let mut h = Harness::new("snap", "hola **mundo** fin");
        let (galley, pos) = h
            .layouts_of_kind(|l| match l {
                BlockLayout::Text { galley, pos } => Some((galley.clone(), *pos)),
                _ => None,
            })
            .unwrap();
        // Between the closing stars, which take no room.
        let at = pos + galley.pos_from_cursor(CCursor::new(13)).center().to_vec2();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frame(vec![Event::PointerMoved(at)]);
        h.frame(vec![button(true)]);
        h.frame(vec![button(false)]);
        h.frame(vec![]);
        let caret = h.editor.caret.expect("the click focused the text");
        assert!(![6, 13].contains(&caret.at), "the cursor split the stars: {}", caret.at);
        h.frame(vec![Event::Text("s".into())]);
        assert!(
            ["hola **mundos** fin", "hola **mundo**s fin"].contains(&h.markdown().as_str()),
            "{}",
            h.markdown()
        );
    }

    #[test]
    fn markup_never_shows_and_editing_keeps_it_whole() {
        let mut h = Harness::new("hidden", "hola **mundo** fin");
        let uid = h.editor.doc.blocks[0].uid();
        let stars_hidden = |h: &Harness| -> bool {
            let galley = h
                .layouts_of_kind(|l| match l {
                    BlockLayout::Text { galley, .. } => Some(galley.clone()),
                    _ => None,
                })
                .unwrap();
            let job = &galley.job;
            job.sections
                .iter()
                .filter(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0] == "**")
                .all(|s| s.format.font_id.size < 2.0)
        };
        let place = |h: &mut Harness, at: usize| {
            h.editor.focus_request = Some(FocusRequest { uid, at, anchor: None });
            for _ in 0..3 {
                h.frame(vec![]);
            }
        };
        // With the cursor right in the word: still hidden.
        place(&mut h, 9);
        assert!(stars_hidden(&h));

        // Backspace right after the stars: the "o" goes, not a star.
        place(&mut h, 14);
        h.key(Key::Backspace);
        assert_eq!(h.markdown(), "hola **mund** fin");
        // Delete right before the opening stars: the "m" goes.
        place(&mut h, 5);
        h.key(Key::Delete);
        assert_eq!(h.markdown(), "hola **und** fin");

        // Right from the end of "und" (8+... = 10): past the stars and the
        // space, in one press.
        place(&mut h, 10);
        h.key(Key::ArrowRight);
        assert_eq!(h.editor.caret.map(|c| c.at), Some(13));
        // And back.
        h.key(Key::ArrowLeft);
        h.key(Key::ArrowLeft);
        assert_eq!(h.editor.caret.map(|c| c.at), Some(9));
    }

    #[test]
    fn replacing_from_disk_can_be_undone() {
        let mut h = Harness::new("replace", "mío");
        h.editor.replace("de otro lado");
        let out = h.frame(vec![]);
        assert!(!out.changed, "the file already has it: nothing to save");
        assert_eq!(h.markdown(), "de otro lado");
        let out = h.key_with(Modifiers::COMMAND, Key::Z);
        assert!(out.changed, "going back is an edit, saved over the file");
        assert!(out.error.is_some_and(|e| e.contains("de fuera")), "and it says so");
        assert_eq!(h.markdown(), "mío");
    }

    #[test]
    fn typing_goes_on_after_a_reload_from_disk() {
        let mut h = Harness::new("reload-typing", "hola");
        h.editor.replace("hola de otro lado");
        h.frame(vec![]);
        h.frame(vec![Event::Text("!".into())]);
        assert_eq!(h.markdown(), "hola! de otro lado", "the cursor stays where it was");
    }

    #[test]
    fn a_slow_pasted_image_lands_where_ctrl_v_was_and_is_kept_on_closing() {
        let mut h = Harness::new("slow-paste", "uno\n![](x.png)\ndos");
        let first = h.editor.doc.blocks[0].uid();
        let (tx, rx) = std::sync::mpsc::channel();
        // Ctrl+V right after "u"; the data is still on its way...
        h.editor.pasting.push(Pasting { data: rx, spot: Some((first, 1)) });
        // ...when the user moves on to the last block.
        h.editor.focus(h.editor.doc.blocks[2].uid(), 3);
        h.frame(vec![]);
        tx.send(Ok(("image/png".to_owned(), b"png".to_vec()))).unwrap();
        let out = h.editor.wait_for_pastes(&h.store, std::time::Duration::from_secs(1));
        assert!(out.changed && out.error.is_none());
        let markdown = h.markdown();
        assert!(markdown.starts_with("u\n![](attachments/nota/pegado-"), "{markdown}");
        assert!(markdown.ends_with(".png)\nno\n![](x.png)\ndos"), "{markdown}");

        // A read that never sends: reported, not silently dropped.
        let (tx, rx) = std::sync::mpsc::channel::<PastedData>();
        h.editor.pasting.push(Pasting { data: rx, spot: None });
        drop(tx);
        let out = h.frame(vec![]);
        assert!(out.error.is_some());
    }

    #[test]
    fn copied_image_files_paste_as_images_and_ctrl_shift_v_as_text() {
        let mut h = Harness::new("paste-files", "antes");
        let source = h.dir.join("foto.png");
        image::RgbaImage::from_pixel(4, 3, image::Rgba([1, 2, 3, 255])).save(&source).unwrap();
        let path = source.display().to_string();
        let pasted = |plain| crate::wayland::Pasted {
            text: path.clone(),
            types: vec!["text/uri-list".into(), "text/plain".into()],
            uri_list: Some(format!("file://{path}\n")),
            plain,
        };

        crate::wayland::remember_pasted(&h.ctx, pasted(false));
        let out = h.frame(vec![Event::Paste(path.clone())]);
        assert!(out.changed);
        assert_eq!(h.markdown(), "antes\n![](attachments/nota/foto.png)");

        // Ctrl+Shift+V: the path, as text.
        h.editor.focus(h.editor.doc.blocks[0].uid(), usize::MAX);
        h.frame(vec![]);
        crate::wayland::remember_pasted(&h.ctx, pasted(true));
        h.frame(vec![Event::Paste(path.clone())]);
        assert_eq!(h.markdown(), format!("antes{path}\n![](attachments/nota/foto.png)"));
    }

    #[test]
    fn dropped_image_files_are_copied_and_inserted() {
        let mut h = Harness::new("drop", "antes");
        let source = h.dir.join("captura de pantalla.png");
        image::RgbaImage::from_pixel(4, 3, image::Rgba([200, 30, 60, 255])).save(&source).unwrap();
        let uri = format!("file://{}\r\n", source.display().to_string().replace(' ', "%20"));
        h.ctx.data_mut(|d| d.insert_temp(Id::unique("wayland-dropped-uri-list"), uri));
        let out = h.frame(vec![]);
        assert!(out.changed, "error: {:?}", out.error);
        assert_eq!(h.markdown(), "antes\n![](attachments/nota/captura-de-pantalla.png)");
        assert!(h.store.resolve("attachments/nota/captura-de-pantalla.png").is_file());
    }

    #[test]
    fn dropping_other_files_is_refused() {
        let mut h = Harness::new("drop-text", "antes");
        let source = h.dir.join("notas.txt");
        std::fs::write(&source, "x").unwrap();
        let uri = format!("file://{}\n", source.display());
        h.ctx.data_mut(|d| d.insert_temp(Id::unique("wayland-dropped-uri-list"), uri));
        let out = h.frame(vec![]);
        assert!(!out.changed);
        assert!(out.error.is_some());
        assert_eq!(h.markdown(), "antes");
    }
}
