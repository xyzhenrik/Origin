//! Cached contents of other folders than the current one, for the column view.
//! They are read on background threads and refreshed when a folder changes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::SystemTime;

use eframe::egui;

use crate::files::{self, Entry, Sort};

struct Cached {
    modified: Option<SystemTime>,
    /// `None` while the first read is running.
    entries: Option<Rc<Vec<Entry>>>,
    loading: bool,
}

pub struct Listings {
    cache: RefCell<HashMap<PathBuf, Cached>>,
    sender: Sender<(PathBuf, Vec<Entry>)>,
    results: Receiver<(PathBuf, Vec<Entry>)>,
    ctx: egui::Context,
}

fn modified(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).and_then(|m| m.modified()).ok()
}

impl Listings {
    pub fn new(ctx: &egui::Context) -> Listings {
        let (sender, results) = channel();
        Listings {
            cache: RefCell::default(),
            sender,
            results,
            ctx: ctx.clone(),
        }
    }

    fn read(&self, dir: PathBuf) {
        let (sender, ctx) = (self.sender.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let entries = files::read_dir(&dir).unwrap_or_default();
            let _ = sender.send((dir, entries));
            ctx.request_repaint();
        });
    }

    /// The entries of `dir`, or `None` while they are being read.
    pub fn get(&self, dir: &Path) -> Option<Rc<Vec<Entry>>> {
        let mut cache = self.cache.borrow_mut();
        if let Some(cached) = cache.get(dir) {
            return cached.entries.clone();
        }
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(
            dir.to_path_buf(),
            Cached {
                modified: modified(dir),
                entries: None,
                loading: true,
            },
        );
        self.read(dir.to_path_buf());
        None
    }

    /// Stores finished reads, filtered and sorted like the main view.
    pub fn poll(&mut self, sort: Sort, show_hidden: bool) {
        for (dir, mut entries) in self.results.try_iter() {
            if let Some(cached) = self.cache.get_mut().get_mut(&dir) {
                entries.retain(|e| show_hidden || !e.is_hidden());
                entries.sort_by(|a, b| sort.compare(a, b));
                cached.entries = Some(Rc::new(entries));
                cached.loading = false;
            }
        }
    }

    /// Re-reads folders that changed on disk.
    pub fn refresh(&mut self) {
        let mut stale = Vec::new();
        for (dir, cached) in self.cache.get_mut() {
            let now = modified(dir);
            if !cached.loading && cached.modified != now {
                cached.modified = now;
                cached.loading = true;
                stale.push(dir.clone());
            }
        }
        for dir in stale {
            self.read(dir);
        }
    }

    /// Forgets everything, after the sort order or hidden files changed.
    pub fn clear(&mut self) {
        self.cache.get_mut().clear();
    }
}
