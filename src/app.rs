//! Application state and the actions that change it. Views only read the state
//! and emit [`Action`]s, which are applied here after drawing.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, Key, Modifiers};

use crate::apps::{self, Application};
use crate::details::Details;
use crate::dnd::{self, Dnd};
use crate::drives::{self, Drive};
use crate::filemanager::{self, Request};
use crate::files::{self, Entry, LocalZone, Sort, SortKey};
use crate::i18n::{self, tr, trf};
use crate::icons::{Art, Symbol};
use crate::listings::Listings;
use crate::ops::batch::{self, Pattern};
use crate::ops::{self, Conflict, Progress, Report, Transfer, Trashed};
use crate::picker::Picker;
use crate::places::{self, Item, Settings, Sidebar, View, Virtual, ICON_SIZES, ZOOMS};
use crate::portal::Spec;
use crate::prof;
use crate::search::Search;
use crate::sizes::Sizes;
use crate::{system, theme, views};

#[derive(Clone)]
pub enum Action {
    Go(PathBuf),
    Back,
    Forward,
    Up,
    Reload,
    /// Open folders in place and files with their default application.
    Open(PathBuf),
    OpenSelection,
    RevealInFolder(PathBuf),
    Terminal(PathBuf),
    Click {
        path: PathBuf,
        modifiers: Modifiers,
    },
    /// Right click: select the item unless it already is part of the selection.
    Context(PathBuf),
    ClearSelection,
    SelectAll,
    SortBy(SortKey),
    SetView(View),
    QuickLook,
    /// Open the selected folder and select its first item (column view).
    Descend,
    Duplicate,
    /// In the chooser: take the selection (or the typed name) as the answer.
    Accept,
    /// In the chooser: really save over an existing file.
    ConfirmSave(PathBuf),
    /// In the chooser: give up.
    GiveUp,
    /// The answer in the dialog about names that already exist.
    Resolve(Conflict),
    ToggleExpand(PathBuf),
    TogglePreview,
    ToggleFolderSizes,
    /// Return trashed items to where they were.
    PutBack,
    OpenWith(Application),
    ChooseApplication,
    BatchRename {
        paths: Vec<PathBuf>,
        names: Vec<String>,
    },
    NewTab(PathBuf),
    CloseTab(usize),
    SelectTab(usize),
    /// Move `1` or `-1` tabs, wrapping around.
    CycleTab(isize),
    CloseWindow,
    NewWindow(PathBuf),
    /// Show a folder in a second pane beside this one.
    Split(PathBuf),
    CloseSplit,
    /// Give the keyboard to the other pane.
    ActivatePane,
    DiskUsage(PathBuf),
    CompressAs(&'static str),
    /// A new item inside the given folder.
    NewIn {
        dir: PathBuf,
        folder: bool,
    },
    FromTemplate {
        template: PathBuf,
        dir: PathBuf,
    },
    /// A symlink to the selected item beside it.
    MakeLink,
    /// Save what is on the system clipboard as a file in this folder.
    PasteAsFile(PathBuf),
    /// Column view: go to `dir` and select `path` in it.
    Pick {
        dir: PathBuf,
        path: PathBuf,
    },
    ToggleHidden,
    ToggleTheme,
    Copy,
    Cut,
    Paste(PathBuf),
    Trash,
    ConfirmDelete,
    Delete(Vec<PathBuf>),
    Undo,
    NewFolder,
    NewFile,
    StartRename,
    SubmitRename {
        path: PathBuf,
        text: String,
    },
    CancelRename,
    Compress,
    Extract(PathBuf),
    Drop {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    /// Files pasted from another program.
    Import(Vec<PathBuf>),
    Properties(PathBuf),
    CopyPath(PathBuf),
    /// Go to a drive, mounting or unlocking it first if needed.
    OpenDrive(Drive),
    Eject(Drive),
    /// Put a folder into the sidebar before the given position.
    Place(Item, usize),
    Pin(PathBuf),
    Unplace(Item),
    ConfirmEmptyTrash,
    EmptyTrash,
    ToggleLanguage,
    MoveWindowButtons,
    /// Ctrl and mouse wheel: factor above 1 enlarges.
    Zoom(f32),
    ResetZoom,
    EditPath,
    FocusSearch,
    SearchChanged,
    CloseSearch,
    CloseDialog,
}

pub struct Rename {
    pub path: PathBuf,
    /// Distinguishes editing sessions, so an abandoned one leaves no state.
    pub serial: u64,
}

pub struct SearchState {
    pub query: String,
    pub everywhere: bool,
    pub running: Option<Search>,
}

pub struct Job {
    pub started: Instant,
    pub label: String,
    pub progress: Arc<Progress>,
    done: Receiver<Report>,
}

#[derive(Debug, Default)]
pub struct FolderSize {
    pub bytes: u64,
    pub items: u64,
    pub done: bool,
}

pub enum Dialog {
    /// The chooser is about to save over a file.
    ConfirmReplace(PathBuf),
    /// Items that would land on names already taken.
    Conflict {
        sources: Vec<PathBuf>,
        dest: PathBuf,
        mode: Transfer,
        names: Vec<String>,
    },
    ChooseApplication {
        files: Vec<PathBuf>,
        filter: String,
    },
    BatchRename {
        paths: Vec<PathBuf>,
        pattern: Pattern,
    },
    ConfirmEmptyTrash,
    ConfirmDelete(Vec<PathBuf>),
    Properties {
        entry: Entry,
        size: Arc<std::sync::Mutex<FolderSize>>,
    },
}

pub struct Message {
    pub text: String,
    pub error: bool,
    pub since: Instant,
}

type Listing = std::io::Result<Vec<Entry>>;

/// Longest pause between the two clicks of a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(600);

/// The folder-related state of the pane that does not have the keyboard.
pub struct Pane {
    expanded: HashSet<PathBuf>,
    dir: PathBuf,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    loading: Option<Receiver<Listing>>,
    load_error: Option<String>,
    dir_modified: Option<SystemTime>,
    selection: HashSet<PathBuf>,
    cursor: Option<PathBuf>,
    anchor: Option<PathBuf>,
    scroll_to: Option<usize>,
    scroll_offset: f32,
    rename: Option<Rename>,
    search: SearchState,
    search_open: bool,
    select_first: bool,
    columns: usize,
}

impl Pane {
    fn new(dir: PathBuf) -> Pane {
        Pane {
            expanded: HashSet::new(),
            dir,
            back: Vec::new(),
            forward: Vec::new(),
            entries: Vec::new(),
            visible: Vec::new(),
            loading: None,
            load_error: None,
            dir_modified: None,
            selection: HashSet::new(),
            cursor: None,
            anchor: None,
            scroll_to: None,
            scroll_offset: 0.0,
            rename: None,
            search: SearchState {
                query: String::new(),
                everywhere: false,
                running: None,
            },
            search_open: false,
            select_first: false,
            columns: 1,
        }
    }
}

/// Where a tab is, while another one is on screen.
pub struct Tab {
    pub dir: PathBuf,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
}

/// Cursor movements for the Home and End keys.
const TO_START: isize = isize::MIN;
const TO_END: isize = isize::MAX;

pub struct App {
    pub dir: PathBuf,
    /// Folder shown in the window title.
    titled: PathBuf,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    /// Folders opened in the list view.
    pub expanded: HashSet<PathBuf>,
    pub sizes: Sizes,
    pub details: Details,
    /// The second pane of the split view.
    pub other: Option<Pane>,
    /// Which side has the keyboard.
    pub right_active: bool,
    /// The folder the next clipboard contents are saved into.
    paste_file: Option<PathBuf>,
    /// All tabs; the entry of the active one is stale while it is on screen.
    pub tabs: Vec<Tab>,
    pub tab: usize,
    /// Every installed application, read when first needed.
    pub applications: Vec<Application>,
    /// The ones that suit the item whose context menu is open.
    pub open_with: Vec<Application>,
    /// Files of the Templates folder, for "Create New".
    pub templates: Vec<PathBuf>,
    /// Entries of the folder, or the hits while searching.
    pub entries: Vec<Entry>,
    /// Indices into `entries` after filtering and sorting.
    pub visible: Vec<usize>,
    loading: Option<Receiver<Listing>>,
    pub load_error: Option<String>,
    dir_modified: Option<SystemTime>,
    last_check: Instant,

    pub selection: HashSet<PathBuf>,
    /// The item clicked last and when, to recognise double clicks.
    last_click: Option<(PathBuf, Instant)>,
    /// The selection rectangle being dragged.
    pub band: Option<views::Band>,
    /// Keyboard cursor and anchor for shift-selection.
    pub cursor: Option<PathBuf>,
    anchor: Option<PathBuf>,
    /// Row the view should scroll to.
    pub scroll_to: Option<usize>,
    /// Scroll position of the last frame.
    pub scroll_offset: f32,
    typed: (String, Instant),

    pub sort: Sort,
    pub settings: Settings,
    pub clipboard: (Vec<PathBuf>, Transfer),
    pub rename: Option<Rename>,
    renames: u64,
    /// Text of the path field while it replaces the breadcrumbs.
    pub path_edit: Option<String>,
    pub search: SearchState,
    pub focus_search: bool,
    /// The search button is unfolded into a field.
    pub search_open: bool,
    pub focus_path: bool,
    pub jobs: Vec<Job>,
    undo: Vec<Trashed>,
    pub dialog: Option<Dialog>,
    pub message: Option<Message>,

    pub drives: Vec<Drive>,
    drive_scan: Option<Receiver<Vec<Drive>>>,
    last_drive_scan: Instant,
    /// A mount, unlock or eject in progress: where to go afterwards.
    mounting: Option<Receiver<std::io::Result<Option<PathBuf>>>>,
    pub sidebar: Sidebar,
    pub art: Art,
    pub listings: Listings,
    pub quick_look: bool,
    /// The folder to select the first item of once it is loaded.
    select_first: bool,
    /// Start of a text file shown in a preview: path and content.
    pub text_preview: std::cell::RefCell<Option<(PathBuf, Option<String>)>>,
    /// Free space of the current drive in bytes.
    pub free_space: Option<u64>,
    dnd: Option<Dnd>,
    /// Set when this window is a file chooser for another program.
    pub picker: Option<Picker>,
    /// Requests of other programs to show a folder or an item.
    show_requests: Option<Receiver<Request>>,
    started: Instant,
    /// Where a drag from outside (or our own, outside egui) hovers.
    pub outside_drag: Option<egui::Pos2>,
    /// Files dropped from the system, handed to egui in two frames.
    dropped: Option<(egui::Pos2, Vec<PathBuf>, bool, bool)>,
    /// Our files are being dragged by the system.
    dragging_out: bool,
    /// Release the button egui still believes is held after a drag left.
    release_pointer: bool,
    /// Whether the drop of this frame copies, if it came from the system.
    drop_copies: Option<bool>,
    trash_full: bool,
    /// When the zoom last changed and still needs saving.
    zoomed: Option<Instant>,
    free_scan: Option<Receiver<Option<u64>>>,
    pub zone: LocalZone,
    /// Columns in the last drawn grid, for arrow key navigation.
    pub columns: usize,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, start: PathBuf, picker: Option<Spec>) -> App {
        theme::install(&cc.egui_ctx);
        let settings = Settings::load();
        i18n::set_german(settings.german.unwrap_or_else(i18n::system_is_german));
        if let Some(dark) = settings.dark {
            cc.egui_ctx.set_theme(if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            });
        }
        let mut app = App {
            dir: start,
            titled: PathBuf::new(),
            back: Vec::new(),
            forward: Vec::new(),
            tabs: vec![Tab {
                dir: PathBuf::new(),
                back: Vec::new(),
                forward: Vec::new(),
            }],
            tab: 0,
            expanded: HashSet::new(),
            sizes: Sizes::new(&cc.egui_ctx),
            details: Details::new(&cc.egui_ctx),
            other: None,
            right_active: false,
            paste_file: None,
            applications: Vec::new(),
            open_with: Vec::new(),
            templates: Vec::new(),
            entries: Vec::new(),
            visible: Vec::new(),
            loading: None,
            load_error: None,
            dir_modified: None,
            last_check: Instant::now(),
            selection: HashSet::new(),
            band: None,
            last_click: None,
            cursor: None,
            anchor: None,
            scroll_to: None,
            scroll_offset: 0.0,
            typed: (String::new(), Instant::now()),
            sort: settings.sort,
            settings,
            clipboard: (Vec::new(), Transfer::Copy),
            rename: None,
            renames: 0,
            path_edit: None,
            search: SearchState {
                query: String::new(),
                everywhere: false,
                running: None,
            },
            focus_search: false,
            search_open: false,
            focus_path: false,
            jobs: Vec::new(),
            undo: Vec::new(),
            dialog: None,
            message: None,
            drives: drives::list(),
            drive_scan: None,
            last_drive_scan: Instant::now(),
            mounting: None,
            sidebar: Sidebar::load(&places::SpecialFolders::load()),
            art: Art::load(&cc.egui_ctx),
            listings: Listings::new(&cc.egui_ctx),
            quick_look: false,
            select_first: false,
            text_preview: Default::default(),
            free_space: None,
            zoomed: None,
            // A chooser is not the file manager of the desktop.
            show_requests: picker
                .is_none()
                .then(|| filemanager::start(&cc.egui_ctx))
                .flatten(),
            picker: picker.map(Picker::new),
            started: Instant::now(),
            dnd: {
                let ctx = cc.egui_ctx.clone();
                Dnd::new(cc, move || ctx.request_repaint())
            },
            outside_drag: None,
            dropped: None,
            dragging_out: false,
            release_pointer: false,
            drop_copies: None,
            trash_full: trash_has_content(),
            free_scan: None,
            zone: LocalZone::load(),
            columns: 1,
        };
        app.load(&cc.egui_ctx);
        app.measure_free_space(&cc.egui_ctx);
        app
    }

    pub fn searching(&self) -> bool {
        !self.search.query.trim().is_empty()
    }

    pub fn trash_symbol(&self) -> Symbol {
        if self.trash_full {
            Symbol::TrashFull
        } else {
            Symbol::TrashEmpty
        }
    }

    /// Turns what the system reports about drags into egui input, so that the
    /// same drop targets work for drags from inside and outside.
    fn drag_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        if std::mem::take(&mut self.release_pointer) {
            raw.events.push(button(egui::pos2(-10.0, -10.0), false));
            raw.events.push(egui::Event::PointerGone);
        }
        let events = self.dnd.as_ref().map(Dnd::poll).unwrap_or_default();
        for event in events {
            match event {
                dnd::Event::Hover { x, y } => {
                    self.outside_drag = Some(egui::pos2(x, y) / ctx.zoom_factor());
                }
                dnd::Event::Leave => {
                    self.outside_drag = None;
                    egui::DragAndDrop::clear_payload(ctx);
                    raw.events.push(egui::Event::PointerGone);
                }
                dnd::Event::Drop { x, y, paths, copy } => {
                    self.outside_drag = None;
                    // Our own files move by default, like a drag within Origin;
                    // files of other programs are copied unless they say move.
                    let at = egui::pos2(x, y) / ctx.zoom_factor();
                    self.dropped = Some((at, paths, copy, false));
                }
                dnd::Event::DragEnded => {
                    self.dragging_out = false;
                    // Another program may have moved the files away.
                    if self.writable() {
                        self.load(ctx);
                    }
                }
            }
        }
        // First frame: point at the target. Second: let go over it.
        if let Some((at, paths, copy, pointed)) = self.dropped.take() {
            egui::DragAndDrop::set_payload(ctx, paths.clone());
            raw.events.push(egui::Event::PointerMoved(at));
            if pointed {
                raw.events.push(button(at, false));
                self.drop_copies = Some(copy);
            } else {
                self.dropped = Some((at, paths, copy, true));
                ctx.request_repaint();
            }
        } else if let Some(at) = self.outside_drag {
            // The files are only known at the drop.
            egui::DragAndDrop::set_payload(ctx, Vec::<PathBuf>::new());
            raw.events.push(egui::Event::PointerMoved(at));
        }
    }

    /// Hands an internal drag over to the system once it leaves the window.
    fn drag_out(&mut self, ctx: &egui::Context) {
        if self.dragging_out || self.outside_drag.is_some() {
            return;
        }
        let Some(dnd) = &self.dnd else { return };
        let Some(paths) = egui::DragAndDrop::payload::<Vec<PathBuf>>(ctx) else {
            return;
        };
        let screen = ctx.content_rect();
        let outside = ctx.input(|i| {
            i.pointer.primary_down() && i.pointer.latest_pos().is_none_or(|p| !screen.contains(p))
        });
        if outside && !paths.is_empty() && dnd.start_drag(&paths) {
            self.dragging_out = true;
            self.release_pointer = true;
            egui::DragAndDrop::clear_payload(ctx);
            ctx.stop_dragging();
            ctx.request_repaint();
        }
    }

    /// Profiling only: selects a growing range of items, frame after frame.
    fn animate_selection(&mut self, ctx: &egui::Context) {
        let frame = ctx.cumulative_frame_nr() as usize;
        if frame == 3 {
            // A hidden window is throttled by the compositor and would skew the measurement.
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        let count = self.visible.len();
        if count > 0 && frame > 60 {
            let upto = (frame % 300) * count / 300;
            let paths: HashSet<PathBuf> = (0..=upto.min(count - 1))
                .map(|r| self.entry(r).path.clone())
                .collect();
            let last = paths.iter().next().cloned();
            self.set_selection(paths, last);
        }
        ctx.request_repaint();
    }

    /// Whether things can be created or pasted here.
    pub fn writable(&self) -> bool {
        !self.searching() && Virtual::of(&self.dir).is_none()
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    fn info(&mut self, text: impl Into<String>) {
        self.message = Some(Message {
            text: text.into(),
            error: false,
            since: Instant::now(),
        });
    }

    fn error(&mut self, text: impl Into<String>) {
        self.message = Some(Message {
            text: text.into(),
            error: true,
            since: Instant::now(),
        });
    }

    /// Reads the current folder on a background thread so that a slow or
    /// network drive never freezes the window.
    fn load(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let dir = self.dir.clone();
        let ctx = ctx.clone();
        self.dir_modified = modified(&dir);
        std::thread::spawn(move || {
            let listing = match Virtual::of(&dir) {
                Some(list) => Ok(list
                    .contents()
                    .into_iter()
                    .filter_map(Entry::from_path)
                    .collect()),
                None => files::read_dir(&dir),
            };
            let _ = tx.send(listing);
            ctx.request_repaint();
        });
        self.loading = Some(rx);
    }

    /// Switches to `dir` without touching the history.
    fn show_dir(&mut self, dir: PathBuf, ctx: &egui::Context) {
        self.dir = dir;
        self.entries.clear();
        self.visible.clear();
        self.load_error = None;
        self.clear_selection();
        self.rename = None;
        self.path_edit = None;
        self.search.query.clear();
        self.search.running = None;
        self.search_open = false;
        self.scroll_to = Some(0);
        self.select_first = false;
        self.expanded.clear();
        self.load(ctx);
        self.measure_free_space(ctx);
    }

    fn go(&mut self, dir: PathBuf, ctx: &egui::Context) {
        if Virtual::of(&dir).is_none() && !dir.is_dir() {
            self.error(trf("Folder not found: {}", &[&dir.display()]));
            return;
        }
        if dir != self.dir {
            self.back.push(self.dir.clone());
            self.forward.clear();
        }
        self.show_dir(dir, ctx);
    }

    /// Asks `df` in the background; a network drive may take a while.
    fn measure_free_space(&mut self, ctx: &egui::Context) {
        if Virtual::of(&self.dir).is_some() {
            self.free_space = None;
            self.free_scan = None;
            return;
        }
        let (tx, rx) = channel();
        let dir = self.dir.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let free = std::process::Command::new("df")
                .args(["-B1", "--output=avail", "--"])
                .arg(dir)
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .and_then(|text| text.lines().nth(1)?.trim().parse().ok());
            let _ = tx.send(free);
            ctx.request_repaint();
        });
        self.free_scan = Some(rx);
    }

    /// The item Quick Look and the previews show.
    pub fn focused(&self) -> Option<&Entry> {
        let cursor = self
            .cursor
            .as_deref()
            .filter(|p| self.selection.contains(*p))?;
        self.entries.iter().find(|e| e.path == cursor)
    }

    /// Rebuilds `visible` from `entries`.
    fn arrange(&mut self) {
        let show_hidden = self.settings.show_hidden || self.searching();
        let sort = self.sort;
        // Search results arrive nearest first and recent items newest first;
        // keep that order by default.
        let ordered = self.searching() || Virtual::of(&self.dir).is_some();
        let keep_order = ordered && sort.key == SortKey::Name && !sort.descending;
        let tree = self.settings.view == View::List && !self.expanded.is_empty();
        let entries = &self.entries;

        let order = |list: &mut Vec<usize>| {
            if !keep_order {
                list.sort_by(|&a, &b| sort.compare(&entries[a], &entries[b]));
            }
        };
        let picker = &self.picker;
        let shown = |i: &usize| {
            (show_hidden || !entries[*i].is_hidden())
                && picker.as_ref().is_none_or(|p| p.shows(&entries[*i]))
        };
        let mut top: Vec<usize> = (0..entries.len())
            .filter(|&i| entries[i].depth == 0)
            .filter(shown)
            .collect();
        order(&mut top);
        if !tree {
            self.visible = top;
            return;
        }
        // Open folders are followed by their contents, sorted like the rest.
        let mut children: HashMap<&Path, Vec<usize>> = HashMap::new();
        for (i, entry) in entries.iter().enumerate().filter(|(_, e)| e.depth > 0) {
            if let Some(parent) = entry.path.parent() {
                if shown(&i) {
                    children.entry(parent).or_default().push(i);
                }
            }
        }
        for list in children.values_mut() {
            order(list);
        }
        let mut visible = Vec::with_capacity(entries.len());
        let mut stack: Vec<usize> = top.into_iter().rev().collect();
        while let Some(i) = stack.pop() {
            visible.push(i);
            if self.expanded.contains(&entries[i].path) {
                if let Some(list) = children.get(entries[i].path.as_path()) {
                    stack.extend(list.iter().rev());
                }
            }
        }
        self.visible = visible;
    }

    /// Reads the contents of `dir` into the list, below the folder itself.
    fn open_folder(&mut self, dir: &Path) {
        let Some(depth) = self.entries.iter().find(|e| e.path == dir).map(|e| e.depth) else {
            return;
        };
        let have: HashSet<PathBuf> = self.entries.iter().map(|e| e.path.clone()).collect();
        let Ok(mut children) = files::read_dir(dir) else {
            return;
        };
        children.truncate(5000);
        for mut child in children {
            if !have.contains(&child.path) {
                child.depth = depth + 1;
                self.entries.push(child);
            }
        }
        self.expanded.insert(dir.to_path_buf());
    }

    fn close_folder(&mut self, dir: &Path) {
        self.entries
            .retain(|e| e.depth == 0 || !e.path.starts_with(dir) || e.path == dir);
        self.expanded.retain(|p| !p.starts_with(dir));
    }

    /// After a reload: opens again what was open.
    fn reopen_folders(&mut self) {
        let mut open: Vec<PathBuf> = self.expanded.drain().collect();
        open.sort_by_key(|p| p.components().count());
        for dir in open {
            self.open_folder(&dir);
        }
    }

    /// Asks for the sizes of the folders in the list, when that is switched on.
    fn want_folder_sizes(&mut self) {
        if !self.settings.folder_sizes || self.settings.view != View::List || !self.writable() {
            return;
        }
        for &i in self.visible.iter().take(400) {
            if self.entries[i].is_dir && !self.entries[i].is_symlink {
                self.sizes.ask(&self.entries[i].path);
            }
        }
    }

    pub fn entry(&self, row: usize) -> &Entry {
        &self.entries[self.visible[row]]
    }

    fn row_of(&self, path: &Path) -> Option<usize> {
        self.visible
            .iter()
            .position(|&i| self.entries[i].path == path)
    }

    /// Selected paths in display order.
    pub fn selected(&self) -> Vec<PathBuf> {
        self.visible
            .iter()
            .map(|&i| &self.entries[i].path)
            .filter(|p| self.selection.contains(*p))
            .cloned()
            .collect()
    }

    fn clear_selection(&mut self) {
        self.selection.clear();
        self.cursor = None;
        self.anchor = None;
    }

    pub fn set_selection(&mut self, selection: HashSet<PathBuf>, cursor: Option<PathBuf>) {
        self.selection = selection;
        self.anchor.clone_from(&cursor);
        self.cursor = cursor;
    }

    fn select_only(&mut self, path: PathBuf) {
        self.selection.clear();
        self.selection.insert(path.clone());
        self.cursor = Some(path.clone());
        self.anchor = Some(path);
    }

    /// Selects everything between the anchor and `row`.
    fn select_range(&mut self, row: usize) {
        let from = self
            .anchor
            .as_deref()
            .and_then(|p| self.row_of(p))
            .unwrap_or(row);
        self.selection = (from.min(row)..=from.max(row))
            .map(|r| self.entry(r).path.clone())
            .collect();
        self.cursor = Some(self.entry(row).path.clone());
    }

    /// Whether this click on `path` completes a double click. Counted per item
    /// because egui counts a quick series of clicks as triple and more, even
    /// across folders, which swallowed fast double clicks.
    fn double_click(&mut self, path: &Path) -> bool {
        let double = self
            .last_click
            .take()
            .is_some_and(|(last, at)| last == path && at.elapsed() < DOUBLE_CLICK);
        if !double {
            self.last_click = Some((path.to_path_buf(), Instant::now()));
        }
        double
    }

    /// The chooser's answer: the files, the folder, or the typed name.
    fn accept(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        if picker.spec.save {
            // Saving: one name, in this folder unless a file was picked.
            let target = match paths.first() {
                Some(file) if file.is_file() => file.clone(),
                _ => self.dir.join(picker.name.trim()),
            };
            if picker.name.trim().is_empty() && paths.is_empty() {
                return;
            }
            if target.exists() {
                self.dialog = Some(Dialog::ConfirmReplace(target));
            } else {
                picker.finish(&[target]);
            }
        } else if picker.spec.directory {
            let folders: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_dir()).collect();
            picker.finish(&if folders.is_empty() {
                vec![self.dir.clone()]
            } else {
                folders
            });
        } else if !paths.is_empty() {
            picker.finish(&paths);
        }
        let _ = ctx;
    }

    fn click(&mut self, path: PathBuf, modifiers: Modifiers) {
        if modifiers.shift {
            if let Some(row) = self.row_of(&path) {
                self.select_range(row);
                return;
            }
        }
        if modifiers.command {
            if !self.selection.remove(&path) {
                self.selection.insert(path.clone());
            }
            self.cursor = Some(path.clone());
            self.anchor = Some(path);
        } else {
            self.select_only(path);
        }
    }

    fn start_job(
        &mut self,
        ctx: &egui::Context,
        label: impl Into<String>,
        work: impl FnOnce(&Progress) -> Report + Send + 'static,
    ) {
        let progress = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let shared = progress.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work(&shared));
            ctx.request_repaint();
        });
        self.quick_look = false;
        self.jobs.push(Job {
            started: Instant::now(),
            label: label.into(),
            progress,
            done: rx,
        });
    }

    fn transfer(
        &mut self,
        ctx: &egui::Context,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        mode: Transfer,
    ) {
        if sources.is_empty() {
            return;
        }
        let names = ops::conflicts(&sources, &dest, mode);
        if !names.is_empty() {
            self.dialog = Some(Dialog::Conflict {
                sources,
                dest,
                mode,
                names,
            });
            return;
        }
        self.transfer_with(ctx, sources, dest, mode, Conflict::KeepBoth);
    }

    fn transfer_with(
        &mut self,
        ctx: &egui::Context,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        mode: Transfer,
        policy: Conflict,
    ) {
        let label = if mode == Transfer::Move {
            trf("Moving {}", &[&describe(&sources)])
        } else {
            trf("Copying {}", &[&describe(&sources)])
        };
        self.start_job(ctx, label, move |p| {
            ops::transfer_with(&sources, &dest, mode, policy, p)
        });
    }

    fn create(&mut self, ctx: &egui::Context, folder: bool) {
        let name = if folder {
            tr("New Folder")
        } else {
            tr("New File.txt")
        };
        let target = ops::unique_path(&self.dir, name);
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        let result = if folder {
            ops::create_folder(&self.dir, &name)
        } else {
            ops::create_file(&self.dir, &name)
        };
        match result {
            Ok(path) => {
                if let Some(entry) = Entry::from_path(path.clone()) {
                    self.entries.push(entry);
                    self.arrange();
                    self.scroll_to = self.row_of(&path);
                }
                self.select_only(path);
                self.start_rename();
            }
            Err(e) => self.error(trf("Could not create it: {}", &[&e])),
        }
        self.load(ctx);
    }

    /// Exchanges the active pane's state with the other one's.
    pub fn swap_pane(&mut self) {
        let Some(other) = &mut self.other else { return };
        macro_rules! swap {
            ($($field:ident),*) => {
                $(std::mem::swap(&mut self.$field, &mut other.$field);)*
            };
        }
        swap!(
            expanded,
            dir,
            back,
            forward,
            entries,
            visible,
            loading,
            load_error,
            dir_modified,
            selection,
            cursor,
            anchor,
            scroll_to,
            scroll_offset,
            rename,
            search,
            search_open,
            select_first,
            columns
        );
    }

    /// Puts the current location away and shows tab `index`.
    fn select_tab(&mut self, index: usize, ctx: &egui::Context) {
        if index == self.tab || index >= self.tabs.len() {
            return;
        }
        let current = &mut self.tabs[self.tab];
        current.dir = self.dir.clone();
        current.back = std::mem::take(&mut self.back);
        current.forward = std::mem::take(&mut self.forward);
        self.tab = index;
        self.restore_tab(ctx);
    }

    fn restore_tab(&mut self, ctx: &egui::Context) {
        let tab = &mut self.tabs[self.tab];
        self.back = std::mem::take(&mut tab.back);
        self.forward = std::mem::take(&mut tab.forward);
        let dir = tab.dir.clone();
        self.show_dir(dir, ctx);
    }

    fn start_rename(&mut self) {
        // Several items are renamed together, in a dialog.
        if self.selection.len() > 1 {
            self.dialog = Some(Dialog::BatchRename {
                paths: self.selected(),
                pattern: Pattern::Replace {
                    find: String::new(),
                    with: String::new(),
                },
            });
            return;
        }
        let Some(path) = self.cursor.clone().filter(|p| self.selection.contains(p)) else {
            return;
        };
        if path.file_name().and_then(|n| n.to_str()).is_none() {
            self.error(tr("This name is not valid UTF-8 and cannot be edited here"));
            return;
        }
        self.renames += 1;
        self.rename = Some(Rename {
            path,
            serial: self.renames,
        });
    }

    fn submit_rename(&mut self, path: PathBuf, text: String, ctx: &egui::Context) {
        self.rename = None;
        let old = path.file_name().and_then(|n| n.to_str());
        if text.is_empty() || Some(text.as_str()) == old {
            return;
        }
        match ops::rename(&path, &text) {
            Ok(new) => {
                if let Some(entry) = self.entries.iter_mut().find(|e| e.path == path) {
                    entry.path = new.clone();
                    entry.name = text;
                }
                self.select_only(new);
                if !self.searching() {
                    self.load(ctx);
                }
            }
            Err(e) => self.error(trf("Could not rename: {}", &[&e])),
        }
    }

    fn restart_search(&mut self, ctx: &egui::Context) {
        self.search.running = None;
        self.entries.clear();
        self.visible.clear();
        self.clear_selection();
        self.rename = None;
        self.scroll_to = Some(0);
        if self.searching() {
            let root = if self.search.everywhere {
                PathBuf::from("/")
            } else {
                self.dir.clone()
            };
            let ctx = ctx.clone();
            self.search.running = Some(Search::start(
                root,
                self.search.query.clone(),
                self.settings.show_hidden,
                move || ctx.request_repaint(),
            ));
            self.loading = None;
        } else {
            self.load(ctx);
        }
    }

    fn open(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.picker.is_some() && !path.is_dir() {
            self.accept(vec![path], ctx);
            return;
        }
        if path.is_dir() {
            self.go(path, ctx);
        } else if let Err(e) = system::open(&path) {
            self.error(trf("Could not open the file: {}", &[&e]));
        }
    }

    pub fn apply(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Go(dir) => self.go(dir, ctx),
            Action::Back => {
                if let Some(dir) = self.back.pop() {
                    self.forward.push(self.dir.clone());
                    self.show_dir(dir, ctx);
                }
            }
            Action::Forward => {
                if let Some(dir) = self.forward.pop() {
                    self.back.push(self.dir.clone());
                    self.show_dir(dir, ctx);
                }
            }
            Action::Up => {
                if let Some(parent) = self.dir.parent().filter(|_| self.dir.is_absolute()) {
                    let child = self.dir.clone();
                    self.go(parent.to_path_buf(), ctx);
                    self.select_only(child);
                }
            }
            Action::Reload => {
                self.drives = drives::list();
                if self.searching() {
                    self.restart_search(ctx);
                } else {
                    self.load(ctx);
                }
            }
            Action::Open(path) => self.open(path, ctx),
            Action::OpenSelection => {
                let selected = self.selected();
                if self.picker.is_some() && selected.iter().any(|p| !p.is_dir()) {
                    self.accept(selected, ctx);
                    return;
                }
                match selected.iter().find(|p| p.is_dir()) {
                    Some(dir) if selected.len() == 1 => self.go(dir.clone(), ctx),
                    _ => {
                        for file in selected.into_iter().filter(|p| !p.is_dir()).take(20) {
                            self.open(file, ctx);
                        }
                    }
                }
            }
            Action::RevealInFolder(path) => {
                if let Some(parent) = path.parent() {
                    self.go(parent.to_path_buf(), ctx);
                    self.select_only(path);
                }
            }
            Action::Terminal(dir) => {
                if let Err(e) = system::open_terminal(&dir) {
                    self.error(trf("Could not open a terminal: {}", &[&e]));
                }
            }
            Action::Click { path, modifiers } => {
                self.rename = None;
                if let Some(picker) = self.picker.as_mut().filter(|p| p.spec.save) {
                    if path.is_file() {
                        picker.name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                    }
                }
                let plain = !modifiers.command && !modifiers.shift;
                if plain && self.double_click(&path) {
                    self.open(path, ctx);
                } else {
                    self.click(path, modifiers);
                }
            }
            Action::Context(path) => {
                self.templates = self.art.special.templates();
                self.open_with.clear();
                if path.exists() {
                    self.load_applications();
                    self.open_with = apps::suited(&self.applications, &path);
                }
                if self.selection.contains(&path) {
                    self.cursor = Some(path);
                } else {
                    self.select_only(path);
                }
            }
            Action::ClearSelection => {
                self.rename = None;
                self.clear_selection();
            }
            Action::SelectAll => {
                self.selection = self
                    .visible
                    .iter()
                    .map(|&i| self.entries[i].path.clone())
                    .collect();
            }
            Action::SortBy(key) => {
                self.sort.choose(key);
                self.settings.sort = self.sort;
                self.save_settings();
                self.arrange();
                self.listings.clear();
            }
            Action::SetView(view) => {
                self.settings.view = view;
                self.arrange();
                self.want_folder_sizes();
                self.scroll_to = self.cursor.as_deref().and_then(|p| self.row_of(p));
                self.save_settings();
            }
            Action::QuickLook => {
                if !self.quick_look && self.focused().is_none() {
                    return;
                }
                self.quick_look = !self.quick_look;
            }
            Action::Descend => {
                if let Some(dir) = self.focused().filter(|e| e.is_dir).map(|e| e.path.clone()) {
                    self.go(dir, ctx);
                    self.select_first = true;
                }
            }
            Action::Resolve(policy) => {
                if let Some(Dialog::Conflict {
                    sources,
                    dest,
                    mode,
                    ..
                }) = self.dialog.take()
                {
                    self.transfer_with(ctx, sources, dest, mode, policy);
                }
            }
            Action::Accept => {
                let selected = self.selected();
                self.accept(selected, ctx);
            }
            Action::ConfirmSave(path) => {
                if let Some(picker) = &self.picker {
                    picker.finish(&[path]);
                }
            }
            Action::GiveUp => std::process::exit(1),
            Action::ToggleExpand(dir) => {
                if self.expanded.contains(&dir) {
                    self.close_folder(&dir);
                } else {
                    self.open_folder(&dir);
                }
                self.arrange();
                self.want_folder_sizes();
            }
            Action::TogglePreview => {
                self.settings.preview = !self.settings.preview;
                self.save_settings();
            }
            Action::ToggleFolderSizes => {
                self.settings.folder_sizes = !self.settings.folder_sizes;
                self.save_settings();
                self.want_folder_sizes();
            }
            Action::Duplicate => {
                let selected = self.selected();
                if self.writable() {
                    self.transfer(ctx, selected, self.dir.clone(), Transfer::Copy);
                }
            }
            Action::CloseWindow => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Action::NewWindow(dir) => {
                if let Err(e) = system::new_window(&dir) {
                    self.error(trf("Could not open a new window: {}", &[&e]));
                }
            }
            Action::Split(dir) => {
                if self.other.is_some() {
                    self.swap_pane();
                    self.right_active = !self.right_active;
                    self.show_dir(dir, ctx);
                } else {
                    self.other = Some(Pane::new(dir.clone()));
                    self.swap_pane();
                    self.right_active = true;
                    self.show_dir(dir, ctx);
                }
            }
            Action::CloseSplit => {
                self.other = None;
                self.right_active = false;
            }
            Action::ActivatePane => {
                if self.other.is_some() {
                    self.swap_pane();
                    self.right_active = !self.right_active;
                    self.measure_free_space(ctx);
                }
            }
            Action::DiskUsage(dir) => {
                if let Err(e) = system::disk_usage(&dir) {
                    self.error(trf("Could not start Filelight: {}", &[&e]));
                }
            }
            Action::CompressAs(suffix) => {
                let selected = self.selected();
                if let Some(parent) = selected.first().and_then(|p| p.parent()) {
                    let dest = parent.to_path_buf();
                    let label = trf("Compressing {}", &[&describe(&selected)]);
                    self.start_job(ctx, label, move |p| {
                        ops::compress_as(&selected, &dest, suffix, p)
                    });
                }
            }
            Action::NewIn { dir, folder } => {
                if dir == self.dir {
                    let action = if folder {
                        Action::NewFolder
                    } else {
                        Action::NewFile
                    };
                    self.apply(action, ctx);
                    return;
                }
                let name = if folder {
                    tr("New Folder")
                } else {
                    tr("New File.txt")
                };
                let target = ops::unique_path(&dir, name);
                let name = target.file_name().unwrap_or_default().to_string_lossy();
                let made = if folder {
                    ops::create_folder(&dir, &name)
                } else {
                    ops::create_file(&dir, &name)
                };
                match made {
                    Ok(path) => self.apply(Action::RevealInFolder(path), ctx),
                    Err(e) => self.error(trf("Could not create it: {}", &[&e])),
                }
            }
            Action::FromTemplate { template, dir } => {
                self.transfer(ctx, vec![template], dir, Transfer::Copy);
            }
            Action::MakeLink => {
                for path in self.selected() {
                    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                        continue;
                    };
                    let name = trf("Link to {}", &[&name.to_string_lossy()]);
                    let link = ops::unique_path(parent, &name);
                    if let Err(e) = std::os::unix::fs::symlink(&path, link) {
                        self.error(trf("Could not create it: {}", &[&e]));
                    }
                }
                self.load(ctx);
            }
            Action::PasteAsFile(dir) => {
                // The contents arrive as a paste event in a later frame.
                self.paste_file = Some(dir);
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
            Action::Pick { dir, path } => {
                if self.double_click(&path) {
                    self.open(path, ctx);
                    return;
                }
                if dir != self.dir {
                    self.go(dir, ctx);
                }
                self.select_only(path);
            }
            Action::ToggleHidden => {
                self.settings.show_hidden = !self.settings.show_hidden;
                self.listings.clear();
                self.save_settings();
                if self.searching() {
                    self.restart_search(ctx);
                } else {
                    self.arrange();
                    let visible: HashSet<_> = self
                        .visible
                        .iter()
                        .map(|&i| self.entries[i].path.clone())
                        .collect();
                    self.selection.retain(|p| visible.contains(p));
                }
            }
            Action::ToggleTheme => {
                let dark = ctx.theme() != egui::Theme::Dark;
                ctx.set_theme(if dark {
                    egui::Theme::Dark
                } else {
                    egui::Theme::Light
                });
                self.settings.dark = Some(dark);
                self.save_settings();
            }
            Action::Copy | Action::Cut => {
                let selected = self.selected();
                if selected.is_empty() {
                    return;
                }
                let cut = matches!(action, Action::Cut);
                // Also put the paths on the system clipboard: egui only
                // reports Ctrl+V when that clipboard holds text.
                ctx.copy_text(clipboard_text(&selected));
                self.info(if cut {
                    trf("Cut {}", &[&describe(&selected)])
                } else {
                    trf("Copied {}", &[&describe(&selected)])
                });
                let mode = if cut { Transfer::Move } else { Transfer::Copy };
                self.clipboard = (selected, mode);
            }
            Action::Paste(dest) => {
                if !dest.is_absolute() {
                    return;
                }
                let (sources, mode) = self.clipboard.clone();
                if mode == Transfer::Move {
                    self.clipboard.0.clear();
                }
                self.transfer(ctx, sources, dest, mode);
            }
            Action::Trash => {
                let selected = self.selected();
                if selected.is_empty() {
                    return;
                }
                if selected.iter().any(|p| ops::is_in_trash(p)) {
                    // Already in the trash: only permanent deletion is left.
                    self.dialog = Some(Dialog::ConfirmDelete(selected));
                } else {
                    self.start_job(ctx, trf("Trashing {}", &[&describe(&selected)]), move |p| {
                        ops::trash(&selected, p)
                    });
                }
            }
            Action::ConfirmDelete => {
                let selected = self.selected();
                if !selected.is_empty() {
                    self.dialog = Some(Dialog::ConfirmDelete(selected));
                }
            }
            Action::Delete(paths) => {
                self.dialog = None;
                self.start_job(ctx, trf("Deleting {}", &[&describe(&paths)]), move |p| {
                    // Items deleted from the trash lose their record too.
                    let records: Vec<Trashed> =
                        paths.iter().filter_map(|p| ops::lookup(p)).collect();
                    let report = ops::delete_permanently(&paths, p);
                    for record in records {
                        if std::fs::symlink_metadata(&record.in_trash).is_err() {
                            let _ = std::fs::remove_file(record.info);
                        }
                    }
                    report
                });
            }
            Action::PutBack => {
                let selected = self.selected();
                let records: Vec<Trashed> =
                    selected.iter().filter_map(|p| ops::lookup(p)).collect();
                if records.len() < selected.len() {
                    self.error(tr("Where this came from is not known"));
                }
                if !records.is_empty() {
                    self.start_job(ctx, tr("Restoring from Trash"), move |_| {
                        ops::restore(&records)
                    });
                }
            }
            Action::OpenWith(app) => {
                self.dialog = None;
                let files = self.selected();
                if let Err(e) = apps::launch(&app, &files) {
                    self.error(trf("Could not open the file: {}", &[&e]));
                }
            }
            Action::ChooseApplication => {
                self.load_applications();
                self.dialog = Some(Dialog::ChooseApplication {
                    files: self.selected(),
                    filter: String::new(),
                });
            }
            Action::BatchRename { paths, names } => {
                self.dialog = None;
                self.start_job(ctx, trf("Renaming {}", &[&describe(&paths)]), move |_| {
                    batch::rename_all(&paths, &names)
                });
            }
            Action::NewTab(dir) => {
                let at = self.tab + 1;
                self.tabs.insert(
                    at,
                    Tab {
                        dir,
                        back: Vec::new(),
                        forward: Vec::new(),
                    },
                );
                self.select_tab(at, ctx);
            }
            Action::CloseTab(index) => {
                if self.tabs.len() == 1 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else if index < self.tabs.len() {
                    self.tabs.remove(index);
                    if index == self.tab {
                        self.tab = index.min(self.tabs.len() - 1);
                        self.restore_tab(ctx);
                    } else if index < self.tab {
                        self.tab -= 1;
                    }
                }
            }
            Action::SelectTab(index) => self.select_tab(index, ctx),
            Action::CycleTab(step) => {
                let count = self.tabs.len() as isize;
                let next = (self.tab as isize + step).rem_euclid(count);
                self.select_tab(next as usize, ctx);
            }
            Action::Undo => {
                if !self.undo.is_empty() {
                    let items = std::mem::take(&mut self.undo);
                    self.start_job(ctx, tr("Restoring from Trash"), move |_| {
                        ops::restore(&items)
                    });
                }
            }
            Action::NewFolder if self.writable() => self.create(ctx, true),
            Action::NewFile if self.writable() => self.create(ctx, false),
            Action::NewFolder | Action::NewFile => {}
            Action::StartRename => self.start_rename(),
            Action::SubmitRename { path, text } => self.submit_rename(path, text, ctx),
            Action::CancelRename => self.rename = None,
            Action::Compress => {
                let selected = self.selected();
                if !selected.is_empty() {
                    // Lists such as recent files have no folder of their own.
                    let dest = match selected[0].parent() {
                        Some(parent) if !self.writable() => parent.to_path_buf(),
                        _ => self.dir.clone(),
                    };
                    self.start_job(
                        ctx,
                        trf("Compressing {}", &[&describe(&selected)]),
                        move |p| ops::compress(&selected, &dest, p),
                    );
                }
            }
            Action::Extract(archive) => {
                if let Some(dest) = archive.parent().map(Path::to_path_buf) {
                    let label = trf(
                        "Extracting {}",
                        &[&describe(std::slice::from_ref(&archive))],
                    );
                    self.start_job(ctx, label, move |p| ops::extract_any(&archive, &dest, p));
                }
            }
            Action::Drop { sources, dest } => {
                if sources.is_empty() || (!dest.is_absolute() && dest != Virtual::Trash.path()) {
                    return;
                }
                // Dragging moves; holding Ctrl copies.
                let copy = self
                    .drop_copies
                    .unwrap_or_else(|| ctx.input(|i| i.modifiers.command));
                let mode = if copy { Transfer::Copy } else { Transfer::Move };
                let sources: Vec<PathBuf> = sources
                    .into_iter()
                    .filter(|s| *s != dest && (copy || s.parent() != Some(&dest)))
                    .collect();
                if dest == Virtual::Trash.path() {
                    self.start_job(ctx, trf("Trashing {}", &[&describe(&sources)]), move |p| {
                        ops::trash(&sources, p)
                    });
                } else {
                    self.transfer(ctx, sources, dest, mode);
                }
            }
            Action::Import(sources) => {
                if self.writable() {
                    self.transfer(ctx, sources, self.dir.clone(), Transfer::Copy);
                }
            }
            Action::Properties(path) => self.show_properties(path, ctx),
            Action::CopyPath(path) => {
                ctx.copy_text(path.to_string_lossy().into_owned());
                self.info(tr("Path copied"));
            }
            Action::OpenDrive(drive) => match drive.mount_point {
                Some(ref point) => self.go(point.clone(), ctx),
                None => self.drive_task(ctx, trf("Mounting {}…", &[&drive.label]), move || {
                    drives::mount(&drive).map(Some)
                }),
            },
            Action::Eject(drive) => {
                // Leave the drive before unmounting it.
                if let Some(point) = &drive.mount_point {
                    if self.dir.starts_with(point) {
                        self.go(places::home_dir(), ctx);
                    }
                }
                self.drive_task(ctx, trf("Ejecting {}…", &[&drive.label]), move || {
                    drives::eject(&drive).map(|()| None)
                });
            }
            Action::Pin(path) => {
                let end = self.sidebar.items.len();
                self.apply(Action::Place(Item::Folder(path), end), ctx);
            }
            Action::Place(item, at) => {
                if let Err(e) = self.sidebar.place(item, at) {
                    self.error(trf("Could not save the sidebar: {}", &[&e]));
                }
            }
            Action::Unplace(item) => {
                if let Err(e) = self.sidebar.remove(&item) {
                    self.error(trf("Could not save the sidebar: {}", &[&e]));
                }
            }
            Action::ConfirmEmptyTrash => self.dialog = Some(Dialog::ConfirmEmptyTrash),
            Action::EmptyTrash => {
                self.dialog = None;
                self.undo.clear();
                self.start_job(ctx, tr("Emptying Trash"), ops::empty_trash);
            }
            Action::ToggleLanguage => {
                let german = !i18n::is_german();
                i18n::set_german(german);
                self.settings.german = Some(german);
                self.save_settings();
                self.drives = drives::list();
            }
            Action::MoveWindowButtons => {
                self.settings.buttons_right = !self.settings.buttons_right;
                self.save_settings();
            }
            Action::Zoom(factor) => {
                let scale = |value: u32, range: std::ops::RangeInclusive<u32>| {
                    ((value as f32 * factor).round() as u32).clamp(*range.start(), *range.end())
                };
                if self.settings.view == View::Icons {
                    self.settings.icon_size = scale(self.settings.icon_size, ICON_SIZES);
                } else {
                    self.settings.zoom = scale(self.settings.zoom, ZOOMS);
                }
                // Saved once the wheel has been still for a moment.
                self.zoomed = Some(Instant::now());
            }
            Action::ResetZoom => {
                self.settings.icon_size = Settings::default().icon_size;
                self.settings.zoom = Settings::default().zoom;
                self.save_settings();
            }
            Action::EditPath => {
                self.path_edit = Some(self.dir.to_string_lossy().into_owned());
                self.focus_path = true;
            }
            Action::FocusSearch => {
                self.search_open = true;
                self.focus_search = true;
            }
            Action::SearchChanged => self.restart_search(ctx),
            Action::CloseSearch => {
                self.search_open = false;
                if !self.search.query.is_empty() {
                    self.search.query.clear();
                    self.restart_search(ctx);
                }
            }
            Action::CloseDialog => self.dialog = None,
        }
    }

    /// Writes pasted text or a pasted picture into a new file.
    fn save_clipboard(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.paste_file.clone() else {
            return;
        };
        let content = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Paste(text) => Some((Some(text.clone()), None)),
                egui::Event::PasteImage(image) => Some((None, Some(image.clone()))),
                _ => None,
            })
        });
        let Some((text, picture)) = content else {
            return;
        };
        self.paste_file = None;
        let name = if text.is_some() {
            tr("Clipboard.txt")
        } else {
            tr("Clipboard.png")
        };
        let target = ops::unique_path(&dir, name);
        let written = std::fs::File::create_new(&target).and_then(|mut file| {
            use std::io::Write;
            if let Some(text) = &text {
                file.write_all(text.as_bytes())
            } else if let Some(picture) = &picture {
                let [width, height] = picture.size;
                let bytes = picture
                    .pixels
                    .iter()
                    .flat_map(|p| p.to_srgba_unmultiplied())
                    .collect();
                image::RgbaImage::from_raw(width as u32, height as u32, bytes)
                    .ok_or_else(|| std::io::Error::other("bad picture"))?
                    .write_to(&mut file, image::ImageFormat::Png)
                    .map_err(std::io::Error::other)
            } else {
                Ok(())
            }
        });
        match written {
            Ok(()) => self.load(ctx),
            Err(e) => self.error(trf("Could not create it: {}", &[&e])),
        }
    }

    fn load_applications(&mut self) {
        if self.applications.is_empty() {
            self.applications = apps::installed();
        }
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.error(trf("Could not save settings: {}", &[&e]));
        }
    }

    /// Runs a `udisksctl` call in the background; it may wait for the
    /// desktop's password prompt.
    fn drive_task(
        &mut self,
        ctx: &egui::Context,
        label: String,
        work: impl FnOnce() -> std::io::Result<Option<PathBuf>> + Send + 'static,
    ) {
        if self.mounting.is_some() {
            return;
        }
        self.info(label);
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
        self.mounting = Some(rx);
    }

    /// "Show in folder" from a browser or another program.
    fn poll_show_requests(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.show_requests else {
            return;
        };
        let requests: Vec<Request> = rx.try_iter().collect();
        for request in requests {
            // Just started because of this call: use the window as it is.
            let fresh = self.started.elapsed() < Duration::from_secs(3) && self.tabs.len() == 1;
            let (paths, items, properties) = match request {
                Request::Folders(paths) => (paths, false, false),
                Request::Items(paths) => (paths, true, false),
                Request::Properties(paths) => (paths, true, true),
            };
            for (i, path) in paths.into_iter().enumerate() {
                let folder = if items {
                    path.parent().map(Path::to_path_buf)
                } else {
                    Some(path.clone())
                };
                let Some(folder) = folder else { continue };
                if i == 0 && fresh {
                    self.apply(Action::Go(folder), ctx);
                } else {
                    self.apply(Action::NewTab(folder), ctx);
                }
                if items {
                    self.apply(Action::RevealInFolder(path.clone()), ctx);
                }
                if properties {
                    self.apply(Action::Properties(path), ctx);
                }
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn poll_drives(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.mounting.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.mounting = None;
            self.message = None;
            self.last_drive_scan = Instant::now() - Duration::from_secs(10);
            match result {
                Ok(Some(point)) => self.go(point, ctx),
                Ok(None) => self.info(tr("The drive can be removed now")),
                Err(e) => self.error(trf("Drive: {}", &[&e])),
            }
        }
        if let Some(drives) = self.drive_scan.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.drive_scan = None;
            self.drives = drives;
        }
        if self.drive_scan.is_none() && self.last_drive_scan.elapsed() >= Duration::from_secs(3) {
            self.last_drive_scan = Instant::now();
            let (tx, rx) = channel();
            std::thread::spawn(move || tx.send(drives::list()));
            self.drive_scan = Some(rx);
        }
    }

    fn show_properties(&mut self, path: PathBuf, ctx: &egui::Context) {
        let Some(entry) = Entry::from_path(path.clone()) else {
            self.error(tr("The item no longer exists"));
            return;
        };
        let size = Arc::new(std::sync::Mutex::new(FolderSize::default()));
        if entry.is_dir && !entry.is_symlink {
            let shared = size.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                measure(&path, &shared);
                if let Ok(mut s) = shared.lock() {
                    s.done = true;
                }
                ctx.request_repaint();
            });
        }
        self.dialog = Some(Dialog::Properties { entry, size });
    }

    /// Collects results from background threads.
    fn poll(&mut self, ctx: &egui::Context) {
        if self
            .zoomed
            .is_some_and(|t| t.elapsed() > Duration::from_millis(600))
        {
            self.zoomed = None;
            self.save_settings();
        }
        self.art.thumbs.poll(ctx);
        self.details.poll();
        let sized = self.sizes.poll();
        if !sized.is_empty() {
            for (dir, bytes) in sized {
                if let Some(entry) = self.entries.iter_mut().find(|e| e.path == dir) {
                    entry.size = bytes;
                }
            }
            if self.sort.key == SortKey::Size {
                self.arrange();
            }
        }
        self.listings.poll(self.sort, self.settings.show_hidden);
        if let Some(free) = self.free_scan.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.free_scan = None;
            self.free_space = free;
        }
        self.poll_drives(ctx);
        self.poll_show_requests(ctx);
        self.poll_pane();
        if self.other.is_some() {
            self.swap_pane();
            self.poll_pane();
            self.swap_pane();
        }

        let mut finished = Vec::new();
        self.jobs.retain(|job| match job.done.try_recv() {
            Ok(report) => {
                finished.push(report);
                false
            }
            Err(TryRecvError::Disconnected) => false,
            Err(TryRecvError::Empty) => true,
        });
        for report in finished {
            self.finish_job(report, ctx);
            // The job may have changed the other pane's folder too.
            if self.other.is_some() {
                self.swap_pane();
                if self.writable() {
                    self.load(ctx);
                }
                self.swap_pane();
            }
        }
        if !self.jobs.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // Pick up changes made by other programs.
        if self.last_check.elapsed() >= Duration::from_secs(1) {
            self.last_check = Instant::now();
            self.listings.refresh();
            self.trash_full = trash_has_content();
            self.check_folder(ctx);
            if self.other.is_some() {
                self.swap_pane();
                self.check_folder(ctx);
                self.swap_pane();
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    /// Takes in a finished folder read or new search hits.
    fn poll_pane(&mut self) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(Ok(entries)) => {
                    self.loading = None;
                    self.load_error = None;
                    self.entries = entries;
                    self.reopen_folders();
                    self.arrange();
                    self.want_folder_sizes();
                    if std::mem::take(&mut self.select_first) && !self.visible.is_empty() {
                        self.select_only(self.entry(0).path.clone());
                    }
                    let exists: HashSet<_> = self.entries.iter().map(|e| &e.path).collect();
                    self.selection.retain(|p| exists.contains(p));
                    if let Some(cursor) = self.cursor.as_deref() {
                        if let Some(row) = self.row_of(cursor) {
                            self.scroll_to = self.scroll_to.map(|_| row);
                        }
                    }
                }
                Ok(Err(e)) => {
                    self.loading = None;
                    self.load_error = Some(e.to_string());
                    self.entries.clear();
                    self.visible.clear();
                }
                Err(TryRecvError::Disconnected) => self.loading = None,
                Err(TryRecvError::Empty) => {}
            }
        }

        if let Some(search) = &mut self.search.running {
            let hits = search.poll();
            if !hits.is_empty() {
                self.entries
                    .extend(hits.into_iter().filter_map(|h| Entry::from_path(h.path)));
                self.arrange();
            }
        }
    }

    /// Re-reads the folder if another program changed it.
    fn check_folder(&mut self, ctx: &egui::Context) {
        if self.writable()
            && self.loading.is_none()
            && self.rename.is_none()
            && modified(&self.dir) != self.dir_modified
        {
            self.load(ctx);
        }
    }

    fn finish_job(&mut self, report: Report, ctx: &egui::Context) {
        if let Some(first) = report.errors.first() {
            let reason = reason_of(first);
            let more = report.errors.len() - 1;
            if more > 0 {
                self.error(trf("{} (and {} more)", &[&reason, &more]));
            } else {
                self.error(reason);
            }
        } else if !report.trashed.is_empty() {
            self.info(tr("Moved to Trash. Press Ctrl+Z to undo."));
        }
        if !report.trashed.is_empty() {
            self.undo = report.trashed;
        }
        if !self.writable() {
            self.entries
                .retain(|e| std::fs::symlink_metadata(&e.path).is_ok());
            self.arrange();
        } else {
            // Select what the job produced in this folder.
            let new: Vec<PathBuf> = report
                .created
                .into_iter()
                .filter(|p| p.parent() == Some(&self.dir))
                .collect();
            if let Some(first) = new.first() {
                self.cursor = Some(first.clone());
                self.anchor = Some(first.clone());
                self.selection = new.into_iter().collect();
            }
            self.load(ctx);
        }
    }

    fn move_cursor(&mut self, delta: isize, extend: bool) {
        if self.visible.is_empty() {
            return;
        }
        let last = self.visible.len() - 1;
        let row = match self.cursor.as_deref().and_then(|p| self.row_of(p)) {
            _ if delta == TO_START => 0,
            _ if delta == TO_END => last,
            Some(row) => row.saturating_add_signed(delta).min(last),
            None if delta < 0 => last,
            None => 0,
        };
        if extend {
            self.select_range(row);
        } else {
            self.select_only(self.entry(row).path.clone());
        }
        self.scroll_to = Some(row);
    }

    /// Selects the first item starting with what was typed recently.
    fn type_to_select(&mut self, text: &str) {
        if self.typed.1.elapsed() > Duration::from_millis(900) {
            self.typed.0.clear();
        }
        self.typed.0.push_str(&text.to_lowercase());
        self.typed.1 = Instant::now();
        let found = (0..self.visible.len())
            .find(|&r| self.entry(r).name.to_lowercase().starts_with(&self.typed.0));
        if let Some(row) = found {
            self.select_only(self.entry(row).path.clone());
            self.scroll_to = Some(row);
        }
    }

    /// Keyboard shortcuts of the file view.
    fn keyboard(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.dialog.is_some() {
            return actions;
        }
        let command = |key| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, key));
        // Shortcuts that also work while a text field has focus.
        if command(Key::F) {
            actions.push(Action::FocusSearch);
        }
        if command(Key::T) {
            actions.push(Action::NewTab(self.dir.clone()));
        }
        if command(Key::W) {
            actions.push(Action::CloseTab(self.tab));
        }
        // The Shift variant first: `consume_key` ignores extra Shift.
        let previous = Modifiers::COMMAND | Modifiers::SHIFT;
        if ctx.input_mut(|i| i.consume_key(previous, Key::Tab)) {
            actions.push(Action::CycleTab(-1));
        } else if command(Key::Tab) {
            actions.push(Action::CycleTab(1));
        }
        if command(Key::L) {
            actions.push(Action::EditPath);
        }
        if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra1)) {
            actions.push(Action::Back);
        }
        if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra2)) {
            actions.push(Action::Forward);
        }
        // Ctrl and the mouse wheel always zoom.
        let zoom = ctx.input(|i| i.zoom_delta());
        if zoom != 1.0 {
            // Damped, so that one notch of the wheel is a small step.
            actions.push(Action::Zoom(zoom.powf(0.5)));
        }
        if ctx.text_edit_focused() || self.rename.is_some() {
            return actions;
        }

        let view = self.settings.view;
        // Space opens Quick Look unless it continues a typed name.
        if self.typed.0.is_empty() || self.typed.1.elapsed() > Duration::from_millis(900) {
            let space = ctx.input_mut(|i| {
                let pressed = i.consume_key(Modifiers::NONE, Key::Space);
                if pressed {
                    i.events
                        .retain(|e| !matches!(e, egui::Event::Text(t) if t == " "));
                }
                pressed
            });
            if space {
                actions.push(Action::QuickLook);
            }
        }

        // Modified shortcuts first: `consume_key` ignores extra Shift/Alt.
        let shift_command = Modifiers::COMMAND | Modifiers::SHIFT;
        ctx.input_mut(|i| {
            for (modifiers, key, action) in [
                (shift_command, Key::N, Action::NewFolder),
                (Modifiers::ALT, Key::ArrowLeft, Action::Back),
                (Modifiers::ALT, Key::ArrowRight, Action::Forward),
                (Modifiers::ALT, Key::ArrowUp, Action::Up),
                (
                    Modifiers::ALT,
                    Key::Enter,
                    Action::Properties(self.cursor.clone().unwrap_or_else(|| self.dir.clone())),
                ),
                (Modifiers::COMMAND, Key::A, Action::SelectAll),
                (Modifiers::COMMAND, Key::H, Action::ToggleHidden),
                (Modifiers::COMMAND, Key::Z, Action::Undo),
                (Modifiers::COMMAND, Key::Num1, Action::SetView(View::Icons)),
                (Modifiers::COMMAND, Key::Num2, Action::SetView(View::List)),
                (
                    Modifiers::COMMAND,
                    Key::Num3,
                    Action::SetView(View::Columns),
                ),
                (
                    Modifiers::COMMAND,
                    Key::Num4,
                    Action::SetView(View::Gallery),
                ),
                (
                    Modifiers::COMMAND | Modifiers::ALT,
                    Key::C,
                    Action::CopyPath(self.cursor.clone().unwrap_or_else(|| self.dir.clone())),
                ),
                (
                    Modifiers::NONE,
                    Key::F3,
                    if self.other.is_some() {
                        Action::CloseSplit
                    } else {
                        Action::Split(self.dir.clone())
                    },
                ),
                (
                    Modifiers::COMMAND | Modifiers::SHIFT,
                    Key::P,
                    Action::TogglePreview,
                ),
                (Modifiers::COMMAND, Key::D, Action::Duplicate),
                (Modifiers::COMMAND, Key::Plus, Action::Zoom(1.15)),
                (Modifiers::COMMAND, Key::Equals, Action::Zoom(1.15)),
                (Modifiers::COMMAND, Key::Minus, Action::Zoom(1.0 / 1.15)),
                (Modifiers::COMMAND, Key::Num0, Action::ResetZoom),
                (
                    Modifiers::COMMAND,
                    Key::I,
                    Action::Properties(self.cursor.clone().unwrap_or_else(|| self.dir.clone())),
                ),
                (Modifiers::COMMAND, Key::O, Action::OpenSelection),
                (Modifiers::COMMAND, Key::ArrowDown, Action::OpenSelection),
                (Modifiers::COMMAND, Key::ArrowUp, Action::Up),
                (Modifiers::COMMAND, Key::Backspace, Action::Trash),
                (Modifiers::SHIFT, Key::Delete, Action::ConfirmDelete),
                (Modifiers::NONE, Key::Delete, Action::Trash),
                (Modifiers::NONE, Key::F2, Action::StartRename),
                (Modifiers::NONE, Key::F5, Action::Reload),
                // As in Finder, Return renames; Ctrl+O or Ctrl+Down opens.
                (
                    Modifiers::NONE,
                    Key::Enter,
                    if self.picker.is_some() {
                        Action::OpenSelection
                    } else {
                        Action::StartRename
                    },
                ),
                (Modifiers::NONE, Key::Backspace, Action::Up),
            ] {
                if i.consume_key(modifiers, key) {
                    actions.push(action);
                }
            }
        });

        let mut steps = Vec::new();
        let mut typed = String::new();
        ctx.input(|i| {
            for event in &i.events {
                match event {
                    egui::Event::Copy => actions.push(Action::Copy),
                    egui::Event::Cut => actions.push(Action::Cut),
                    egui::Event::Paste(text) => {
                        // Files copied in another file manager.
                        let ours = !self.clipboard.0.is_empty()
                            && *text == clipboard_text(&self.clipboard.0);
                        let foreign = system::paths_from_uris(text);
                        if !ours && !foreign.is_empty() {
                            actions.push(Action::Import(foreign));
                        } else if ours && self.writable() {
                            actions.push(Action::Paste(self.dir.clone()));
                        }
                    }
                    egui::Event::Text(t) if !i.modifiers.command => typed.push_str(t),
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => {
                        let across = if view == View::Icons {
                            self.columns as isize
                        } else {
                            1
                        };
                        let delta = match key {
                            Key::ArrowUp => -across,
                            Key::ArrowDown => across,
                            Key::ArrowLeft if matches!(view, View::Icons | View::Gallery) => -1,
                            Key::ArrowRight if matches!(view, View::Icons | View::Gallery) => 1,
                            Key::ArrowRight if view == View::List => {
                                if let Some(dir) = self.focused().filter(|e| e.is_dir) {
                                    if !self.expanded.contains(&dir.path) {
                                        actions.push(Action::ToggleExpand(dir.path.clone()));
                                    }
                                }
                                continue;
                            }
                            Key::ArrowLeft if view == View::List => {
                                match self.focused() {
                                    Some(e) if self.expanded.contains(&e.path) => {
                                        actions.push(Action::ToggleExpand(e.path.clone()));
                                    }
                                    // Inside an open folder: back to the folder.
                                    Some(e) if e.depth > 0 => {
                                        if let Some(parent) = e.path.parent() {
                                            let parent = parent.to_path_buf();
                                            self.select_only(parent.clone());
                                            self.scroll_to = self.row_of(&parent);
                                        }
                                    }
                                    _ => {}
                                }
                                continue;
                            }
                            Key::ArrowLeft if view == View::Columns => {
                                actions.push(Action::Up);
                                continue;
                            }
                            Key::ArrowRight if view == View::Columns => {
                                actions.push(Action::Descend);
                                continue;
                            }
                            Key::PageUp => -10 * across,
                            Key::PageDown => 10 * across,
                            Key::Home => TO_START,
                            Key::End => TO_END,
                            Key::Escape => {
                                actions.push(
                                    if self.picker.is_some()
                                        && !self.quick_look
                                        && !self.searching()
                                    {
                                        Action::GiveUp
                                    } else if self.quick_look {
                                        Action::QuickLook
                                    } else if self.searching() {
                                        Action::CloseSearch
                                    } else {
                                        Action::ClearSelection
                                    },
                                );
                                continue;
                            }
                            _ => continue,
                        };
                        steps.push((delta, modifiers.shift));
                    }
                    _ => {}
                }
            }
        });
        for (delta, extend) in steps {
            self.move_cursor(delta, extend);
        }
        if !typed.is_empty() && (!typed.trim().is_empty() || !self.typed.0.is_empty()) {
            self.type_to_select(&typed);
        }
        actions
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        prof::frame_period("period");
        if prof::animate() {
            self.animate_selection(&ctx);
        }
        prof::time("poll", || self.poll(&ctx));
        let mut actions = if self.paste_file.is_some() {
            self.save_clipboard(&ctx);
            Vec::new()
        } else {
            self.keyboard(&ctx)
        };
        prof::time("draw", || views::draw(self, ui, &mut actions));
        self.drag_out(&ctx);
        views::window_resize(&ctx);
        for action in actions {
            self.apply(action, &ctx);
        }
        self.drop_copies = None;
        // Only on change: every viewport command schedules another repaint.
        if self.picker.is_some() {
            // The title was given by the program that asked.
        } else if self.titled != self.dir {
            self.titled.clone_from(&self.dir);
            let title = match Virtual::of(&self.dir) {
                Some(list) => list.label().to_string(),
                None => self.art.special.label(&self.dir),
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{title} - Origin")));
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.drag_input(ctx, raw);
        // On X11 winit reports dropped files itself.
        let dropped: Vec<PathBuf> = raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .collect();
        if !dropped.is_empty() && self.writable() {
            self.transfer(ctx, dropped, self.dir.clone(), Transfer::Copy);
        }
    }

    /// Transparent, so that the corners of the window can be round.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    /// Closing while a copy or move runs would cut it off half way, so ask the
    /// jobs to cancel and let them clean up.
    fn on_exit(&mut self) {
        if self.picker.is_some() {
            std::process::exit(1);
        }
        // Before the window and its Wayland connection go away.
        self.dnd = None;
        for job in &self.jobs {
            job.progress.cancel.store(true, Ordering::Relaxed);
        }
        for job in self.jobs.drain(..) {
            let _ = job.done.recv_timeout(Duration::from_secs(10));
        }
    }
}

fn trash_has_content() -> bool {
    ops::trash_dirs()
        .iter()
        .any(|dir| std::fs::read_dir(dir).is_ok_and(|mut read| read.next().is_some()))
}

fn modified(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).and_then(|m| m.modified()).ok()
}

/// Only what went wrong, from "Could not copy "/long/path": Permission denied
/// (os error 13)", and in the interface language.
fn reason_of(message: &str) -> String {
    let after = message
        .rsplit_once("\": ")
        .map_or(message, |(_, reason)| reason);
    let reason = after.split(" (os error").next().unwrap_or(after).trim();
    let known = [
        ("Permission denied", tr("Permission denied")),
        ("No such file or directory", tr("No such file or directory")),
        ("Read-only file system", tr("Read-only file system")),
        ("No space left on device", tr("No space left on device")),
        ("File exists", tr("File exists")),
        ("Directory not empty", tr("Directory not empty")),
    ];
    known
        .iter()
        .find(|(english, _)| *english == reason)
        .map_or_else(|| reason.to_string(), |(_, text)| (*text).to_string())
}

/// "“name”" for one item, "3 items" otherwise.
pub fn describe(paths: &[PathBuf]) -> String {
    match paths {
        [one] => trf(
            "“{}”",
            &[&one.file_name().unwrap_or(one.as_os_str()).to_string_lossy()],
        ),
        many => trf("{} items", &[&many.len()]),
    }
}

fn clipboard_text(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Adds up the size of everything below `dir`, without following symlinks.
fn measure(dir: &Path, total: &Arc<std::sync::Mutex<FolderSize>>) {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        // Stop when the dialog was closed.
        if Arc::strong_count(total) == 1 {
            return;
        }
        let Ok(read) = std::fs::read_dir(dir) else {
            continue;
        };
        let (mut bytes, mut items) = (0, 0);
        for entry in read.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            items += 1;
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                bytes += meta.len();
            }
        }
        if let Ok(mut t) = total.lock() {
            t.bytes += bytes;
            t.items += items;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_show_only_the_reason() {
        let long = "Could not move to trash \"/run/media/x/@home/.cache/y\": Permission denied (os error 13)";
        assert_eq!(reason_of(long), "Permission denied");
        assert_eq!(reason_of("something else"), "something else");
    }
}
