//! Previews of images, videos and PDFs, and the pictures shown on folders.
//! Decoding runs on worker threads; the most recently requested item goes
//! first, so what is on screen appears before what was scrolled past.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;

use eframe::egui::{self, ColorImage, TextureHandle};
use image::{DynamicImage, ImageDecoder, ImageReader};

use crate::files::{Category, Entry};

/// Longest edge of a preview in pixels.
const FILE_EDGE: u32 = 384;
/// Longest edge of the one large preview (Quick Look, preview pane).
const LARGE_EDGE: u32 = 1600;
/// Longest edge of a picture on a folder.
const FOLDER_EDGE: u32 = 128;
/// Pictures shown on one folder.
const PER_FOLDER: usize = 4;
/// Directory entries looked at when searching a folder for pictures.
const SCAN_LIMIT: usize = 2000;
/// Larger image files are not decoded.
const MAX_FILE: u64 = 60_000_000;
/// The cache is emptied when it holds this many items.
const CACHE_LIMIT: usize = 600;

/// Path, modification time and longest edge.
type Key = (PathBuf, Option<SystemTime>, u32);

enum Slot {
    Pending,
    Ready(Vec<TextureHandle>),
}

struct Request {
    key: Key,
    folder: bool,
}

type Queue = Arc<(Mutex<Vec<Request>>, Condvar)>;

pub struct Thumbs {
    cache: RefCell<HashMap<Key, Slot>>,
    queue: Queue,
    results: Receiver<(Key, Vec<ColorImage>)>,
}

impl Thumbs {
    pub fn new(ctx: &egui::Context) -> Thumbs {
        let queue: Queue = Arc::default();
        let (sender, results) = channel();
        for _ in 0..2 {
            let (queue, sender, ctx) = (queue.clone(), sender.clone(), ctx.clone());
            std::thread::spawn(move || work(queue, sender, ctx));
        }
        Thumbs {
            cache: RefCell::default(),
            queue,
            results,
        }
    }

    /// Uploads finished previews to the GPU.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let cache = self.cache.get_mut();
        for (key, images) in self.results.try_iter() {
            // A large preview that was dropped meanwhile stays dropped.
            if key.2 == LARGE_EDGE && !cache.contains_key(&key) {
                continue;
            }
            let textures = images
                .into_iter()
                .map(|image| ctx.load_texture("thumb", image, egui::TextureOptions::LINEAR))
                .collect();
            cache.insert(key, Slot::Ready(textures));
        }
    }

    /// Whether this kind of file can have a preview.
    pub fn supports(entry: &Entry) -> bool {
        let ext = entry.extension();
        !entry.is_dir
            && match Category::of(&ext) {
                Category::Image => matches!(
                    ext.as_str(),
                    "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
                ),
                Category::Video | Category::Pdf => true,
                _ => false,
            }
    }

    /// The preview of a file, or up to four pictures from a folder. Empty
    /// while loading or when there is nothing to show.
    pub fn get(&self, entry: &Entry) -> Vec<TextureHandle> {
        if !entry.is_dir && !Thumbs::supports(entry) {
            return Vec::new();
        }
        let edge = if entry.is_dir { FOLDER_EDGE } else { FILE_EDGE };
        self.request((entry.path.clone(), entry.modified, edge), entry.is_dir)
    }

    /// A sharp preview for a single big display. Falls back to the small one
    /// while the large one is loading. Only one large preview is kept.
    pub fn large(&self, entry: &Entry) -> Option<TextureHandle> {
        if !Thumbs::supports(entry) {
            return None;
        }
        let key = (entry.path.clone(), entry.modified, LARGE_EDGE);
        self.cache
            .borrow_mut()
            .retain(|k, _| k.2 != LARGE_EDGE || *k == key);
        self.request(key, false)
            .pop()
            .or_else(|| self.get(entry).pop())
    }

    fn request(&self, key: Key, folder: bool) -> Vec<TextureHandle> {
        let mut cache = self.cache.borrow_mut();
        match cache.get(&key) {
            Some(Slot::Ready(textures)) => textures.clone(),
            Some(Slot::Pending) => Vec::new(),
            None => {
                if cache.len() >= CACHE_LIMIT {
                    cache.retain(|_, slot| matches!(slot, Slot::Pending));
                }
                cache.insert(key.clone(), Slot::Pending);
                let (lock, wake) = &*self.queue;
                if let Ok(mut queue) = lock.lock() {
                    queue.push(Request { key, folder });
                    wake.notify_one();
                }
                Vec::new()
            }
        }
    }
}

extern "C" {
    fn nice(increment: i32) -> i32;
}

fn work(queue: Queue, sender: Sender<(Key, Vec<ColorImage>)>, ctx: egui::Context) {
    // Decoding pictures must never take the processor from the window.
    // SAFETY: `nice` only changes the priority of the calling thread.
    unsafe {
        nice(10);
    }
    let (lock, wake) = &*queue;
    loop {
        let request = {
            let Ok(mut pending) = lock.lock() else { return };
            loop {
                if let Some(request) = pending.pop() {
                    break request;
                }
                let Ok(next) = wake.wait(pending) else { return };
                pending = next;
            }
        };
        let path = &request.key.0;
        // A broken file must not take the worker down with it.
        let images = std::panic::catch_unwind(|| {
            if request.folder {
                pictures_in(path)
                    .iter()
                    .filter_map(|p| decode(p, FOLDER_EDGE))
                    .collect()
            } else {
                preview(path, request.key.2).into_iter().collect::<Vec<_>>()
            }
        })
        .unwrap_or_default();
        if sender.send((request.key, images)).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

/// The newest visible pictures directly inside `dir`.
fn pictures_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(SystemTime, PathBuf)> = read
        .flatten()
        .take(SCAN_LIMIT)
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter(|e| {
            let ext = e.path().extension().map(|x| x.to_ascii_lowercase());
            matches!(
                ext.as_ref().and_then(|x| x.to_str()),
                Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
            )
        })
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            (meta.is_file() && meta.len() <= MAX_FILE).then(|| (meta.modified().ok(), e.path()))
        })
        .map(|(time, path)| (time.unwrap_or(SystemTime::UNIX_EPOCH), path))
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found
        .into_iter()
        .take(PER_FOLDER)
        .map(|(_, path)| path)
        .collect()
}

fn preview(path: &Path, edge: u32) -> Option<ColorImage> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    match Category::of(&ext) {
        Category::Video => from_tool(Command::new("ffmpegthumbnailer").arg("-i").arg(path).args([
            "-o",
            "-",
            "-c",
            "png",
            "-s",
            &edge.to_string(),
        ])),
        Category::Pdf => from_tool(
            Command::new("pdftoppm")
                .args(["-png", "-singlefile", "-scale-to", &edge.to_string()])
                .arg(path),
        ),
        _ => decode(path, edge),
    }
}

/// Reads a PNG that an external thumbnailer writes to standard output.
fn from_tool(command: &mut Command) -> Option<ColorImage> {
    let output = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let image = image::load_from_memory(&output.stdout).ok()?;
    Some(color_image(image))
}

fn decode(path: &Path, edge: u32) -> Option<ColorImage> {
    // Not a regular file (a FIFO would block) or too large: skip.
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let mut reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(300_000_000);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    if image.width() > edge || image.height() > edge {
        image = image.thumbnail(edge, edge);
    }
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Some(color_image(image))
}

fn color_image(image: DynamicImage) -> ColorImage {
    let rgba = image.to_rgba8();
    ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_decodes_pictures() {
        let dir = std::env::temp_dir().join(format!("origin-thumbs-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(800, 400)
            .save(dir.join("wide.png"))
            .unwrap();
        fs::write(dir.join("broken.jpg"), b"not a picture").unwrap();
        fs::write(dir.join(".hidden.png"), b"x").unwrap();
        fs::write(dir.join("notes.txt"), b"x").unwrap();

        assert_eq!(pictures_in(&dir).len(), 2);
        let image = decode(&dir.join("wide.png"), 128).unwrap();
        assert_eq!(image.size, [128, 64]);
        assert!(decode(&dir.join("broken.jpg"), 128).is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
