//! The tab bar, shown from the second tab on: equally wide tabs with a close
//! button on hover and a plus at the end.

use std::path::PathBuf;

use eframe::egui::{self, vec2, Align2, FontId, Rect, Sense};

use crate::app::{Action, App};
use crate::i18n::tr;
use crate::icons::{self, Glyph};
use crate::places::Virtual;
use crate::theme::Palette;

const HEIGHT: f32 = 26.0;
const PLUS: f32 = 30.0;

pub fn draw(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let width = (bar.width() - PLUS) / app.tabs.len() as f32;
    for (index, tab) in app.tabs.iter().enumerate() {
        let active = index == app.tab;
        let dir: &PathBuf = if active { &app.dir } else { &tab.dir };
        let rect = Rect::from_min_size(
            bar.min + vec2(index as f32 * width, 0.0),
            vec2(width - 2.0, HEIGHT),
        );
        let response = ui.interact(rect, ui.scope_id().with(("tab", index)), Sense::click());
        let hovered = ui.rect_contains_pointer(rect);
        if active || hovered {
            let fill = if active {
                p.hover
            } else {
                p.hover.gamma_multiply(0.5)
            };
            ui.painter().rect_filled(rect, 7.0, fill);
        }
        let name = match Virtual::of(dir) {
            Some(list) => list.label().to_string(),
            None => app.art.special.label(dir),
        };
        let text = rect.shrink2(vec2(24.0, 0.0));
        ui.painter()
            .with_clip_rect(text.intersect(ui.clip_rect()))
            .text(
                rect.center(),
                Align2::CENTER_CENTER,
                name,
                FontId::proportional(12.0),
                if active { p.text } else { p.muted },
            );

        let mut closed = false;
        if hovered {
            let at = rect.left_center() + vec2(14.0, 0.0);
            let button = Rect::from_center_size(at, vec2(18.0, 18.0));
            let close = ui.interact(button, response.id.with("close"), Sense::click());
            if close.hovered() {
                ui.painter().rect_filled(button, 5.0, p.field);
            }
            icons::paint_glyph(ui, Glyph::Close, at, p.muted);
            closed = close.on_hover_text(tr("Close Tab")).clicked();
        }
        if closed || response.middle_clicked() {
            actions.push(Action::CloseTab(index));
        } else if response.clicked() {
            actions.push(Action::SelectTab(index));
        }
        // Files dropped on a tab go into its folder.
        if let Some(sources) = response.dnd_release_payload::<Vec<PathBuf>>() {
            actions.push(Action::Drop {
                sources: sources.to_vec(),
                dest: dir.clone(),
            });
        }
    }
    let plus = Rect::from_min_max(bar.right_top() - vec2(PLUS - 2.0, 0.0), bar.max);
    let response = ui.interact(plus, ui.scope_id().with("new tab"), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(plus, 7.0, p.hover);
    }
    let stroke = egui::Stroke::new(1.4, p.icon);
    ui.painter().hline(
        plus.center().x - 5.0..=plus.center().x + 5.0,
        plus.center().y,
        stroke,
    );
    ui.painter().vline(
        plus.center().x,
        plus.center().y - 5.0..=plus.center().y + 5.0,
        stroke,
    );
    if response.on_hover_text(tr("New Tab")).clicked() {
        actions.push(Action::NewTab(app.dir.clone()));
    }
}
