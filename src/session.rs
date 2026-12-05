//! A note open in an editor, and its file: saving, and noticing when
//! someone else (Obsidian, git, Syncthing, another stickynotes view) wrote
//! the file.
//!
//! The rule: never overwrite a change made elsewhere. Before every save the
//! file's stamp is checked against what was last read or written. If the
//! file changed and the editor has nothing unsaved, the editor simply shows
//! the new text; if both changed, saving stops and the user picks a side.

use crate::editor::Editor;
use crate::store::Stamp;
use crate::store::Store;
use crate::theme::Colors;
use std::time::Duration;
use std::time::Instant;

/// Time without typing before the note is written to disk.
pub const AUTOSAVE_AFTER: Duration = Duration::from_millis(800);

/// The line under a version set aside on closing (see [`Session::set_aside`]).
const SET_ASIDE_NOTE: &str = "\n> Versión guardada aparte al cerrar: la nota cambió o se borró fuera de la app mientras la editabas.\n";

/// Longest wait, on closing, for images still being pasted.
const PASTE_WAIT: Duration = Duration::from_secs(3);

/// The file changed under unsaved edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// Someone else wrote it.
    Changed,
    /// Someone else deleted it.
    Deleted,
}

/// What a check of the file found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskChange {
    None,
    /// The new text is in the editor.
    Reloaded,
    /// The file is gone and nothing was unsaved: the note was deleted.
    Deleted,
    /// Both changed: see [`Session::conflict`].
    Conflict,
}

pub struct Session {
    pub editor: Editor,
    id: String,
    dirty_since: Option<Instant>,
    /// The file as last read or written: its stamp and text.
    disk_stamp: Option<Stamp>,
    disk_text: String,
    pub conflict: Option<Conflict>,
}

impl Session {
    pub fn open(store: &Store, id: &str) -> std::io::Result<Self> {
        let stamp = store.stamp(id);
        let text = store.load(id)?;
        Ok(Self {
            editor: Editor::new(id, &text),
            id: id.to_owned(),
            dirty_since: None,
            disk_stamp: stamp,
            disk_text: text,
            conflict: None,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty_since.is_some()
    }

    /// The editor changed the note.
    pub fn changed(&mut self) {
        self.dirty_since = Some(Instant::now());
    }

    /// Puts in the images still being pasted (waiting a little for them),
    /// so a save right before closing doesn't leave them out.
    pub fn finish_pastes(&mut self, store: &Store) -> Option<String> {
        let out = self.editor.wait_for_pastes(store, PASTE_WAIT);
        if out.changed {
            self.changed();
        }
        out.error
    }

    /// Writes the note if it has unsaved changes and the file wasn't changed
    /// elsewhere meanwhile. `Ok(true)` if it was written.
    pub fn save(&mut self, store: &Store) -> Result<bool, String> {
        if self.dirty_since.is_none() || self.conflict.is_some() {
            return Ok(false);
        }
        if self.check(store) == DiskChange::Conflict {
            return Ok(false);
        }
        self.write(store)
    }

    fn write(&mut self, store: &Store) -> Result<bool, String> {
        let text = self.editor.doc.to_markdown();
        store.save(&self.id, &text).map_err(|e| format!("No se pudo guardar: {e}"))?;
        self.disk_stamp = store.stamp(&self.id);
        self.disk_text = text;
        self.dirty_since = None;
        Ok(true)
    }

    /// Saves once typing has paused. `Ok(true)` if it wrote the file.
    pub fn autosave(&mut self, store: &Store, ctx: &egui::Context) -> Result<bool, String> {
        let Some(since) = self.dirty_since else { return Ok(false) };
        let elapsed = since.elapsed();
        if elapsed >= AUTOSAVE_AFTER {
            self.save(store)
        } else {
            ctx.request_repaint_after(AUTOSAVE_AFTER - elapsed);
            Ok(false)
        }
    }

    /// Compares the file with what was last read or written, and acts.
    /// Views call it when the notes folder changed (see `watch.rs`).
    pub fn check(&mut self, store: &Store) -> DiskChange {
        if self.conflict.is_some() {
            return DiskChange::Conflict;
        }
        let stamp = store.stamp(&self.id);
        if stamp == self.disk_stamp {
            return DiskChange::None;
        }
        let Some(stamp) = stamp else {
            if self.is_dirty() {
                self.conflict = Some(Conflict::Deleted);
                return DiskChange::Conflict;
            }
            return DiskChange::Deleted;
        };
        let Ok(text) = store.load(&self.id) else {
            // Being replaced right now: look again next time.
            return DiskChange::None;
        };
        self.disk_stamp = Some(stamp);
        if text == self.disk_text {
            // Touched, or rewritten with the same text.
            return DiskChange::None;
        }
        self.disk_text = text;
        if self.is_dirty() {
            self.conflict = Some(Conflict::Changed);
            return DiskChange::Conflict;
        }
        self.editor.replace(&self.disk_text);
        DiskChange::Reloaded
    }

    /// The note is about to close (the panel, the app, the session) with a
    /// conflict unresolved: the editor's text can't go over the file, and
    /// closing would lose it. It goes to a new note instead, with a line
    /// saying why. Returns that note's id.
    pub fn set_aside(&mut self, store: &Store) -> Result<Option<String>, String> {
        if self.conflict.is_none() || !self.is_dirty() {
            return Ok(None);
        }
        let mut text = self.editor.doc.to_markdown();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(SET_ASIDE_NOTE);
        let id = store.create().and_then(|id| store.save(&id, &text).map(|()| id));
        let id = id.map_err(|e| format!("No se pudo guardar aparte la versión en conflicto: {e}"))?;
        // Kept: nothing left to lose here.
        self.conflict = None;
        self.dirty_since = None;
        Ok(Some(id))
    }

    /// Ends a conflict keeping the text in the editor: it is written over
    /// the file (or recreates it).
    pub fn keep_mine(&mut self, store: &Store) -> Result<(), String> {
        self.conflict = None;
        self.dirty_since.get_or_insert_with(Instant::now);
        self.write(store).map(|_| ())
    }

    /// Ends a conflict taking the file's text. `false` if the file is gone
    /// (the caller closes the note).
    pub fn take_theirs(&mut self, store: &Store) -> bool {
        self.conflict = None;
        self.dirty_since = None;
        match (store.load(&self.id), store.stamp(&self.id)) {
            (Ok(text), stamp) => {
                self.editor.replace(&text);
                self.disk_text = text;
                self.disk_stamp = stamp;
                true
            }
            (Err(_), _) => false,
        }
    }
}

/// What the user picked in the conflict banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    KeepMine,
    TakeTheirs,
}

/// A banner over the note while its file and the editor disagree.
pub fn conflict_banner(ui: &mut egui::Ui, conflict: &Conflict, colors: &Colors, compact: bool) -> Option<Resolution> {
    let mut picked = None;
    egui::Frame::new()
        .fill(colors.danger.gamma_multiply(0.14))
        .stroke(egui::Stroke::new(1.0, colors.danger))
        .corner_radius(crate::theme::RADIUS)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (text, mine, theirs) = match conflict {
                Conflict::Changed => (
                    "Esta nota cambió fuera de la app mientras la editabas. No se guarda hasta que elijas.",
                    "Quedarme con la mía",
                    "Cargar la del disco",
                ),
                Conflict::Deleted => (
                    "Esta nota se borró fuera de la app mientras la editabas.",
                    "Volver a guardarla",
                    "Descartarla",
                ),
            };
            ui.label(egui::RichText::new(text).color(colors.text).size(if compact { 12.0 } else { 13.0 }));
            ui.horizontal_wrapped(|ui| {
                if ui.button(mine).clicked() {
                    picked = Some(Resolution::KeepMine);
                }
                if ui.button(theirs).clicked() {
                    picked = Some(Resolution::TakeTheirs);
                }
            });
        });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> (Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("stickynotes-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (Store::at(dir.clone()).unwrap(), dir)
    }

    /// Writes the note as another program would, with a later mtime.
    fn write_elsewhere(dir: &std::path::Path, id: &str, text: &str) {
        let path = dir.join(format!("{id}.md"));
        std::fs::write(&path, text).unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    }

    #[test]
    fn outside_changes_reload_a_clean_note() {
        let (store, dir) = scratch("reload");
        store.save("n", "uno").unwrap();
        let mut s = Session::open(&store, "n").unwrap();
        write_elsewhere(&dir, "n", "dos");
        assert_eq!(s.check(&store), DiskChange::Reloaded);
        assert_eq!(s.editor.doc.to_markdown(), "dos");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn outside_changes_never_get_overwritten() {
        let (store, dir) = scratch("conflict");
        store.save("n", "uno").unwrap();
        let mut s = Session::open(&store, "n").unwrap();
        s.editor.doc.blocks[0] = crate::doc::Block::Text { uid: 1, text: "mío".into(), implicit: false };
        s.changed();
        write_elsewhere(&dir, "n", "de otro");

        assert_eq!(s.save(&store), Ok(false));
        assert_eq!(s.conflict, Some(Conflict::Changed));
        assert_eq!(store.load("n").unwrap(), "de otro", "the other change is kept");

        s.keep_mine(&store).unwrap();
        assert_eq!(store.load("n").unwrap(), "mío");
        assert_eq!(s.conflict, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn closing_with_a_conflict_sets_the_edits_aside() {
        let (store, dir) = scratch("aside");
        store.save("n", "uno").unwrap();
        let mut s = Session::open(&store, "n").unwrap();
        s.editor.doc.blocks[0] = crate::doc::Block::Text { uid: 1, text: "mío".into(), implicit: false };
        s.changed();
        write_elsewhere(&dir, "n", "de otro");
        assert_eq!(s.save(&store), Ok(false));

        let aside = s.set_aside(&store).unwrap().expect("a new note");
        assert_eq!(store.load("n").unwrap(), "de otro", "the other change stays");
        let text = store.load(&aside).unwrap();
        assert!(text.starts_with("mío\n\n> Versión guardada aparte"), "{text}");
        assert_eq!(s.set_aside(&store), Ok(None), "only once");
        // Nothing unsaved, or no conflict: nothing set aside.
        let mut clean = Session::open(&store, "n").unwrap();
        assert_eq!(clean.set_aside(&store), Ok(None));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deleting_elsewhere() {
        let (store, dir) = scratch("deleted");
        store.save("n", "uno").unwrap();
        let mut s = Session::open(&store, "n").unwrap();
        std::fs::remove_file(dir.join("n.md")).unwrap();
        assert_eq!(s.check(&store), DiskChange::Deleted);

        store.save("m", "uno").unwrap();
        let mut s = Session::open(&store, "m").unwrap();
        s.changed();
        std::fs::remove_file(dir.join("m.md")).unwrap();
        assert_eq!(s.save(&store), Ok(false));
        assert_eq!(s.conflict, Some(Conflict::Deleted));
        assert!(!s.take_theirs(&store), "nothing left to load: the note closes");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
