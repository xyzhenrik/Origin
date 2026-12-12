//! Renaming several items at once, after the three modes of Finder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{rename, unique_path, Report};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pattern {
    Replace {
        find: String,
        with: String,
    },
    Add {
        text: String,
        after: bool,
    },
    /// A common name with a running number; extensions are kept.
    Number {
        base: String,
        start: u64,
    },
}

/// Name and extension (with its dot); folders have no extension.
fn split(path: &Path) -> (String, String) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match name.rfind('.') {
        Some(dot) if dot > 0 && !path.is_dir() => {
            (name[..dot].to_string(), name[dot..].to_string())
        }
        _ => (name, String::new()),
    }
}

/// The names `paths` would get.
pub fn new_names(paths: &[PathBuf], pattern: &Pattern) -> Vec<String> {
    let last = paths.len() as u64;
    paths
        .iter()
        .zip(0u64..)
        .map(|(path, index)| {
            let (stem, ext) = split(path);
            match pattern {
                Pattern::Replace { find, with } if !find.is_empty() => {
                    format!("{}{ext}", stem.replace(find.as_str(), with))
                }
                Pattern::Replace { .. } => format!("{stem}{ext}"),
                Pattern::Add { text, after: true } => format!("{stem}{text}{ext}"),
                Pattern::Add { text, after: false } => format!("{text}{stem}{ext}"),
                Pattern::Number { base, start } => {
                    // Padded so that the names sort in order.
                    let width = start.saturating_add(last).to_string().len();
                    let number = start.saturating_add(index);
                    format!("{base} {number:0width$}{ext}")
                }
            }
        })
        .collect()
}

/// The first name that makes the whole rename impossible, if any.
pub fn conflict(paths: &[PathBuf], names: &[String]) -> Option<String> {
    let moving: HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
    let mut targets = HashSet::new();
    paths.iter().zip(names).find_map(|(path, name)| {
        let target = path.with_file_name(name);
        let bad = name.is_empty()
            || name == "."
            || name == ".."
            || name.contains(['/', '\0'])
            || !targets.insert(target.clone())
            || (std::fs::symlink_metadata(&target).is_ok() && !moving.contains(target.as_path()));
        bad.then(|| name.clone())
    })
}

/// Renames all or reports why not. Goes through temporary names, so that names
/// may be swapped or shifted among the selected items.
pub fn rename_all(paths: &[PathBuf], names: &[String]) -> Report {
    let mut report = Report::default();
    if let Some(name) = conflict(paths, names) {
        report.errors.push(format!("\"{name}\""));
        return report;
    }
    // (current location, original name, wanted name)
    let mut parked: Vec<(PathBuf, String, &String)> = Vec::new();
    for (path, name) in paths.iter().zip(names) {
        let (Some(parent), Some(old)) = (path.parent(), path.file_name()) else {
            continue;
        };
        let old = old.to_string_lossy().into_owned();
        let temporary = unique_path(parent, &format!(".origin-rename-{old}"));
        let temporary = temporary
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match rename(path, &temporary) {
            Ok(at) => parked.push((at, old, name)),
            Err(e) => report.fail("rename", path, e),
        }
    }
    for (at, old, name) in parked {
        match rename(&at, name) {
            Ok(new) => report.created.push(new),
            Err(e) => {
                report.fail("rename", &at.with_file_name(&old), e);
                // Back to the old name, or at least a visible one.
                if rename(&at, &old).is_err() {
                    if let Some(parent) = at.parent() {
                        let free = unique_path(parent, &old);
                        if let Some(free) = free.file_name().and_then(|n| n.to_str()) {
                            let _ = rename(&at, free);
                        }
                    }
                }
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder(name: &str, files: &[&str]) -> (PathBuf, Vec<PathBuf>) {
        let dir = std::env::temp_dir().join(format!("origin-batch-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let paths = files
            .iter()
            .map(|f| {
                fs::write(dir.join(f), f).unwrap();
                dir.join(f)
            })
            .collect();
        (dir, paths)
    }

    #[test]
    fn three_patterns() {
        let paths = [
            PathBuf::from("/x/img one.jpg"),
            PathBuf::from("/x/img two.jpg"),
        ];
        let replace = Pattern::Replace {
            find: "img".into(),
            with: "bild".into(),
        };
        assert_eq!(
            new_names(&paths, &replace),
            ["bild one.jpg", "bild two.jpg"]
        );
        let add = Pattern::Add {
            text: "_x".into(),
            after: true,
        };
        assert_eq!(new_names(&paths, &add), ["img one_x.jpg", "img two_x.jpg"]);
        let number = Pattern::Number {
            base: "Urlaub".into(),
            start: 9,
        };
        assert_eq!(
            new_names(&paths, &number),
            ["Urlaub 09.jpg", "Urlaub 10.jpg"]
        );
    }

    #[test]
    fn names_can_be_swapped_but_nothing_is_overwritten() {
        let (dir, paths) = folder("swap", &["a", "b", "other"]);
        let report = rename_all(&paths[..2], &["b".into(), "a".into()]);
        assert!(report.errors.is_empty(), "{report:?}");
        assert_eq!(fs::read_to_string(dir.join("a")).unwrap(), "b");
        assert_eq!(fs::read_to_string(dir.join("b")).unwrap(), "a");

        let report = rename_all(&paths[..2], &["other".into(), "c".into()]);
        assert!(!report.errors.is_empty());
        assert_eq!(fs::read_to_string(dir.join("other")).unwrap(), "other");
        assert!(!dir.join("c").exists());
        assert_eq!(
            conflict(&paths[..2], &["same".into(), "same".into()]),
            Some("same".into())
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
