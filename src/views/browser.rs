//! Chooses the view, and holds what all views share: item input, the inline
//! rename field and the context menus.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, FontId, Rect, Sense};

use super::{columns, gallery, grid, list};
use crate::app::{Action, App};
use crate::files::Entry;
use crate::i18n::{keys, tr, trf};
use crate::ops::{self, Transfer};
use crate::places::{View, Virtual};
use crate::theme::Palette;

pub fn draw(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    let area = ui.available_rect_before_wrap();

    // The background takes clicks that miss every item.
    let background = ui.interact(area, ui.scope_id().with("background"), Sense::click());
    if background.clicked() || background.secondary_clicked() {
        actions.push(Action::ClearSelection);
    }
    background.context_menu(|ui| folder_menu(app, ui, actions));

    // Search results have no hierarchy to show in columns.
    let view = match app.settings.view {
        View::Columns if !app.writable() => View::List,
        view => view,
    };
    let empty = app.visible.is_empty();
    if let Some(error) = &app.load_error {
        let text = trf("This folder cannot be opened: {}", &[error]);
        notice(ui, area, &text, &p);
    } else if view != View::Columns && empty && app.searching() {
        let done = app.search.running.as_ref().is_none_or(|s| s.is_finished());
        let text = if done {
            tr("No results")
        } else {
            tr("Searching…")
        };
        notice(ui, area, text, &p);
    } else if view != View::Columns && empty && !app.is_loading() {
        let text = if Virtual::of(&app.dir) == Some(Virtual::Network) {
            tr("No network shares are connected")
        } else {
            tr("This folder is empty")
        };
        notice(ui, area, text, &p);
    }

    match view {
        View::Icons => grid::draw(app, ui, actions),
        View::List => list::draw(app, ui, actions),
        View::Columns => columns::draw(app, ui, actions),
        View::Gallery => gallery::draw(app, ui, actions),
    }

    // A drop that no folder took goes into the folder on screen. Checked after
    // the view, because the first one to ask gets the payload.
    let released = ui.input(|i| i.pointer.primary_released());
    if released && app.writable() && ui.rect_contains_pointer(area) {
        if let Some(sources) = egui::DragAndDrop::take_payload::<Vec<PathBuf>>(ui.ctx()) {
            actions.push(Action::Drop {
                sources: sources.to_vec(),
                dest: app.dir.clone(),
            });
        }
    }
}

pub fn notice(ui: &egui::Ui, area: Rect, text: &str, p: &Palette) {
    ui.painter().text(
        area.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(15.0),
        p.muted,
    );
}

/// The vertical scroll offset that brings `row` into view, if it is not.
pub fn offset_to_show(app: &mut App, row: usize, row_height: f32, height: f32) -> Option<f32> {
    app.scroll_to = None;
    let top = row as f32 * row_height;
    if top < app.scroll_offset {
        Some(top)
    } else if top + row_height > app.scroll_offset + height {
        Some(top + row_height - height)
    } else {
        None
    }
}

/// Click, double click, context menu and drag and drop, shared by both views.
/// Returns whether a drag hovers over this folder.
pub fn item_input(
    app: &App,
    ui: &egui::Ui,
    response: &egui::Response,
    entry: &Entry,
    actions: &mut Vec<Action>,
) -> bool {
    let path = &entry.path;
    // Double clicks are recognised from the clicks, see `App::double_click`.
    if response.clicked() {
        actions.push(Action::Click {
            path: path.clone(),
            modifiers: ui.input(|i| i.modifiers),
        });
    }
    if response.secondary_clicked() {
        actions.push(Action::Context(path.clone()));
    }
    if entry.is_dir && response.middle_clicked() {
        actions.push(Action::NewTab(path.clone()));
    }
    response.context_menu(|ui| item_menu(app, ui, entry, actions));

    // Dragging a selected item drags the whole selection.
    // Not while a selection rectangle is being drawn from the row's empty part.
    if app.band.is_none() && response.drag_started_by(egui::PointerButton::Primary) {
        let payload = if app.selection.contains(path) {
            app.selected()
        } else {
            actions.push(Action::Context(path.clone()));
            vec![path.clone()]
        };
        response.dnd_set_drag_payload(payload);
    }
    if !entry.is_dir {
        return false;
    }
    if let Some(sources) = response.dnd_release_payload::<Vec<PathBuf>>() {
        if !sources.contains(path) {
            actions.push(Action::Drop {
                sources: sources.to_vec(),
                dest: path.clone(),
            });
        }
    }
    response
        .dnd_hover_payload::<Vec<PathBuf>>()
        .is_some_and(|s| !s.contains(path))
}

pub fn is_faded(app: &App, entry: &Entry) -> bool {
    app.clipboard.1 == Transfer::Move && app.clipboard.0.contains(&entry.path)
}

/// The inline name editor. Enter or clicking elsewhere applies, Esc cancels.
/// The text lives in egui memory while editing and is copied out on commit.
pub fn rename_field(
    app: &App,
    ui: &mut egui::Ui,
    area: Rect,
    entry: &Entry,
    actions: &mut Vec<Action>,
) {
    let serial = app.rename.as_ref().map_or(0, |r| r.serial);
    let id = egui::Id::unique(("rename", serial));
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| entry.name.clone());
    let started = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let mut output = ui
        .scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            // No blue focus ring around the name.
            ui.visuals_mut().selection.stroke = egui::Stroke::NONE;
            egui::TextEdit::singleline(&mut text)
                .id(id.with("field"))
                .desired_width(area.width())
                .show(ui)
        })
        .inner;
    if !started {
        // Focus and preselect the name without its extension.
        output.response.request_focus();
        let stem = match entry.name.rfind('.') {
            Some(dot) if dot > 0 && !entry.is_dir => entry.name[..dot].chars().count(),
            _ => entry.name.chars().count(),
        };
        output
            .state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::default(),
                egui::text::CCursor::new(stem),
            )));
        output.state.store(ui.ctx(), output.response.id);
        ui.data_mut(|d| d.insert_temp(id, true));
    }
    let finished = started && output.response.lost_focus();
    if finished {
        ui.data_mut(|d| {
            d.remove::<String>(id);
            d.remove::<bool>(id);
        });
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            actions.push(Action::CancelRename);
        } else {
            actions.push(Action::SubmitRename {
                path: entry.path.clone(),
                text,
            });
        }
    } else {
        ui.data_mut(|d| d.insert_temp(id, text));
    }
}

fn menu_item(ui: &mut egui::Ui, label: &str, shortcut: &str) -> bool {
    ui.set_min_width(210.0);
    let button = egui::Button::new(label).shortcut_text(keys(shortcut));
    ui.add(button.frame_when_inactive(false)).clicked()
}

/// "Create New": into `dir`.
fn new_menu(app: &App, ui: &mut egui::Ui, dir: &Path, link: bool, actions: &mut Vec<Action>) {
    ui.menu_button(tr("Create New"), |ui| {
        ui.set_min_width(200.0);
        for (folder, label) in [(true, tr("Folder")), (false, tr("Text File"))] {
            if ui.button(label).clicked() {
                actions.push(Action::NewIn {
                    dir: dir.to_path_buf(),
                    folder,
                });
            }
        }
        if link && ui.button(tr("Link to Selection")).clicked() {
            actions.push(Action::MakeLink);
        }
        if !app.templates.is_empty() {
            ui.separator();
            for template in &app.templates {
                let name = template.file_name().unwrap_or_default().to_string_lossy();
                if ui.button(name).clicked() {
                    actions.push(Action::FromTemplate {
                        template: template.clone(),
                        dir: dir.to_path_buf(),
                    });
                }
            }
        }
    });
}

fn open_with_menu(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    ui.menu_button(tr("Open With"), |ui| {
        ui.set_min_width(220.0);
        for application in &app.open_with {
            if ui.button(&application.name).clicked() {
                actions.push(Action::OpenWith(application.clone()));
            }
        }
        if !app.open_with.is_empty() {
            ui.separator();
        }
        if ui.button(tr("Other Application…")).clicked() {
            actions.push(Action::ChooseApplication);
        }
    });
}

fn open_elsewhere(ui: &mut egui::Ui, dir: &Path, actions: &mut Vec<Action>) {
    if menu_item(ui, tr("Open in New Tab"), "") {
        actions.push(Action::NewTab(dir.to_path_buf()));
    }
    if menu_item(ui, tr("Open in New Window"), "") {
        actions.push(Action::NewWindow(dir.to_path_buf()));
    }
    if menu_item(ui, tr("Open in Split View"), "F3") {
        actions.push(Action::Split(dir.to_path_buf()));
    }
}

fn actions_menu(ui: &mut egui::Ui, dir: &Path, actions: &mut Vec<Action>) {
    ui.menu_button(tr("Actions"), |ui| {
        ui.set_min_width(220.0);
        if ui.button(tr("Disk Usage Statistics")).clicked() {
            actions.push(Action::DiskUsage(dir.to_path_buf()));
        }
    });
}

/// The menu of an item, in the order of Dolphin.
pub fn item_menu(app: &App, ui: &mut egui::Ui, entry: &Entry, actions: &mut Vec<Action>) {
    let path = entry.path.clone();
    let many = app.selection.len() > 1;
    let parent = path.parent().unwrap_or(&path).to_path_buf();
    let in_trash = ops::is_in_trash(&path);

    if menu_item(ui, tr("Open"), "Ctrl+O") {
        actions.push(Action::OpenSelection);
    }
    if entry.is_dir && !many {
        open_elsewhere(ui, &path, actions);
    }
    open_with_menu(app, ui, actions);
    if !app.writable() && menu_item(ui, tr("Show in Folder"), "") {
        actions.push(Action::RevealInFolder(path.clone()));
    }
    if !many && menu_item(ui, tr("Quick Look"), "Space") {
        actions.push(Action::QuickLook);
    }
    ui.separator();
    if !in_trash {
        let target = if entry.is_dir && !many {
            &path
        } else {
            &parent
        };
        new_menu(app, ui, target, true, actions);
        ui.separator();
    }

    if menu_item(ui, tr("Cut"), "Ctrl+X") {
        actions.push(Action::Cut);
    }
    if menu_item(ui, tr("Copy"), "Ctrl+C") {
        actions.push(Action::Copy);
    }
    if !many && menu_item(ui, tr("Copy Path"), "Ctrl+Alt+C") {
        actions.push(Action::CopyPath(path.clone()));
    }
    if entry.is_dir && !many {
        if !app.clipboard.0.is_empty() && menu_item(ui, tr("Paste Into Folder"), "") {
            actions.push(Action::Paste(path.clone()));
        }
        if menu_item(ui, tr("Paste Clipboard Contents…"), "") {
            actions.push(Action::PasteAsFile(path.clone()));
        }
    }
    if app.writable() && menu_item(ui, tr("Duplicate Here"), "Ctrl+D") {
        actions.push(Action::Duplicate);
    }
    let rename = if many {
        trf("Rename {} Items…", &[&app.selection.len()])
    } else {
        tr("Rename").to_string()
    };
    if menu_item(ui, &rename, "Enter") {
        actions.push(Action::StartRename);
    }
    ui.separator();

    if ops::lookup(&path).is_some() && menu_item(ui, tr("Put Back"), "") {
        actions.push(Action::PutBack);
    }
    if !in_trash && menu_item(ui, tr("Move to Trash"), "Del") {
        actions.push(Action::Trash);
    }
    if menu_item(ui, tr("Delete Immediately…"), "Shift+Del") {
        actions.push(Action::ConfirmDelete);
    }
    ui.separator();

    let target = if entry.is_dir && !many {
        &path
    } else {
        &parent
    };
    actions_menu(ui, target, actions);
    ui.menu_button(tr("Compress"), |ui| {
        ui.set_min_width(160.0);
        if ui.button("ZIP").clicked() {
            actions.push(Action::Compress);
        }
        for (label, suffix) in [("7z", "7z"), ("tar.gz", "tar.gz"), ("tar.xz", "tar.xz")] {
            if ui.button(label).clicked() {
                actions.push(Action::CompressAs(suffix));
            }
        }
    });
    if !many
        && !entry.is_dir
        && ops::is_archive(&entry.name)
        && menu_item(ui, tr("Extract Here"), "")
    {
        actions.push(Action::Extract(path.clone()));
    }
    if entry.is_dir && !many && menu_item(ui, tr("Add to Sidebar"), "") {
        actions.push(Action::Pin(path.clone()));
    }
    ui.separator();
    if !many && menu_item(ui, tr("Get Info"), "Ctrl+I") {
        actions.push(Action::Properties(path));
    }
}

/// The menu of the empty space: about the folder on screen.
fn folder_menu(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    ui.set_min_width(230.0);
    if app.writable() {
        new_menu(app, ui, &app.dir, false, actions);
        open_elsewhere(ui, &app.dir, actions);
        ui.separator();
        if !app.clipboard.0.is_empty() && menu_item(ui, tr("Paste"), "Ctrl+V") {
            actions.push(Action::Paste(app.dir.clone()));
        }
        if menu_item(ui, tr("Paste Clipboard Contents…"), "") {
            actions.push(Action::PasteAsFile(app.dir.clone()));
        }
        if menu_item(ui, tr("Copy Path"), "") {
            actions.push(Action::CopyPath(app.dir.clone()));
        }
        ui.separator();
    }
    if super::sidebar::is_trash(&app.dir) && menu_item(ui, tr("Empty Trash…"), "") {
        actions.push(Action::ConfirmEmptyTrash);
    }
    ui.menu_button(tr("View as"), |ui| {
        ui.set_width(180.0);
        for view in View::ALL {
            if super::menu_row(ui, app.settings.view == view, true, view.name()).clicked() {
                actions.push(Action::SetView(view));
            }
        }
    });
    ui.menu_button(tr("Sort by"), |ui| super::sort_choices(app, ui, actions));
    let preview = if app.settings.preview {
        tr("Hide Preview")
    } else {
        tr("Show Preview")
    };
    if menu_item(ui, preview, "Ctrl+Shift+P") {
        actions.push(Action::TogglePreview);
    }
    if menu_item(ui, tr("Select All"), "Ctrl+A") {
        actions.push(Action::SelectAll);
    }
    let hidden = if app.settings.show_hidden {
        tr("Hide Hidden Files")
    } else {
        tr("Show Hidden Files")
    };
    if menu_item(ui, hidden, "Ctrl+H") {
        actions.push(Action::ToggleHidden);
    }
    if menu_item(ui, tr("Refresh"), "F5") {
        actions.push(Action::Reload);
    }
    if app.writable() {
        ui.separator();
        actions_menu(ui, &app.dir, actions);
        if menu_item(ui, tr("Add to Sidebar"), "") {
            actions.push(Action::Pin(app.dir.clone()));
        }
        if menu_item(ui, tr("Get Info"), "") {
            actions.push(Action::Properties(app.dir.clone()));
        }
    }
}
