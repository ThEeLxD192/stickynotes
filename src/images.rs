//! Images shown in notes: decoded in the background, downscaled to a
//! sensible size and uploaded once as egui textures.
//!
//! Decoding goes through a small shared queue: pasting thirty photos at
//! once decodes a few at a time instead of all thirty side by side (thirty
//! threads, each with a full-size image in memory).

use egui::ColorImage;
use egui::TextureHandle;
use egui::TextureOptions;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::SystemTime;

/// Wider images are scaled down when decoded: a note never shows them
/// bigger, and it keeps GPU memory small.
const MAX_SIDE: u32 = 1600;

/// Most images decoded at the same time.
const WORKERS: usize = 3;

struct Job {
    path: PathBuf,
    version: u64,
    done: Arc<Mutex<Vec<Decoded>>>,
    ctx: egui::Context,
}

/// Images waiting to be decoded, and how many threads are decoding.
/// Threads exist only while there is work: the last one leaves when the
/// queue is empty.
struct Queue {
    jobs: VecDeque<Job>,
    workers: usize,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { jobs: VecDeque::new(), workers: 0 });

fn submit(job: Job) {
    let mut queue = QUEUE.lock().unwrap();
    queue.jobs.push_back(job);
    if queue.workers < WORKERS {
        queue.workers += 1;
        std::thread::spawn(work);
    }
}

fn work() {
    loop {
        let job = {
            let mut queue = QUEUE.lock().unwrap();
            match queue.jobs.pop_front() {
                Some(job) => job,
                None => {
                    queue.workers -= 1;
                    return;
                }
            }
        };
        let result = decode(&job.path);
        job.done.lock().unwrap().push((job.path, job.version, result));
        job.ctx.request_repaint();
    }
}

pub enum Entry {
    Loading,
    Ready(TextureHandle),
    Failed(String),
}

/// A decoded image: its path, the version of the file it is, the result.
type Decoded = (PathBuf, u64, Result<ColorImage, String>);

/// The file's modification time and size when it was read.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

struct Slot {
    entry: Entry,
    stamp: Stamp,
    /// Goes up each time the file is read again: an older decode that
    /// finishes late is dropped.
    version: u64,
}

#[derive(Default)]
pub struct ImageCache {
    entries: HashMap<PathBuf, Slot>,
    done: Arc<Mutex<Vec<Decoded>>>,
}

fn decode(path: &Path) -> Result<ColorImage, String> {
    let img = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let img = if img.width().max(img.height()) > MAX_SIDE {
        img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

impl ImageCache {
    /// The image at `path`, starting to load it the first time.
    pub fn get(&mut self, ctx: &egui::Context, path: &Path) -> &Entry {
        let finished: Vec<Decoded> = std::mem::take(&mut *self.done.lock().unwrap());
        for (done_path, version, result) in finished {
            let Some(slot) = self.entries.get_mut(&done_path).filter(|s| s.version == version) else {
                continue;
            };
            slot.entry = match result {
                Ok(image) => Entry::Ready(ctx.load_texture(
                    done_path.to_string_lossy(),
                    image,
                    TextureOptions::LINEAR,
                )),
                Err(e) => Entry::Failed(e),
            };
        }

        if !self.entries.contains_key(path) {
            let slot = Slot { entry: Entry::Loading, stamp: stamp(path), version: 0 };
            self.entries.insert(path.to_owned(), slot);
            submit(Job { path: path.to_owned(), version: 0, done: self.done.clone(), ctx: ctx.clone() });
        }
        &self.entries[path].entry
    }

    /// Files may have changed on disk (see `watch.rs`): images whose file
    /// did are read again. The old picture stays until the new one is ready.
    pub fn refresh(&mut self, ctx: &egui::Context) {
        for (path, slot) in &mut self.entries {
            let now = stamp(path);
            if now != slot.stamp {
                slot.stamp = now;
                slot.version += 1;
                submit(Job { path: path.clone(), version: slot.version, done: self.done.clone(), ctx: ctx.clone() });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Polls the cache until `path` shows an image `width` wide.
    fn wait_for_width(cache: &mut ImageCache, ctx: &egui::Context, path: &Path, width: usize) {
        for _ in 0..400 {
            if let Entry::Ready(texture) = cache.get(ctx, path)
                && texture.resolution()[0] == width
            {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the image never became {width} wide");
    }

    #[test]
    fn images_changed_on_disk_are_read_again() {
        let dir = std::env::temp_dir().join(format!("stickynotes-images-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.png");
        image::RgbaImage::from_pixel(4, 3, image::Rgba([1, 2, 3, 255])).save(&path).unwrap();

        let ctx = egui::Context::default();
        let mut cache = ImageCache::default();
        wait_for_width(&mut cache, &ctx, &path, 4);

        // Unchanged: nothing is read again.
        cache.refresh(&ctx);
        assert!(matches!(cache.get(&ctx, &path), Entry::Ready(_)));

        image::RgbaImage::from_pixel(7, 3, image::Rgba([1, 2, 3, 255])).save(&path).unwrap();
        cache.refresh(&ctx);
        assert!(matches!(cache.get(&ctx, &path), Entry::Ready(_)), "the old picture stays meanwhile");
        wait_for_width(&mut cache, &ctx, &path, 7);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
