//! The list view: sortable columns and striped rows, virtualised so that
//! folders with many thousands of files stay fast.

use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, FontFamily, FontId, Rect, Sense, Stroke, StrokeKind,
};

use super::band;
use super::browser::{is_faded, item_input, offset_to_show, rename_field};
use crate::app::{Action, App};
use crate::files::{self, SortKey};
use crate::i18n::tr;
use crate::icons;
use crate::theme::{self, Palette};

const ROW: f32 = 26.0;
const HEADER: f32 = 26.0;

pub fn draw(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    header(app, ui, actions);
    let row_height = (ROW * app.settings.zoom as f32 / 100.0).round();
    let area = ui.available_rect_before_wrap();

    // Stripes continue below the last row.
    let used = app.visible.len();
    for row in (used..(area.height() / row_height) as usize).filter(|r| r % 2 == 1) {
        let stripe = Rect::from_min_size(
            pos2(area.left() + 8.0, area.top() + row as f32 * row_height),
            vec2(area.width() - 16.0, row_height),
        );
        ui.painter().rect_filled(stripe, 5.0, p.stripe);
    }

    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(&app.dir)
        .auto_shrink(false);
    if let Some(index) = app.scroll_to.filter(|_| !app.is_loading()) {
        if let Some(offset) = offset_to_show(app, index, row_height, area.height()) {
            scroll = scroll.vertical_scroll_offset(offset);
        }
    }
    if let Some(offset) = band::scroll_target(app, ui, area) {
        scroll = scroll.vertical_scroll_offset(offset);
    }
    // Icon and name of each row; the rest of the row is free for a rectangle.
    let [name_end, ..] = columns_of(area);
    let font = FontId::proportional(13.0);
    let widths: Vec<f32> = app
        .visible
        .iter()
        .map(|&i| {
            let name = &app.entries[i].name;
            let measured = name.chars().count().min(80) as f32 * font.size * 0.55;
            let indent = f32::from(app.entries[i].depth) * 16.0;
            (54.0 + indent + measured).min(name_end - area.left() - 8.0)
        })
        .collect();
    let output = scroll.show_rows(ui, row_height, app.visible.len(), |ui, range| {
        for row in range {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), row_height), Sense::hover());
            row_view(app, ui, rect, row, actions);
        }
    });
    app.scroll_offset = output.state.clamped_offset().y;
    let row = |index: usize, width: f32| {
        Rect::from_min_size(
            pos2(6.0, index as f32 * row_height),
            vec2(width, row_height),
        )
    };
    band::update(
        app,
        ui,
        area,
        app.scroll_offset,
        |index| row(index, widths[index]),
        |index| row(index, area.width()),
    );
}

/// Right edges of the Name, Date and Size columns inside `rect`.
fn columns_of(rect: Rect) -> [f32; 3] {
    let kind = 130.0;
    let size = 90.0;
    let date = 170.0;
    let name = (rect.width() - kind - size - date).max(180.0);
    let x = rect.left() + name;
    [x, x + date, x + date + size]
}

fn header(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER), Sense::hover());
    let [name_end, date_end, size_end] = columns_of(rect);
    for (key, label, left, right) in [
        (SortKey::Name, tr("Name"), rect.left(), name_end),
        (SortKey::Modified, tr("Date Modified"), name_end, date_end),
        (SortKey::Size, tr("Size"), date_end, size_end),
        (SortKey::Kind, tr("Kind"), size_end, rect.right()),
    ] {
        let cell = Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom()));
        let response = ui.interact(cell, ui.scope_id().with(label), Sense::click());
        if response.clicked() {
            actions.push(Action::SortBy(key));
        }
        let active = app.sort.key == key;
        let color = if active || response.hovered() {
            p.text
        } else {
            p.muted
        };
        let inset = if key == SortKey::Name { 54.0 } else { 8.0 };
        let text = ui.painter().text(
            cell.left_center() + vec2(inset, 0.0),
            Align2::LEFT_CENTER,
            label,
            FontId::new(12.0, FontFamily::Name(theme::BOLD.into())),
            color,
        );
        if active {
            let c = pos2(text.right() + 9.0, cell.center().y);
            let tip = if app.sort.descending { 2.5 } else { -2.5 };
            ui.painter().add(egui::Shape::line(
                vec![
                    c + vec2(-3.5, -tip),
                    c + vec2(0.0, tip),
                    c + vec2(3.5, -tip),
                ],
                Stroke::new(1.3, color),
            ));
        }
    }
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, p.line),
    );
}

fn row_view(app: &App, ui: &mut egui::Ui, rect: Rect, row: usize, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let theme = ui.ctx().theme();
    let entry = app.entry(row);
    let inner = rect.shrink2(vec2(6.0, 0.0));
    let response = ui.interact(
        inner,
        ui.scope_id().with(&entry.path),
        Sense::click_and_drag(),
    );
    let drop_target = item_input(app, ui, &response, entry, actions);
    let selected = app.selection.contains(&entry.path);

    let fill = if selected {
        Some(p.selection)
    } else if response.hovered() {
        Some(p.hover)
    } else {
        (row % 2 == 1).then_some(p.stripe)
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(inner, 6.0, fill);
    }
    if drop_target {
        ui.painter()
            .rect_stroke(inner, 6.0, Stroke::new(1.5, p.accent), StrokeKind::Inside);
    }

    let text = if selected { p.on_accent } else { p.text };
    let muted = if selected { p.on_accent } else { p.muted };
    let zoom = app.settings.zoom as f32 / 100.0;
    let indent = f32::from(entry.depth) * 16.0;
    let icon = Rect::from_center_size(
        rect.left_center() + vec2(36.0 + indent, 0.0),
        vec2(18.0, 18.0) * zoom.min(1.5),
    );
    icons::paint_entry(
        ui.painter(),
        &app.art,
        entry,
        icon,
        theme,
        is_faded(app, entry),
    );

    // The little triangle that opens a folder.
    if entry.is_dir && !entry.is_symlink && !app.searching() {
        let at = rect.left_center() + vec2(15.0 + indent, 0.0);
        let hit = Rect::from_center_size(at, vec2(18.0, rect.height()));
        let toggle = ui.interact(hit, response.id.with("open"), Sense::click());
        let open = app.expanded.contains(&entry.path);
        let color = if selected { p.on_accent } else { p.muted };
        let stroke = Stroke::new(1.5, color);
        let (a, b, c) = if open {
            (vec2(-3.5, -1.5), vec2(0.0, 2.0), vec2(3.5, -1.5))
        } else {
            (vec2(-1.5, -3.5), vec2(2.0, 0.0), vec2(-1.5, 3.5))
        };
        ui.painter()
            .add(egui::Shape::line(vec![at + a, at + b, at + c], stroke));
        if toggle.clicked() {
            actions.push(Action::ToggleExpand(entry.path.clone()));
        }
    }

    let [name_end, date_end, size_end] = columns_of(rect);
    let cell = |ui: &egui::Ui, left: f32, right: f32, value: &str, color: Color32, align: Align| {
        let area = Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom()));
        let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        let (anchor, at) = match align {
            Align::Max => (Align2::RIGHT_CENTER, area.right_center()),
            _ => (Align2::LEFT_CENTER, area.left_center()),
        };
        painter.text(
            at,
            anchor,
            value,
            FontId::proportional(13.0 * zoom.clamp(0.95, 1.3)),
            color,
        );
    };

    let indent = f32::from(entry.depth) * 16.0;
    let name_left = rect.left() + 42.0 + 12.0 * zoom.min(1.5) + indent;
    if app.rename.as_ref().is_some_and(|r| r.path == entry.path) {
        let area = Rect::from_min_max(
            pos2(name_left - 4.0, rect.top() + 2.0),
            pos2(name_end - 8.0, rect.bottom() - 2.0),
        );
        rename_field(app, ui, area, entry, actions);
    } else if app.searching() {
        // Show where each hit lives next to its name.
        let parent = entry.path.parent().map(|d| match d.strip_prefix(&app.dir) {
            Ok(below) if !app.search.everywhere => below.to_string_lossy(),
            _ => d.to_string_lossy(),
        });
        let split = name_left + (name_end - name_left) * 0.5;
        cell(ui, name_left, split - 8.0, &entry.name, text, Align::Min);
        cell(
            ui,
            split,
            name_end - 8.0,
            &parent.unwrap_or_default(),
            muted,
            Align::Min,
        );
    } else {
        cell(ui, name_left, name_end - 8.0, &entry.name, text, Align::Min);
    }
    let date = files::format_time(entry.modified, &app.zone);
    cell(ui, name_end + 8.0, date_end - 8.0, &date, muted, Align::Min);
    let size = if !entry.is_dir {
        files::format_size(entry.size)
    } else if let Some(bytes) = app.sizes.get(&entry.path) {
        files::format_size(bytes)
    } else if app.settings.folder_sizes && app.sizes.pending(&entry.path) {
        "…".into()
    } else {
        "--".into()
    };
    cell(ui, date_end + 8.0, size_end - 8.0, &size, muted, Align::Max);
    cell(
        ui,
        size_end + 12.0,
        rect.right() - 8.0,
        &entry.kind(),
        muted,
        Align::Min,
    );
}
