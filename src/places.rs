//! Special folders, the sidebar's list of places, recent and network
//! locations, and saved settings.

use std::fs;
use std::path::{Path, PathBuf};

use crate::files::{Sort, SortKey};
use crate::i18n::tr;

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg_dir(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home_dir().join(fallback))
}

fn config_dir() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config").join("origin")
}

/// Folders with their own artwork.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderKind {
    #[default]
    Plain,
    Home,
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
    Public,
    Templates,
    Applications,
}

/// The special folders of this user, identified by path. XDG folder names are
/// localised, so the name alone says nothing.
#[derive(Debug)]
pub struct SpecialFolders(Vec<(PathBuf, FolderKind)>);

impl SpecialFolders {
    pub fn load() -> SpecialFolders {
        let home = home_dir();
        let config = fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
        SpecialFolders::from_config(&config, &home)
    }

    fn from_config(config: &str, home: &Path) -> SpecialFolders {
        use FolderKind::*;
        let mut list = vec![(home.to_path_buf(), Home)];
        for (key, fallback, kind) in [
            ("DESKTOP", "Desktop", Desktop),
            ("DOCUMENTS", "Documents", Documents),
            ("DOWNLOAD", "Downloads", Downloads),
            ("MUSIC", "Music", Music),
            ("PICTURES", "Pictures", Pictures),
            ("VIDEOS", "Videos", Videos),
            ("PUBLICSHARE", "Public", Public),
            ("TEMPLATES", "Templates", Templates),
        ] {
            let path = user_dir(config, key, home).unwrap_or_else(|| home.join(fallback));
            // A folder set to the home directory itself is switched off.
            if path != home {
                list.push((path, kind));
            }
        }
        list.push((home.join("Applications"), Applications));
        SpecialFolders(list)
    }

    pub fn kind(&self, path: &Path) -> FolderKind {
        self.0
            .iter()
            .find(|(p, _)| p == path)
            .map_or(FolderKind::Plain, |(_, kind)| *kind)
    }

    /// The name to show for a folder: special ones in the interface language.
    pub fn label(&self, path: &Path) -> String {
        if path == crate::ops::trash_files_dir() {
            return tr("Trash").into();
        }
        let special = match self.kind(path) {
            FolderKind::Home => Some(tr("Home")),
            FolderKind::Desktop => Some(tr("Desktop")),
            _ => None,
        };
        match (special, path.file_name()) {
            (Some(name), _) => name.into(),
            (None, Some(name)) => name.to_string_lossy().into_owned(),
            (None, None) => tr("File System").into(),
        }
    }

    /// The files in the Templates folder.
    pub fn templates(&self) -> Vec<PathBuf> {
        let Some((dir, _)) = self.0.iter().find(|(_, k)| *k == FolderKind::Templates) else {
            return Vec::new();
        };
        let mut found: Vec<PathBuf> = fs::read_dir(dir)
            .map(|read| read.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        found.retain(|p| p.is_file());
        found.sort();
        found.truncate(30);
        found
    }

    /// The default sidebar entries that exist.
    fn defaults(&self) -> Vec<PathBuf> {
        use FolderKind::*;
        [Home, Desktop, Documents, Downloads, Music, Pictures, Videos]
            .iter()
            .filter_map(|wanted| self.0.iter().find(|(_, kind)| kind == wanted))
            .filter(|(path, _)| path.is_dir())
            .map(|(path, _)| path.clone())
            .collect()
    }
}

fn user_dir(config: &str, key: &str, home: &Path) -> Option<PathBuf> {
    let prefix = format!("XDG_{key}_DIR=");
    let value = config
        .lines()
        .find_map(|l| l.trim().strip_prefix(&prefix))?
        .trim_matches('"');
    match value.strip_prefix("$HOME") {
        Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
        None => Some(PathBuf::from(value)).filter(|p| p.is_absolute()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Folder(PathBuf),
    Trash,
}

/// The user's list of places, in their order. Starts out as Dolphin's list.
#[derive(Debug)]
pub struct Sidebar {
    file: PathBuf,
    pub items: Vec<Item>,
}

impl Sidebar {
    pub fn load(special: &SpecialFolders) -> Sidebar {
        let file = config_dir().join("places.txt");
        let items = match fs::read_to_string(&file) {
            Ok(text) => parse_places(&text),
            Err(_) => {
                let dolphin = xdg_dir("XDG_DATA_HOME", ".local/share").join("user-places.xbel");
                let mut items = from_xbel(&fs::read_to_string(dolphin).unwrap_or_default());
                if items.is_empty() {
                    items = special.defaults().into_iter().map(Item::Folder).collect();
                    items.push(Item::Trash);
                }
                // Folders pinned in earlier versions of Origin.
                let old = fs::read_to_string(config_dir().join("favorites.txt"));
                for line in old.unwrap_or_default().lines() {
                    if let Some((_, path)) = line.split_once('\t') {
                        let item = Item::Folder(path.into());
                        if !items.contains(&item) {
                            items.push(item);
                        }
                    }
                }
                items
            }
        };
        Sidebar { file, items }
    }

    /// Adds `folder` before position `at`, or moves it there if listed.
    pub fn place(&mut self, item: Item, at: usize) -> std::io::Result<()> {
        let mut at = at.min(self.items.len());
        if let Some(old) = self.items.iter().position(|i| *i == item) {
            self.items.remove(old);
            if old < at {
                at -= 1;
            }
        }
        self.items.insert(at, item);
        self.save()
    }

    pub fn remove(&mut self, item: &Item) -> std::io::Result<()> {
        self.items.retain(|i| i != item);
        self.save()
    }

    fn save(&self) -> std::io::Result<()> {
        let text: String = self
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Trash => Some("trash:\n".to_string()),
                Item::Folder(path) => Some(format!("{}\n", path.to_str()?)),
            })
            .collect();
        write_config(&self.file, &text)
    }
}

fn parse_places(text: &str) -> Vec<Item> {
    text.lines()
        .filter_map(|line| match line {
            "trash:" => Some(Item::Trash),
            _ if line.starts_with('/') => Some(Item::Folder(line.into())),
            _ => None,
        })
        .collect()
}

/// The value of `name="…"` in an XML tag.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[start..].split('"').next()
}

/// A `file://` address as a path.
fn from_uri(href: &str) -> Option<PathBuf> {
    let href = href.replace("&apos;", "'").replace("&amp;", "&");
    crate::system::paths_from_uris(&href).pop()
}

fn from_xbel(xml: &str) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for tag in xml.split("<bookmark ").skip(1) {
        let tag = format!(" {}", tag.split('>').next().unwrap_or(""));
        let Some(href) = attribute(&tag, "href") else {
            continue;
        };
        let item = if href == "trash:/" {
            Item::Trash
        } else if let Some(path) = from_uri(href) {
            Item::Folder(path)
        } else {
            continue;
        };
        if !items.contains(&item) {
            items.push(item);
        }
    }
    items
}

/// Locations that are lists rather than folders on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Virtual {
    RecentFiles,
    RecentPlaces,
    Network,
    /// The trash of the home folder and of every drive.
    Trash,
}

impl Virtual {
    /// A pseudo path that no folder on disk can have, because it is relative.
    pub fn path(self) -> PathBuf {
        PathBuf::from(match self {
            Virtual::RecentFiles => "origin:/recent-files",
            Virtual::RecentPlaces => "origin:/recent-places",
            Virtual::Network => "origin:/network",
            Virtual::Trash => "origin:/trash",
        })
    }

    pub fn of(path: &Path) -> Option<Virtual> {
        [
            Virtual::RecentFiles,
            Virtual::RecentPlaces,
            Virtual::Network,
            Virtual::Trash,
        ]
        .into_iter()
        .find(|v| v.path() == path)
    }

    pub fn label(self) -> &'static str {
        match self {
            Virtual::RecentFiles => tr("Recent Files"),
            Virtual::RecentPlaces => tr("Recent Places"),
            Virtual::Network => tr("Network"),
            Virtual::Trash => tr("Trash"),
        }
    }

    /// The paths listed there, newest first. May touch the disk a lot.
    pub fn contents(self) -> Vec<PathBuf> {
        let data = xdg_dir("XDG_DATA_HOME", ".local/share");
        match self {
            Virtual::Network => network_mounts(),
            Virtual::Trash => crate::ops::trash_dirs()
                .iter()
                .filter_map(|dir| fs::read_dir(dir).ok())
                .flat_map(|read| read.flatten().map(|e| e.path()))
                .collect(),
            _ => {
                let xml = fs::read_to_string(data.join("recently-used.xbel")).unwrap_or_default();
                let files = recent_from(&xml).into_iter().filter(|p| p.is_file());
                if self == Virtual::RecentFiles {
                    files.take(100).collect()
                } else {
                    let mut places: Vec<PathBuf> = Vec::new();
                    for parent in files.filter_map(|f| f.parent().map(Path::to_path_buf)) {
                        if !places.contains(&parent) {
                            places.push(parent);
                        }
                    }
                    places.truncate(50);
                    places
                }
            }
        }
    }
}

/// Files of `recently-used.xbel`, the desktop-wide list, newest first.
fn recent_from(xml: &str) -> Vec<PathBuf> {
    let mut found: Vec<(String, PathBuf)> = xml
        .split("<bookmark ")
        .skip(1)
        .filter_map(|tag| {
            let tag = format!(" {}", tag.split('>').next()?);
            let time = attribute(&tag, "modified").unwrap_or("").to_string();
            Some((time, from_uri(attribute(&tag, "href")?)?))
        })
        .collect();
    // ISO 8601 times sort as text.
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, path)| path).collect()
}

/// Mounted network shares, including those of GVfs.
fn network_mounts() -> Vec<PathBuf> {
    let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
    let mut found: Vec<PathBuf> = mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            let (point, kind) = (fields.next()?, fields.next()?);
            matches!(kind, "nfs" | "nfs4" | "cifs" | "smb3" | "fuse.sshfs")
                .then(|| PathBuf::from(point.replace("\\040", " ")))
        })
        .collect();
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        if let Ok(read) = fs::read_dir(PathBuf::from(runtime).join("gvfs")) {
            found.extend(read.flatten().map(|e| e.path()));
        }
    }
    found
}

fn write_config(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(file, text)
}

/// View preferences that survive a restart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub view: View,
    /// Icon edge length in the icon view.
    pub icon_size: u32,
    /// Size of rows in the other views, in percent.
    pub zoom: u32,
    pub show_hidden: bool,
    /// The preview pane at the right.
    pub preview: bool,
    /// Work out the size of every folder shown in the list.
    pub folder_sizes: bool,
    pub sort: Sort,
    /// Window buttons at the right end of the toolbar instead of the sidebar.
    pub buttons_right: bool,
    /// `None` follows the system theme.
    pub dark: Option<bool>,
    /// `None` follows the system language.
    pub german: Option<bool>,
}

pub const ICON_SIZES: std::ops::RangeInclusive<u32> = 48..=256;
pub const ZOOMS: std::ops::RangeInclusive<u32> = 85..=200;

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            view: View::Icons,
            icon_size: 72,
            zoom: 100,
            show_hidden: false,
            preview: false,
            folder_sizes: false,
            sort: Sort::default(),
            buttons_right: false,
            dark: None,
            german: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Icons,
    List,
    Columns,
    Gallery,
}

impl View {
    pub const ALL: [View; 4] = [View::Icons, View::List, View::Columns, View::Gallery];

    /// Name used in the settings file.
    fn key(self) -> &'static str {
        match self {
            View::Icons => "Icons",
            View::List => "List",
            View::Columns => "Columns",
            View::Gallery => "Gallery",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            View::Icons => tr("Icons"),
            View::List => tr("List"),
            View::Columns => tr("Columns"),
            View::Gallery => tr("Gallery"),
        }
    }
}

impl Settings {
    pub fn load() -> Settings {
        Settings::parse(&fs::read_to_string(config_dir().join("settings.txt")).unwrap_or_default())
    }

    fn parse(text: &str) -> Settings {
        let mut settings = Settings::default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("view", v)) => {
                    if let Some(view) = View::ALL.into_iter().find(|x| x.key() == v) {
                        settings.view = view;
                    }
                }
                Some(("icon_size", v)) => {
                    let size = v.parse().unwrap_or(settings.icon_size);
                    settings.icon_size = size.clamp(*ICON_SIZES.start(), *ICON_SIZES.end());
                }
                Some(("zoom", v)) => {
                    let zoom = v.parse().unwrap_or(settings.zoom);
                    settings.zoom = zoom.clamp(*ZOOMS.start(), *ZOOMS.end());
                }
                Some(("show_hidden", v)) => settings.show_hidden = v == "true",
                Some(("preview", v)) => settings.preview = v == "true",
                Some(("folder_sizes", v)) => settings.folder_sizes = v == "true",
                Some(("sort", v)) => {
                    let keys = [
                        SortKey::Name,
                        SortKey::Modified,
                        SortKey::Size,
                        SortKey::Kind,
                    ];
                    if let Some(key) = keys.into_iter().find(|k| k.key() == v) {
                        settings.sort.key = key;
                    }
                }
                Some(("sort_descending", v)) => settings.sort.descending = v == "true",
                Some(("buttons_right", v)) => settings.buttons_right = v == "true",
                Some(("dark", v)) => settings.dark = v.parse().ok(),
                Some(("german", v)) => settings.german = v.parse().ok(),
                _ => {}
            }
        }
        settings
    }

    fn serialize(&self) -> String {
        let mut text = format!(
            "view={}\nicon_size={}\nzoom={}\nshow_hidden={}\nbuttons_right={}\npreview={}\nfolder_sizes={}\n",
            self.view.key(),
            self.icon_size,
            self.zoom,
            self.show_hidden,
            self.buttons_right,
            self.preview,
            self.folder_sizes
        );
        text.push_str(&format!(
            "sort={}\nsort_descending={}\n",
            self.sort.key.key(),
            self.sort.descending
        ));
        for (key, value) in [("dark", self.dark), ("german", self.german)] {
            if let Some(value) = value {
                text.push_str(&format!("{key}={value}\n"));
            }
        }
        text
    }

    pub fn save(&self) -> std::io::Result<()> {
        write_config(&config_dir().join("settings.txt"), &self.serialize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_folders_follow_the_configured_paths() {
        let config = "XDG_PICTURES_DIR=\"$HOME/Bilder\"\nXDG_DESKTOP_DIR=\"$HOME/\"\n";
        let folders = SpecialFolders::from_config(config, Path::new("/h"));
        assert_eq!(folders.kind(Path::new("/h/Bilder")), FolderKind::Pictures);
        assert_eq!(folders.kind(Path::new("/h/Pictures")), FolderKind::Plain);
        assert_eq!(folders.kind(Path::new("/h")), FolderKind::Home);
    }

    #[test]
    fn dolphin_places_are_imported_in_order() {
        let xml = r#"<xbel><bookmark href="file:///home/u"><title>Home</title></bookmark>
            <bookmark href="remote:/"></bookmark><bookmark href="trash:/"></bookmark>
            <bookmark href="file:///home/u/My%20Stuff"></bookmark></xbel>"#;
        assert_eq!(
            from_xbel(xml),
            [
                Item::Folder("/home/u".into()),
                Item::Trash,
                Item::Folder("/home/u/My Stuff".into())
            ]
        );
    }

    #[test]
    fn places_can_be_reordered() {
        let mut sidebar = Sidebar {
            file: std::env::temp_dir().join(format!("origin-places-{}", std::process::id())),
            items: parse_places("/a\ntrash:\n/b\n"),
        };
        sidebar.place(Item::Folder("/b".into()), 0).unwrap();
        sidebar.place(Item::Folder("/c".into()), 99).unwrap();
        let expected = parse_places("/b\n/a\ntrash:\n/c\n");
        assert_eq!(sidebar.items, expected);
        assert_eq!(
            parse_places(&fs::read_to_string(&sidebar.file).unwrap()),
            expected
        );
        fs::remove_file(&sidebar.file).unwrap();
    }

    #[test]
    fn recent_files_come_newest_first() {
        let xml = r#"<bookmark href="file:///old" modified="2026-01-01T00:00:00Z"/>
            <bookmark href="file:///new" modified="2026-02-01T00:00:00Z"/>"#;
        assert_eq!(
            recent_from(xml),
            [PathBuf::from("/new"), PathBuf::from("/old")]
        );
    }

    #[test]
    fn settings_round_trip() {
        let settings = Settings {
            view: View::Columns,
            icon_size: 96,
            zoom: 120,
            show_hidden: false,
            preview: true,
            folder_sizes: true,
            buttons_right: true,
            sort: Sort {
                key: SortKey::Modified,
                descending: true,
            },
            dark: Some(true),
            german: Some(false),
        };
        assert_eq!(Settings::parse(&settings.serialize()), settings);
    }
}
