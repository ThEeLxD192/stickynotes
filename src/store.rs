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

    /// Moves the note to the trash folder instead of deleting it.
    pub fn trash(&self, id: &str) -> io::Result<()> {
        let trash = self.dir.join(".trash");
        fs::create_dir_all(&trash)?;
        let mut target = trash.join(format!("{id}.md"));
        let mut n = 2;
        while target.exists() {
            target = trash.join(format!("{id}_{n}.md"));
            n += 1;
        }
        fs::rename(self.path(id), target)
    }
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

        store.trash(&a).unwrap();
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
