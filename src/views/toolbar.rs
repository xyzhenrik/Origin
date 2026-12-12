//! The flat toolbar of the classic Finder, which doubles as the title bar.
//! Every button gets its own rectangle, so that nothing can ever overlap.

use eframe::egui::{
    self, vec2, Align, FontFamily, FontId, Layout, Rect, RichText, Sense, Shape, Stroke, UiBuilder,
};

use super::{glyph_button, BUTTON};
use crate::app::{Action, App};
use crate::files::SortKey;
use crate::i18n::{keys, tr, trf};
use crate::icons::{self, Glyph};
use crate::places::{View, Virtual};
use crate::theme::{self, Palette};

pub const HEIGHT: f32 = 32.0;
const GAP: f32 = 8.0;
/// Width of a button with a symbol and chevrons.
const MENU_BUTTON: f32 = 46.0;
const SEARCH: f32 = 200.0;

/// A child area laid out left to right.
fn area(ui: &mut egui::Ui, rect: Rect, contents: impl FnOnce(&mut egui::Ui)) {
    let builder = UiBuilder::new()
        .max_rect(rect)
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(builder, contents);
}

pub fn draw(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    // Empty parts of the toolbar move the window, like a title bar.
    super::window_handle(ui, bar.expand2(vec2(12.0, 10.0)), "toolbar handle");

    let mut right = bar.right();
    let mut take = |width: f32| {
        let rect = Rect::from_min_max(
            egui::pos2(right - width, bar.top()),
            egui::pos2(right, bar.bottom()),
        );
        right -= width + GAP;
        rect
    };

    // The search field narrows when space runs out; the title takes the rest.
    let searching = app.search_open || app.searching();
    let search_width = if searching {
        (bar.width() - 460.0).clamp(110.0, SEARCH)
    } else {
        BUTTON
    };

    if app.settings.buttons_right {
        let rect = take(super::WINDOW_BUTTONS.x);
        let buttons = Rect::from_center_size(rect.center(), super::WINDOW_BUTTONS);
        super::window_buttons(app, ui, buttons, actions);
    }
    let search = take(search_width);
    let more = take(MENU_BUTTON);
    let sort = take(MENU_BUTTON);
    let views = take(VIEWS);

    let nav = Rect::from_min_size(bar.min, vec2(2.0 * BUTTON, HEIGHT));
    area(ui, nav, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let tip = trf("Back ({})", &[&"Alt+←"]);
        if glyph_button(ui, Glyph::Back, &tip, app.can_go_back(), false).clicked() {
            actions.push(Action::Back);
        }
        let tip = trf("Forward ({})", &[&"Alt+→"]);
        if glyph_button(ui, Glyph::Forward, &tip, app.can_go_forward(), false).clicked() {
            actions.push(Action::Forward);
        }
    });

    // The title takes whatever is left between the two ends.
    let title_area = Rect::from_min_max(
        egui::pos2(nav.right() + GAP, bar.top()),
        egui::pos2(views.left() - GAP, bar.bottom()),
    );
    if title_area.width() > 24.0 {
        area(ui, title_area, |ui| {
            if app.path_edit.is_some() {
                path_field(app, ui, actions);
            } else {
                title(app, ui, actions);
            }
        });
    }

    view_switcher(app, ui, views, actions);
    area(ui, sort, |ui| sort_menu(app, ui, actions));
    area(ui, more, |ui| more_menu(app, ui, actions));
    area(ui, search, |ui| {
        search_control(app, ui, search_width, actions)
    });

    if app.searching() {
        search_bar(app, ui, actions);
    }
}

/// A flat toolbar button with a symbol and a small chevron.
fn menu_button(
    ui: &mut egui::Ui,
    tooltip: &str,
    symbol: impl FnOnce(&egui::Ui, egui::Pos2, egui::Color32),
) -> egui::Response {
    let p = Palette::of(ui.ctx().theme());
    let (rect, response) = ui.allocate_exact_size(vec2(MENU_BUTTON, 28.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, rect.height() / 2.0, p.hover);
    }
    let color = p.icon;
    symbol(ui, rect.left_center() + vec2(15.0, 0.0), color);
    let at = rect.right_center() - vec2(10.0, 0.0);
    let stroke = Stroke::new(1.3, color);
    ui.painter().add(Shape::line(
        vec![
            at + vec2(-3.0, -1.5),
            at + vec2(0.0, 1.5),
            at + vec2(3.0, -1.5),
        ],
        stroke,
    ));
    response.on_hover_text(tooltip)
}

/// Width of the element holding the four view buttons.
const VIEWS: f32 = 4.0 * VIEW + 3.0 + 6.0;
const VIEW: f32 = 34.0;

/// The four views side by side in one rounded element, placed by hand so that
/// it lines up exactly with the other toolbar buttons.
fn view_switcher(app: &App, ui: &mut egui::Ui, bounds: Rect, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let element = Rect::from_center_size(bounds.center(), vec2(VIEWS, 30.0));
    ui.painter().rect(
        element,
        15.0,
        p.field,
        Stroke::new(1.0, p.line),
        egui::StrokeKind::Inside,
    );
    for ((view, key), index) in View::ALL.into_iter().zip(1..).zip(0..) {
        let glyph = match view {
            View::Icons => Glyph::Grid,
            View::List => Glyph::List,
            View::Columns => Glyph::Columns,
            View::Gallery => Glyph::Gallery,
        };
        let rect = Rect::from_min_size(
            element.min + vec2(3.0 + index as f32 * (VIEW + 1.0), 2.0),
            vec2(VIEW, 26.0),
        );
        let response = ui.interact(rect, ui.scope_id().with(("view", index)), Sense::click());
        if app.settings.view == view || response.hovered() {
            ui.painter().rect_filled(rect, 13.0, p.hover);
        }
        icons::paint_glyph(ui, glyph, rect.center(), p.icon);
        let tip = format!("{} ({})", view.name(), keys(&format!("Ctrl+{key}")));
        if response.on_hover_text(tip).clicked() {
            actions.push(Action::SetView(view));
        }
    }
}

fn sort_menu(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let button = menu_button(ui, tr("Sort by"), |ui, at, color| {
        // Two rows of three little squares: grouped items.
        for x in [-6.0, 0.0, 6.0] {
            for y in [-3.5, 3.5] {
                ui.painter().rect_stroke(
                    Rect::from_center_size(at + vec2(x, y), vec2(3.6, 3.6)),
                    0.8,
                    Stroke::new(1.2, color),
                    egui::StrokeKind::Middle,
                );
            }
        }
    });
    egui::Popup::menu(&button).show(|ui| {
        ui.set_min_width(180.0);
        super::sort_choices(app, ui, actions);
    });
}

fn more_menu(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let button = menu_button(ui, tr("More"), |ui, at, color| {
        ui.painter().circle_stroke(at, 8.0, Stroke::new(1.3, color));
        for x in [-3.6, 0.0, 3.6] {
            ui.painter().circle_filled(at + vec2(x, 0.0), 1.2, color);
        }
    });
    egui::Popup::menu(&button).show(|ui| {
        ui.set_width(super::MENU_WIDTH);
        let writable = app.writable();
        let item = |ui: &mut egui::Ui, enabled: bool, text: &str| {
            super::menu_row(ui, false, enabled, text).clicked()
        };
        if item(ui, true, tr("New Tab")) {
            actions.push(Action::NewTab(app.dir.clone()));
        }
        let split = app.other.is_some();
        if super::menu_row(ui, split, true, tr("Split View")).clicked() {
            actions.push(if split {
                Action::CloseSplit
            } else {
                Action::Split(app.dir.clone())
            });
        }
        if item(ui, writable, tr("New Folder")) {
            actions.push(Action::NewFolder);
        }
        if item(ui, writable, tr("New Text File")) {
            actions.push(Action::NewFile);
        }
        if item(ui, writable, tr("Open in Terminal")) {
            actions.push(Action::Terminal(app.dir.clone()));
        }
        if item(ui, writable, tr("Add to Sidebar")) {
            actions.push(Action::Pin(app.dir.clone()));
        }
        if super::sidebar::is_trash(&app.dir) && item(ui, true, tr("Empty Trash…")) {
            actions.push(Action::ConfirmEmptyTrash);
        }
        ui.separator();
        if super::menu_row(ui, app.settings.preview, true, tr("Show Preview")).clicked() {
            actions.push(Action::TogglePreview);
        }
        let label = tr("Calculate All Folder Sizes");
        if super::menu_row(ui, app.settings.folder_sizes, true, label).clicked() {
            actions.push(Action::ToggleFolderSizes);
        }
        if super::menu_row(ui, app.settings.show_hidden, true, tr("Show Hidden Files")).clicked() {
            actions.push(Action::ToggleHidden);
        }
        let label = tr("Window Buttons on the Right");
        if super::menu_row(ui, app.settings.buttons_right, true, label).clicked() {
            actions.push(Action::MoveWindowButtons);
        }
        let appearance = if ui.ctx().theme() == egui::Theme::Dark {
            tr("Light Appearance")
        } else {
            tr("Dark Appearance")
        };
        if super::menu_row(ui, false, true, appearance).clicked() {
            actions.push(Action::ToggleTheme);
        }
        // Each language is named in itself.
        let language = if crate::i18n::is_german() {
            "English"
        } else {
            "Deutsch"
        };
        if super::menu_row(ui, false, true, language).clicked() {
            actions.push(Action::ToggleLanguage);
        }
    });
}

fn title(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let list = Virtual::of(&app.dir);
    let name = match list {
        Some(list) => list.label().to_string(),
        None => app.art.special.label(&app.dir),
    };
    let text = RichText::new(name).font(FontId::new(15.0, FontFamily::Name(theme::BOLD.into())));
    let response = ui.add(egui::Label::new(text).truncate().sense(Sense::click()));
    if list.is_none()
        && response
            .on_hover_text(tr("Click to type a path (Ctrl+L)"))
            .clicked()
    {
        actions.push(Action::EditPath);
    }
}

fn path_field(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let Some(text) = app.path_edit.as_mut() else {
        return;
    };
    let mut output = egui::TextEdit::singleline(text)
        .desired_width(ui.available_width() - 16.0)
        .margin(egui::Margin::symmetric(8, 6))
        .show(ui);
    let response = output.response.response.clone();
    if app.focus_path {
        // Preselect everything so that typing replaces the old path.
        response.request_focus();
        output
            .state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::default(),
                egui::text::CCursor::new(text.chars().count()),
            )));
        output.state.store(ui.ctx(), response.id);
        app.focus_path = false;
    } else if response.lost_focus() {
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let text = text.trim();
            let path = match text.strip_prefix('~') {
                Some(rest) => crate::places::home_dir().join(rest.trim_start_matches('/')),
                None => app.dir.join(text),
            };
            actions.push(Action::Go(path));
        }
        app.path_edit = None;
    }
}

/// A round button that unfolds into a field.
fn search_control(app: &mut App, ui: &mut egui::Ui, width: f32, actions: &mut Vec<Action>) {
    if !app.search_open && !app.searching() {
        let tip = trf("Search ({})", &[&keys("Ctrl+F")]);
        if glyph_button(ui, Glyph::Search, &tip, true, false).clicked() {
            actions.push(Action::FocusSearch);
        }
        return;
    }
    // A pill like the view switcher, with the field inside and no focus ring.
    let p = Palette::of(ui.ctx().theme());
    let pill = Rect::from_center_size(ui.max_rect().center(), vec2(width, 30.0));
    ui.painter().rect(
        pill,
        15.0,
        p.field,
        Stroke::new(1.0, p.line),
        egui::StrokeKind::Inside,
    );
    icons::paint_glyph(
        ui,
        Glyph::Search,
        pill.left_center() + vec2(17.0, 0.0),
        p.muted,
    );
    // The field is as tall as the pill and centres its text vertically.
    let field = Rect::from_min_max(pill.min + vec2(34.0, 0.0), pill.max - vec2(12.0, 0.0));
    let response = ui.put(
        field,
        egui::TextEdit::singleline(&mut app.search.query)
            .hint_text(tr("Search"))
            .frame(egui::Frame::NONE)
            .align(egui::Align2::LEFT_CENTER)
            .margin(egui::Margin::symmetric(3, 0)),
    );
    if app.focus_search {
        response.request_focus();
        app.focus_search = false;
    } else if response.changed() {
        actions.push(Action::SearchChanged);
    }
    let escaped = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
    // Folds back into the button when left empty.
    if escaped || (response.lost_focus() && app.search.query.is_empty()) {
        actions.push(Action::CloseSearch);
    }
}

fn search_bar(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        ui.label(RichText::new(tr("Search:")).color(p.muted));
        let here = trf("“{}”", &[&app.art.special.label(&app.dir)]);
        let mut scopes = vec![(true, tr("Everywhere").to_string())];
        if Virtual::of(&app.dir).is_none() {
            scopes.push((false, here));
        }
        for (everywhere, label) in scopes {
            if ui
                .selectable_label(app.search.everywhere == everywhere, label)
                .clicked()
                && app.search.everywhere != everywhere
            {
                app.search.everywhere = everywhere;
                actions.push(Action::SearchChanged);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if glyph_button(ui, Glyph::Close, tr("Close search (Esc)"), true, false).clicked() {
                actions.push(Action::CloseSearch);
            }
            if let Some(search) = &app.search.running {
                let text = if !search.is_finished() {
                    ui.add(egui::Spinner::new().size(14.0));
                    trf("{} scanned", &[&search.scanned()])
                } else if search.is_truncated() {
                    tr("Showing the first 5000 results").to_string()
                } else {
                    match app.entries.len() {
                        1 => tr("1 result").to_string(),
                        n => trf("{} results", &[&n]),
                    }
                };
                ui.label(RichText::new(text).color(p.muted));
            }
        });
    });
}

/// The sort keys with their names.
pub const SORT_KEYS: [SortKey; 4] = [
    SortKey::Name,
    SortKey::Modified,
    SortKey::Size,
    SortKey::Kind,
];
