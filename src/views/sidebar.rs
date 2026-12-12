//! The sidebar: the user's places (add and reorder by dragging), network,
//! recent items and devices.

use std::path::{Path, PathBuf};

use eframe::egui::{self, vec2, Color32, FontFamily, FontId, Rect, RichText, Sense, Stroke};

use crate::app::{Action, App};
use crate::drives::Drive;
use crate::i18n::tr;
use crate::icons::{self, Symbol};
use crate::ops;
use crate::places::{Item, Virtual};
use crate::theme::{self, Palette};

const ROW: f32 = 33.0;
const ICON: f32 = 24.0;
const TEXT: f32 = 15.0;
/// Where labels start.
const INDENT: f32 = 43.0;

/// A sidebar entry being dragged to a new position.
#[derive(Clone)]
struct Moving(Item);

pub fn draw(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 1.0;
    if app.settings.buttons_right {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
        super::window_handle(ui, rect, "sidebar handle");
    } else {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        super::window_handle(ui, rect, "sidebar handle");
        let area = Rect::from_min_size(rect.min + vec2(2.0, 4.0), super::WINDOW_BUTTONS);
        super::window_buttons(app, ui, area, actions);
    }
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            places(app, ui, actions);

            heading(ui, tr("Remote"));
            virtual_row(app, ui, Virtual::Network, Symbol::Network, actions);

            heading(ui, tr("Recently Used"));
            virtual_row(app, ui, Virtual::RecentFiles, Symbol::RecentFiles, actions);
            virtual_row(
                app,
                ui,
                Virtual::RecentPlaces,
                Symbol::RecentPlaces,
                actions,
            );

            heading(ui, tr("Devices"));
            for drive in &app.drives {
                drive_row(app, ui, drive, actions);
            }
            ui.add_space(8.0);
        });
}

fn heading(ui: &mut egui::Ui, text: &str) {
    let p = Palette::of(ui.ctx().theme());
    ui.add_space(9.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(
            RichText::new(text)
                .font(FontId::new(12.5, FontFamily::Name(theme::BOLD.into())))
                .color(p.muted),
        );
    });
    ui.add_space(4.0);
}

/// Background and label of a row; returns where the icon goes.
fn row(
    ui: &mut egui::Ui,
    label: &str,
    current: bool,
    dimmed: bool,
    height: f32,
    trailing: f32,
) -> (Rect, Rect, egui::Response) {
    let p = Palette::of(ui.ctx().theme());
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    if current || response.hovered() {
        let fill = if current {
            p.hover
        } else {
            p.hover.gamma_multiply(0.5)
        };
        ui.painter().rect_filled(rect, 8.0, fill);
    }
    let middle = rect.top() + ROW / 2.0;
    let icon = Rect::from_center_size(egui::pos2(rect.left() + 21.0, middle), vec2(ICON, ICON));
    let text = Rect::from_min_max(rect.min, rect.max - vec2(trailing + 6.0, 0.0));
    ui.painter()
        .with_clip_rect(text.intersect(ui.clip_rect()))
        .text(
            egui::pos2(rect.left() + INDENT, middle),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(TEXT),
            if dimmed { p.muted } else { p.text },
        );
    (rect, icon, response)
}

/// The user's list. Dropping a folder between two rows adds it there; dropping
/// items onto the middle of a row moves them into that folder.
fn places(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    heading(ui, tr("Places"));
    let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos()));
    let released = ui.input(|i| i.pointer.primary_released());
    let files = egui::DragAndDrop::payload::<Vec<PathBuf>>(ui.ctx());
    let moving = egui::DragAndDrop::payload::<Moving>(ui.ctx());
    let dragging = files.is_some() || moving.is_some() || app.outside_drag.is_some();
    let pointer = app.outside_drag.or(pointer).filter(|_| dragging);
    // Position in the list where a dragged entry would be inserted.
    let mut insert: Option<(usize, f32)> = None;
    let mut bottom = ui.cursor().top();

    for (index, item) in app.sidebar.items.iter().enumerate() {
        let (label, path) = match item {
            Item::Trash => (tr("Trash").to_string(), Virtual::Trash.path()),
            Item::Folder(path) => (app.art.special.label(path), path.clone()),
        };
        let current = app.dir == path && !app.searching();
        let missing = *item != Item::Trash && !path.is_dir();
        let (rect, icon, response) = row(ui, &label, current, missing, ROW, 0.0);
        bottom = rect.bottom();
        match item {
            Item::Trash => icons::paint_symbol(ui, app.trash_symbol(), icon),
            Item::Folder(path) => app.art.paint_place(ui, path, icon),
        }

        if let Some(at) = pointer.filter(|at| rect.contains(*at)) {
            let edge = ROW * if files.is_some() { 0.28 } else { 0.5 };
            if at.y - rect.top() < edge {
                insert = Some((index, rect.top()));
            } else if rect.bottom() - at.y < edge {
                insert = Some((index + 1, rect.bottom()));
            } else {
                ui.painter().rect_stroke(
                    rect,
                    8.0,
                    Stroke::new(1.5, p.accent),
                    egui::StrokeKind::Inside,
                );
                if released {
                    if let Some(sources) = &files {
                        actions.push(Action::Drop {
                            sources: sources.to_vec(),
                            dest: path.clone(),
                        });
                    }
                }
            }
        }

        if response.drag_started_by(egui::PointerButton::Primary) {
            response.dnd_set_drag_payload(Moving(item.clone()));
        }
        if response.middle_clicked() {
            actions.push(Action::NewTab(path.clone()));
        }
        if response.clicked() {
            actions.push(Action::Go(path.clone()));
        }
        response.context_menu(|ui| {
            ui.set_min_width(210.0);
            if ui.button(tr("Open in New Tab")).clicked() {
                actions.push(Action::NewTab(path.clone()));
            }
            if *item == Item::Trash && ui.button(tr("Empty Trash…")).clicked() {
                actions.push(Action::ConfirmEmptyTrash);
            }
            if ui.button(tr("Remove from Sidebar")).clicked() {
                actions.push(Action::Unplace(item.clone()));
            }
        });
        if !dragging {
            response.on_hover_text(path.to_string_lossy());
        }
    }

    // Room below the list also accepts folders.
    let (rest, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
    if pointer.is_some_and(|at| rest.expand2(vec2(0.0, 3.0)).contains(at)) {
        insert = Some((app.sidebar.items.len(), bottom + 2.0));
    }

    let Some((at, y)) = insert else {
        return;
    };
    let folder = files
        .as_ref()
        .and_then(|paths| paths.iter().find(|p| p.is_dir()).cloned());
    if moving.is_some() || folder.is_some() || app.outside_drag.is_some() {
        let x = ui.max_rect().x_range();
        ui.painter()
            .hline(x.shrink(6.0), y, Stroke::new(2.0, p.accent));
    }
    if released {
        if let Some(moving) = moving {
            actions.push(Action::Place(moving.0.clone(), at));
        } else if let Some(folder) = folder {
            actions.push(Action::Place(Item::Folder(folder), at));
        }
    }
}

fn virtual_row(
    app: &App,
    ui: &mut egui::Ui,
    list: Virtual,
    symbol: Symbol,
    actions: &mut Vec<Action>,
) {
    let current = app.dir == list.path() && !app.searching();
    let (_, icon, response) = row(ui, list.label(), current, false, ROW, 0.0);
    icons::paint_symbol(ui, symbol, icon);
    if response.clicked() {
        actions.push(Action::Go(list.path()));
    }
}

/// A disk with its fill level; unmounted ones are mounted on click.
fn drive_row(app: &App, ui: &mut egui::Ui, drive: &Drive, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let symbol = if drive.locked {
        Symbol::DriveLocked
    } else if drive.removable {
        Symbol::DriveRemovable
    } else {
        Symbol::Drive
    };
    let current = drive.mount_point.as_deref() == Some(&app.dir) && !app.searching();
    let eject = drive.ejectable();
    let height = if drive.usage.is_some() {
        ROW + 7.0
    } else {
        ROW
    };
    let (rect, icon, response) = row(
        ui,
        &drive.label,
        current,
        drive.mount_point.is_none(),
        height,
        if eject { 24.0 } else { 0.0 },
    );
    icons::paint_symbol(ui, symbol, icon);
    if let Some(usage) = drive.usage {
        let bar = Rect::from_min_max(
            egui::pos2(rect.left() + INDENT, rect.bottom() - 8.0),
            egui::pos2(rect.right() - 10.0, rect.bottom() - 5.0),
        );
        ui.painter().rect_filled(bar, 1.5, p.line);
        let mut filled = bar;
        filled.set_width(bar.width() * usage.clamp(0.0, 1.0));
        let color = if usage > 0.9 {
            Color32::from_rgb(255, 69, 58)
        } else {
            p.accent
        };
        ui.painter().rect_filled(filled, 1.5, color);
    }
    let mut ejected = false;
    if eject {
        let at = egui::pos2(rect.right() - 14.0, rect.top() + ROW / 2.0);
        let button = Rect::from_center_size(at, vec2(22.0, 22.0));
        let hit = ui.interact(button, response.id.with("eject"), Sense::click());
        let color = if hit.hovered() { p.text } else { p.muted };
        icons::paint_glyph(ui, icons::Glyph::Eject, at, color);
        ejected = hit.on_hover_text(tr("Eject")).clicked();
    }
    if ejected {
        actions.push(Action::Eject(drive.clone()));
    } else if response.clicked() {
        actions.push(Action::OpenDrive(drive.clone()));
    }
    if let Some(point) = &drive.mount_point {
        if let Some(sources) = response.dnd_release_payload::<Vec<PathBuf>>() {
            actions.push(Action::Drop {
                sources: sources.to_vec(),
                dest: point.clone(),
            });
        }
    }
    response.context_menu(|ui| {
        ui.set_min_width(180.0);
        let open = match (&drive.mount_point, drive.locked) {
            (Some(_), _) => tr("Open"),
            (None, true) => tr("Unlock…"),
            (None, false) => tr("Mount"),
        };
        if ui.button(open).clicked() {
            actions.push(Action::OpenDrive(drive.clone()));
        }
        if eject && ui.button(tr("Eject")).clicked() {
            actions.push(Action::Eject(drive.clone()));
        }
    });
    let state = match &drive.mount_point {
        Some(point) => point.display().to_string(),
        None if drive.locked => tr("locked").to_string(),
        None => tr("not mounted").to_string(),
    };
    response.on_hover_text(format!("{} ({state})", drive.device));
}

/// Whether `path` is the home trash.
pub fn is_trash(path: &Path) -> bool {
    path == Virtual::Trash.path() || ops::is_in_trash(path)
}
