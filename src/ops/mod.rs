//! File operations. Nothing in this module overwrites an existing entry, and
//! symlinks are always handled as links, never followed.
//!
//! All functions block; the UI runs them on a worker thread and observes
//! [`Progress`].

mod archive;
pub mod batch;
mod external;
mod trashcan;

pub use archive::{compress, extract};
pub use external::{compress_as, extract_any, is_archive};
pub use trashcan::{empty_trash, is_in_trash, lookup, restore, trash, trash_dirs, trash_files_dir};

use std::collections::HashSet;
use std::ffi::{c_char, CString, OsStr, OsString};
use std::fs::{self, File, Metadata, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{symlink, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

/// Shared between a running operation and the UI.
#[derive(Default)]
pub struct Progress {
    /// Files processed so far (folders are not counted).
    pub done: AtomicU64,
    /// Files the operation will process, once known (0 until then). Counts
    /// regular files and symlinks, not folders; a same-filesystem move counts
    /// one per top-level item.
    pub total_files: AtomicU64,
    /// Bytes the operation will copy, once known (0 until then). Only set for
    /// operations that stream data.
    pub total_bytes: AtomicU64,
    /// Bytes streamed so far, at most 1 MiB behind the real position.
    pub bytes: AtomicU64,
    /// Set by the UI to stop the operation.
    pub cancel: AtomicBool,
    /// Name of the file in progress.
    pub current: Mutex<String>,
}

impl Progress {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn start(&self, path: &Path) {
        let name = path.file_name().unwrap_or(path.as_os_str());
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) =
            name.to_string_lossy().into_owned();
        // Lets tests cancel at a deterministic point inside a tree.
        #[cfg(test)]
        if name == "__cancel__" {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn tick(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    fn add_bytes(&self, n: u64) {
        self.bytes.fetch_add(n, Ordering::Relaxed);
    }

    fn set_totals(&self, files: u64, bytes: u64) {
        self.total_files.store(files, Ordering::Relaxed);
        self.total_bytes.store(bytes, Ordering::Relaxed);
    }
}

#[derive(Default, Debug)]
pub struct Report {
    /// Top-level results.
    pub created: Vec<PathBuf>,
    pub trashed: Vec<Trashed>,
    /// Human-readable messages.
    pub errors: Vec<String>,
}

impl Report {
    fn fail(&mut self, action: &str, path: &Path, error: impl std::fmt::Display) {
        self.errors.push(message(action, path, error));
    }
}

fn message(action: &str, path: &Path, error: impl std::fmt::Display) -> String {
    format!("Could not {action} \"{}\": {error}", path.display())
}

#[derive(Debug, Clone)]
pub struct Trashed {
    pub original: PathBuf,
    pub in_trash: PathBuf,
    pub info: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    Copy,
    Move,
}

/// What to do when the destination already has an item with the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// The new item gets a free name ("name copy").
    KeepBoth,
    /// The existing item is moved to the Trash first, so it can be restored.
    Replace,
    /// The item is left alone: no error, nothing created.
    Skip,
}

/// Counts the files and bytes below `paths` without following symlinks.
/// Regular files and symlinks count as files; folders and special files do
/// not. Errors are ignored; a cancel stops the scan early.
fn scan(paths: &[PathBuf], progress: &Progress) -> (u64, u64) {
    let (mut files, mut bytes) = (0u64, 0u64);
    let mut stack: Vec<PathBuf> = paths.iter().filter_map(|p| entry_path(p).ok()).collect();
    while let Some(path) = stack.pop() {
        if progress.cancelled() {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if let Ok(entries) = fs::read_dir(&path) {
                stack.extend(entries.flatten().map(|e| e.path()));
            }
        } else if meta.is_file() {
            files += 1;
            bytes = bytes.saturating_add(meta.len());
        } else if meta.is_symlink() {
            files += 1;
        }
    }
    (files, bytes)
}

// ---------------------------------------------------------------- names

/// `dir/name` if free, otherwise "name copy", "name copy 2", ... with the
/// extension kept at the end.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let is_dir = fs::symlink_metadata(dir.join(name)).is_ok_and(|m| m.is_dir());
    free_path(dir, OsStr::new(name), is_dir)
}

/// Whether anything, including a dangling symlink, is at `path`.
fn occupied(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn free_path(dir: &Path, name: &OsStr, is_dir: bool) -> PathBuf {
    let plain = dir.join(name);
    if !occupied(&plain) {
        return plain;
    }
    (1u64..)
        .map(|n| match n {
            1 => dir.join(suffixed(name, " copy", is_dir)),
            _ => dir.join(suffixed(name, &format!(" copy {n}"), is_dir)),
        })
        .find(|p| !occupied(p))
        .expect("unbounded sequence")
}

/// Inserts `suffix` before the extension (folders have none).
fn suffixed(name: &OsStr, suffix: &str, is_dir: bool) -> OsString {
    let bytes = name.as_bytes();
    let mut split = bytes.len();
    if !is_dir {
        if let Some(dot) = bytes.iter().rposition(|&b| b == b'.').filter(|&i| i > 0) {
            split = dot;
            if bytes[..dot].ends_with(b".tar") && dot > 4 {
                split = dot - 4;
            }
        }
    }
    let mut out = bytes[..split].to_vec();
    out.extend_from_slice(suffix.as_bytes());
    out.extend_from_slice(&bytes[split..]);
    OsString::from_vec(out)
}

fn invalid(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, text)
}

fn valid_name(name: &str) -> io::Result<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return Err(invalid("invalid name"));
    }
    Ok(())
}

/// Strips trailing slashes (which would make the OS follow a symlink) and
/// rejects paths that do not end in a name, such as `/` or `a/..`.
fn entry_path(path: &Path) -> io::Result<PathBuf> {
    let clean: PathBuf = path.components().collect();
    if clean.file_name().is_none() {
        return Err(invalid("this path cannot be modified"));
    }
    Ok(clean)
}

fn parent_of(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

// ---------------------------------------------------------------- create / rename

pub fn create_folder(parent: &Path, name: &str) -> io::Result<PathBuf> {
    valid_name(name)?;
    let path = parent.join(name);
    fs::create_dir(&path)?;
    Ok(path)
}

pub fn create_file(parent: &Path, name: &str) -> io::Result<PathBuf> {
    valid_name(name)?;
    let path = parent.join(name);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    Ok(path)
}

pub fn rename(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    valid_name(new_name)?;
    let path = entry_path(path)?;
    let target = parent_of(&path).join(new_name);
    if path.file_name() == Some(OsStr::new(new_name)) {
        fs::symlink_metadata(&path)?;
    } else {
        rename_noreplace(&path, &target)?;
    }
    Ok(target)
}

/// `rename(2)` that fails with `AlreadyExists` instead of replacing.
fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    // Declared here to avoid a dependency on the libc crate (glibc >= 2.28).
    extern "C" {
        fn renameat2(
            olddirfd: i32,
            oldpath: *const c_char,
            newdirfd: i32,
            newpath: *const c_char,
            flags: u32,
        ) -> i32;
    }
    const AT_FDCWD: i32 = -100;
    const RENAME_NOREPLACE: u32 = 1;
    const EINVAL: i32 = 22;
    const ENOSYS: i32 = 38;

    let c_from = CString::new(from.as_os_str().as_bytes())?;
    let c_to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both pointers are NUL-terminated strings that outlive the call.
    let result = unsafe {
        renameat2(
            AT_FDCWD,
            c_from.as_ptr(),
            AT_FDCWD,
            c_to.as_ptr(),
            RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if !matches!(error.raw_os_error(), Some(EINVAL | ENOSYS)) {
        return Err(error);
    }
    // Some filesystems lack the flag: check, then rename.
    if occupied(to) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

// ---------------------------------------------------------------- copy / move

/// Copies in chunks so that cancelling also interrupts large files.
fn stream<R: Read, W: Write>(from: &mut R, to: &mut W, progress: &Progress) -> io::Result<()> {
    const CHUNK: u64 = 1 << 20;
    loop {
        if progress.cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = io::copy(&mut (&mut *from).take(CHUNK), to)?;
        if n == 0 {
            return Ok(());
        }
        progress.add_bytes(n);
    }
}

struct Copied {
    from: PathBuf,
    to: PathBuf,
    meta: Metadata,
}

/// Copy of one top-level item, remembering every entry it created.
struct CopyJob<'a> {
    progress: &'a Progress,
    copied: Vec<Copied>,
    errors: Vec<String>,
    /// Device and inode of the destination root, to stop endless recursion
    /// through bind mounts.
    root: Option<(u64, u64)>,
}

impl<'a> CopyJob<'a> {
    fn new(progress: &'a Progress) -> Self {
        CopyJob {
            progress,
            copied: Vec::new(),
            errors: Vec::new(),
            root: None,
        }
    }

    fn record(&mut self, from: &Path, to: &Path, meta: Metadata) {
        self.copied.push(Copied {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            meta,
        });
    }

    fn copy(&mut self, from: &Path, to: &Path) {
        if self.progress.cancelled() {
            return;
        }
        if let Err(e) = self.try_copy(from, to) {
            if !self.progress.cancelled() {
                self.errors.push(message("copy", from, e));
            }
        }
    }

    fn try_copy(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let meta = fs::symlink_metadata(from)?;
        let kind = meta.file_type();
        if kind.is_dir() {
            if self.root == Some((meta.dev(), meta.ino())) {
                return Err(invalid("the folder contains the destination"));
            }
            let mut names = fs::read_dir(from)?
                .map(|entry| entry.map(|e| e.file_name()))
                .collect::<io::Result<Vec<_>>>()?;
            names.sort();
            fs::create_dir(to)?;
            if self.root.is_none() {
                let created = fs::symlink_metadata(to)?;
                self.root = Some((created.dev(), created.ino()));
            }
            self.record(from, to, meta);
            for name in names {
                self.copy(&from.join(&name), &to.join(&name));
            }
            return Ok(());
        }

        self.progress.start(from);
        if kind.is_symlink() {
            symlink(fs::read_link(from)?, to)?;
        } else if kind.is_file() {
            let mut input = File::open(from)?;
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(to)?;
            if let Err(e) = stream(&mut input, &mut output, self.progress) {
                let _ = fs::remove_file(to);
                return Err(e);
            }
            // Best effort: not every filesystem stores these.
            let _ = output.set_permissions(Permissions::from_mode(meta.mode() & 0o777));
            if let Ok(time) = meta.modified() {
                let _ = output.set_modified(time);
            }
        } else {
            return Err(invalid("special files cannot be copied"));
        }
        self.record(from, to, meta);
        self.progress.tick();
        Ok(())
    }

    /// Applied last, so that read-only folders do not block filling them.
    fn finish_folders(&self) {
        for item in self.copied.iter().rev().filter(|c| c.meta.is_dir()) {
            if let Ok(folder) = File::open(&item.to) {
                if let Ok(time) = item.meta.modified() {
                    let _ = folder.set_modified(time);
                }
                let _ = folder.set_permissions(Permissions::from_mode(item.meta.mode() & 0o7777));
            }
        }
    }

    /// Removes exactly what this job created.
    fn roll_back(&mut self) {
        for item in self.copied.drain(..).rev() {
            let result = if item.meta.is_dir() {
                fs::remove_dir(&item.to)
            } else {
                fs::remove_file(&item.to)
            };
            if let Err(e) = result {
                self.errors.push(message("clean up", &item.to, e));
            }
        }
    }

    /// Removes exactly the sources that were copied. Anything added to a
    /// source folder in the meantime stays (and keeps the folder alive).
    fn remove_sources(&mut self) {
        for item in self.copied.iter().rev() {
            let result = if item.meta.is_dir() {
                fs::remove_dir(&item.from)
            } else {
                fs::remove_file(&item.from)
            };
            if let Err(e) = result {
                self.errors
                    .push(message("remove the original", &item.from, e));
            }
        }
    }
}

/// Copies `from` to the unused path `to`; for a move, removes the source only
/// if the whole copy succeeded.
fn copy_item(from: &Path, to: PathBuf, mode: Transfer, progress: &Progress, report: &mut Report) {
    let mut job = CopyJob::new(progress);
    job.copy(from, &to);
    let incomplete = mode == Transfer::Move && !job.errors.is_empty();
    if progress.cancelled() || incomplete {
        job.roll_back();
    } else if !job.copied.is_empty() {
        job.finish_folders();
        if mode == Transfer::Move {
            job.remove_sources();
        }
        report.created.push(to);
    }
    report.errors.append(&mut job.errors);
}

/// Copies or moves, keeping both on conflicts.
#[allow(dead_code)]
pub fn transfer(
    sources: &[PathBuf],
    dest_dir: &Path,
    mode: Transfer,
    progress: &Progress,
) -> Report {
    transfer_with(sources, dest_dir, mode, Conflict::KeepBoth, progress)
}

fn same_item(a: &Metadata, b: &Metadata) -> bool {
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

/// Like [`transfer`], with a policy for names that already exist in
/// `dest_dir`. Copying into the folder the item already lives in is not a
/// conflict: it makes "name copy" whatever the policy. With `Replace`, the
/// existing item is trashed first (also listed in `Report::trashed`); if that
/// fails, the item is reported as an error and nothing is overwritten.
pub fn transfer_with(
    sources: &[PathBuf],
    dest_dir: &Path,
    mode: Transfer,
    policy: Conflict,
    progress: &Progress,
) -> Report {
    transfer_core(sources, dest_dir, mode, policy, progress, &|paths, p| {
        trashcan::trash(paths, p)
    })
}

/// File names in `dest_dir` that `transfer_with` would treat as conflicts.
pub fn conflicts(sources: &[PathBuf], dest_dir: &Path, mode: Transfer) -> Vec<String> {
    let dest_meta = fs::metadata(dest_dir).ok();
    let mut names = Vec::new();
    for source in sources {
        let Ok(source) = entry_path(source) else {
            continue;
        };
        let (Ok(meta), Some(name)) = (fs::symlink_metadata(&source), source.file_name()) else {
            continue;
        };
        if mode == Transfer::Move
            && dest_meta
                .as_ref()
                .zip(fs::metadata(parent_of(&source)).ok())
                .is_some_and(|(d, p)| same_item(d, &p))
        {
            continue;
        }
        let clash = fs::symlink_metadata(dest_dir.join(name)).is_ok_and(|m| !same_item(&m, &meta));
        let name = name.to_string_lossy().into_owned();
        if clash && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

type Trasher<'a> = &'a dyn Fn(&[PathBuf], &Progress) -> Report;

struct Item {
    source: PathBuf,
    meta: Metadata,
}

pub(crate) fn transfer_core(
    sources: &[PathBuf],
    dest_dir: &Path,
    mode: Transfer,
    policy: Conflict,
    progress: &Progress,
    trasher: Trasher,
) -> Report {
    let mut report = Report::default();
    let verb = match mode {
        Transfer::Copy => "copy",
        Transfer::Move => "move",
    };
    let dest = fs::canonicalize(dest_dir).and_then(|d| {
        let meta = fs::metadata(&d)?;
        if meta.is_dir() {
            Ok((d, meta))
        } else {
            Err(invalid("the destination is not a folder"))
        }
    });
    let (dest_real, dest_meta) = match dest {
        Ok(found) => found,
        Err(e) => {
            report.fail("open", dest_dir, e);
            return report;
        }
    };

    // Validate everything first so that the totals are known up front.
    let mut items = Vec::new();
    for source in sources {
        if progress.cancelled() {
            return report;
        }
        let checked =
            entry_path(source).and_then(|p| fs::symlink_metadata(&p).map(|meta| (p, meta)));
        let (source, meta) = match checked {
            Ok(found) => found,
            Err(e) => {
                report.fail(verb, source, e);
                continue;
            }
        };
        // Compared by device and inode, which sees through symlinks and bind mounts.
        if meta.is_dir()
            && dest_real
                .ancestors()
                .any(|a| fs::metadata(a).is_ok_and(|m| same_item(&m, &meta)))
        {
            report.fail(verb, &source, "a folder cannot be put inside itself");
            continue;
        }
        if mode == Transfer::Move
            && fs::metadata(parent_of(&source)).is_ok_and(|m| same_item(&m, &dest_meta))
        {
            continue;
        }
        if policy == Conflict::Skip {
            let name = source.file_name().expect("checked by entry_path");
            let clash =
                fs::symlink_metadata(dest_dir.join(name)).is_ok_and(|m| !same_item(&m, &meta));
            if clash {
                continue;
            }
        }
        items.push(Item { source, meta });
    }

    let (mut files, mut bytes) = (0, 0);
    for item in &items {
        // A move on one filesystem is a rename and streams no data.
        if mode == Transfer::Move && item.meta.dev() == dest_meta.dev() {
            files += 1;
        } else {
            let (f, b) = scan(std::slice::from_ref(&item.source), progress);
            files += f;
            bytes += b;
        }
    }
    progress.set_totals(files, bytes);

    let mut made: HashSet<PathBuf> = HashSet::new();
    for Item { source, meta } in items {
        if progress.cancelled() {
            break;
        }
        let name = source.file_name().expect("checked by entry_path");
        let plain = dest_dir.join(name);
        let clash = fs::symlink_metadata(&plain).is_ok_and(|m| !same_item(&m, &meta));
        let mut replaced = None;
        if clash {
            // An item created earlier in this run is never replaced or skipped
            // in favour of a later one: names are made unique instead.
            let ours = made.contains(&plain);
            match policy {
                Conflict::Skip if !ours => continue,
                Conflict::Replace if !ours => {
                    match replace_target(&plain, &source, &dest_real, trasher) {
                        Ok(trashed) => replaced = Some(trashed),
                        Err(e) => {
                            report.fail("replace", &plain, e);
                            continue;
                        }
                    }
                }
                _ => {}
            }
        }
        let target = || free_path(dest_dir, name, meta.is_dir());
        let before = report.created.len();

        if mode == Transfer::Copy {
            copy_item(&source, target(), mode, progress, &mut report);
        } else {
            progress.start(&source);
            loop {
                let to = target();
                match rename_noreplace(&source, &to) {
                    Ok(()) => {
                        report.created.push(to);
                        progress.tick();
                    }
                    // Someone else took the name in the meantime.
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
                        copy_item(&source, to, mode, progress, &mut report);
                    }
                    Err(e) => report.fail(verb, &source, e),
                }
                break;
            }
        }

        let created = report.created.len() > before;
        if created {
            made.extend(report.created[before..].iter().cloned());
        }
        if let Some(trashed) = replaced {
            if created {
                report.trashed.push(trashed);
            } else {
                // Nothing took its place: put the old item back.
                let back = trashcan::restore(&[trashed]);
                report.errors.extend(back.errors);
            }
        }
    }
    report
}

/// Moves the existing `target` to the Trash so that something can take its
/// place. Refuses if the source lies inside it.
fn replace_target(
    target: &Path,
    source: &Path,
    dest_real: &Path,
    trasher: Trasher,
) -> Result<Trashed, String> {
    let name = target.file_name().expect("checked by entry_path");
    let inside = fs::canonicalize(parent_of(source))
        .map(|p| p.join(source.file_name().unwrap_or_default()))
        .is_ok_and(|real| real.starts_with(dest_real.join(name)));
    if inside {
        return Err("the item to copy is inside the item it would replace".into());
    }
    let mut result = trasher(&[target.to_path_buf()], &Progress::default());
    match result.trashed.pop() {
        Some(trashed) if result.errors.is_empty() => Ok(trashed),
        _ => Err(format!(
            "the existing item could not be moved to the Trash{}",
            result
                .errors
                .first()
                .map(|e| format!(" ({e})"))
                .unwrap_or_default()
        )),
    }
}

// ---------------------------------------------------------------- delete

/// Returns whether `path` is gone.
fn remove_tree(path: &Path, progress: &Progress, report: &mut Report) -> bool {
    if progress.cancelled() {
        return false;
    }
    let result = fs::symlink_metadata(path).and_then(|meta| {
        if !meta.is_dir() {
            progress.start(path);
            fs::remove_file(path)?;
            progress.tick();
            return Ok(true);
        }
        let mut emptied = true;
        for entry in fs::read_dir(path)? {
            emptied &= remove_tree(&entry?.path(), progress, report);
        }
        // If a child remains, its error has been reported already.
        if emptied && !progress.cancelled() {
            fs::remove_dir(path)?;
            return Ok(true);
        }
        Ok(false)
    });
    result.unwrap_or_else(|e| {
        report.fail("delete", path, e);
        false
    })
}

pub fn delete_permanently(paths: &[PathBuf], progress: &Progress) -> Report {
    let mut report = Report::default();
    progress.set_totals(scan(paths, progress).0, 0);
    for path in paths {
        match entry_path(path) {
            Ok(p) => {
                remove_tree(&p, progress, &mut report);
            }
            Err(e) => report.fail("delete", path, e),
        }
    }
    report
}

#[cfg(test)]
mod tests;
