//! Directory entries: reading, sorting and human-readable formatting.

use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::i18n::{is_german, tr, trf};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    /// True for folders and for symlinks that point to a folder.
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// How deep inside an expanded folder of the list view (0 = top level).
    pub depth: u16,
}

impl Entry {
    /// Reads one path. Broken symlinks are still listed.
    pub fn from_path(path: PathBuf) -> Option<Entry> {
        let link = fs::symlink_metadata(&path).ok()?;
        let is_symlink = link.file_type().is_symlink();
        let meta = if is_symlink {
            fs::metadata(&path).unwrap_or(link)
        } else {
            link
        };
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        Some(Entry {
            name,
            is_dir: meta.is_dir(),
            is_symlink,
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: meta.modified().ok(),
            depth: 0,
            path,
        })
    }

    pub fn is_hidden(&self) -> bool {
        self.name.starts_with('.')
    }

    /// Lowercase extension of a file, empty for folders.
    pub fn extension(&self) -> String {
        if self.is_dir {
            return String::new();
        }
        self.path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    }

    pub fn kind(&self) -> String {
        if self.is_dir {
            return tr("Folder").into();
        }
        let ext = self.extension();
        let upper = ext.to_uppercase();
        match Category::of(&ext) {
            Category::Other if ext.is_empty() => tr("Document").into(),
            Category::Other => trf("{} file", &[&upper]),
            Category::Image => trf("{} image", &[&upper]),
            Category::Video => trf("{} video", &[&upper]),
            Category::Audio => trf("{} audio", &[&upper]),
            Category::Archive => trf("{} archive", &[&upper]),
            Category::Code => trf("{} source", &[&upper]),
            Category::Text => tr("Text").into(),
            Category::Pdf => tr("PDF document").into(),
        }
    }
}

/// Coarse file type, used for the kind label and the icon colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Image,
    Video,
    Audio,
    Archive,
    Code,
    Text,
    Pdf,
    Other,
}

impl Category {
    pub fn of(ext: &str) -> Category {
        match ext {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff" | "heic"
            | "avif" | "ico" => Category::Image,
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" => Category::Video,
            "mp3" | "flac" | "ogg" | "wav" | "m4a" | "opus" | "aac" => Category::Audio,
            "zip" | "tar" | "gz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "iso" => Category::Archive,
            "rs" | "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "cs" | "py" | "pyw" | "js"
            | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "java" | "kt" | "kts" | "go" | "sh"
            | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" | "lua" | "luau" | "html" | "htm"
            | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml" | "php" | "rb"
            | "swift" | "sql" | "zig" => Category::Code,
            "txt" | "md" | "log" | "csv" | "ini" | "conf" | "cfg" | "properties" | "srt"
            | "vtt" | "lock" | "env" => Category::Text,
            "pdf" => Category::Pdf,
            _ => Category::Other,
        }
    }
}

pub fn read_dir(dir: &Path) -> io::Result<Vec<Entry>> {
    Ok(fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| Entry::from_path(e.path()))
        .collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Size,
    Kind,
}

impl SortKey {
    /// Name used in the settings file.
    pub fn key(self) -> &'static str {
        match self {
            SortKey::Name => "Name",
            SortKey::Modified => "Modified",
            SortKey::Size => "Size",
            SortKey::Kind => "Kind",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            SortKey::Name => tr("Name"),
            SortKey::Modified => tr("Date Modified"),
            SortKey::Size => tr("Size"),
            SortKey::Kind => tr("Kind"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Sort {
            key: SortKey::Name,
            descending: false,
        }
    }
}

impl Sort {
    /// Choosing a column starts with what people look for first: the newest
    /// files and the largest ones. Choosing it again turns the order around.
    pub fn choose(&mut self, key: SortKey) {
        self.descending = if self.key == key {
            !self.descending
        } else {
            matches!(key, SortKey::Modified | SortKey::Size)
        };
        self.key = key;
    }

    /// Folders come first, except by date: there the newest item is at the
    /// top, whatever it is.
    pub fn compare(&self, a: &Entry, b: &Entry) -> Ordering {
        let folders_first = match self.key {
            SortKey::Modified => Ordering::Equal,
            _ => b.is_dir.cmp(&a.is_dir),
        };
        folders_first.then_with(|| {
            let order = match self.key {
                SortKey::Name => Ordering::Equal,
                SortKey::Modified => a.modified.cmp(&b.modified),
                SortKey::Size => a.size.cmp(&b.size),
                SortKey::Kind => a.kind().cmp(&b.kind()),
            }
            .then_with(|| natural_cmp(&a.name, &b.name));
            if self.descending {
                order.reverse()
            } else {
                order
            }
        })
    }
}

/// Case-insensitive comparison where digit runs compare as numbers
/// (`file2` before `file10`).
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut x = a.chars().flat_map(char::to_lowercase).peekable();
    let mut y = b.chars().flat_map(char::to_lowercase).peekable();
    fn number(it: &mut std::iter::Peekable<impl Iterator<Item = char>>) -> String {
        let mut digits = String::new();
        while let Some(c) = it.next_if(char::is_ascii_digit) {
            digits.push(c);
        }
        digits.trim_start_matches('0').to_string()
    }
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let (m, n) = (number(&mut x), number(&mut y));
                let order = m.len().cmp(&n.len()).then_with(|| m.cmp(&n));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(c), Some(d)) => {
                if c != d {
                    return c.cmp(&d);
                }
                x.next();
                y.next();
            }
        }
    }
}

/// "1.5 MB" (decimal units, like Finder and Dolphin's SI mode).
pub fn format_size(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB", "PB"] {
        if size < 999.95 {
            break;
        }
        size /= 1000.0;
        unit = next;
    }
    let text = format!("{size:.1} {unit}");
    if is_german() {
        text.replace('.', ",")
    } else {
        text
    }
}

/// "11 Dec 2026, 14:05" in local time.
pub fn format_time(time: Option<SystemTime>, zone: &LocalZone) -> String {
    let Some(secs) = time.and_then(|t| t.duration_since(UNIX_EPOCH).ok()) else {
        return "--".into();
    };
    let utc = secs.as_secs() as i64;
    let local = utc + zone.offset_at(utc);
    let (year, month, day) = civil_from_days(local.div_euclid(86_400));
    let in_day = local.rem_euclid(86_400);
    const ENGLISH: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const GERMAN: [&str; 12] = [
        "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.",
        "Dez.",
    ];
    let at = (month - 1) as usize;
    let (hour, minute) = (in_day / 3600, in_day % 3600 / 60);
    if is_german() {
        format!("{day}. {} {year}, {hour:02}:{minute:02}", GERMAN[at])
    } else {
        format!("{day} {} {year}, {hour:02}:{minute:02}", ENGLISH[at])
    }
}

/// Days since 1970-01-01 to (year, month, day), after Howard Hinnant.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// UTC offsets of the system time zone, read from `/etc/localtime` (TZif).
#[derive(Debug, Default)]
pub struct LocalZone {
    /// (transition time, offset from then on), ascending.
    transitions: Vec<(i64, i64)>,
    first_offset: i64,
}

impl LocalZone {
    pub fn load() -> LocalZone {
        fs::read("/etc/localtime")
            .ok()
            .and_then(|data| LocalZone::parse(&data))
            .unwrap_or_default()
    }

    /// Parses the version 1 block of a TZif file (valid until 2038).
    fn parse(data: &[u8]) -> Option<LocalZone> {
        if data.get(..4)? != b"TZif" {
            return None;
        }
        let word = |at: usize| -> Option<i32> {
            Some(i32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
        };
        let times = word(32)? as usize;
        let types = word(36)? as usize;
        let index_at = 44 + times * 4;
        let types_at = index_at + times;
        let offset = |kind: usize| -> Option<i64> {
            (kind < types).then_some(())?;
            word(types_at + kind * 6).map(i64::from)
        };
        let transitions = (0..times)
            .map(|i| {
                let kind = *data.get(index_at + i)? as usize;
                Some((i64::from(word(44 + i * 4)?), offset(kind)?))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(LocalZone {
            transitions,
            first_offset: offset(0)?,
        })
    }

    pub fn offset_at(&self, utc: i64) -> i64 {
        match self.transitions.partition_point(|&(at, _)| at <= utc) {
            0 => self.first_offset,
            n => self.transitions[n - 1].1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn entry(name: &str, is_dir: bool, size: u64) -> Entry {
        Entry {
            name: name.into(),
            path: name.into(),
            is_dir,
            is_symlink: false,
            size,
            modified: None,
            depth: 0,
        }
    }

    #[test]
    fn natural_order() {
        let mut names = ["file10", "File2", "a", "file1"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["a", "file1", "File2", "file10"]);
    }

    #[test]
    fn folders_stay_first_when_descending() {
        let sort = Sort {
            key: SortKey::Size,
            descending: true,
        };
        let mut list = [
            entry("small", false, 1),
            entry("dir", true, 0),
            entry("big", false, 9),
        ];
        list.sort_by(|a, b| sort.compare(a, b));
        let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["dir", "big", "small"]);
    }

    #[test]
    fn newest_first_when_sorting_by_date() {
        let mut sort = Sort::default();
        sort.choose(SortKey::Modified);
        let at = |name: &str, is_dir, secs| Entry {
            modified: Some(UNIX_EPOCH + Duration::from_secs(secs)),
            ..entry(name, is_dir, 0)
        };
        let mut list = [
            at("old dir", true, 1),
            at("new", false, 9),
            at("mid", false, 5),
        ];
        list.sort_by(|a, b| sort.compare(a, b));
        let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["new", "mid", "old dir"]);
        sort.choose(SortKey::Modified);
        assert!(!sort.descending);
    }

    #[test]
    fn sizes() {
        assert_eq!(format_size(999), "999 B");
        assert_eq!(format_size(1500), "1.5 KB");
        assert_eq!(format_size(999_999), "1.0 MB");
    }

    #[test]
    fn time_in_utc() {
        let t = UNIX_EPOCH + Duration::from_secs(1_796_997_900);
        assert_eq!(
            format_time(Some(t), &LocalZone::default()),
            "11 Dec 2026, 14:05"
        );
        assert_eq!(format_time(None, &LocalZone::default()), "--");
    }

    #[test]
    fn zone_transitions() {
        let zone = LocalZone {
            transitions: vec![(100, 7200), (200, 3600)],
            first_offset: 3600,
        };
        assert_eq!(zone.offset_at(50), 3600);
        assert_eq!(zone.offset_at(150), 7200);
        assert_eq!(zone.offset_at(250), 3600);
    }
}
