//! The archive formats beyond ZIP, through `bsdtar`. Like everything here,
//! nothing existing is overwritten. By default `bsdtar` refuses entries that
//! would escape the target folder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::{unique_path, Progress, Report};

/// Runs a command, killing it when the user cancels.
fn run(mut command: Command, progress: &Progress) -> io::Result<()> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(io::Error::other("bsdtar failed"))
            };
        }
        if progress.cancel.load(Ordering::Relaxed) {
            child.kill()?;
            child.wait()?;
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Packs `sources` into "<name>.<suffix>" in `dest_dir`. The suffix (such as
/// `tar.gz` or `7z`) chooses the format. `total_files`/`total_bytes` come from
/// a scan of the sources; `bytes` and `done` jump to the totals at the end.
pub fn compress_as(
    sources: &[PathBuf],
    dest_dir: &Path,
    suffix: &str,
    progress: &Progress,
) -> Report {
    let mut report = Report::default();
    let name = match sources {
        [one] => one.file_name().map(|n| n.to_string_lossy().into_owned()),
        _ => None,
    };
    let name = format!("{}.{suffix}", name.unwrap_or_else(|| "Archive".into()));
    let (files, bytes) = super::scan(sources, progress);
    progress.set_totals(files, bytes);
    let target = unique_path(dest_dir, &name);
    let mut command = Command::new("bsdtar");
    command.arg("-c").arg("-a").arg("-f").arg(&target);
    for source in sources {
        let (Some(parent), Some(file)) = (source.parent(), source.file_name()) else {
            continue;
        };
        // "./name" keeps a name starting with "-" or "@" from being an option.
        command.arg("-C").arg(parent).arg(Path::new(".").join(file));
    }
    match run(command, progress) {
        Ok(()) => {
            // bsdtar gives no progress: the counters jump to the end.
            progress.done.store(files, Ordering::Relaxed);
            progress.bytes.store(bytes, Ordering::Relaxed);
            report.created.push(target);
        }
        Err(e) => {
            let _ = fs::remove_file(&target);
            if !progress.cancel.load(Ordering::Relaxed) {
                report.fail("create", &target, e);
            }
        }
    }
    report
}

/// Whether [`extract_any`] knows this file name.
pub fn is_archive(name: &str) -> bool {
    let name = name.to_lowercase();
    [
        ".zip", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tar.zst", ".7z", ".rar",
    ]
    .iter()
    .any(|s| name.ends_with(s))
}

/// Unpacks any supported archive into a new folder named after it. ZIP files
/// report exact progress. For the other formats `total_bytes` is the archive
/// size, `total_files` is 1, and `bytes`/`done` stay 0 until the end.
pub fn extract_any(archive: &Path, dest_dir: &Path, progress: &Progress) -> Report {
    let name = archive
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name.to_lowercase().ends_with(".zip") {
        return super::extract(archive, dest_dir, progress);
    }
    let mut report = Report::default();
    // bsdtar gives no progress, so only the archive size is known as the
    // total; `bytes` and `done` jump to the end on success.
    let size = fs::metadata(archive).map(|m| m.len()).unwrap_or(0);
    progress.set_totals(1, size);
    let mut stem = name.split('.').next().unwrap_or_default();
    if stem.is_empty() {
        stem = "Archive";
    }
    let folder = unique_path(dest_dir, stem);
    if let Err(e) = fs::create_dir(&folder) {
        report.fail("create", &folder, e);
        return report;
    }
    let mut command = Command::new("bsdtar");
    command
        .arg("-x")
        .arg("-f")
        .arg(archive)
        .arg("-C")
        .arg(&folder);
    match run(command, progress) {
        Ok(()) => {
            progress.done.store(1, Ordering::Relaxed);
            progress.bytes.store(size, Ordering::Relaxed);
            report.created.push(folder);
        }
        Err(e) => {
            // Keep partly extracted files; drop the folder only if empty.
            let _ = fs::remove_dir(&folder);
            if !progress.cancel.load(Ordering::Relaxed) {
                report.fail("extract", archive, e);
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tar_and_7z_round_trip() {
        let dir = std::env::temp_dir().join(format!("origin-external-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("-odd dir")).unwrap();
        fs::write(dir.join("-odd dir/a.txt"), "hello").unwrap();
        for suffix in ["tar.gz", "7z"] {
            let progress = Progress::default();
            let made = compress_as(&[dir.join("-odd dir")], &dir, suffix, &progress);
            assert!(made.errors.is_empty(), "{made:?}");
            let again = compress_as(&[dir.join("-odd dir")], &dir, suffix, &progress);
            assert_ne!(made.created, again.created);
            let out = extract_any(&made.created[0], &dir, &progress);
            assert!(out.errors.is_empty(), "{out:?}");
            let file = out.created[0].join("-odd dir/a.txt");
            assert_eq!(fs::read_to_string(file).unwrap(), "hello");
        }
        assert!(is_archive("x.TAR.XZ") && !is_archive("x.txt"));
        fs::remove_dir_all(dir).unwrap();
    }
}
