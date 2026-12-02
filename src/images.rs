//! Images shown in notes: decoded on a background thread, downscaled to a
//! sensible size and uploaded once as egui textures.

use egui::ColorImage;
use egui::TextureHandle;
use egui::TextureOptions;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;

/// Wider images are scaled down when decoded: a note never shows them
/// bigger, and it keeps GPU memory small.
const MAX_SIDE: u32 = 1600;

pub enum Entry {
    Loading,
    Ready(TextureHandle),
    Failed(String),
}

type Decoded = (PathBuf, Result<ColorImage, String>);

#[derive(Default)]
pub struct ImageCache {
    entries: HashMap<PathBuf, Entry>,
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
        for (done_path, result) in finished {
            let entry = match result {
                Ok(image) => Entry::Ready(ctx.load_texture(
                    done_path.to_string_lossy(),
                    image,
                    TextureOptions::LINEAR,
                )),
                Err(e) => Entry::Failed(e),
            };
            self.entries.insert(done_path, entry);
        }

        if !self.entries.contains_key(path) {
            self.entries.insert(path.to_owned(), Entry::Loading);
            let done = self.done.clone();
            let ctx = ctx.clone();
            let path = path.to_owned();
            std::thread::spawn(move || {
                let result = decode(&path);
                done.lock().unwrap().push((path, result));
                ctx.request_repaint();
            });
        }
        &self.entries[path]
    }
}
