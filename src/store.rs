//! Notes on disk: one markdown file per note, so the folder works as an
//! Obsidian vault and can be synced with Syncthing or git.
//!
//! Layout: `$XDG_DATA_HOME/stickynotes/notes/<id>.md`. Deleted notes are moved
//! to `notes/.trash/`, which Obsidian also uses and hides.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct NoteMeta {
    pub id: String,
    pub title: String,
    pub modified: SystemTime,
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open() -> io::Result<Self> {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
        Self::at(data_home.join("stickynotes").join("notes"))
    }

    pub fn at(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.md"))
    }

    /// All notes, most recently modified first.
    pub fn list(&self) -> io::Result<Vec<NoteMeta>> {
        let mut notes = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let modified = entry.metadata()?.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let text = fs::read_to_string(&path).unwrap_or_default();
            notes.push(NoteMeta {
                id: id.to_owned(),
                title: title_of(&text),
                modified,
            });
        }
        notes.sort_by(|a, b| b.modified.cmp(&a.modified));
        Ok(notes)
    }

    pub fn load(&self, id: &str) -> io::Result<String> {
        fs::read_to_string(self.path(id))
    }

    /// Writes through a temporary file and a rename, so a crash mid-write
    /// never leaves a half-written note.
    pub fn save(&self, id: &str, text: &str) -> io::Result<()> {
        let tmp = self.dir.join(format!(".{id}.md.tmp"));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, self.path(id))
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

    /// Moves the note, and its attachments, to the trash folder instead of
    /// deleting them.
    pub fn trash(&self, id: &str) -> io::Result<()> {
        let trash = self.dir.join(".trash");
        fs::create_dir_all(&trash)?;
        let note = free_path(&trash, id, ".md");
        let attachments = self.attachments_dir(id);
        if attachments.is_dir() {
            let trash_attachments = trash.join(ATTACHMENTS);
            fs::create_dir_all(&trash_attachments)?;
            fs::rename(&attachments, free_path(&trash_attachments, id, ""))?;
        }
        fs::rename(self.path(id), note)
    }

    fn attachments_dir(&self, id: &str) -> PathBuf {
        self.dir.join(ATTACHMENTS).join(id)
    }

    /// Where an image path written in a note points to.
    pub fn resolve(&self, path_in_note: &str) -> PathBuf {
        self.dir.join(path_in_note)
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
    fn title_skips_blank_lines_and_heading_marks() {
        assert_eq!(title_of("\n\n## Compras  \n- pan"), "Compras");
        assert_eq!(title_of("   \n"), "Nota sin título");
    }
}
