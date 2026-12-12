//! Background file name search, breadth-first, with streamed results.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Maximum number of results.
const LIMIT: usize = 5000;
/// Minimum time between batches, and so between `wake` calls.
const INTERVAL: Duration = Duration::from_millis(50);
/// Virtual filesystems, not entered when walking from above them.
const SKIPPED: [&str; 4] = ["/proc", "/sys", "/dev", "/run"];

#[derive(Debug, Clone)]
pub struct Hit {
    pub path: PathBuf,
    /// True also for a link to a folder (which is not searched).
    #[allow(dead_code)]
    pub is_dir: bool,
}

#[derive(Default)]
struct Shared {
    cancel: AtomicBool,
    truncated: AtomicBool,
    scanned: AtomicU64,
}

/// A running search. Dropping it cancels the background thread.
pub struct Search {
    shared: Arc<Shared>,
    results: Receiver<Vec<Hit>>,
    finished: bool,
}

impl Search {
    /// Finds entries below `root` whose name contains every word of `query`,
    /// ignoring case. A blank query finds nothing.
    pub fn start(
        root: PathBuf,
        query: String,
        include_hidden: bool,
        wake: impl Fn() + Send + 'static,
    ) -> Search {
        let shared = Arc::new(Shared::default());
        let (sender, results) = mpsc::channel();
        let state = Arc::clone(&shared);
        std::thread::spawn(move || {
            walk(&root, &query, include_hidden, &state, &sender, &wake);
            // Disconnect first, so that the final wake sees completion.
            drop(sender);
            wake();
        });
        Search {
            shared,
            results,
            finished: false,
        }
    }

    /// Hits found since the last call. Does not block.
    pub fn poll(&mut self) -> Vec<Hit> {
        let mut hits = Vec::new();
        loop {
            match self.results.try_recv() {
                Ok(batch) => hits.extend(batch),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.finished = true;
                    break;
                }
            }
        }
        hits
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn is_truncated(&self) -> bool {
        self.shared.truncated.load(Ordering::Relaxed)
    }

    pub fn scanned(&self) -> u64 {
        self.shared.scanned.load(Ordering::Relaxed)
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
}

fn walk(
    root: &Path,
    query: &str,
    include_hidden: bool,
    shared: &Shared,
    sender: &Sender<Vec<Hit>>,
    wake: &impl Fn(),
) {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return;
    }
    let real_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut queue = VecDeque::from([root.to_path_buf()]);
    let mut batch: Vec<Hit> = Vec::new();
    let mut found = 0;
    let mut last_sent: Option<Instant> = None;
    let mut flush = |batch: &mut Vec<Hit>, force: bool| {
        let due = force || last_sent.is_none_or(|t| t.elapsed() >= INTERVAL);
        if due && !batch.is_empty() {
            // Fails only if the search was dropped.
            if sender.send(std::mem::take(batch)).is_ok() {
                wake();
            }
            last_sent = Some(Instant::now());
        }
    };

    'walk: while let Some(dir) = queue.pop_front() {
        // Unreadable folders are skipped.
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if shared.cancel.load(Ordering::Relaxed) {
                return;
            }
            shared.scanned.fetch_add(1, Ordering::Relaxed);
            let file_name = entry.file_name();
            let name = file_name.to_string_lossy();
            if !include_hidden && name.starts_with('.') {
                continue;
            }
            // Does not follow links.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let lower = name.to_lowercase();
            if words.iter().all(|w| lower.contains(w.as_str())) {
                if found == LIMIT {
                    shared.truncated.store(true, Ordering::Relaxed);
                    break 'walk;
                }
                found += 1;
                batch.push(Hit {
                    is_dir: kind.is_dir() || (kind.is_symlink() && path.is_dir()),
                    path: path.clone(),
                });
            }
            if kind.is_dir() {
                if !skipped(root, &real_root, &path) {
                    queue.push_back(path);
                } else if real_root.join("run") == Path::new("/run")
                    && path.file_name() == Some("run".as_ref())
                    && path.join("media").is_dir()
                {
                    // Removable drives are mounted below /run.
                    queue.push_back(path.join("media"));
                }
            }
            flush(&mut batch, false);
        }
        flush(&mut batch, false);
    }
    flush(&mut batch, true);
}

fn skipped(root: &Path, real_root: &Path, dir: &Path) -> bool {
    // No links are followed below the root, so this is the real location.
    dir.strip_prefix(root).is_ok_and(|below| {
        let real = real_root.join(below);
        SKIPPED.iter().any(|s| real == Path::new(s))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::AtomicU32;

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Temp {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "origin-search-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Temp(path)
        }

        fn file(&self, name: &str) {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"").unwrap();
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn run(root: &Path, query: &str, hidden: bool) -> (Vec<String>, Search) {
        let mut search = Search::start(root.to_path_buf(), query.into(), hidden, || {});
        let mut names = Vec::new();
        let start = Instant::now();
        while !search.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(20), "search hangs");
            for hit in search.poll() {
                names.push(hit.path.strip_prefix(root).unwrap().display().to_string());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        (names, search)
    }

    #[test]
    fn matches_all_words_ignoring_case_near_results_first() {
        let t = Temp::new();
        t.file("a/b/Annual Report 2026.PDF");
        t.file("report-annual.txt");
        t.file("a/report.txt");
        let (names, search) = run(&t.0, "  REPORT annual ", false);
        assert_eq!(names, ["report-annual.txt", "a/b/Annual Report 2026.PDF"]);
        assert!(search.scanned() >= 5);
        assert!(!search.is_truncated());
        assert!(run(&t.0, "   ", false).0.is_empty());
    }

    #[test]
    fn hidden_entries_only_on_request() {
        let t = Temp::new();
        t.file(".cache/needle");
        t.file(".needle");
        assert!(run(&t.0, "needle", false).0.is_empty());
        assert_eq!(run(&t.0, "needle", true).0, [".needle", ".cache/needle"]);
    }

    #[test]
    fn linked_folders_are_not_followed() {
        let t = Temp::new();
        let outside = Temp::new();
        outside.file("needle");
        symlink(&outside.0, t.0.join("needle-link")).unwrap();
        symlink(&t.0, t.0.join("loop")).unwrap();
        let mut search = Search::start(t.0.clone(), "needle".into(), false, || {});
        let mut hits = Vec::new();
        while !search.is_finished() {
            hits.extend(search.poll());
        }
        assert_eq!(hits.len(), 1);
        assert!(hits[0].is_dir);
    }

    #[test]
    fn virtual_filesystems_are_skipped_only_from_above() {
        let root = Path::new("/");
        for dir in SKIPPED {
            assert!(skipped(root, root, Path::new(dir)));
        }
        let inside = Path::new("/run/media");
        assert!(!skipped(inside, inside, Path::new("/run/media/disk")));
        assert!(!skipped(root, root, Path::new("/home/run")));
    }

    #[test]
    fn stops_at_the_limit() {
        let t = Temp::new();
        for i in 0..LIMIT + 10 {
            t.file(&format!("needle{i}"));
        }
        let (names, search) = run(&t.0, "needle", false);
        assert_eq!(names.len(), LIMIT);
        assert!(search.is_truncated());
    }

    #[test]
    fn wakes_on_completion_and_drop_cancels() {
        let t = Temp::new();
        t.file("needle");
        let (tx, rx) = mpsc::channel();
        let mut search = Search::start(t.0.clone(), "needle".into(), false, move || {
            let _ = tx.send(());
        });
        let mut hits = 0;
        while !search.is_finished() {
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
            hits += search.poll().len();
        }
        assert_eq!(hits, 1);

        let search = Search::start(PathBuf::from("/usr"), "x".into(), true, || {});
        let shared = Arc::clone(&search.shared);
        drop(search);
        // The thread releases its handle on the shared state when it ends.
        let start = Instant::now();
        while Arc::strong_count(&shared) > 1 {
            assert!(start.elapsed() < Duration::from_secs(5), "not cancelled");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
