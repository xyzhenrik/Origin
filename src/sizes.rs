//! Sizes of folders, worked out on two background threads when asked for.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use eframe::egui;

/// Folder size cache; entries are valid while the folder's date is unchanged.
pub struct Sizes {
    known: HashMap<PathBuf, (Option<SystemTime>, u64)>,
    asked: HashSet<PathBuf>,
    work: Sender<(PathBuf, Option<SystemTime>)>,
    done: Receiver<(PathBuf, Option<SystemTime>, u64)>,
}

fn modified(dir: &Path) -> Option<SystemTime> {
    fs::metadata(dir).and_then(|m| m.modified()).ok()
}

/// Everything below `dir`, without following links.
pub fn total(dir: &Path) -> u64 {
    let mut bytes = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = fs::read_dir(dir) else {
            continue;
        };
        for entry in read.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                bytes += meta.len();
            }
        }
    }
    bytes
}

impl Sizes {
    pub fn new(ctx: &egui::Context) -> Sizes {
        let (work, queue) = channel::<(PathBuf, Option<SystemTime>)>();
        let (sender, done) = channel();
        let queue = Arc::new(Mutex::new(queue));
        for _ in 0..2 {
            let (queue, sender, ctx) = (queue.clone(), sender.clone(), ctx.clone());
            std::thread::spawn(move || loop {
                let job = queue.lock().ok().and_then(|q| q.recv().ok());
                let Some((dir, time)) = job else { return };
                if sender.send((dir.clone(), time, total(&dir))).is_err() {
                    return;
                }
                ctx.request_repaint();
            });
        }
        Sizes {
            known: HashMap::new(),
            asked: HashSet::new(),
            work,
            done,
        }
    }

    /// The size of a folder, if known and still current.
    pub fn get(&self, dir: &Path) -> Option<u64> {
        let (time, bytes) = self.known.get(dir)?;
        (*time == modified(dir)).then_some(*bytes)
    }

    pub fn pending(&self, dir: &Path) -> bool {
        self.asked.contains(dir)
    }

    /// Asks for a size unless it is known or already being worked out.
    pub fn ask(&mut self, dir: &Path) {
        if self.get(dir).is_none() && self.asked.insert(dir.to_path_buf()) {
            let _ = self.work.send((dir.to_path_buf(), modified(dir)));
        }
    }

    /// Finished sizes since the last call.
    pub fn poll(&mut self) -> Vec<(PathBuf, u64)> {
        let mut finished = Vec::new();
        for (dir, time, bytes) in self.done.try_iter() {
            self.asked.remove(&dir);
            self.known.insert(dir.clone(), (time, bytes));
            finished.push((dir, bytes));
        }
        finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_up_nested_files() {
        let dir = std::env::temp_dir().join(format!("origin-sizes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("x"), [0u8; 10]).unwrap();
        fs::write(dir.join("a/b/y"), [0u8; 32]).unwrap();
        assert_eq!(total(&dir), 42);
        fs::remove_dir_all(dir).unwrap();
    }
}
