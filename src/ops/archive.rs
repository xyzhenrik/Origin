//! Zip compression and extraction.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read};
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use zip::write::FileOptions;
use zip::{ZipArchive, ZipWriter};

use super::{
    entry_path, free_path, invalid, message, stream, suffixed, valid_name, Progress, Report,
};

const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;
const S_IFLNK: u32 = 0o120000;

// ---------------------------------------------------------------- compress

struct Packer<'a> {
    zip: ZipWriter<File>,
    /// Device and inode of the archive itself, which must not be packed.
    own: (u64, u64),
    progress: &'a Progress,
    errors: Vec<String>,
    entries: u64,
}

impl Packer<'_> {
    /// Unreadable sources are reported and skipped. An `Err` means the archive
    /// is unusable (cancelled or failed while writing).
    fn add(&mut self, path: &Path, name: &str) -> io::Result<()> {
        if self.progress.cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) => return self.skip(path, e),
        };
        if (meta.dev(), meta.ino()) == self.own {
            return Ok(());
        }
        let options = FileOptions::default()
            .unix_permissions(meta.mode())
            .large_file(meta.len() >= 0xF000_0000);

        if meta.is_dir() {
            let listing = fs::read_dir(path).and_then(|entries| {
                entries
                    .map(|e| e.map(|e| e.file_name()))
                    .collect::<io::Result<Vec<_>>>()
            });
            let mut children = match listing {
                Ok(children) => children,
                Err(e) => return self.skip(path, e),
            };
            children.sort();
            self.zip.add_directory(name, options)?;
            self.entries += 1;
            for child in children {
                match child.to_str() {
                    Some(text) => self.add(&path.join(&child), &format!("{name}/{text}"))?,
                    None => {
                        self.skip(&path.join(&child), invalid("the name is not valid UTF-8"))?
                    }
                }
            }
            return Ok(());
        }

        self.progress.start(path);
        if meta.is_symlink() {
            let target = fs::read_link(path).and_then(|t| {
                t.into_os_string()
                    .into_string()
                    .map_err(|_| invalid("the link target is not valid UTF-8"))
            });
            match target {
                Ok(target) => self.zip.add_symlink(name, target, options)?,
                Err(e) => return self.skip(path, e),
            }
        } else if meta.is_file() {
            let mut file = match File::open(path) {
                Ok(file) => file,
                Err(e) => return self.skip(path, e),
            };
            self.zip.start_file(name, options)?;
            stream(&mut file, &mut self.zip, self.progress)?;
        } else {
            return self.skip(path, invalid("special files cannot be compressed"));
        }
        self.entries += 1;
        self.progress.tick();
        Ok(())
    }

    fn skip(&mut self, path: &Path, error: io::Error) -> io::Result<()> {
        self.errors.push(message("compress", path, error));
        Ok(())
    }
}

/// Packs `sources` into "<name>.zip" (one source) or "Archive.zip".
pub fn compress(sources: &[PathBuf], dest_dir: &Path, progress: &Progress) -> Report {
    let mut report = Report::default();
    if sources.is_empty() {
        return report;
    }
    let single = match sources {
        [one] => one.file_name().and_then(OsStr::to_str),
        _ => None,
    };
    let base = format!("{}.zip", single.unwrap_or("Archive"));

    let (path, file) = loop {
        let path = free_path(dest_dir, OsStr::new(&base), false);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => break (path, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                report.fail("create", &path, e);
                return report;
            }
        }
    };
    let (files, bytes) = super::scan(sources, progress);
    progress.set_totals(files, bytes);
    let own = match file.metadata() {
        Ok(meta) => (meta.dev(), meta.ino()),
        Err(e) => {
            report.fail("create", &path, e);
            let _ = fs::remove_file(&path);
            return report;
        }
    };

    let mut packer = Packer {
        zip: ZipWriter::new(file),
        own,
        progress,
        errors: Vec::new(),
        entries: 0,
    };
    // Sources from different folders may share a name.
    let mut used = HashSet::new();
    let mut result = Ok(());
    for source in sources {
        let checked = entry_path(source).and_then(|p| {
            let name = p
                .file_name()
                .and_then(OsStr::to_str)
                .ok_or_else(|| invalid("the name is not valid UTF-8"))?
                .to_string();
            Ok((p, name))
        });
        let (source, name) = match checked {
            Ok(found) => found,
            Err(e) => {
                report.fail("compress", source, e);
                continue;
            }
        };
        let mut unique = name.clone();
        let mut n = 2;
        while !used.insert(unique.clone()) {
            unique = suffixed(OsStr::new(&name), &format!(" {n}"), source.is_dir())
                .to_string_lossy()
                .into_owned();
            n += 1;
        }
        result = packer.add(&source, &unique);
        if result.is_err() {
            break;
        }
    }
    if result.is_ok() {
        result = packer.zip.finish().map(drop).map_err(io::Error::from);
    }
    report.errors.append(&mut packer.errors);
    let entries = packer.entries;
    drop(packer);

    match result {
        Ok(()) if entries > 0 => report.created.push(path),
        outcome => {
            if let Err(e) = outcome {
                if !progress.cancelled() {
                    report.fail("create", &path, e);
                }
            }
            let _ = fs::remove_file(&path);
        }
    }
    report
}

// ---------------------------------------------------------------- extract

/// Only plain names: no root and no "..".
fn safe_relative(name: &str) -> io::Result<PathBuf> {
    let mut out = PathBuf::new();
    for part in Path::new(name).components() {
        match part {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return Err(invalid("unsafe path in the archive")),
        }
    }
    if name.contains('\0') {
        return Err(invalid("unsafe path in the archive"));
    }
    Ok(out)
}

/// A link target is accepted if it is relative, climbs only at its start and
/// no higher than the extraction folder. By induction over all links created
/// this way, no chain of them can lead outside.
fn safe_target(target: &str, depth: usize) -> bool {
    let mut climbed = 0;
    let mut descended = false;
    for part in Path::new(target).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(_) => descended = true,
            Component::ParentDir if !descended && climbed < depth => climbed += 1,
            _ => return false,
        }
    }
    !target.is_empty() && !target.contains('\0')
}

struct Unpacker {
    root: PathBuf,
    /// Everything created, with the mode still to be applied to folders.
    created: Vec<(PathBuf, bool, Option<u32>)>,
}

impl Unpacker {
    /// Creates folders below the root one by one, never passing through a link.
    fn folders(&mut self, relative: &Path) -> io::Result<PathBuf> {
        let mut path = self.root.clone();
        for part in relative.components() {
            path.push(part);
            match fs::create_dir(&path) {
                Ok(()) => self.created.push((path.clone(), true, None)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if !fs::symlink_metadata(&path)?.is_dir() {
                        return Err(invalid("a file is in the way of a folder"));
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(path)
    }

    /// An unused path for a file or link; duplicate entries get a new name.
    fn slot(&mut self, relative: &Path) -> io::Result<PathBuf> {
        let name = relative
            .file_name()
            .ok_or_else(|| invalid("empty name in the archive"))?;
        let dir = self.folders(relative.parent().unwrap_or(Path::new("")))?;
        Ok(free_path(&dir, name, false))
    }

    fn file(
        &mut self,
        relative: &Path,
        data: &mut impl Read,
        mode: u32,
        progress: &Progress,
    ) -> io::Result<()> {
        let path = self.slot(relative)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        if let Err(e) = stream(data, &mut file, progress) {
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        // Drops setuid, setgid and sticky bits.
        if mode & 0o777 != 0 {
            let _ = file.set_permissions(Permissions::from_mode(mode & 0o777 | 0o400));
        }
        self.created.push((path, false, None));
        Ok(())
    }
}

fn folder_name(archive: &Path) -> String {
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    let stem = match name.len().checked_sub(4) {
        Some(cut) if cut > 0 && name.as_bytes()[cut..].eq_ignore_ascii_case(b".zip") => {
            name[..cut].to_string()
        }
        _ => archive
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    };
    if valid_name(&stem).is_ok() {
        stem
    } else {
        "Archive".into()
    }
}

fn open(archive: &Path) -> io::Result<ZipArchive<File>> {
    // Checked before opening: opening a FIFO would block.
    if !fs::metadata(archive)?.is_file() {
        return Err(invalid("not a regular file"));
    }
    Ok(ZipArchive::new(File::open(archive)?)?)
}

/// Extracts into a new folder named after the archive.
pub fn extract(archive: &Path, dest_dir: &Path, progress: &Progress) -> Report {
    let mut report = Report::default();
    let mut zip = match open(archive) {
        Ok(zip) => zip,
        Err(e) => {
            report.fail("extract", archive, e);
            return report;
        }
    };
    let (mut files, mut bytes) = (0u64, 0u64);
    for index in 0..zip.len() {
        if let Ok(entry) = zip.by_index_raw(index) {
            let mode = entry.unix_mode().unwrap_or(0);
            if !(entry.is_dir() || mode & S_IFMT == S_IFDIR) {
                files += 1;
                bytes = bytes.saturating_add(entry.size());
            }
        }
    }
    progress.set_totals(files, bytes);
    let name = folder_name(archive);
    let root = loop {
        let root = free_path(dest_dir, OsStr::new(&name), true);
        match fs::create_dir(&root) {
            Ok(()) => break root,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                report.fail("create", &root, e);
                return report;
            }
        }
    };
    let mut out = Unpacker {
        root: root.clone(),
        created: Vec::new(),
    };
    // Links are created last so that no file is ever written through one.
    let mut links: Vec<(PathBuf, String)> = Vec::new();

    for index in 0..zip.len() {
        if progress.cancelled() {
            break;
        }
        let mut entry = match zip.by_index(index) {
            Ok(entry) => entry,
            Err(e) => {
                report.fail("extract an entry of", archive, e);
                continue;
            }
        };
        let name = entry.name().to_string();
        let mode = entry.unix_mode().unwrap_or(0);
        let is_dir = entry.is_dir() || mode & S_IFMT == S_IFDIR;
        let result = safe_relative(&name).and_then(|relative| {
            if is_dir {
                let path = out.folders(&relative)?;
                if mode & 0o777 != 0 && path != out.root {
                    out.created.push((path, true, Some(mode & 0o777 | 0o700)));
                }
                return Ok(());
            }
            progress.start(&relative);
            match mode & S_IFMT {
                S_IFLNK => {
                    let mut target = String::new();
                    (&mut entry).take(4096).read_to_string(&mut target)?;
                    links.push((relative, target));
                }
                0 | S_IFREG => out.file(&relative, &mut entry, mode, progress)?,
                _ => return Err(invalid("special files are not extracted")),
            }
            progress.tick();
            Ok(())
        });
        if let Err(e) = result {
            if !progress.cancelled() {
                report.fail("extract", Path::new(&name), e);
            }
        }
    }

    for (relative, target) in links {
        if progress.cancelled() {
            break;
        }
        let depth = relative.components().count().saturating_sub(1);
        let result = if safe_target(&target, depth) {
            out.slot(&relative).and_then(|path| {
                symlink(&target, &path)?;
                out.created.push((path, false, None));
                Ok(())
            })
        } else {
            Err(invalid("the link points outside the archive"))
        };
        if let Err(e) = result {
            report.fail("extract", &relative, e);
        }
    }

    if progress.cancelled() {
        // Remove only what was created here. A folder listed twice is fine.
        for (path, is_dir, mode) in out.created.iter().rev() {
            if mode.is_none() {
                let _ = if *is_dir {
                    fs::remove_dir(path)
                } else {
                    fs::remove_file(path)
                };
            }
        }
        let _ = fs::remove_dir(&root);
    } else {
        for (path, _, mode) in out.created.iter().rev() {
            if let Some(mode) = mode {
                let _ = fs::set_permissions(path, Permissions::from_mode(*mode));
            }
        }
        report.created.push(root);
    }
    report
}
