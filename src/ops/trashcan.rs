//! Trashing after the freedesktop.org trash specification. There is no
//! fallback that deletes: if an item cannot be moved to a trash, that is an
//! error.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use super::{
    entry_path, free_path, invalid, occupied, parent_of, rename_noreplace, Progress, Report,
    Trashed,
};

/// `$XDG_DATA_HOME/Trash`, defaulting to `~/.local/share/Trash`.
fn home_trash() -> Option<PathBuf> {
    let absolute = |key| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    absolute("XDG_DATA_HOME")
        .or_else(|| absolute("HOME").map(|h| h.join(".local/share")))
        .map(|data| data.join("Trash"))
}

/// Home trash "files" directory; empty if no home directory is known.
pub fn trash_files_dir() -> PathBuf {
    home_trash().map(|t| t.join("files")).unwrap_or_default()
}

pub fn trash(paths: &[PathBuf], progress: &Progress) -> Report {
    match home_trash() {
        Some(home) => trash_into(&home, paths, progress),
        None => Report {
            errors: vec!["Could not move to trash: no home directory is set".into()],
            ..Report::default()
        },
    }
}

pub(super) fn trash_into(home: &Path, paths: &[PathBuf], progress: &Progress) -> Report {
    let mut report = Report::default();
    progress.set_totals(paths.len() as u64, 0);
    let date = local_time();
    for path in paths {
        if progress.cancelled() {
            break;
        }
        progress.start(path);
        match trash_one(home, path, &date) {
            Ok(item) => {
                report.trashed.push(item);
                progress.tick();
            }
            Err(e) => report.fail("move to trash", path, e),
        }
    }
    report
}

/// Local time as required by `DeletionDate`.
fn local_time() -> String {
    Command::new("date")
        .arg("+%Y-%m-%dT%H:%M:%S")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "1970-01-01T00:00:00".into())
}

fn trash_one(home: &Path, path: &Path, date: &str) -> io::Result<Trashed> {
    let path = entry_path(path)?;
    fs::symlink_metadata(&path)?;
    // Parents are resolved; the item itself stays a link if it is one.
    let parent = fs::canonicalize(parent_of(&path))?;
    let real = parent.join(path.file_name().expect("checked by entry_path"));
    let device = fs::metadata(&parent)?.dev();

    // The home trash may not exist yet: its nearest ancestor tells the device.
    let home_device = home
        .ancestors()
        .find_map(|a| fs::metadata(a).ok())
        .map(|m| m.dev());

    let (trash, recorded) = if home_device == Some(device) {
        (home.to_path_buf(), real.clone())
    } else {
        let top = parent
            .ancestors()
            .take_while(|a| fs::metadata(a).is_ok_and(|m| m.dev() == device))
            .last()
            .ok_or_else(|| invalid("cannot find the top of this drive"))?;
        match volume_trash(top) {
            Ok(trash) => {
                let relative = real.strip_prefix(top).map_err(io::Error::other)?;
                (trash, relative.to_path_buf())
            }
            // The top of the drive is not ours to write to (a btrfs subvolume
            // owned by root, say): use the trash in the user's folder on that
            // drive, or else the one at home, which copies across.
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                let alternative = drive_home_trash(&parent, device).unwrap_or(home.to_path_buf());
                (alternative, real.clone())
            }
            Err(e) => return Err(e),
        }
    };

    let resolved_trash = fs::canonicalize(&trash).unwrap_or_else(|_| trash.clone());
    if resolved_trash.starts_with(&real) {
        return Err(invalid("it contains the trash"));
    }
    if real.starts_with(resolved_trash.join("files")) {
        return Err(invalid("it is already in the trash"));
    }
    put(&trash, &real, &recorded, date).map(|(in_trash, info)| Trashed {
        original: std::path::absolute(&path).unwrap_or(real),
        in_trash,
        info,
    })
}

/// The trash in the user's own folder on the drive of `parent`: the nearest
/// folder above it that has a `.local/share` we own, on the same device.
fn drive_home_trash(parent: &Path, device: u64) -> Option<PathBuf> {
    let uid = current_uid();
    parent
        .ancestors()
        .take_while(|a| fs::metadata(a).is_ok_and(|m| m.dev() == device))
        .map(|a| a.join(".local/share"))
        .find(|share| fs::metadata(share).is_ok_and(|m| m.is_dir() && m.uid() == uid))
        .map(|share| share.join("Trash"))
}

/// `$topdir/.Trash-$uid` for items outside the home filesystem.
pub(super) fn volume_trash(top: &Path) -> io::Result<PathBuf> {
    let uid = fs::metadata("/proc/self")?.uid();
    let trash = top.join(format!(".Trash-{uid}"));
    match DirBuilder::new().mode(0o700).create(&trash) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    // Refuse a symlink or a folder planted by another user.
    let meta = fs::symlink_metadata(&trash)?;
    if !meta.is_dir() || meta.uid() != uid {
        return Err(invalid("the trash folder of this drive is not safe to use"));
    }
    Ok(trash)
}

/// Moves between drives: copies completely, and removes the original only
/// when that worked.
fn move_across(item: &Path, target: &Path) -> io::Result<()> {
    let mut report = Report::default();
    super::copy_item(
        item,
        target.to_path_buf(),
        super::Transfer::Move,
        &Progress::default(),
        &mut report,
    );
    match report.errors.first() {
        Some(first) => Err(io::Error::other(first.clone())),
        None if report.created.is_empty() => Err(io::Error::other("nothing was moved")),
        None => Ok(()),
    }
}

/// Moves `item` into `trash`, writing `recorded` as its original path.
/// Returns the new location and the info file.
pub(super) fn put(
    trash: &Path,
    item: &Path,
    recorded: &Path,
    date: &str,
) -> io::Result<(PathBuf, PathBuf)> {
    let files = trash.join("files");
    let infos = trash.join("info");
    for dir in [&files, &infos] {
        DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let content = format!(
        "[Trash Info]\nPath={}\nDeletionDate={date}\n",
        percent_encode(recorded.as_os_str())
    );
    let name = shortened(item.file_name().unwrap_or_default());

    for n in 1u32.. {
        let candidate = numbered(&name, n);
        let mut info_name = candidate.clone();
        info_name.push(".trashinfo");
        let info = infos.join(info_name);
        let target = files.join(&candidate);

        // Creating the info file exclusively reserves the name.
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&info) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let moved = if occupied(&target) {
            Err(io::ErrorKind::AlreadyExists.into())
        } else {
            file.write_all(content.as_bytes()).and_then(|()| {
                match rename_noreplace(item, &target) {
                    // Another drive than the trash: copy it over, then remove.
                    Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
                        move_across(item, &target)
                    }
                    other => other,
                }
            })
        };
        match moved {
            Ok(()) => return Ok((target, info)),
            Err(e) => {
                let _ = fs::remove_file(&info);
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
    }
    Err(invalid("no free name in the trash"))
}

/// Leaves room for a number and ".trashinfo" within the 255 byte limit.
fn shortened(name: &OsStr) -> OsString {
    let bytes = name.as_bytes();
    let mut end = bytes.len().min(230);
    // Do not cut a UTF-8 character in half.
    while end < bytes.len() && end > 0 && (bytes[end] & 0xC0) == 0x80 {
        end -= 1;
    }
    OsString::from_vec(bytes[..end].to_vec())
}

fn numbered(name: &OsStr, n: u32) -> OsString {
    if n == 1 {
        name.to_os_string()
    } else {
        super::suffixed(name, &format!(" {n}"), false)
    }
}

fn percent_encode(path: &OsStr) -> String {
    let mut out = String::new();
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The record of an item lying directly in a trash "files" directory (the home
/// trash or one of a drive), which says where it came from.
pub fn lookup(in_trash: &Path) -> Option<Trashed> {
    let files = in_trash.parent()?;
    if files == trash_files_dir() {
        return lookup_in(files, in_trash);
    }
    // The trash in a user's folder on another drive records absolute paths.
    if files.ends_with(".local/share/Trash/files") {
        return lookup_in(files, in_trash);
    }
    let top = volume_top(files, current_uid())?;
    lookup_with(files, in_trash, Some(&top))
}

pub(super) fn lookup_in(files: &Path, in_trash: &Path) -> Option<Trashed> {
    lookup_with(files, in_trash, None)
}

/// `top` is the top directory of the drive for a volume trash, which makes a
/// relative `Path=` valid. The home trash needs an absolute one.
pub(super) fn lookup_with(files: &Path, in_trash: &Path, top: Option<&Path>) -> Option<Trashed> {
    if in_trash.parent()? != files {
        return None;
    }
    let mut name = in_trash.file_name()?.to_os_string();
    name.push(".trashinfo");
    let info = files.parent()?.join("info").join(name);
    let text = fs::read_to_string(&info).ok()?;
    let recorded = text.lines().find_map(|l| l.strip_prefix("Path="))?;
    let decoded = crate::system::percent_decode(recorded);
    let original = if decoded.is_absolute() {
        decoded
    } else {
        let escapes = decoded.components().any(|c| c == Component::ParentDir);
        match top {
            Some(top) if !escapes && decoded.file_name().is_some() => top.join(decoded),
            _ => return None,
        }
    };
    Some(Trashed {
        original,
        in_trash: in_trash.to_path_buf(),
        info,
    })
}

fn current_uid() -> u32 {
    fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0)
}

/// If `files` is `$top/.Trash-$uid/files` or `$top/.Trash/$uid/files`, the
/// top directory. Decided by the shape of the path only.
pub(super) fn volume_top(files: &Path, uid: u32) -> Option<PathBuf> {
    if files.file_name()? != "files" {
        return None;
    }
    let root = files.parent()?;
    if root.file_name()? == OsString::from(format!(".Trash-{uid}")).as_os_str() {
        return root.parent().map(Path::to_path_buf);
    }
    let shared = root.parent()?;
    let owner = root.file_name()? == OsString::from(uid.to_string()).as_os_str();
    if owner && shared.file_name()? == ".Trash" {
        return shared.parent().map(Path::to_path_buf);
    }
    None
}

/// Whether `path` is a trash "files" directory or lies below one, judged by
/// the shape of the path (so also if the directory does not exist now).
pub fn is_in_trash(path: &Path) -> bool {
    is_in_trash_for(path, &trash_files_dir(), current_uid())
}

pub(super) fn is_in_trash_for(path: &Path, home_files: &Path, uid: u32) -> bool {
    if path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    if !home_files.as_os_str().is_empty() && path.starts_with(home_files) {
        return true;
    }
    let parts: Vec<_> = path.components().collect();
    // A trash in a user's folder: `.local/share/Trash/files`.
    let is_at = |i: usize, text: &str| {
        parts
            .get(i)
            .is_some_and(|c| c.as_os_str() == OsStr::new(text))
    };
    if (0..parts.len()).any(|i| {
        is_at(i, ".local")
            && is_at(i + 1, "share")
            && is_at(i + 2, "Trash")
            && is_at(i + 3, "files")
    }) {
        return true;
    }
    let mine = format!(".Trash-{uid}");
    let uid = uid.to_string();
    parts.iter().enumerate().any(|(i, part)| {
        let is = |c: &Component, text: &str| c.as_os_str() == OsStr::new(text);
        let next = parts.get(i + 1);
        let after = parts.get(i + 2);
        (is(part, &mine) && next.is_some_and(|n| is(n, "files")))
            || (is(part, ".Trash")
                && next.is_some_and(|n| is(n, &uid))
                && after.is_some_and(|a| is(a, "files")))
    })
}

/// Every existing trash "files" directory: the home trash and those of all
/// mounted drives. Includes tmpfs and overlay mounts (items trashed from
/// `/tmp` land there) but skips pseudo filesystems.
/// Folders directly in `top`, and in those called `@home`, `home` or `Users`.
fn own_folders(top: &Path) -> Vec<PathBuf> {
    let list = |dir: &Path| -> Vec<PathBuf> {
        fs::read_dir(dir)
            .map(|read| read.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    };
    let mut found = Vec::new();
    for dir in list(top) {
        let homes = matches!(
            dir.file_name().and_then(|n| n.to_str()),
            Some("@home" | "home" | "Users")
        );
        if homes {
            found.extend(list(&dir));
        }
        found.push(dir);
    }
    found
}

pub fn trash_dirs() -> Vec<PathBuf> {
    let mounts = fs::read("/proc/mounts").unwrap_or_default();
    trash_dirs_in(
        Some(trash_files_dir()),
        &String::from_utf8_lossy(&mounts),
        current_uid(),
    )
}

const VIRTUAL: &[&str] = &[
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "securityfs",
    "debugfs",
    "tracefs",
    "configfs",
    "fusectl",
    "pstore",
    "bpf",
    "mqueue",
    "hugetlbfs",
    "autofs",
    "binfmt_misc",
    "efivarfs",
    "selinuxfs",
    "ramfs",
    "nsfs",
    "rpc_pipefs",
    "fuse.gvfsd-fuse",
    "fuse.portal",
];

pub(super) fn trash_dirs_in(home_files: Option<PathBuf>, mounts: &str, uid: u32) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |path: PathBuf| {
        let Ok(meta) = fs::metadata(&path) else {
            return;
        };
        if meta.is_dir() && seen.insert((meta.dev(), meta.ino())) {
            found.push(path);
        }
    };
    if let Some(home) = home_files.filter(|h| !h.as_os_str().is_empty()) {
        add(home);
    }
    for line in mounts.lines() {
        let mut fields = line.split_whitespace();
        let (Some(_), Some(point), Some(kind)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if VIRTUAL.contains(&kind) {
            continue;
        }
        let top = unescape_mount(point);
        // `$topdir/.Trash-$uid`: a real folder owned by the user.
        let own = top.join(format!(".Trash-{uid}"));
        if fs::symlink_metadata(&own).is_ok_and(|m| m.is_dir() && m.uid() == uid) {
            add(own.join("files"));
        }
        // The user's own folder on the drive: `<top>/<name>/.local/share/Trash`
        // and one level deeper below folders such as `@home`.
        if !kind.starts_with("fuse.") && !matches!(kind, "nfs" | "nfs4" | "cifs" | "smb3") {
            for dir in own_folders(&top) {
                let files = dir.join(".local/share/Trash/files");
                if fs::metadata(dir.join(".local/share")).is_ok_and(|m| m.uid() == uid) {
                    add(files);
                }
            }
        }
        // `$topdir/.Trash`: sticky and not a symlink, else it must be ignored.
        let shared = top.join(".Trash");
        let sticky = |m: &fs::Metadata| m.is_dir() && m.mode() & 0o1000 != 0;
        if fs::symlink_metadata(&shared).is_ok_and(|m| sticky(&m)) {
            let user = shared.join(uid.to_string());
            if fs::symlink_metadata(&user).is_ok_and(|m| m.is_dir() && m.uid() == uid) {
                add(user.join("files"));
            }
        }
    }
    found
}

/// `/proc/mounts` writes space, tab, newline and backslash as `\040` style
/// octal escapes.
pub(super) fn unescape_mount(field: &str) -> PathBuf {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let octal = (bytes[i] == b'\\')
            .then(|| bytes.get(i + 1..i + 4))
            .flatten()
            .filter(|d| d.iter().all(|c| (b'0'..=b'7').contains(c)))
            .and_then(|d| u32::from_str_radix(std::str::from_utf8(d).ok()?, 8).ok())
            .filter(|&n| n <= 0xFF);
        match octal {
            Some(n) => {
                out.push(n as u8);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    PathBuf::from(OsString::from_vec(out))
}

/// Deletes everything in every trash (see [`trash_dirs`]): the contents of
/// `files/` and `info/` and the `directorysizes` file. The trash folders
/// themselves stay. Symlinks are removed, never followed.
pub fn empty_trash(progress: &Progress) -> Report {
    empty_trash_in(&trash_dirs(), progress)
}

pub(super) fn empty_trash_in(dirs: &[PathBuf], progress: &Progress) -> Report {
    let mut report = Report::default();
    let mut victims = Vec::new();
    for files in dirs {
        // Never touch anything that is not shaped like a trash.
        let Some(root) = files
            .parent()
            .filter(|_| files.file_name() == Some(OsStr::new("files")))
        else {
            report.fail("empty the trash", files, invalid("not a trash folder"));
            continue;
        };
        for dir in [files.clone(), root.join("info")] {
            match fs::read_dir(&dir) {
                Ok(entries) => victims.extend(entries.flatten().map(|e| e.path())),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => report.fail("read", &dir, e),
            }
        }
        let sizes = root.join("directorysizes");
        if fs::symlink_metadata(&sizes).is_ok() {
            victims.push(sizes);
        }
    }
    progress.set_totals(super::scan(&victims, progress).0, 0);
    for victim in &victims {
        super::remove_tree(victim, progress, &mut report);
    }
    report
}

/// Undoes [`trash`]. A taken original name gets a "copy" name instead.
pub fn restore(items: &[Trashed]) -> Report {
    let mut report = Report::default();
    for item in items {
        match restore_one(item) {
            Ok(path) => report.created.push(path),
            Err(e) => report.fail("restore", &item.original, e),
        }
    }
    report
}

fn restore_one(item: &Trashed) -> io::Result<PathBuf> {
    let meta = fs::symlink_metadata(&item.in_trash)?;
    let name = item
        .original
        .file_name()
        .ok_or_else(|| invalid("no original name"))?;
    let parent = parent_of(&item.original);
    fs::create_dir_all(parent)?;
    loop {
        let target = free_path(parent, name, meta.is_dir());
        match rename_noreplace(&item.in_trash, &target) {
            Ok(()) => {
                // A leftover info file is harmless.
                let _ = fs::remove_file(&item.info);
                return Ok(target);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}
