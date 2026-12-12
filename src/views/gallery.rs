//! The gallery view: a large preview with details above a strip of thumbnails.

use eframe::egui::{self, vec2, Rect, Sense, Stroke, Vec2};

use super::browser::{is_faded, item_input, rename_field};
use super::preview;
use crate::app::{Action, App};
use crate::icons;
use crate::theme::Palette;

const THUMB: f32 = 56.0;
const CELL: f32 = 70.0;
const STRIP: f32 = 82.0;

pub fn draw(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let theme = ui.ctx().theme();
    let area = ui.available_rect_before_wrap();
    if app.visible.is_empty() {
        return;
    }
    let zoom = (app.settings.zoom as f32 / 100.0).min(1.8);
    let (thumb, cell_size, strip_height) = (THUMB * zoom, CELL * zoom, STRIP + CELL * (zoom - 1.0));
    let top = Rect::from_min_max(area.min, area.max - vec2(0.0, strip_height));
    let strip = Rect::from_min_max(egui::pos2(area.left(), top.bottom()), area.max);

    // Without a selection the first item is shown.
    let current = app
        .cursor
        .as_deref()
        .and_then(|c| app.visible.iter().position(|&i| app.entries[i].path == c))
        .unwrap_or(0);
    let scroll_here = app.scroll_to.take().is_some();
    preview::gallery(app, ui, top, app.entry(current));
    ui.painter()
        .hline(area.x_range(), strip.top(), Stroke::new(1.0, p.line));

    ui.scope_builder(egui::UiBuilder::new().max_rect(strip), |ui| {
        egui::ScrollArea::horizontal()
            .id_salt(&app.dir)
            .auto_shrink(false)
            .show_viewport(ui, |ui, viewport| {
                let count = app.visible.len();
                ui.set_width(count as f32 * cell_size);
                ui.set_height(strip_height - 8.0);
                let origin = ui.min_rect().min;
                let cell = |i: usize| {
                    Rect::from_min_size(
                        origin + vec2(i as f32 * cell_size, 6.0),
                        Vec2::splat(cell_size),
                    )
                };
                if scroll_here {
                    ui.scroll_to_rect(cell(current), None);
                }
                let first = (viewport.min.x / cell_size).floor().max(0.0) as usize;
                let last = ((viewport.max.x / cell_size).ceil() as usize + 1).min(count);
                for index in first..last {
                    let entry = app.entry(index);
                    let rect = cell(index);
                    let response = ui.interact(
                        rect,
                        ui.scope_id().with(&entry.path),
                        Sense::click_and_drag(),
                    );
                    let drop_target = item_input(app, ui, &response, entry, actions);
                    if app.selection.contains(&entry.path) || index == current || drop_target {
                        ui.painter().rect_filled(rect.shrink(2.0), 8.0, p.hover);
                    }
                    let icon = Rect::from_center_size(rect.center(), Vec2::splat(thumb));
                    let faded = is_faded(app, entry);
                    icons::paint_entry(ui.painter(), &app.art, entry, icon, theme, faded);
                    response.on_hover_text(&entry.name);
                }
            });
    });

    // Renaming happens under the large preview.
    let entry = app.entry(current);
    if app.rename.as_ref().is_some_and(|r| r.path == entry.path) {
        let field = Rect::from_center_size(
            egui::pos2(top.center().x, top.bottom() - 20.0),
            vec2(320.0, 24.0),
        );
        rename_field(app, ui, field, entry, actions);
    }
}
