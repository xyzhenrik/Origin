//! The column view: one column per folder on the way to the current one, then
//! either the contents of the selected folder or a preview of the file.
//! The current folder's column has the keyboard; the path through the others
//! stays highlighted in grey.

use std::path::{Path, PathBuf};

use eframe::egui::{self, pos2, vec2, Align, Align2, FontId, Layout, Rect, Sense, Stroke};

use super::band;
use super::browser::{is_faded, item_input, offset_to_show, rename_field};
use super::preview;
use crate::app::{Action, App};
use crate::files::Entry;
use crate::icons::{self, Glyph};
use crate::theme::Palette;

const WIDTH: f32 = 220.0;
const PREVIEW_WIDTH: f32 = 300.0;
const ROW: f32 = 26.0;

/// Row height at the current zoom.
fn row_height(app: &App) -> f32 {
    (ROW * app.settings.zoom as f32 / 100.0).round()
}

/// Folders from home (or the root) down to the current one.
fn chain(dir: &Path) -> Vec<PathBuf> {
    let home = crate::places::home_dir();
    let root: &Path = if dir.starts_with(&home) {
        &home
    } else {
        Path::new("/")
    };
    let mut parts: Vec<PathBuf> = dir
        .ancestors()
        .take_while(|a| *a != root)
        .map(Path::to_path_buf)
        .collect();
    parts.push(root.to_path_buf());
    parts.reverse();
    parts
}

pub fn draw(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let folders = chain(&app.dir);
    let height = ui.available_height();

    // Scroll the focused column into view after navigating.
    let moved_id = ui.scope_id().with("shown");
    let focus = app.focused().map(|e| e.path.clone());
    let shown: Option<(PathBuf, Option<PathBuf>)> = ui.data(|d| d.get_temp(moved_id));
    let now = (app.dir.clone(), focus.clone());
    let moved = shown.as_ref() != Some(&now);
    ui.data_mut(|d| d.insert_temp(moved_id, now));

    // Only the focused column follows the keyboard.
    let mut offset = None;
    if let Some(index) = app.scroll_to.filter(|_| !app.is_loading()) {
        offset = offset_to_show(app, index, row_height(app), height);
    }

    let mut scrolled = app.scroll_offset;
    egui::ScrollArea::horizontal()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                for (i, folder) in folders.iter().enumerate() {
                    if folder == &app.dir {
                        let column = Rect::from_min_size(ui.cursor().min, vec2(WIDTH, height));
                        let offset = offset.or_else(|| band::scroll_target(app, ui, column));
                        scrolled = current_column(app, ui, height, offset, actions);
                        let row = row_height(app);
                        let area = column.intersect(ui.clip_rect());
                        // Rows fill the column; empty space is below them.
                        let item = |index: usize| {
                            let min = pos2(column.left() - area.left(), index as f32 * row);
                            Rect::from_min_size(min, vec2(WIDTH, row))
                        };
                        band::update(app, ui, area, scrolled, item, item);
                    } else {
                        let on_path = folders.get(i + 1);
                        other_column(app, ui, height, folder, on_path, actions);
                    }
                    divider(ui, &p, height);
                }
                let last = match focus.as_ref().and_then(|_| app.focused()) {
                    Some(entry) if entry.is_dir => {
                        other_column(app, ui, height, &entry.path, None, actions)
                    }
                    Some(entry) => {
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(PREVIEW_WIDTH, height), Sense::hover());
                        preview::pane(app, ui, rect, entry);
                        rect
                    }
                    None => ui.allocate_exact_size(vec2(1.0, height), Sense::hover()).0,
                };
                if moved {
                    ui.scroll_to_rect(last, Some(egui::Align::Max));
                }
            });
        });
    app.scroll_offset = scrolled;
}

fn divider(ui: &mut egui::Ui, p: &Palette, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, height), Sense::hover());
    ui.painter()
        .vline(rect.center().x, rect.y_range(), Stroke::new(1.0, p.line));
}

#[derive(Clone, Copy, PartialEq)]
enum Highlight {
    None,
    /// Selected in the column that has the keyboard.
    Focused,
    /// Part of the path leading there.
    Path,
}

fn paint_row(
    app: &App,
    ui: &mut egui::Ui,
    rect: Rect,
    entry: &Entry,
    highlight: Highlight,
    hovered: bool,
) {
    let p = Palette::of(ui.ctx().theme());
    let theme = ui.ctx().theme();
    let inner = rect.shrink2(vec2(5.0, 0.0));
    let fill = match highlight {
        Highlight::Focused => Some(p.selection),
        Highlight::Path => Some(p.hover),
        Highlight::None => hovered.then_some(p.stripe),
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(inner, 5.0, fill);
    }
    let color = if highlight == Highlight::Focused {
        p.on_accent
    } else {
        p.text
    };
    let icon = Rect::from_center_size(
        rect.left_center() + vec2(19.0, 0.0),
        vec2(18.0, 18.0) * (app.settings.zoom as f32 / 100.0).min(1.4),
    );
    icons::paint_entry(
        ui.painter(),
        &app.art,
        entry,
        icon,
        theme,
        is_faded(app, entry),
    );
    let text = Rect::from_min_max(
        pos2(rect.left() + 32.0, rect.top()),
        pos2(rect.right() - 22.0, rect.bottom()),
    );
    ui.painter()
        .with_clip_rect(text.intersect(ui.clip_rect()))
        .text(
            text.left_center(),
            Align2::LEFT_CENTER,
            &entry.name,
            FontId::proportional(13.0 * (app.settings.zoom as f32 / 100.0).clamp(0.95, 1.3)),
            color,
        );
    if entry.is_dir {
        let at = rect.right_center() - vec2(13.0, 0.0);
        let muted = if highlight == Highlight::Focused {
            p.on_accent
        } else {
            p.muted
        };
        icons::paint_glyph(ui, Glyph::ChevronRight, at, muted);
    }
}

/// The column of the current folder, with the full selection behaviour.
fn current_column(
    app: &App,
    ui: &mut egui::Ui,
    height: f32,
    offset: Option<f32>,
    actions: &mut Vec<Action>,
) -> f32 {
    // The offset is needed next frame to keep the cursor in view.
    ui.allocate_ui_with_layout(vec2(WIDTH, height), Layout::top_down(Align::Min), |ui| {
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("column", &app.dir))
            .auto_shrink(false);
        if let Some(offset) = offset {
            scroll = scroll.vertical_scroll_offset(offset);
        }
        let output = scroll.show_rows(ui, row_height(app), app.visible.len(), |ui, range| {
            for row in range {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(WIDTH, row_height(app)), Sense::hover());
                let entry = app.entry(row);
                let response = ui.interact(
                    rect,
                    ui.scope_id().with(&entry.path),
                    Sense::click_and_drag(),
                );
                let drop_target = item_input(app, ui, &response, entry, actions);
                let highlight = if app.selection.contains(&entry.path) {
                    Highlight::Focused
                } else if drop_target {
                    Highlight::Path
                } else {
                    Highlight::None
                };
                paint_row(app, ui, rect, entry, highlight, response.hovered());
                if app.rename.as_ref().is_some_and(|r| r.path == entry.path) {
                    let area = Rect::from_min_max(
                        pos2(rect.left() + 30.0, rect.top() + 1.0),
                        pos2(rect.right() - 8.0, rect.bottom() - 1.0),
                    );
                    rename_field(app, ui, area, entry, actions);
                }
            }
        });
        output.state.clamped_offset().y
    })
    .inner
}

/// A parent folder, or the contents of the selected folder.
fn other_column(
    app: &App,
    ui: &mut egui::Ui,
    height: f32,
    folder: &Path,
    on_path: Option<&PathBuf>,
    actions: &mut Vec<Action>,
) -> Rect {
    let entries = app.listings.get(folder);
    ui.allocate_ui_with_layout(vec2(WIDTH, height), Layout::top_down(Align::Min), |ui| {
        let Some(entries) = entries else {
            ui.allocate_exact_size(vec2(WIDTH, height), Sense::hover());
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt(("column", folder))
            .auto_shrink(false)
            .show_rows(ui, row_height(app), entries.len(), |ui, range| {
                for entry in &entries[range] {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(WIDTH, row_height(app)), Sense::click());
                    let highlight = if on_path == Some(&entry.path) {
                        Highlight::Path
                    } else {
                        Highlight::None
                    };
                    paint_row(app, ui, rect, entry, highlight, response.hovered());
                    if response.clicked() || response.secondary_clicked() {
                        actions.push(Action::Pick {
                            dir: folder.to_path_buf(),
                            path: entry.path.clone(),
                        });
                    }
                }
            });
    })
    .response
    .rect
}
