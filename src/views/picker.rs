//! The bar at the bottom of the chooser window: the name when saving, the
//! filter, and the buttons.

use eframe::egui::{self, vec2, Align, Layout, Rect, RichText, Sense, Stroke};

use super::dialogs::{pill, Role};
use crate::app::{Action, App};
use crate::i18n::tr;
use crate::picker::stem_length;
use crate::theme::Palette;

pub fn bar(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let has_files = app.selection.iter().any(|path| !path.is_dir());
    let Some(picker) = app.picker.as_mut() else {
        return;
    };

    if picker.spec.save {
        ui.horizontal(|ui| {
            // The row is as tall as the field, so the label centres against it.
            ui.set_min_height(30.0);
            ui.label(RichText::new(tr("Name:")).color(p.muted));
            // The field's rectangle is allocated first, so that the row is as
            // tall as the field and the label is centred against it.
            let (pill_rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
            ui.painter().rect(
                pill_rect,
                15.0,
                p.field,
                Stroke::new(1.0, p.line),
                egui::StrokeKind::Inside,
            );
            let field = Rect::from_min_max(
                pill_rect.min + vec2(14.0, 0.0),
                pill_rect.max - vec2(14.0, 0.0),
            );
            let id = ui.make_persistent_id("chooser name");
            let mut output = egui::TextEdit::singleline(&mut picker.name)
                .id(id)
                .frame(egui::Frame::NONE)
                .align(egui::Align2::LEFT_CENTER)
                .margin(egui::Margin::symmetric(0, 0))
                .show(&mut ui.new_child(egui::UiBuilder::new().max_rect(field)));
            // The name is focused with everything before the extension selected.
            let first = !ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
            if first {
                ui.data_mut(|d| d.insert_temp(id, true));
                output.response.request_focus();
                output
                    .state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(stem_length(&picker.name)),
                    )));
                output.state.store(ui.ctx(), output.response.id);
            }
            if output.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                actions.push(Action::Accept);
            }
        });
        ui.add_space(8.0);
    }

    ui.horizontal(|ui| {
        // The filter: what kinds of files are listed.
        if picker.spec.filters.len() > 1 {
            let label = picker.spec.filters[picker.filter].0.clone();
            let button = ui.add(egui::Button::new(format!("{label}  ⌄")).corner_radius(15));
            egui::Popup::menu(&button).show(|ui| {
                ui.set_width(super::MENU_WIDTH);
                for (index, (name, _)) in picker.spec.filters.iter().enumerate() {
                    if super::menu_row(ui, picker.filter == index, true, name).clicked() {
                        picker.filter = index;
                        actions.push(Action::Reload);
                    }
                }
            });
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let ready = if picker.spec.save {
                !picker.name.trim().is_empty()
            } else {
                picker.spec.directory || has_files
            };
            let accept = picker.accept_label();
            if pill(ui, &accept, Role::Default, ready).clicked() {
                actions.push(Action::Accept);
            }
            if pill(ui, tr("Cancel"), Role::Cancel, true).clicked() {
                actions.push(Action::GiveUp);
            }
        });
    });
}
