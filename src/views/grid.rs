//! The icon view. As in Finder, a selected item gets a soft box behind its
//! icon and a coloured pill behind its name.

use eframe::egui::{self, pos2, vec2, Align, FontId, Rect, Sense, Stroke, StrokeKind, Vec2};

use super::band;
use super::browser::{is_faded, item_input, offset_to_show, rename_field};
use crate::app::{Action, App};
use crate::files;
use crate::icons;
use crate::theme::Palette;

/// Size of one cell for an icon size.
fn cell(icon: f32) -> Vec2 {
    vec2((icon + 40.0).max(100.0), icon + 58.0)
}

/// The part of a cell that is the item: around the icon and the name. The rest
/// is empty space, where a selection rectangle can start.
fn grab(cell: Rect, icon: f32) -> Rect {
    let width = (icon + 20.0).min(cell.width() - 6.0);
    Rect::from_center_size(
        pos2(cell.center().x, cell.top() + 4.0 + (icon + 46.0) / 2.0),
        vec2(width, icon + 46.0),
    )
}

pub fn draw(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let area = ui.available_rect_before_wrap();
    let icon = app.settings.icon_size as f32;
    let tile_size = cell(icon);
    let columns = ((area.width() - 16.0) / tile_size.x).floor().max(1.0) as usize;
    app.columns = columns;

    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(&app.dir)
        .auto_shrink(false);
    if let Some(index) = app.scroll_to.filter(|_| !app.is_loading()) {
        if let Some(offset) = offset_to_show(app, index / columns, tile_size.y, area.height()) {
            scroll = scroll.vertical_scroll_offset(offset);
        }
    }
    if let Some(offset) = band::scroll_target(app, ui, area) {
        scroll = scroll.vertical_scroll_offset(offset);
    }
    let rows = app.visible.len().div_ceil(columns);
    let output = crate::prof::time("tiles", || {
        scroll.show_rows(ui, tile_size.y, rows, |ui, range| {
            for row in range {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), tile_size.y), Sense::hover());
                let first = row * columns;
                for (column, index) in (first..app.visible.len().min(first + columns)).enumerate() {
                    let min = rect.min + vec2(8.0 + column as f32 * tile_size.x, 0.0);
                    tile(app, ui, Rect::from_min_size(min, tile_size), index, actions);
                }
            }
        })
    });
    app.scroll_offset = output.state.clamped_offset().y;
    let item = |index: usize| {
        let min = pos2(
            8.0 + (index % columns) as f32 * tile_size.x,
            (index / columns) as f32 * tile_size.y,
        );
        grab(Rect::from_min_size(min, tile_size), icon)
    };
    crate::prof::time("band", || {
        band::update(app, ui, area, app.scroll_offset, item, item)
    });
}

fn tile(app: &App, ui: &mut egui::Ui, rect: Rect, index: usize, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let theme = ui.ctx().theme();
    let entry = app.entry(index);
    let icon_size = app.settings.icon_size as f32;
    let inner = rect.shrink(3.0);
    let response = ui.interact(
        grab(rect, icon_size),
        ui.scope_id().with(&entry.path),
        Sense::click_and_drag(),
    );
    let drop_target = item_input(app, ui, &response, entry, actions);
    let selected = app.selection.contains(&entry.path);

    let icon = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + 10.0 + icon_size / 2.0),
        Vec2::splat(icon_size),
    );
    if selected || drop_target {
        ui.painter().rect_filled(icon.expand(5.0), 8.0, p.hover);
    }
    if drop_target {
        ui.painter().rect_stroke(
            icon.expand(5.0),
            8.0,
            Stroke::new(1.5, p.accent),
            StrokeKind::Inside,
        );
    }
    icons::paint_entry(
        ui.painter(),
        &app.art,
        entry,
        icon,
        theme,
        is_faded(app, entry),
    );

    let label_area = Rect::from_min_max(
        pos2(inner.left() + 3.0, icon.bottom() + 8.0),
        pos2(inner.right() - 3.0, inner.bottom()),
    );
    if app.rename.as_ref().is_some_and(|r| r.path == entry.path) {
        let area = Rect::from_min_size(label_area.min, vec2(label_area.width(), 24.0));
        rename_field(app, ui, area, entry, actions);
        return;
    }
    let color = if selected { p.on_accent } else { p.text };
    let mut job = egui::text::LayoutJob::simple(
        entry.name.clone(),
        FontId::proportional(12.0),
        color,
        label_area.width(),
    );
    job.wrap.max_rows = 2;
    job.wrap.break_anywhere = true;
    job.halign = Align::Center;
    let galley = ui.painter().layout_job(job);
    let top = pos2(label_area.center().x, label_area.top());
    if selected {
        let pill = galley.rect.translate(top.to_vec2()).expand2(vec2(5.0, 1.0));
        ui.painter().rect_filled(pill, 5.0, p.selection);
    }
    ui.painter().galley(top, galley, color);
    response.on_hover_text(format!(
        "{}\n{}",
        entry.name,
        files::format_time(entry.modified, &app.zone)
    ));
}
