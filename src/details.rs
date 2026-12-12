//! Extra facts for the preview pane: picture size, duration, pages, folder
//! contents. They need the file to be opened or a tool to run, so they are
//! looked up on a background thread and shown once they are there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};

use eframe::egui;

use crate::files::Category;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    pub dimensions: Option<(u32, u32)>,
    /// Seconds of a video or audio file.
    pub duration: Option<f64>,
    pub pages: Option<u32>,
    /// Entries of a folder.
    pub items: Option<usize>,
}

pub struct Details {
    cache: RefCell<HashMap<PathBuf, Option<Extra>>>,
    work: Sender<PathBuf>,
    done: Receiver<(PathBuf, Extra)>,
}

impl Details {
    pub fn new(ctx: &egui::Context) -> Details {
        let (work, queue) = channel::<PathBuf>();
        let (sender, done) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            while let Ok(path) = queue.recv() {
                let extra = std::panic::catch_unwind(|| look_up(&path)).unwrap_or_default();
                if sender.send((path, extra)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Details {
            cache: RefCell::default(),
            work,
            done,
        }
    }

    /// What is known about `path`; asks for it the first time.
    pub fn get(&self, path: &Path) -> Extra {
        let mut cache = self.cache.borrow_mut();
        match cache.get(path) {
            Some(known) => known.clone().unwrap_or_default(),
            None => {
                if cache.len() > 400 {
                    cache.clear();
                }
                cache.insert(path.to_path_buf(), None);
                let _ = self.work.send(path.to_path_buf());
                Extra::default()
            }
        }
    }

    pub fn poll(&mut self) {
        for (path, extra) in self.done.try_iter() {
            self.cache.get_mut().insert(path, Some(extra));
        }
    }
}

fn look_up(path: &Path) -> Extra {
    let mut extra = Extra::default();
    if path.is_dir() {
        extra.items = std::fs::read_dir(path)
            .ok()
            .map(|read| read.take(200_000).count());
        return extra;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match Category::of(&ext) {
        Category::Image if ext != "svg" => {
            extra.dimensions = image::ImageReader::open(path)
                .ok()
                .and_then(|r| r.with_guessed_format().ok())
                .and_then(|r| r.into_dimensions().ok());
        }
        Category::Video | Category::Audio => {
            let output = Command::new("ffprobe")
                .args(["-v", "error", "-show_entries"])
                .arg("stream=width,height:format=duration")
                .args(["-of", "default=nw=1"])
                .arg(path)
                .stdin(Stdio::null())
                .output();
            if let Ok(output) = output {
                parse_probe(&String::from_utf8_lossy(&output.stdout), &mut extra);
            }
        }
        Category::Pdf => {
            let output = Command::new("pdfinfo")
                .arg(path)
                .stdin(Stdio::null())
                .output();
            if let Ok(output) = output {
                extra.pages = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .find_map(|l| l.strip_prefix("Pages:"))
                    .and_then(|n| n.trim().parse().ok());
            }
        }
        _ => {}
    }
    extra
}

/// `width=1920`, `height=1080`, `duration=12.5` lines of ffprobe.
fn parse_probe(text: &str, extra: &mut Extra) {
    let value = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .and_then(|v| v.trim().parse::<f64>().ok())
    };
    if let (Some(w), Some(h)) = (value("width"), value("height")) {
        extra.dimensions = Some((w as u32, h as u32));
    }
    extra.duration = value("duration").filter(|d| *d > 0.0);
}

/// "3:25" or "1:02:03".
pub fn format_duration(seconds: f64) -> String {
    let total = seconds.round() as u64;
    let (h, m, s) = (total / 3600, total % 3600 / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_output() {
        let mut extra = Extra::default();
        parse_probe("width=1920\nheight=1080\nduration=125.4\n", &mut extra);
        assert_eq!(extra.dimensions, Some((1920, 1080)));
        assert_eq!(format_duration(extra.duration.unwrap()), "2:05");
        assert_eq!(format_duration(3723.0), "1:02:03");
    }

    #[test]
    fn folders_count_their_items() {
        let dir = std::env::temp_dir().join(format!("origin-details-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a"), "x").unwrap();
        assert_eq!(look_up(&dir).items, Some(2));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
