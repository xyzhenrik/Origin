//! The chooser mode of Origin: a window that picks files to open, a folder, or
//! a name to save under, and prints the result for the portal service.

use std::path::{Path, PathBuf};

use crate::files::Entry;
use crate::portal::Spec;

pub struct Picker {
    pub spec: Spec,
    /// Index into `spec.filters`.
    pub filter: usize,
    /// The file name when saving.
    pub name: String,
}

impl Picker {
    pub fn new(spec: Spec) -> Picker {
        let name = spec.name.clone();
        Picker {
            spec,
            filter: 0,
            name,
        }
    }

    /// Folders are always shown (to get around); files only when they fit the
    /// filter, and not at all when a folder is wanted.
    pub fn shows(&self, entry: &Entry) -> bool {
        if entry.is_dir {
            return true;
        }
        if self.spec.directory {
            return false;
        }
        match self.spec.filters.get(self.filter) {
            Some((_, patterns)) if !patterns.is_empty() => {
                patterns.iter().any(|p| glob(p, &entry.name))
            }
            _ => true,
        }
    }

    /// The text of the main button.
    pub fn accept_label(&self) -> String {
        use crate::i18n::tr;
        if !self.spec.accept.is_empty() {
            return self.spec.accept.clone();
        }
        match (self.spec.save, self.spec.directory) {
            (true, _) => tr("Save").into(),
            (false, true) => tr("Choose").into(),
            (false, false) => tr("Open").into(),
        }
    }

    /// Prints the result and ends the program.
    pub fn finish(&self, paths: &[PathBuf]) -> ! {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        for path in paths {
            let _ = writeln!(out, "URI {}", crate::portal::uri_of(path));
        }
        let _ = writeln!(out, "FILTER {}", self.filter);
        let _ = out.flush();
        std::process::exit(0);
    }
}

/// `*` and `?` patterns, ignoring case.
pub fn glob(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (
        pattern.to_lowercase().chars().collect(),
        name.to_lowercase().chars().collect(),
    );
    fn matches(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => matches(&p[1..], n) || (!n.is_empty() && matches(p, &n[1..])),
            (Some('?'), Some(_)) => matches(&p[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => matches(&p[1..], &n[1..]),
            _ => false,
        }
    }
    matches(&p, &n)
}

/// Where the chooser starts.
pub fn start_folder(spec: &Spec) -> PathBuf {
    spec.folder
        .clone()
        .filter(|f| f.is_dir())
        .or_else(|| Some(crate::places::home_dir().join("Downloads")).filter(|d| d.is_dir()))
        .unwrap_or_else(crate::places::home_dir)
}

/// The name without its extension, in characters: what is selected first.
pub fn stem_length(name: &str) -> usize {
    let stem = Path::new(name)
        .file_stem()
        .map_or(name, |s| s.to_str().unwrap_or(name));
    stem.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob("*.png", "Bild.PNG"));
        assert!(glob("*", "x"));
        assert!(glob("a?c", "abc"));
        assert!(!glob("*.png", "a.jpg"));
    }

    #[test]
    fn selected_stem() {
        assert_eq!(stem_length("CHANGELOG (1).md"), 13);
        assert_eq!(stem_length("Makefile"), 8);
    }
}
