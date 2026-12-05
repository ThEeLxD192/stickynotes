//! Notes on disk: one markdown file per note, so the folder works as an
//! Obsidian vault and can be synced with Syncthing or git.
//!
//! Layout: `$XDG_DATA_HOME/stickynotes/notes/<id>.md`. Deleted notes are moved
//! to `notes/.trash/`, which Obsidian also uses and hides.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct NoteMeta {
    pub id: String,
    pub title: String,
    pub modified: SystemTime,
    /// The file's size when read: with `modified`, tells whether it changed.
    pub len: u64,
    /// When the note was made: from its id (the app names notes after their
    /// creation time), else its modification time. Files are replaced on
    /// every save, so the file system's birth time is no use.
    pub created: SystemTime,
    /// The whole text, for searching.
    pub text: String,
    /// `title` and `text` folded (see [`fold`]): searching compares with
    /// these instead of folding every note on every frame.
    pub folded_title: String,
    pub folded_text: String,
}

impl NoteMeta {
    /// Updates the folded copies after `title` or `text` changed.
    pub fn refold(&mut self) {
        self.folded_title = fold(&self.title);
        self.folded_text = fold(&self.text);
    }
}

/// What a note file looked like when it was last read or written: if it
/// changes, someone else wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    modified: SystemTime,
    len: u64,
}

/// A note in the trash. `name` is its file name there, without `.md`.
#[derive(Clone, Debug)]
pub struct TrashedNote {
    pub name: String,
    pub title: String,
    /// When it was moved to the trash.
    pub trashed: SystemTime,
    pub text: String,
}

pub struct Store {
    dir: PathBuf,
    /// Where bare file names (`![[foto.png]]`) were found in the folder,
    /// or that they weren't and when that was checked.
    found: Mutex<HashMap<String, (Option<PathBuf>, Instant)>>,
}

/// A bare name not found is looked for again after this long.
const LOOK_AGAIN_AFTER: Duration = Duration::from_secs(5);

impl Store {
    pub fn open() -> io::Result<Self> {
        let dir = Self::default_dir().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
        Self::at(dir)
    }

    /// Where [`Store::open`] keeps the notes.
    pub fn default_dir() -> Option<PathBuf> {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
        Some(data_home.join("stickynotes").join("notes"))
    }

    pub fn at(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        Ok(Self { dir, found: Mutex::new(HashMap::new()) })
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.md"))
    }

    /// All notes, most recently modified first.
    pub fn list(&self) -> io::Result<Vec<NoteMeta>> {
        self.list_reusing(&[])
    }

    /// Like [`Store::list`], but notes in `previous` whose file has the same
    /// modification time and size are kept as they are instead of read
    /// again: the folder only gets one `stat` per note.
    pub fn list_reusing(&self, previous: &[NoteMeta]) -> io::Result<Vec<NoteMeta>> {
        let previous: std::collections::HashMap<&str, &NoteMeta> =
            previous.iter().map(|n| (n.id.as_str(), n)).collect();
        let mut notes = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            // One note that can't be read (deleted right now by a sync tool)
            // is left out, not the whole list.
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            // Hidden files are not notes (as in Obsidian).
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).filter(|id| !id.starts_with('.')) else {
                continue;
            };
            let Ok(meta) = entry.metadata() else { continue };
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let len = meta.len();
            if let Some(known) = previous.get(id)
                && known.modified == modified
                && known.len == len
            {
                notes.push((*known).clone());
                continue;
            }
            let text = fs::read_to_string(&path).unwrap_or_default();
            let mut note = NoteMeta {
                id: id.to_owned(),
                title: title_of(&text),
                modified,
                len,
                created: created_from_id(id).unwrap_or(modified),
                text,
                folded_title: String::new(),
                folded_text: String::new(),
            };
            note.refold();
            notes.push(note);
        }
        notes.sort_by_key(|n| std::cmp::Reverse(n.modified));
        Ok(notes)
    }

    pub fn load(&self, id: &str) -> io::Result<String> {
        fs::read_to_string(self.path(id))
    }

    /// The note file's stamp; `None` if it doesn't exist.
    pub fn stamp(&self, id: &str) -> Option<Stamp> {
        let meta = fs::metadata(self.path(id)).ok()?;
        Some(Stamp {
            modified: meta.modified().ok()?,
            len: meta.len(),
        })
    }

    /// The folder's own modification time: it changes when notes are
    /// created, deleted or saved (saving renames a temporary file).
    pub fn dir_stamp(&self) -> Option<SystemTime> {
        fs::metadata(&self.dir).ok()?.modified().ok()
    }

    /// Writes the note, keeping now and then the text it replaces (see
    /// [`Store::keep_version`]).
    pub fn save(&self, id: &str, text: &str) -> io::Result<()> {
        if let Err(e) = self.keep_version(id, text) {
            log::warn!("no se pudo guardar una versión anterior de {id}: {e}");
        }
        self.write(id, text)
    }

    /// Writes through a temporary file and a rename, so a crash mid-write
    /// never leaves a half-written note.
    fn write(&self, id: &str, text: &str) -> io::Result<()> {
        let tmp = self.dir.join(format!(".{id}.md.tmp"));
        let result = (|| {
            let mut file = fs::File::create(&tmp)?;
            io::Write::write_all(&mut file, text.as_bytes())?;
            // On disk before the rename: a power cut right after it must
            // not leave an empty note in place of the old one.
            file.sync_all()?;
            fs::rename(&tmp, self.path(id))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    /// Where the earlier versions of a note are kept: `.history/<id>/`, one
    /// file per version, named after when it was written. Hidden, like
    /// `.trash`: Obsidian and the note list leave it alone.
    pub fn history_dir(&self, id: &str) -> PathBuf {
        self.dir.join(HISTORY).join(id)
    }

    /// Before the note becomes `new`: keeps the text on disk as a version
    /// if the last one kept is older than [`VERSION_EVERY`] (autosave
    /// writes every pause, and each would be a version), and drops the
    /// oldest past [`VERSIONS_KEPT`].
    fn keep_version(&self, id: &str, new: &str) -> io::Result<()> {
        let current = self.path(id);
        let old = match fs::read(&current) {
            Ok(old) if !old.is_empty() && old != new.as_bytes() => old,
            _ => return Ok(()),
        };
        let dir = self.history_dir(id);
        let mut versions = versions_in(&dir);
        if let Some(last) = versions.last() {
            let age = fs::metadata(last)?.modified()?.elapsed().unwrap_or_default();
            if age < VERSION_EVERY || fs::read(last)? == old {
                return Ok(());
            }
        }
        fs::create_dir_all(&dir)?;
        let written: chrono::DateTime<chrono::Local> = fs::metadata(&current)?.modified()?.into();
        let target = free_path(&dir, &written.format("%Y-%m-%d_%H-%M-%S").to_string(), ".md");
        fs::write(&target, &old)?;
        versions.push(target);
        while versions.len() > VERSIONS_KEPT {
            fs::remove_file(versions.remove(0))?;
        }
        Ok(())
    }

    /// Creates an empty note and returns its id (its creation time).
    pub fn create(&self) -> io::Result<String> {
        let base = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
        let mut id = base.clone();
        let mut n = 2;
        while self.path(&id).exists() {
            id = format!("{base}_{n}");
            n += 1;
        }
        fs::write(self.path(&id), "")?;
        Ok(id)
    }

    fn trash_dir(&self) -> PathBuf {
        self.dir.join(TRASH)
    }

    /// Moves the note, and its attachments, to the trash folder instead of
    /// deleting them. Returns its name in the trash.
    ///
    /// The note and its attachments get the same name there, and the note's
    /// links follow it, so the trash folder is consistent on its own (and
    /// Obsidian shows the images of a note in its trash).
    pub fn trash(&self, id: &str) -> io::Result<String> {
        let trash = self.trash_dir();
        let trash_attachments = trash.join(ATTACHMENTS);
        fs::create_dir_all(&trash)?;
        let name = free_name(id, |name| {
            !trash.join(format!("{name}.md")).exists() && !trash_attachments.join(name).exists()
        });
        let attachments = self.attachments_dir(id);
        let moved_attachments = attachments.is_dir();
        if moved_attachments {
            fs::create_dir_all(&trash_attachments)?;
            fs::rename(&attachments, trash_attachments.join(&name))?;
        }
        let target = trash.join(format!("{name}.md"));
        let moved = if name == id {
            fs::rename(self.path(id), &target)
        } else {
            fs::read_to_string(self.path(id))
                .and_then(|text| fs::write(&target, relink(&text, id, &name)))
                .and_then(|()| fs::remove_file(self.path(id)))
        };
        if let Err(e) = moved {
            // All or nothing: the note stays, with its images.
            if name != id {
                let _ = fs::remove_file(&target);
            }
            if moved_attachments {
                let _ = fs::rename(trash_attachments.join(&name), &attachments);
            }
            return Err(e);
        }
        Ok(name)
    }

    /// The notes in the trash, most recently trashed first.
    pub fn list_trash(&self) -> io::Result<Vec<TrashedNote>> {
        use std::os::unix::fs::MetadataExt;
        let mut notes = Vec::new();
        let entries = match fs::read_dir(self.trash_dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(notes),
            Err(e) => return Err(e),
        };
        for entry in entries {
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("md") || !path.is_file() {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            // Moving a file keeps its modification time but updates its
            // status change time: that is when it was trashed.
            let Ok(meta) = fs::metadata(&path) else { continue };
            let trashed = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(meta.ctime().max(0) as u64);
            let text = fs::read_to_string(&path).unwrap_or_default();
            notes.push(TrashedNote {
                name: name.to_owned(),
                title: title_of(&text),
                trashed,
                text,
            });
        }
        notes.sort_by_key(|n| std::cmp::Reverse(n.trashed));
        Ok(notes)
    }

    /// Takes a note out of the trash; returns its id. It keeps its old id
    /// unless a note already has it.
    pub fn restore(&self, name: &str) -> io::Result<String> {
        let trash = self.trash_dir();
        let source = trash.join(format!("{name}.md"));
        let text = fs::read_to_string(&source)?;
        let id = free_name(name, |id| !self.path(id).exists() && !self.attachments_dir(id).exists());
        let attachments = trash.join(ATTACHMENTS).join(name);
        let moved_attachments = attachments.is_dir();
        if moved_attachments {
            fs::create_dir_all(self.dir.join(ATTACHMENTS))?;
            fs::rename(&attachments, self.attachments_dir(&id))?;
        }
        let moved = if id == name {
            fs::rename(&source, self.path(&id))
        } else {
            self.write(&id, &relink(&text, name, &id)).and_then(|()| fs::remove_file(&source))
        };
        if let Err(e) = moved {
            // All or nothing: the note stays in the trash, with its images.
            if id != name && source.exists() {
                let _ = fs::remove_file(self.path(&id));
            }
            if moved_attachments {
                let _ = fs::rename(self.attachments_dir(&id), &attachments);
            }
            return Err(e);
        }
        Ok(id)
    }

    /// Deletes a note in the trash, and its attachments, for good.
    pub fn delete_trashed(&self, name: &str) -> io::Result<()> {
        let trash = self.trash_dir();
        let attachments = trash.join(ATTACHMENTS).join(name);
        if attachments.is_dir() {
            fs::remove_dir_all(attachments)?;
        }
        fs::remove_file(trash.join(format!("{name}.md")))?;
        // Its earlier versions go too (the name in the trash is its id,
        // unless another note took that id meanwhile).
        let history = self.history_dir(name);
        if history.is_dir() && !self.path(name).exists() {
            fs::remove_dir_all(history)?;
        }
        Ok(())
    }

    /// Deletes every note in the trash. Other files there (Obsidian puts
    /// what it deletes in the same folder) are left alone.
    pub fn empty_trash(&self) -> io::Result<()> {
        for note in self.list_trash()? {
            self.delete_trashed(&note.name)?;
        }
        Ok(())
    }

    fn attachments_dir(&self, id: &str) -> PathBuf {
        self.dir.join(ATTACHMENTS).join(id)
    }

    /// Files moved or appeared: bare names are looked for again.
    pub fn forget_lookups(&self) {
        self.found.lock().unwrap().clear();
    }

    /// Where an image path written in a note points to: relative to the
    /// notes folder. A bare file name (Obsidian's `![[foto.png]]`) that is
    /// not at the top is looked for in the whole folder, as Obsidian does:
    /// the match with the shortest path wins. Lookups are remembered (this
    /// runs every frame).
    pub fn resolve(&self, path_in_note: &str) -> PathBuf {
        let direct = self.dir.join(path_in_note);
        if path_in_note.contains('/') || path_in_note.is_empty() {
            return direct;
        }
        let mut found = self.found.lock().unwrap();
        match found.get(path_in_note) {
            Some((Some(path), _)) => return path.clone(),
            Some((None, at)) if at.elapsed() < LOOK_AGAIN_AFTER => return direct,
            _ => {}
        }
        let path = if direct.is_file() { Some(direct.clone()) } else { find_by_name(&self.dir, path_in_note) };
        found.insert(path_in_note.to_owned(), (path.clone(), Instant::now()));
        path.unwrap_or(direct)
    }

    /// Stores image bytes for a note; returns the path to write in it.
    pub fn add_attachment(&self, id: &str, stem: &str, ext: &str, bytes: &[u8]) -> io::Result<String> {
        let dir = self.attachments_dir(id);
        fs::create_dir_all(&dir)?;
        let target = free_path(&dir, &sanitize(stem), &format!(".{ext}"));
        fs::write(&target, bytes)?;
        self.relative(&target)
    }

    /// Copies an image file into the note's attachments, so the notes
    /// folder stays self-contained.
    pub fn import_attachment(&self, id: &str, source: &std::path::Path) -> io::Result<String> {
        let dir = self.attachments_dir(id);
        fs::create_dir_all(&dir)?;
        let stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or("imagen");
        let ext = source.extension().and_then(|s| s.to_str()).unwrap_or("png").to_ascii_lowercase();
        let target = free_path(&dir, &sanitize(stem), &format!(".{ext}"));
        fs::copy(source, &target)?;
        self.relative(&target)
    }

    fn relative(&self, path: &std::path::Path) -> io::Result<String> {
        path.strip_prefix(&self.dir)
            .ok()
            .and_then(|p| p.to_str())
            .map(str::to_owned)
            .ok_or_else(|| io::Error::other("ruta de adjunto inválida"))
    }
}

const ATTACHMENTS: &str = "attachments";
const TRASH: &str = ".trash";
const HISTORY: &str = ".history";
/// A note's text is kept as a version at most this often.
const VERSION_EVERY: Duration = Duration::from_secs(10 * 60);
/// Versions kept per note; older ones are deleted.
const VERSIONS_KEPT: usize = 30;

/// The versions in a history folder, oldest first.
fn versions_in(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut versions: Vec<PathBuf> = fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "md")).collect())
        .unwrap_or_default();
    versions.sort();
    versions
}

/// A file in `$XDG_STATE_HOME/stickynotes/`: where things that are about
/// this computer, not the notes, are kept (panel place, list order,
/// notes on the desktop).
pub fn state_file(name: &str) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(dir.join("stickynotes").join(name))
}

/// Writes a state file whole or not at all: to a temporary file first,
/// flushed to disk, then renamed over the old one. A plain write empties
/// the file before filling it, and a crash or power cut in between (a
/// reboot) would leave it empty or cut, and everything in it forgotten.
pub fn write_state(name: &str, bytes: &[u8]) {
    let Some(path) = state_file(name) else { return };
    let tmp = path.with_extension("json.tmp");
    let result = (|| {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut file = fs::File::create(&tmp)?;
        io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, &path)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        log::warn!("could not save {}: {e}", path.display());
    }
}

/// The file called `name` closest to the top of `dir`, skipping hidden
/// folders (`.trash`, `.obsidian`, `.git`).
fn find_by_name(dir: &std::path::Path, name: &str) -> Option<PathBuf> {
    let mut level = vec![dir.to_owned()];
    while !level.is_empty() {
        let mut next = Vec::new();
        let mut files = Vec::new();
        for folder in &level {
            let Ok(entries) = fs::read_dir(folder) else { continue };
            for entry in entries.flatten() {
                let file_name = entry.file_name();
                if file_name.to_str().is_some_and(|n| n.starts_with('.')) {
                    continue;
                }
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() {
                    next.push(entry.path());
                } else if file_name == name {
                    files.push(entry.path());
                }
            }
        }
        if !files.is_empty() {
            files.sort();
            return files.into_iter().next();
        }
        next.sort();
        level = next;
    }
    None
}

/// `base`, or `base_2`, `base_3`... the first one `free` accepts.
fn free_name(base: &str, free: impl Fn(&str) -> bool) -> String {
    let mut name = base.to_owned();
    let mut n = 2;
    while !free(&name) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

/// A note's links to its attachments folder, pointed at another one.
fn relink(text: &str, from: &str, to: &str) -> String {
    text.replace(&format!("{ATTACHMENTS}/{from}/"), &format!("{ATTACHMENTS}/{to}/"))
}

/// The time in an id made by [`Store::create`] (`2026-12-01_21-40-05`).
fn created_from_id(id: &str) -> Option<SystemTime> {
    use chrono::TimeZone;
    let stamp = id.get(..19)?;
    let naive = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d_%H-%M-%S").ok()?;
    let local = chrono::Local.from_local_datetime(&naive).earliest()?;
    Some(local.into())
}

/// `dir/name+suffix`, or `dir/name_2+suffix`... if taken.
fn free_path(dir: &std::path::Path, name: &str, suffix: &str) -> PathBuf {
    let mut target = dir.join(format!("{name}{suffix}"));
    let mut n = 2;
    while target.exists() {
        target = dir.join(format!("{name}_{n}{suffix}"));
        n += 1;
    }
    target
}

/// A file name safe in markdown links: letters, digits, `-` and `_`.
fn sanitize(stem: &str) -> String {
    let clean: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let clean = clean.trim_matches('-');
    if clean.is_empty() { "imagen".to_owned() } else { clean.chars().take(60).collect() }
}

/// Lowercase without accents, for searching: "Canción" finds "cancion".
/// Keeps line breaks where they were: line `n` of the result is line `n`
/// of `s`.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// The first non-empty line, without markdown heading marks.
pub fn title_of(text: &str) -> String {
    let line = text
        .lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if line.is_empty() {
        return "Nota sin título".to_owned();
    }
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    title
}

#[cfg(test)]
mod tests {
    use super::Store;
    use super::title_of;

    fn scratch_store(name: &str) -> (Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("stickynotes-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (Store::at(dir.clone()).unwrap(), dir)
    }

    #[test]
    fn create_save_list_and_trash() {
        let (store, dir) = scratch_store("roundtrip");
        let a = store.create().unwrap();
        let b = store.create().unwrap();
        assert_ne!(a, b, "two notes in the same second get different ids");

        store.save(&a, "# Compras\n- pan\n").unwrap();
        assert_eq!(store.load(&a).unwrap(), "# Compras\n- pan\n");
        let titles: Vec<_> = store.list().unwrap().into_iter().map(|n| n.title).collect();
        assert!(titles.contains(&"Compras".to_owned()));
        assert_eq!(titles.len(), 2, "temporary files are not listed");

        let rel = store.add_attachment(&a, "pegado 1", "png", b"png").unwrap();
        assert_eq!(rel, format!("attachments/{a}/pegado-1.png"));
        assert!(store.resolve(&rel).is_file());

        store.trash(&a).unwrap();
        assert!(dir.join(".trash/attachments").join(&a).join("pegado-1.png").is_file());
        let ids: Vec<_> = store.list().unwrap().into_iter().map(|n| n.id).collect();
        assert_eq!(ids, vec![b]);
        assert!(dir.join(".trash").join(format!("{a}.md")).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn listing_again_rereads_only_changed_notes() {
        let (store, dir) = scratch_store("relist");
        store.save("a", "uno").unwrap();
        store.save("b", "dos").unwrap();
        let mut notes = store.list().unwrap();
        // A stale title that only a reread would fix: kept if `a` is unchanged.
        notes.iter_mut().find(|n| n.id == "a").unwrap().title = "en caché".into();

        store.save("b", "tres!").unwrap();
        store.save("c", "cuatro").unwrap();
        let notes = store.list_reusing(&notes).unwrap();
        let title = |id: &str| notes.iter().find(|n| n.id == id).map(|n| n.title.clone());
        assert_eq!(title("a").as_deref(), Some("en caché"), "unchanged: not reread");
        assert_eq!(title("b").as_deref(), Some("tres!"), "changed: reread");
        assert_eq!(title("c").as_deref(), Some("cuatro"), "new: read");

        std::fs::remove_file(dir.join("a.md")).unwrap();
        let notes = store.list_reusing(&notes).unwrap();
        assert!(notes.iter().all(|n| n.id != "a"), "deleted: gone");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bare_names_are_found_anywhere_like_obsidian() {
        let (store, dir) = scratch_store("resolve");
        std::fs::create_dir_all(dir.join("attachments/x/sub")).unwrap();
        std::fs::create_dir_all(dir.join(".trash")).unwrap();
        std::fs::write(dir.join("attachments/x/sub/foto.png"), "a").unwrap();
        std::fs::write(dir.join("attachments/x/foto.png"), "b").unwrap();
        std::fs::write(dir.join(".trash/otra.png"), "c").unwrap();
        assert_eq!(store.resolve("foto.png"), dir.join("attachments/x/foto.png"), "shortest path wins");
        assert_eq!(store.resolve("otra.png"), dir.join("otra.png"), "hidden folders are skipped");
        assert_eq!(store.resolve("attachments/x/sub/foto.png"), dir.join("attachments/x/sub/foto.png"));
        std::fs::write(dir.join("foto.png"), "d").unwrap();
        assert_eq!(store.resolve("foto.png"), dir.join("attachments/x/foto.png"), "remembered");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn earlier_versions_are_kept_now_and_then() {
        let (store, dir) = scratch_store("versions");
        store.save("n", "uno").unwrap();
        assert!(!store.history_dir("n").exists(), "a new note has nothing earlier");
        store.save("n", "dos").unwrap();
        store.save("n", "tres").unwrap();
        let versions = super::versions_in(&store.history_dir("n"));
        assert_eq!(versions.len(), 1, "autosave doesn't make a version each time");
        assert_eq!(std::fs::read_to_string(&versions[0]).unwrap(), "uno");
        // Hidden: not a note, and not listed.
        std::fs::write(dir.join(".oculta.md"), "x").unwrap();
        let ids: Vec<_> = store.list().unwrap().into_iter().map(|n| n.id).collect();
        assert_eq!(ids, vec!["n".to_owned()]);
        // Deleted for good: its versions too.
        let name = store.trash("n").unwrap();
        store.delete_trashed(&name).unwrap();
        assert!(!store.history_dir("n").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_trash_that_fails_halfway_leaves_everything_in_place() {
        let (store, dir) = scratch_store("trash-fails");
        store.add_attachment("n", "foto", "png", b"png").unwrap();
        // The trash has an `n` already (so it goes in as `n_2`, rewritten),
        // and `n.md` can't be read.
        std::fs::create_dir_all(dir.join(".trash")).unwrap();
        std::fs::write(dir.join(".trash/n.md"), "otra").unwrap();
        std::fs::create_dir(dir.join("n.md")).unwrap();
        assert!(store.trash("n").is_err());
        assert!(dir.join("attachments/n/foto.png").is_file(), "its images are back");
        assert!(!dir.join(".trash/n_2.md").exists());
        assert!(!dir.join(".trash/attachments/n_2").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn title_skips_blank_lines_and_heading_marks() {
        assert_eq!(title_of("\n\n## Compras  \n- pan"), "Compras");
        assert_eq!(title_of("   \n"), "Nota sin título");
    }
}
