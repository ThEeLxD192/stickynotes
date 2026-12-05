//! Noticing files changed on disk without looking every few seconds.
//!
//! One thread waits on inotify for the notes folder (with its subfolders,
//! for images) and the wallpaper palette. When something there changes it
//! counts a new generation and asks every view for a frame; in that frame
//! each view sees the new generation and checks what it shows (the open
//! note's stamp, the list, its images, the palette). While nothing changes,
//! nothing wakes up.
//!
//! Without inotify (or if its thread stops), views go back to checking every
//! few seconds.

use rustix::fs::inotify;
use rustix::fd::OwnedFd;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

/// How often views look when inotify can't tell them.
const FALLBACK_EVERY: Duration = Duration::from_secs(2);

/// What happens in the notes folder: a note written, renamed or deleted.
const NOTES_EVENTS: inotify::WatchFlags = inotify::WatchFlags::CLOSE_WRITE
    .union(inotify::WatchFlags::MOVED_TO)
    .union(inotify::WatchFlags::MOVED_FROM)
    .union(inotify::WatchFlags::CREATE)
    .union(inotify::WatchFlags::DELETE)
    .union(inotify::WatchFlags::ONLYDIR);

/// The palette's folder may not exist yet: its parent tells when it does.
const PARENT_EVENTS: inotify::WatchFlags = inotify::WatchFlags::CREATE
    .union(inotify::WatchFlags::MOVED_TO)
    .union(inotify::WatchFlags::ONLYDIR);

struct Shared {
    generation: AtomicU64,
    /// The thread stopped: views look by themselves again.
    failed: AtomicBool,
    /// Views to wake, by subscription.
    views: Mutex<Vec<(u64, egui::Context)>>,
    next_id: AtomicU64,
}

impl Shared {
    fn wake_all(&self) {
        for (_, ctx) in self.views.lock().unwrap().iter() {
            ctx.request_repaint();
        }
    }
}

static SHARED: OnceLock<Option<Arc<Shared>>> = OnceLock::new();

fn shared() -> Option<&'static Arc<Shared>> {
    SHARED.get_or_init(start).as_ref()
}

/// The palette file, its folder and that folder's parent.
struct PalettePaths {
    file: PathBuf,
    dir: PathBuf,
    parent: PathBuf,
}

fn start() -> Option<Arc<Shared>> {
    if cfg!(test) {
        return None;
    }
    let notes = crate::store::Store::default_dir()?;
    let fd = match inotify::init(inotify::CreateFlags::CLOEXEC) {
        Ok(fd) => fd,
        Err(e) => {
            log::warn!("inotify no disponible ({e}): se revisa el disco cada pocos segundos");
            return None;
        }
    };
    let notes_wd = match inotify::add_watch(&fd, &notes, NOTES_EVENTS) {
        Ok(wd) => wd,
        Err(e) => {
            log::warn!("no se puede vigilar {} ({e}): se revisa cada pocos segundos", notes.display());
            return None;
        }
    };
    let palette = crate::theme::palette_path().and_then(|file| {
        let dir = file.parent()?.to_owned();
        let parent = dir.parent()?.to_owned();
        Some(PalettePaths { file, dir, parent })
    });
    let shared = Arc::new(Shared {
        generation: AtomicU64::new(0),
        failed: AtomicBool::new(false),
        views: Mutex::new(Vec::new()),
        next_id: AtomicU64::new(0),
    });
    let thread_shared = shared.clone();
    let spawned = std::thread::Builder::new()
        .name("stickynotes-watch".into())
        .spawn(move || {
            if let Err(e) = run(&fd, notes_wd, &notes, palette, &thread_shared) {
                log::warn!("dejo de vigilar el disco ({e}): se revisa cada pocos segundos");
            }
            thread_shared.failed.store(true, Ordering::Release);
            thread_shared.wake_all();
        });
    spawned.ok().map(|_| shared)
}

/// Watches the palette's folder if it exists; `None` if it doesn't.
fn watch_palette_dir(fd: &OwnedFd, palette: &PalettePaths) -> Option<i32> {
    let flags = NOTES_EVENTS | inotify::WatchFlags::DELETE_SELF;
    inotify::add_watch(fd, &palette.dir, flags).ok()
}

/// Hidden folders (`.trash`, `.obsidian`, `.git`) are not watched.
fn is_hidden(name: &OsStr) -> bool {
    name.as_bytes().starts_with(b".")
}

/// Watches the subfolders of `dir`, and theirs, for images.
fn watch_subfolders(fd: &OwnedFd, dir: &Path, folders: &mut HashMap<i32, PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if is_hidden(&entry.file_name()) || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = entry.path();
        if let Ok(wd) = inotify::add_watch(fd, &path, NOTES_EVENTS) {
            folders.insert(wd, path.clone());
        }
        watch_subfolders(fd, &path, folders);
    }
}

fn is_image(name: &OsStr) -> bool {
    crate::clipboard::is_image_file(Path::new(name))
}

fn run(
    fd: &OwnedFd,
    notes_wd: i32,
    notes: &Path,
    palette: Option<PalettePaths>,
    shared: &Shared,
) -> rustix::io::Result<()> {
    // Subfolders of the notes folder (attachments): images change there.
    let mut folders = HashMap::new();
    watch_subfolders(fd, notes, &mut folders);

    let palette_name = palette.as_ref().and_then(|p| p.file.file_name().map(OsStr::to_owned));
    let palette_dir_name = palette.as_ref().and_then(|p| p.dir.file_name().map(OsStr::to_owned));
    let mut palette_wd = palette.as_ref().and_then(|p| watch_palette_dir(fd, p));
    let parent_wd = palette.as_ref().and_then(|p| inotify::add_watch(fd, &p.parent, PARENT_EVENTS).ok());

    let mut buf = [MaybeUninit::<u8>::uninit(); 8192];
    let mut reader = inotify::Reader::new(fd, &mut buf);
    let mut relevant = false;
    loop {
        let (wd, flags, name) = match reader.next() {
            Ok(event) => (event.wd(), event.events(), event.file_name().map(|n| OsStr::from_bytes(n.to_bytes()).to_owned())),
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(e),
        };
        let name = name.as_deref();
        let new_folder = flags.contains(inotify::ReadFlags::ISDIR)
            && flags.intersects(inotify::ReadFlags::CREATE | inotify::ReadFlags::MOVED_TO)
            && name.is_some_and(|n| !is_hidden(n));
        if flags.contains(inotify::ReadFlags::QUEUE_OVERFLOW) {
            relevant = true;
        } else if wd == notes_wd || folders.contains_key(&wd) {
            let moved_out = flags.contains(inotify::ReadFlags::ISDIR)
                && flags.contains(inotify::ReadFlags::MOVED_FROM)
                && name.is_some_and(|n| !is_hidden(n));
            if flags.contains(inotify::ReadFlags::IGNORED) {
                // A folder went away: no more events from it.
                folders.remove(&wd);
            } else if moved_out && let Some(name) = name {
                // A folder moved away: its watches (and its subfolders')
                // would go on with the old paths. Dropped; if it moved
                // within the notes folder, its arrival watches it anew.
                let dir = if wd == notes_wd { notes.to_owned() } else { folders[&wd].clone() };
                let gone = dir.join(name);
                let stale: Vec<i32> = folders.iter().filter(|(_, p)| p.starts_with(&gone)).map(|(w, _)| *w).collect();
                for stale in stale {
                    let _ = inotify::remove_watch(fd, stale);
                    folders.remove(&stale);
                }
                relevant = true;
            } else if new_folder && let Some(name) = name {
                let dir = if wd == notes_wd { notes.to_owned() } else { folders[&wd].clone() };
                // A folder made or moved in: watch it (and what it holds).
                let path = dir.join(name);
                if let Ok(new_wd) = inotify::add_watch(fd, &path, NOTES_EVENTS) {
                    folders.insert(new_wd, path.clone());
                }
                watch_subfolders(fd, &path, &mut folders);
                relevant = true;
            }
            // Notes are `<id>.md` at the top; saving goes through
            // `.<id>.md.tmp`, which only matters once renamed. `.trash` is
            // the trash. Images anywhere.
            let top = wd == notes_wd;
            relevant |= name.is_some_and(|n| {
                is_image(n) || (top && (Path::new(n).extension() == Some(OsStr::new("md")) || n == ".trash"))
            });
        } else if Some(wd) == palette_wd {
            if flags.contains(inotify::ReadFlags::IGNORED) {
                // The folder went away; its parent says if it comes back.
                palette_wd = None;
                relevant = true;
            } else {
                relevant |= name.is_some() && name == palette_name.as_deref();
            }
        } else if Some(wd) == parent_wd && name.is_some() && name == palette_dir_name.as_deref() {
            if let Some(palette) = &palette {
                palette_wd = watch_palette_dir(fd, palette);
            }
            relevant = true;
        }
        // One wake-up for everything read at once (a save is a write and a
        // rename; a sync tool may bring many notes).
        if relevant && reader.is_buffer_empty() {
            relevant = false;
            shared.generation.fetch_add(1, Ordering::AcqRel);
            shared.wake_all();
        }
    }
}

/// One view's watch on the files: tells it, once per change, to check them.
pub struct DiskWatch {
    subscription: Option<u64>,
    seen: Option<u64>,
    last_look: Option<Instant>,
}

impl DiskWatch {
    pub fn new() -> Self {
        Self { subscription: None, seen: None, last_look: None }
    }

    /// Whether the files may have changed since the last call (the first
    /// call says yes). `ctx` is woken when they change.
    pub fn changed(&mut self, ctx: &egui::Context) -> bool {
        if let Some(shared) = shared()
            && !shared.failed.load(Ordering::Acquire)
        {
            if self.subscription.is_none() {
                let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
                shared.views.lock().unwrap().push((id, ctx.clone()));
                self.subscription = Some(id);
            }
            // After subscribing: a change from now on wakes this view.
            let generation = shared.generation.load(Ordering::Acquire);
            let changed = self.seen != Some(generation);
            self.seen = Some(generation);
            return changed;
        }
        ctx.request_repaint_after(FALLBACK_EVERY);
        let due = self.last_look.is_none_or(|t| t.elapsed() >= FALLBACK_EVERY);
        if due {
            self.last_look = Some(Instant::now());
        }
        due
    }
}

impl Drop for DiskWatch {
    fn drop(&mut self) {
        if let (Some(id), Some(shared)) = (self.subscription, SHARED.get().and_then(Option::as_ref)) {
            shared.views.lock().unwrap().retain(|(view, _)| *view != id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The watch thread on `notes`, as the app runs it; the generation
    /// counts what it found relevant.
    fn watching(notes: &Path) -> Arc<Shared> {
        let shared = Arc::new(Shared {
            generation: AtomicU64::new(0),
            failed: AtomicBool::new(false),
            views: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(0),
        });
        let fd = inotify::init(inotify::CreateFlags::CLOEXEC).unwrap();
        let notes_wd = inotify::add_watch(&fd, notes, NOTES_EVENTS).unwrap();
        let (thread_shared, notes) = (shared.clone(), notes.to_owned());
        // Runs until the test process ends.
        std::thread::spawn(move || run(&fd, notes_wd, &notes, None, &thread_shared));
        // Its subfolders are watched before anything else happens.
        std::thread::sleep(Duration::from_millis(100));
        shared
    }

    /// Whether the generation moves past `from` within a short while.
    fn bumps(shared: &Shared, from: u64) -> bool {
        let until = Instant::now() + Duration::from_millis(400);
        while Instant::now() < until {
            if shared.generation.load(Ordering::Acquire) > from {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// Waits for the events of what was just done, and returns the count.
    fn settle(shared: &Shared) -> u64 {
        std::thread::sleep(Duration::from_millis(200));
        shared.generation.load(Ordering::Acquire)
    }

    #[test]
    fn folders_moved_in_out_and_around_are_followed() {
        let root = std::env::temp_dir().join(format!("stickynotes-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (notes, outside) = (root.join("notes"), root.join("outside"));
        std::fs::create_dir_all(notes.join("attachments/a/sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let shared = watching(&notes);

        // Moved within: what is made in it afterwards, deep down, counts.
        std::fs::rename(notes.join("attachments/a"), notes.join("attachments/b")).unwrap();
        let seen = settle(&shared);
        std::fs::create_dir(notes.join("attachments/b/sub/nueva")).unwrap();
        let seen_dir = settle(&shared);
        std::fs::write(notes.join("attachments/b/sub/nueva/foto.png"), "x").unwrap();
        assert!(bumps(&shared, seen.max(seen_dir)), "an image in a folder made in a moved one");

        // Moved out: what happens there no longer wakes the views.
        std::fs::rename(notes.join("attachments/b"), outside.join("b")).unwrap();
        let seen = settle(&shared);
        std::fs::write(outside.join("b/sub/otra.png"), "x").unwrap();
        assert!(!bumps(&shared, seen), "an image outside the notes folder");

        // And back in: watched again.
        std::fs::rename(outside.join("b"), notes.join("attachments/c")).unwrap();
        let seen = settle(&shared);
        std::fs::write(notes.join("attachments/c/sub/tercera.png"), "x").unwrap();
        assert!(bumps(&shared, seen), "an image in a folder moved back in");
        std::fs::remove_dir_all(root).unwrap();
    }
}
