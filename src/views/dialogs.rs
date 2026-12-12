//! Modal dialogs in the style of Apple's alerts: a symbol, a bold headline, a
//! short explanation and pill-shaped buttons, the main one on the right.
//! A destructive choice is red and never the default one.

use eframe::egui::{
    self, vec2, Align, Color32, FontFamily, FontId, Layout, Rect, RichText, Sense, Stroke,
};

use crate::app::{describe, Action, App, Dialog};
use crate::files::{format_size, format_time};
use crate::i18n::{tr, trf};
use crate::icons::{self, Symbol};
use crate::ops::batch::{self, Pattern};
use crate::ops::Conflict;
use crate::theme::{self, Palette};

/// Width of the content of a dialog; one with four buttons needs more.
const WIDTH: f32 = 340.0;
const WIDE: f32 = 540.0;
const ICON: f32 = 56.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    /// Dismisses without doing anything.
    Cancel,
    Normal,
    /// The preferred choice: filled with the accent colour, taken by Return.
    Default,
    /// Something that cannot be undone: red, and Return never takes it.
    Destructive,
}

/// A fully rounded button.
pub fn pill(ui: &mut egui::Ui, label: &str, role: Role, enabled: bool) -> egui::Response {
    pill_wide(ui, label, role, enabled, None)
}

/// A pill of a fixed width, or as wide as its text when `width` is `None`.
fn pill_wide(
    ui: &mut egui::Ui,
    label: &str,
    role: Role,
    enabled: bool,
    width: Option<f32>,
) -> egui::Response {
    let p = Palette::of(ui.ctx().theme());
    let bold = role == Role::Default || role == Role::Destructive;
    let font = if bold {
        FontId::new(13.5, FontFamily::Name(theme::BOLD.into()))
    } else {
        FontId::proportional(13.5)
    };
    let galley = ui.painter().layout_no_wrap(label.into(), font, p.text);
    let size = vec2(
        width.unwrap_or_else(|| (galley.size().x + 30.0).max(76.0)),
        30.0,
    );
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let hot = enabled && response.hovered();
    let (fill, text) = match role {
        Role::Default => (p.accent, Color32::WHITE),
        Role::Destructive => (Color32::from_rgb(255, 69, 58), Color32::WHITE),
        Role::Cancel | Role::Normal => (p.field, p.text),
    };
    let fill = if hot { lift(fill) } else { fill };
    let alpha = if enabled { 1.0 } else { 0.4 };
    ui.painter()
        .rect_filled(rect, rect.height() / 2.0, fill.gamma_multiply(alpha));
    if matches!(role, Role::Cancel | Role::Normal) {
        ui.painter().rect_stroke(
            rect,
            rect.height() / 2.0,
            Stroke::new(1.0, p.line),
            egui::StrokeKind::Inside,
        );
    }
    let font = if bold {
        FontId::new(13.5, FontFamily::Name(theme::BOLD.into()))
    } else {
        FontId::proportional(13.5)
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        text.gamma_multiply(alpha),
    );
    response
}

/// A little brighter, for hovering.
fn lift(color: Color32) -> Color32 {
    let mix = |c: u8| (f32::from(c) + (255.0 - f32::from(c)) * 0.16) as u8;
    Color32::from_rgb(mix(color.r()), mix(color.g()), mix(color.b()))
}

/// Symbol on the left, headline and text on the right, buttons below. Returns
/// the index of the button that was chosen. Return takes the default button.
fn alert(
    width: f32,
    ui: &mut egui::Ui,
    icon: impl FnOnce(&egui::Ui, Rect),
    title: &str,
    body: &str,
    extra: impl FnOnce(&mut egui::Ui),
    buttons: &[(&str, Role, bool)],
) -> Option<usize> {
    let p = Palette::of(ui.ctx().theme());
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(ICON, ICON), Sense::hover());
        icon(ui, rect);
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.set_width(width - ICON - 16.0);
            let font = FontId::new(15.0, FontFamily::Name(theme::BOLD.into()));
            ui.add(egui::Label::new(RichText::new(title).font(font)).wrap());
            if !body.is_empty() {
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new(body).size(12.5).color(p.muted)).wrap());
            }
            extra(ui);
        });
    });
    ui.add_space(18.0);
    let mut chosen = None;
    // All buttons are equally wide and together fill the row, as in Apple's
    // alerts.
    let gap = 8.0;
    let each = (width - gap * (buttons.len() as f32 - 1.0)) / buttons.len() as f32;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (index, (label, role, enabled)) in buttons.iter().enumerate() {
            if pill_wide(ui, label, *role, *enabled, Some(each)).clicked() {
                chosen = Some(index);
            }
        }
    });
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    if chosen.is_none() && enter {
        chosen = buttons
            .iter()
            .position(|(_, role, enabled)| *role == Role::Default && *enabled);
    }
    chosen
}

fn app_icon(ui: &egui::Ui, rect: Rect) {
    icons::paint_app_icon(ui, rect);
}

pub fn draw(app: &mut App, ctx: &egui::Context, actions: &mut Vec<Action>) {
    let Some(dialog) = &mut app.dialog else {
        return;
    };
    let p = Palette::of(ctx.theme());
    let frame = egui::Frame::new()
        .fill(p.sidebar)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(20)
        .inner_margin(egui::Margin::same(22))
        .shadow(egui::Shadow {
            offset: [0, 14],
            blur: 44,
            spread: 0,
            color: Color32::from_black_alpha(110),
        });
    let modal = egui::Modal::new(egui::Id::unique("dialog"))
        .backdrop_color(Color32::from_black_alpha(90))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(if matches!(dialog, Dialog::Conflict { .. }) {
                WIDE
            } else {
                WIDTH
            });
            // Fields are plain and rounded, without the blue focus ring.
            {
                let visuals = ui.visuals_mut();
                visuals.selection.stroke = Stroke::NONE;
                for widget in [
                    &mut visuals.widgets.inactive,
                    &mut visuals.widgets.hovered,
                    &mut visuals.widgets.active,
                ] {
                    widget.corner_radius = 10.into();
                }
            }
            match dialog {
                Dialog::Conflict { dest, names, .. } => {
                    let place = app.art.special.label(dest);
                    let title = match names.as_slice() {
                        [one] => trf("“{}” already exists in “{}”", &[one, &place]),
                        many => trf("{} items already exist in “{}”", &[&many.len(), &place]),
                    };
                    let listed = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                    let more = if names.len() > 3 { ", …" } else { "" };
                    let body = format!(
                        "{listed}{more}\n{}",
                        tr("Replaced items go to the Trash, so they can be restored.")
                    );
                    let buttons = [
                        (tr("Cancel"), Role::Cancel, true),
                        (tr("Skip"), Role::Normal, true),
                        (tr("Replace"), Role::Normal, true),
                        (tr("Keep Both"), Role::Default, true),
                    ];
                    match alert(WIDE, ui, app_icon, &title, &body, |_| {}, &buttons) {
                        Some(0) => actions.push(Action::CloseDialog),
                        Some(1) => actions.push(Action::Resolve(Conflict::Skip)),
                        Some(2) => actions.push(Action::Resolve(Conflict::Replace)),
                        Some(3) => actions.push(Action::Resolve(Conflict::KeepBoth)),
                        _ => {}
                    }
                }
                Dialog::ConfirmReplace(path) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let title = trf("“{}” already exists. Replace it?", &[&name]);
                    let body = tr("Saving here overwrites the file that is there.");
                    let buttons = [
                        (tr("Cancel"), Role::Cancel, true),
                        (tr("Replace"), Role::Destructive, true),
                    ];
                    match alert(WIDTH, ui, app_icon, &title, body, |_| {}, &buttons) {
                        Some(0) => actions.push(Action::CloseDialog),
                        Some(1) => actions.push(Action::ConfirmSave(path.clone())),
                        _ => {}
                    }
                }
                Dialog::ConfirmEmptyTrash => {
                    let buttons = [
                        (tr("Cancel"), Role::Cancel, true),
                        (tr("Empty Trash"), Role::Destructive, true),
                    ];
                    let icon =
                        |ui: &egui::Ui, rect| icons::paint_symbol(ui, Symbol::TrashFull, rect);
                    let body = tr("Everything in it is deleted for good.");
                    match alert(
                        WIDTH,
                        ui,
                        icon,
                        tr("Empty the Trash?"),
                        body,
                        |_| {},
                        &buttons,
                    ) {
                        Some(0) => actions.push(Action::CloseDialog),
                        Some(1) => actions.push(Action::EmptyTrash),
                        _ => {}
                    }
                }
                Dialog::ConfirmDelete(paths) => {
                    let title = trf("Delete {} permanently?", &[&describe(paths)]);
                    let buttons = [
                        (tr("Cancel"), Role::Cancel, true),
                        (tr("Delete"), Role::Destructive, true),
                    ];
                    let icon =
                        |ui: &egui::Ui, rect| icons::paint_symbol(ui, Symbol::TrashFull, rect);
                    let body = tr("This cannot be undone.");
                    match alert(WIDTH, ui, icon, &title, body, |_| {}, &buttons) {
                        Some(0) => actions.push(Action::CloseDialog),
                        Some(1) => actions.push(Action::Delete(paths.clone())),
                        _ => {}
                    }
                }
                Dialog::ChooseApplication { files, filter } => {
                    let title = trf("Open {} with", &[&describe(files)]);
                    let buttons = [(tr("Cancel"), Role::Cancel, true)];
                    let list = |ui: &mut egui::Ui| {
                        ui.add_space(8.0);
                        let field = ui.add(
                            egui::TextEdit::singleline(filter)
                                .hint_text(tr("Search"))
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(10, 6)),
                        );
                        if ui.memory(|m| m.focused().is_none()) {
                            field.request_focus();
                        }
                        ui.add_space(6.0);
                        let needle = filter.to_lowercase();
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for application in app
                                    .applications
                                    .iter()
                                    .filter(|a| a.listed && a.name.to_lowercase().contains(&needle))
                                {
                                    let button = egui::Button::new(&application.name)
                                        .frame_when_inactive(false);
                                    if ui.add_sized([ui.available_width(), 26.0], button).clicked()
                                    {
                                        actions.push(Action::OpenWith(application.clone()));
                                    }
                                }
                            });
                    };
                    if alert(WIDTH, ui, app_icon, &title, "", list, &buttons) == Some(0) {
                        actions.push(Action::CloseDialog);
                    }
                }
                Dialog::BatchRename { paths, pattern } => {
                    let names = batch::new_names(paths, pattern);
                    let conflict = batch::conflict(paths, &names);
                    let changes = paths
                        .iter()
                        .zip(&names)
                        .any(|(p, n)| p.file_name().is_none_or(|old| old != n.as_str()));
                    let ready = changes && conflict.is_none();
                    let title = trf("Rename {} Items", &[&paths.len()]);
                    let buttons = [
                        (tr("Cancel"), Role::Cancel, true),
                        (tr("Rename"), Role::Default, ready),
                    ];
                    let fields = |ui: &mut egui::Ui| {
                        ui.add_space(8.0);
                        batch_fields(ui, pattern);
                        ui.add_space(8.0);
                        for (path, name) in paths.iter().zip(&names).take(4) {
                            let old = path.file_name().unwrap_or_default().to_string_lossy();
                            let text = format!("{old}  →  {name}");
                            ui.add(
                                egui::Label::new(RichText::new(text).size(11.5).color(p.muted))
                                    .truncate(),
                            );
                        }
                        if paths.len() > 4 {
                            ui.label(RichText::new("…").color(p.muted));
                        }
                        if let Some(name) = &conflict {
                            let text = trf("Not possible: “{}” is invalid or taken", &[name]);
                            ui.colored_label(ui.visuals().error_fg_color, text);
                        }
                    };
                    match alert(WIDTH, ui, app_icon, &title, "", fields, &buttons) {
                        Some(0) => actions.push(Action::CloseDialog),
                        Some(1) => actions.push(Action::BatchRename {
                            paths: paths.clone(),
                            names: names.clone(),
                        }),
                        _ => {}
                    }
                }
                Dialog::Properties { entry, size } => {
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(52.0, 52.0), egui::Sense::hover());
                        icons::paint_entry(
                            ui.painter(),
                            &app.art,
                            entry,
                            rect,
                            ui.ctx().theme(),
                            false,
                        );
                        let font = FontId::new(15.0, FontFamily::Name(theme::BOLD.into()));
                        ui.add(egui::Label::new(RichText::new(&entry.name).font(font)).wrap());
                    });
                    ui.add_space(8.0);
                    let size_text = if entry.is_dir && !entry.is_symlink {
                        size.lock().map_or_else(
                            |_| "--".into(),
                            |s| {
                                let text =
                                    trf("{} in {} items", &[&format_size(s.bytes), &s.items]);
                                if s.done {
                                    text
                                } else {
                                    format!("{text} {}", tr("(counting…)"))
                                }
                            },
                        )
                    } else {
                        trf("{} ({} bytes)", &[&format_size(entry.size), &entry.size])
                    };
                    let mut rows = vec![
                        (tr("Kind"), entry.kind()),
                        (tr("Size"), size_text),
                        (
                            tr("Location"),
                            entry
                                .path
                                .parent()
                                .unwrap_or(&entry.path)
                                .to_string_lossy()
                                .into_owned(),
                        ),
                        (tr("Modified"), format_time(entry.modified, &app.zone)),
                    ];
                    if entry.is_symlink {
                        if let Ok(target) = std::fs::read_link(&entry.path) {
                            rows.push((tr("Points to"), target.to_string_lossy().into_owned()));
                        }
                    }
                    use std::os::unix::fs::PermissionsExt;
                    if let Ok(meta) = std::fs::metadata(&entry.path) {
                        rows.push((tr("Permissions"), permissions(meta.permissions().mode())));
                    }
                    egui::Grid::new("properties")
                        .num_columns(2)
                        .spacing(egui::vec2(14.0, 6.0))
                        .show(ui, |ui| {
                            for (key, value) in rows {
                                ui.label(RichText::new(key).color(p.muted));
                                ui.add(egui::Label::new(value).wrap().selectable(true));
                                ui.end_row();
                            }
                        });
                    ui.add_space(16.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill(ui, tr("Close"), Role::Default, true).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Enter))
                        {
                            actions.push(Action::CloseDialog);
                        }
                    });
                }
            }
        });
    if modal.should_close() {
        actions.push(Action::CloseDialog);
    }
}

/// One choice of a row of pills; the chosen one is filled.
fn segment(ui: &mut egui::Ui, chosen: bool, label: &str) -> bool {
    let role = if chosen { Role::Default } else { Role::Normal };
    pill(ui, label, role, true).clicked()
}

/// The mode switch and text fields of the batch rename dialog.
fn batch_fields(ui: &mut egui::Ui, pattern: &mut Pattern) {
    ui.horizontal(|ui| {
        let replace = matches!(pattern, Pattern::Replace { .. });
        if segment(ui, replace, tr("Replace Text")) && !replace {
            *pattern = Pattern::Replace {
                find: String::new(),
                with: String::new(),
            };
        }
        let add = matches!(pattern, Pattern::Add { .. });
        if segment(ui, add, tr("Add Text")) && !add {
            *pattern = Pattern::Add {
                text: String::new(),
                after: true,
            };
        }
        let number = matches!(pattern, Pattern::Number { .. });
        if segment(ui, number, tr("Number")) && !number {
            *pattern = Pattern::Number {
                base: tr("File").into(),
                start: 1,
            };
        }
    });
    ui.add_space(4.0);
    let field = |ui: &mut egui::Ui, label: &str, text: &mut String| {
        ui.label(label);
        ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY));
    };
    match pattern {
        Pattern::Replace { find, with } => {
            field(ui, tr("Find"), find);
            field(ui, tr("Replace with"), with);
        }
        Pattern::Add { text, after } => {
            field(ui, tr("Text"), text);
            ui.horizontal(|ui| {
                ui.radio_value(after, false, tr("Before the name"));
                ui.radio_value(after, true, tr("After the name"));
            });
        }
        Pattern::Number { base, start } => {
            field(ui, tr("Name"), base);
            ui.horizontal(|ui| {
                ui.label(tr("Start at"));
                ui.add(egui::DragValue::new(start));
            });
        }
    }
}

/// `rwxr-xr-x` form of the permission bits.
fn permissions(mode: u32) -> String {
    (0..9)
        .map(|i| {
            if mode & (0o400 >> i) != 0 {
                ['r', 'w', 'x'][i % 3]
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn permission_string() {
        assert_eq!(super::permissions(0o100754), "rwxr-xr--");
    }
}
