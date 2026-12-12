//! Window layout in the style of Finder: a full-height sidebar, a toolbar,
//! the file view, and path and status bars below it.

mod band;
mod browser;
mod columns;
mod dialogs;
mod gallery;
mod grid;
mod list;
mod picker;
mod preview;
mod sidebar;
mod statusbar;
mod tabs;
mod toolbar;

pub use band::Band;
use eframe::egui::{self, CornerRadius, Frame, Margin, Panel, Rect, Sense, ViewportCommand};

use crate::app::{Action, App};
use crate::icons::{self, Glyph};
use crate::theme::Palette;

/// Corner radius of the window; none while it fills the screen.
const WINDOW_RADIUS: u8 = 20;
/// Gap between the window edge and the floating sidebar.
const SIDEBAR_GAP: i8 = 8;

pub fn maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        let viewport = i.viewport();
        viewport.maximized.unwrap_or(false) || viewport.fullscreen.unwrap_or(false)
    })
}

pub fn draw(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let r = if maximized(ui.ctx()) {
        0
    } else {
        WINDOW_RADIUS
    };
    let corners = |nw, ne, sw, se| CornerRadius { nw, ne, sw, se };
    Panel::left("sidebar")
        .resizable(true)
        .default_size(272.0)
        .size_range(200.0..=380.0)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(p.window)
                .corner_radius(corners(r, 0, r, 0))
                .inner_margin(Margin::same(SIDEBAR_GAP)),
        )
        .show(ui, |ui| {
            // The sidebar floats as a rounded card inside the window.
            Frame::new()
                .fill(p.sidebar)
                .stroke(egui::Stroke::new(1.0, p.line))
                // Concentric with the window corner: radius minus the gap.
                .corner_radius(WINDOW_RADIUS - SIDEBAR_GAP as u8)
                .inner_margin(Margin::symmetric(8, 8))
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    sidebar::draw(app, ui, actions);
                });
        });
    Panel::top("toolbar")
        .show_separator_line(true)
        .frame(
            Frame::new()
                .fill(p.window)
                .corner_radius(corners(0, r, 0, 0))
                .inner_margin(Margin::symmetric(12, 10)),
        )
        .show(ui, |ui| {
            crate::prof::time("toolbar", || toolbar::draw(app, ui, actions))
        });
    if app.tabs.len() > 1 {
        Panel::top("tabs")
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(p.window)
                    .inner_margin(Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| tabs::draw(app, ui, actions));
    }
    Panel::bottom("statusbar")
        .frame(
            Frame::new()
                .fill(p.window)
                .corner_radius(corners(0, 0, 0, r))
                .inner_margin(Margin::symmetric(12, 3)),
        )
        .show(ui, |ui| {
            crate::prof::time("statusbar", || statusbar::draw(app, ui, actions))
        });
    if app.picker.is_some() {
        Panel::bottom("chooser")
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(p.window)
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(ui, |ui| picker::bar(app, ui, actions));
    }
    if app.settings.preview && app.settings.view != crate::places::View::Columns {
        Panel::right("preview")
            .resizable(true)
            .default_size(290.0)
            .size_range(220.0..=480.0)
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(p.window)
                    .inner_margin(Margin::symmetric(4, 8)),
            )
            .show(ui, |ui| preview::side(app, ui));
    }
    egui::CentralPanel::default()
        .frame(Frame::new().fill(p.window))
        .show(ui, |ui| {
            if app.other.is_some() {
                split(app, ui, actions);
            } else {
                crate::prof::time("browser", || browser::draw(app, ui, actions));
            }
        });
    preview::quick_look(app, ui.ctx(), actions);
    dialogs::draw(app, ui.ctx(), actions);
}

/// Two panes side by side. The one without the keyboard is drawn by lending it
/// the state; touching it makes it the active one.
fn split(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let area = ui.available_rect_before_wrap();
    let half = (area.width() - 1.0) / 2.0;
    for right in [false, true] {
        let min = area.min + egui::vec2(if right { half + 1.0 } else { 0.0 }, 0.0);
        let pane = Rect::from_min_size(min, egui::vec2(half, area.height()));
        let active = right == app.right_active;
        let builder = egui::UiBuilder::new()
            .max_rect(pane)
            .id_salt(("pane", right));
        ui.scope_builder(builder, |ui| {
            ui.set_clip_rect(pane.intersect(ui.clip_rect()));
            if active {
                browser::draw(app, ui, actions);
            } else {
                let mut theirs = Vec::new();
                app.swap_pane();
                browser::draw(app, ui, &mut theirs);
                app.swap_pane();
                let pressed = ui.input(|i| i.pointer.any_pressed());
                if !theirs.is_empty() || (pressed && ui.rect_contains_pointer(pane)) {
                    actions.push(Action::ActivatePane);
                    actions.append(&mut theirs);
                }
            }
        });
        if active {
            ui.painter().hline(
                pane.x_range(),
                pane.top() + 1.0,
                egui::Stroke::new(2.0, p.accent),
            );
        }
    }
    ui.painter().vline(
        area.left() + half + 0.5,
        area.y_range(),
        egui::Stroke::new(1.0, p.line),
    );
}

/// Lets `rect` move the window, and a double click maximise it. Call before
/// adding widgets there, so that they keep priority.
fn window_handle(ui: &mut egui::Ui, rect: Rect, salt: &str) {
    let response = ui.interact(rect, ui.scope_id().with(salt), Sense::click_and_drag());
    if response.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if response.double_clicked() {
        let maximize = !maximized(ui.ctx());
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(maximize));
    }
}

/// Resizing by the window edges, which the missing system frame would offer.
pub fn window_resize(ctx: &egui::Context) {
    if maximized(ctx) {
        return;
    }
    let screen = ctx.content_rect();
    let Some(at) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    const EDGE: f32 = 5.0;
    let west = at.x - screen.left() < EDGE;
    let east = screen.right() - at.x < EDGE;
    let north = at.y - screen.top() < EDGE;
    let south = screen.bottom() - at.y < EDGE;
    use egui::{CursorIcon, ResizeDirection};
    let (direction, cursor) = match (north, south, west, east) {
        (true, _, true, _) => (ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest),
        (true, _, _, true) => (ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast),
        (_, true, true, _) => (ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest),
        (_, true, _, true) => (ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast),
        (true, ..) => (ResizeDirection::North, CursorIcon::ResizeNorth),
        (_, true, ..) => (ResizeDirection::South, CursorIcon::ResizeSouth),
        (_, _, true, _) => (ResizeDirection::West, CursorIcon::ResizeWest),
        (.., true) => (ResizeDirection::East, CursorIcon::ResizeEast),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

/// Size of the area of the three window buttons.
pub const WINDOW_BUTTONS: egui::Vec2 = egui::vec2(68.0, 20.0);

/// Close, minimise and maximise as coloured discs, with their symbols on
/// hover. On the right side the close button is outermost, as on the left.
pub fn window_buttons(app: &App, ui: &mut egui::Ui, area: Rect, actions: &mut Vec<Action>) {
    use icons::WindowGlyph;
    let maximized = maximized(ui.ctx());
    let zoom = if maximized {
        WindowGlyph::Restore
    } else {
        WindowGlyph::Zoom
    };
    // Disc colour and the darker colour of its symbol.
    let close = ((255, 95, 87), (122, 12, 8), WindowGlyph::Close);
    let minimize = ((254, 188, 46), (143, 85, 0), WindowGlyph::Minimize);
    let maximize = ((40, 200, 64), (0, 99, 20), zoom);
    let order = if app.settings.buttons_right {
        [minimize, maximize, close]
    } else {
        [close, minimize, maximize]
    };
    let hovered = ui.rect_contains_pointer(area);
    for (i, ((r, g, b), (sr, sg, sb), glyph)) in order.into_iter().enumerate() {
        // On a whole screen pixel, so that disc and symbol share one centre.
        let scale = ui.ctx().pixels_per_point();
        let center = area.left_center() + egui::vec2(10.0 + i as f32 * 23.0, 0.0);
        let center = ((center.to_vec2() * scale).round() / scale).to_pos2();
        let hit = Rect::from_center_size(center, egui::vec2(21.0, 21.0));
        let response = ui.interact(hit, ui.scope_id().with(("window", i)), Sense::click());
        ui.painter()
            .circle_filled(center, 7.0, egui::Color32::from_rgb(r, g, b));
        if hovered {
            let color = egui::Color32::from_rgb(sr, sg, sb);
            icons::paint_window_glyph(ui, glyph, center, 8.0, color);
        }
        if response.clicked() {
            match glyph {
                WindowGlyph::Close => actions.push(Action::CloseWindow),
                WindowGlyph::Minimize => {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true))
                }
                _ => ui
                    .ctx()
                    .send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
            }
        }
    }
}

/// Width of a toolbar button.
const BUTTON: f32 = 32.0;

/// A flat button showing a line icon.
fn glyph_button(
    ui: &mut egui::Ui,
    glyph: Glyph,
    tooltip: &str,
    enabled: bool,
    active: bool,
) -> egui::Response {
    let p = Palette::of(ui.ctx().theme());
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(BUTTON, 28.0), sense);
    if active || (enabled && response.hovered()) {
        // Fully rounded, like the view switcher.
        ui.painter().rect_filled(rect, rect.height() / 2.0, p.hover);
    }
    let color = if enabled {
        p.icon
    } else {
        p.icon.gamma_multiply(0.4)
    };
    icons::paint_glyph(ui, glyph, rect.center(), color);
    response.on_hover_text(tooltip)
}

/// Width of menus made of [`menu_row`]s.
pub const MENU_WIDTH: f32 = 220.0;

/// A row of a menu with room for a check mark at the left, as in Finder.
/// Rows without a mark keep the same gutter, so all texts line up.
pub fn menu_row(ui: &mut egui::Ui, checked: bool, enabled: bool, label: &str) -> egui::Response {
    let p = Palette::of(ui.ctx().theme());
    let font = egui::FontId::proportional(13.5);
    // Menus fix their own width; do not stretch to the whole window.
    let width = ui.available_width().min(MENU_WIDTH);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 24.0), sense);
    if enabled && response.hovered() {
        ui.painter().rect_filled(rect, 6.0, p.hover);
    }
    let color = if enabled { p.text } else { p.muted };
    if checked {
        let at = rect.left_center() + egui::vec2(14.0, 0.0);
        ui.painter().add(egui::Shape::line(
            vec![
                at + egui::vec2(-4.5, 0.5),
                at + egui::vec2(-1.5, 3.5),
                at + egui::vec2(4.5, -3.5),
            ],
            egui::Stroke::new(1.8, color),
        ));
    }
    ui.painter().text(
        rect.left_center() + egui::vec2(28.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
    response
}

/// Radio buttons for the sort order, shared by toolbar and context menu.
fn sort_choices(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    ui.set_width(180.0);
    for key in toolbar::SORT_KEYS {
        if menu_row(ui, app.sort.key == key, true, key.name()).clicked() {
            actions.push(Action::SortBy(key));
        }
    }
}
