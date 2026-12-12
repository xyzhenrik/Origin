//! Running jobs, the path bar, and the status line with messages and the
//! icon size slider.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use eframe::egui::{self, vec2, Align, Align2, FontId, Layout, Rect, RichText, Sense};

use super::glyph_button;
use crate::app::{Action, App};
use crate::files::format_size;
use crate::i18n::{tr, trf};
use crate::icons::{self, Glyph};
use crate::theme::Palette;

pub fn draw(app: &mut App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    for job in &app.jobs {
        job_row(job, ui);
    }
    path_bar(app, ui, actions);
    status_line(app, ui);
}

/// What one running job says: a bar, how far it is, and how long it takes.
fn job_row(job: &crate::app::Job, ui: &mut egui::Ui) {
    let p = Palette::of(ui.ctx().theme());
    let progress = &job.progress;
    let done = progress.done.load(Ordering::Relaxed);
    let (bytes, total_bytes) = (
        progress.bytes.load(Ordering::Relaxed),
        progress.total_bytes.load(Ordering::Relaxed),
    );
    let total_files = progress.total_files.load(Ordering::Relaxed);
    // Bytes tell more than files, when the operation knows them.
    let (fraction, text) = if total_bytes > 0 {
        (
            bytes as f32 / total_bytes as f32,
            trf(
                "{} of {}",
                &[&format_size(bytes), &format_size(total_bytes)],
            ),
        )
    } else if total_files > 0 {
        (
            done as f32 / total_files as f32,
            trf("{} of {} files", &[&done, &total_files]),
        )
    } else {
        (0.0, trf("{} files done", &[&done]))
    };
    let fraction = fraction.clamp(0.0, 1.0);
    let elapsed = job.started.elapsed().as_secs_f32();
    let left = (elapsed > 1.5 && fraction > 0.02 && fraction < 1.0)
        .then(|| elapsed * (1.0 - fraction) / fraction);
    let mut line = format!("{} - {text}", job.label);
    if let Some(left) = left {
        line = format!("{line} - {}", remaining(left));
    }
    ui.horizontal(|ui| {
        ui.set_height(24.0);
        ui.label(RichText::new(line).size(12.5));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if glyph_button(ui, Glyph::Close, tr("Cancel"), true, false).clicked() {
                progress.cancel.store(true, Ordering::Relaxed);
            }
            let bar = egui::ProgressBar::new(fraction)
                .desired_width(ui.available_width().min(220.0))
                .desired_height(6.0)
                .fill(p.accent);
            if fraction > 0.0 {
                ui.add(bar);
            } else {
                ui.add(egui::Spinner::new().size(14.0));
            }
        });
    });
}

/// "about 40 seconds", "about 3 minutes".
fn remaining(seconds: f32) -> String {
    let seconds = seconds.round() as u64;
    if seconds < 60 {
        trf("about {} seconds left", &[&seconds.max(1)])
    } else {
        trf("about {} minutes left", &[&seconds.div_ceil(60)])
    }
}

/// The folders leading to the current one, or to the selected item.
fn path_bar(app: &App, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx().theme());
    let target = app
        .focused()
        .map(|e| e.path.clone())
        .unwrap_or_else(|| app.dir.clone());
    // Lists such as recent files only have a path once something is selected.
    if !target.is_absolute() {
        ui.allocate_exact_size(vec2(1.0, 28.0), Sense::hover());
        return;
    }
    let home = crate::places::home_dir();
    let trash = crate::ops::trash_files_dir();
    // The trash is a place of its own, not four folders deep.
    let root: &Path = if target.starts_with(&trash) {
        &trash
    } else if target.starts_with(&home) {
        &home
    } else {
        Path::new("/")
    };
    let mut parts: Vec<&Path> = target.ancestors().take_while(|a| *a != root).collect();
    parts.push(root);
    parts.reverse();

    let font = FontId::proportional(14.0);
    let name = |path: &Path| app.art.special.label(path);
    let galleys: Vec<_> = parts
        .iter()
        .map(|part| {
            ui.painter()
                .layout_no_wrap(name(part), font.clone(), p.muted)
        })
        .collect();
    // Icon, name and chevron of each step; drop leading ones until it fits.
    let width = |i: usize| galleys[i].size().x + 48.0;
    let mut first = 0;
    while first + 1 < parts.len()
        && (first..parts.len()).map(width).sum::<f32>() > ui.available_width()
    {
        first += 1;
    }

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for i in first..parts.len() {
            if i > first {
                let (rect, _) = ui.allocate_exact_size(vec2(18.0, 28.0), Sense::hover());
                icons::paint_glyph(ui, Glyph::ChevronRight, rect.center(), p.muted);
            }
            let size = vec2(galleys[i].size().x + 33.0, 28.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(rect, 5.0, p.hover);
            }
            let is_dir = parts[i].is_dir();
            let icon =
                Rect::from_center_size(rect.left_center() + vec2(14.0, 0.0), vec2(19.0, 19.0));
            if is_dir {
                app.art.paint_place(ui, parts[i], icon);
            } else if let Some(entry) = app.focused() {
                icons::paint_entry(ui.painter(), &app.art, entry, icon, ui.ctx().theme(), false);
            }
            ui.painter().text(
                rect.left_center() + vec2(28.0, 0.0),
                Align2::LEFT_CENTER,
                name(parts[i]),
                font.clone(),
                p.muted,
            );
            if response.clicked() && is_dir {
                actions.push(Action::Go(parts[i].to_path_buf()));
            }
            if let Some(sources) = response.dnd_release_payload::<Vec<PathBuf>>() {
                if is_dir {
                    actions.push(Action::Drop {
                        sources: sources.to_vec(),
                        dest: parts[i].to_path_buf(),
                    });
                }
            }
            response.context_menu(|ui| {
                if ui.button(tr("Copy Path")).clicked() {
                    actions.push(Action::CopyPath(parts[i].to_path_buf()));
                }
            });
        }
    });
}

/// "12 items, 245.3 GB available", centred as in Finder.
fn status_line(app: &mut App, ui: &mut egui::Ui) {
    let p = Palette::of(ui.ctx().theme());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());

    // Errors stay until dismissed; hints fade out.
    if app
        .message
        .as_ref()
        .is_some_and(|m| !m.error && m.since.elapsed() > Duration::from_secs(5))
    {
        app.message = None;
    }
    if let Some(message) = &app.message {
        let color = if message.error {
            ui.visuals().error_fg_color
        } else {
            p.text
        };
        let text = message.text.clone();
        ui.painter().with_clip_rect(rect).text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(12.5),
            color,
        );
        let response = ui.interact(rect, ui.scope_id().with("message"), Sense::click());
        if response.clicked() {
            app.message = None;
        }
    } else {
        let count = app.visible.len();
        let selected = app
            .visible
            .iter()
            .filter(|&&i| app.selection.contains(&app.entries[i].path))
            .count();
        let mut text = match (selected, count) {
            (0, 1) => tr("1 item").to_string(),
            (0, n) => trf("{} items", &[&n]),
            (s, n) => trf("{} of {} selected", &[&s, &n]),
        };
        if let Some(free) = app.free_space {
            let free = trf("{} available", &[&format_size(free)]);
            text = format!("{text}, {free}");
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(12.5),
            p.muted,
        );
    }
}
