//! Selecting by dragging a rectangle over empty space. The geometry of the
//! items is computed, not taken from widgets, so it also works for the rows
//! that are scrolled out of sight.

use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui::{self, pos2, Pos2, Rect, Stroke, StrokeKind, Vec2};

use crate::app::App;
use crate::theme::Palette;

pub struct Band {
    /// Where the drag began, in content coordinates (including the scroll).
    origin: Pos2,
    /// Selected before, kept when Ctrl or Shift is held.
    base: HashSet<PathBuf>,
    /// The pointer moved far enough to mean a rectangle, not a click.
    active: bool,
}

/// Scroll offset to use while a rectangle is dragged past the top or bottom.
pub fn scroll_target(app: &App, ui: &egui::Ui, area: Rect) -> Option<f32> {
    app.band.as_ref().filter(|b| b.active)?;
    let at = ui.input(|i| i.pointer.latest_pos())?;
    const EDGE: f32 = 24.0;
    let step = if at.y < area.top() + EDGE {
        (at.y - area.top() - EDGE) * 0.4
    } else if at.y > area.bottom() - EDGE {
        (at.y - area.bottom() + EDGE) * 0.4
    } else {
        return None;
    };
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(8));
    Some((app.scroll_offset + step).max(0.0))
}

/// Call after drawing a view. Both functions give a part of item `index` in
/// content coordinates: presses on `grab` belong to the item, and a rectangle
/// touching `hit` selects it.
pub fn update(
    app: &mut App,
    ui: &egui::Ui,
    area: Rect,
    offset: f32,
    grab: impl Fn(usize) -> Rect,
    hit: impl Fn(usize) -> Rect,
) {
    let (pressed, down, at, press, add) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.latest_pos(),
            i.pointer.press_origin(),
            i.modifiers.command || i.modifiers.shift,
        )
    });
    // Window coordinates to content coordinates and back.
    let shift = area.min.to_vec2() - Vec2::new(0.0, offset);
    if pressed && app.dialog.is_none() && !app.quick_look {
        // Not on the scroll bar or the window's resize edge.
        let inside = Rect::from_min_max(area.min, area.max - Vec2::new(14.0, 0.0));
        if let Some(press) = press.filter(|p| inside.contains(*p) && ui.rect_contains_pointer(area))
        {
            let origin = press - shift;
            if (0..app.visible.len()).all(|i| !grab(i).contains(origin)) {
                app.band = Some(Band {
                    origin,
                    base: if add {
                        app.selection.clone()
                    } else {
                        HashSet::new()
                    },
                    active: false,
                });
            }
        }
    }
    if !down {
        app.band = None;
        return;
    }
    let (Some(band), Some(at)) = (app.band.as_mut(), at) else {
        return;
    };
    // Never select beyond the sides of the view.
    let at = pos2(
        at.x.clamp(area.left(), area.right()),
        at.y.clamp(area.top(), area.bottom()),
    );
    let rect = Rect::from_two_pos(band.origin, at - shift);
    band.active |= rect.size().max_elem() > 6.0;
    if !band.active {
        return;
    }

    let mut selection = band.base.clone();
    let mut last = None;
    for index in 0..app.visible.len() {
        if hit(index).intersects(rect) {
            let path = app.entries[app.visible[index]].path.clone();
            last = Some(path.clone());
            selection.insert(path);
        }
    }
    app.set_selection(selection, last);

    let p = Palette::of(ui.ctx().theme());
    let screen = rect.translate(shift);
    let painter = ui.painter().with_clip_rect(area);
    painter.rect_filled(screen, 3.0, p.accent.gamma_multiply(0.18));
    painter.rect_stroke(screen, 3.0, Stroke::new(1.0, p.accent), StrokeKind::Inside);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(8));
}
