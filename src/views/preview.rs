//! Large previews: the column view's preview pane, the gallery and Quick Look.

use std::io::Read;

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontFamily, FontId, Rect, RichText, Sense, Vec2,
};

use crate::app::{Action, App};
use crate::files::{self, Category, Entry};
use crate::i18n::{tr, trf};
use crate::icons;
use crate::theme::{self, Palette};

/// Bytes of a text file that are shown.
const TEXT_LIMIT: u64 = 20_000;

/// The start of a text file, remembered for the last file asked for.
fn text_of(app: &App, entry: &Entry) -> Option<String> {
    let texty = matches!(
        Category::of(&entry.extension()),
        Category::Text | Category::Code
    ) || (!entry.is_dir && entry.extension().is_empty());
    if !texty {
        return None;
    }
    let mut cache = app.text_preview.borrow_mut();
    if cache.as_ref().map(|c| &c.0) != Some(&entry.path) {
        // Only regular files: opening a FIFO would block.
        let text = std::fs::metadata(&entry.path)
            .ok()
            .filter(|m| m.is_file())
            .and_then(|_| std::fs::File::open(&entry.path).ok())
            .and_then(|file| {
                let mut bytes = Vec::new();
                file.take(TEXT_LIMIT).read_to_end(&mut bytes).ok()?;
                // Binary files contain NUL bytes.
                (!bytes.contains(&0)).then(|| String::from_utf8_lossy(&bytes).into_owned())
            });
        *cache = Some((entry.path.clone(), text));
    }
    cache.as_ref()?.1.clone()
}

/// The picture, text or icon of `entry` inside `rect`.
fn content(app: &App, ui: &mut egui::Ui, rect: Rect, entry: &Entry) {
    let theme = ui.ctx().theme();
    let side = rect.width().min(rect.height());
    if let Some(texture) = app.art.thumbs.large(entry) {
        // Small pictures are not blown up.
        let size = texture.size_vec2();
        let fit = (rect.width() / size.x).min(rect.height() / size.y).min(1.0);
        let area = Rect::from_center_size(rect.center(), size * fit);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let radius = icons::picture_radius(area.size());
        let source = Some((texture.id(), uv));
        icons::paint_squircle(ui.painter(), area, radius, source, Color32::WHITE, 0.0);
    } else if let Some(text) = text_of(app, entry) {
        ui.painter()
            .rect_filled(rect, 6.0, ui.visuals().extreme_bg_color);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(10.0)), |ui| {
            egui::ScrollArea::both()
                .id_salt(("text", &entry.path))
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(text).monospace().size(11.0)).extend());
                });
        });
    } else {
        let icon = Rect::from_center_size(rect.center(), Vec2::splat(side.min(220.0)));
        icons::paint_entry(ui.painter(), &app.art, entry, icon, theme, false);
    }
}

/// "PNG image - 1.2 MB"
/// "PNG image - 1.2 MB"; for a folder with a known size, its size too.
fn summary(app: &App, entry: &Entry) -> String {
    if entry.is_dir {
        match app.sizes.get(&entry.path) {
            Some(bytes) => format!("{} - {}", entry.kind(), files::format_size(bytes)),
            None => entry.kind(),
        }
    } else {
        format!("{} - {}", entry.kind(), files::format_size(entry.size))
    }
}

fn centered(ui: &egui::Ui, at: egui::Pos2, width: f32, text: &str, font: FontId, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = ui.painter().layout_job(job);
    let origin = at - vec2(galley.size().x / 2.0, 0.0);
    ui.painter().galley(origin, galley, color);
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(theme::BOLD.into()))
}

/// Preview, name and an "Information" list, as in Finder: used by the column
/// view and the preview pane.
pub fn pane(app: &App, ui: &mut egui::Ui, rect: Rect, entry: &Entry) {
    let p = Palette::of(ui.ctx().theme());
    let inner = rect.shrink2(vec2(18.0, 16.0));
    // The picture leaves room for the list below it.
    let picture = Rect::from_min_size(
        inner.min,
        vec2(inner.width(), (inner.height() * 0.42).clamp(70.0, 250.0)),
    );
    content(app, ui, picture, entry);
    let x = inner.center().x;
    let mut y = picture.bottom() + 16.0;
    centered(
        ui,
        pos2(x, y),
        inner.width(),
        &entry.name,
        bold(14.5),
        p.text,
    );
    y += 22.0;
    centered(
        ui,
        pos2(x, y),
        inner.width(),
        &summary(app, entry),
        FontId::proportional(12.0),
        p.muted,
    );
    y += 28.0;

    // The list: a heading, then name and value on each line.
    ui.painter().text(
        pos2(inner.left(), y),
        Align2::LEFT_TOP,
        tr("Information"),
        bold(12.5),
        p.text,
    );
    y += 22.0;
    let extra = app.details.get(&entry.path);
    let mut rows: Vec<(&str, String)> = Vec::new();
    if let Ok(meta) = std::fs::symlink_metadata(&entry.path) {
        let when =
            |time: std::io::Result<std::time::SystemTime>| files::format_time(time.ok(), &app.zone);
        rows.push((tr("Created"), when(meta.created())));
        rows.push((tr("Modified"), when(meta.modified())));
        rows.push((tr("Last Opened"), when(meta.accessed())));
    }
    if let Some((w, h)) = extra.dimensions {
        rows.push((tr("Dimensions"), format!("{w} × {h}")));
    }
    if let Some(seconds) = extra.duration {
        rows.push((tr("Duration"), crate::details::format_duration(seconds)));
    }
    if let Some(pages) = extra.pages {
        rows.push((tr("Pages"), pages.to_string()));
    }
    if let Some(items) = extra.items {
        rows.push((tr("Items"), items.to_string()));
    }
    if let Some(parent) = entry.path.parent() {
        rows.push((tr("Where"), parent.to_string_lossy().into_owned()));
    }
    for (key, value) in rows {
        if y + 16.0 > rect.bottom() {
            break;
        }
        ui.painter().hline(
            inner.x_range(),
            y - 3.0,
            egui::Stroke::new(1.0, p.line.gamma_multiply(0.6)),
        );
        ui.painter().text(
            pos2(inner.left(), y),
            Align2::LEFT_TOP,
            key,
            FontId::proportional(12.0),
            p.muted,
        );
        // Long values (paths) are cut from the left, so the end stays visible.
        let galley = ui
            .painter()
            .layout_no_wrap(value.clone(), FontId::proportional(12.0), p.text);
        let room = inner.width() * 0.62;
        let shown = if galley.size().x > room {
            let keep = ((value.chars().count() as f32 * room / galley.size().x) as usize)
                .saturating_sub(1)
                .max(4);
            let tail: String = value
                .chars()
                .rev()
                .take(keep)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            format!("…{tail}")
        } else {
            value
        };
        ui.painter().text(
            pos2(inner.right(), y),
            Align2::RIGHT_TOP,
            shown,
            FontId::proportional(12.0),
            p.text,
        );
        y += 24.0;
    }
}

/// The preview pane at the side: the selected item, or the folder itself.
pub fn side(app: &App, ui: &mut egui::Ui) {
    let p = Palette::of(ui.ctx().theme());
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    if let Some(entry) = app.focused() {
        pane(app, ui, rect, entry);
        return;
    }
    let name = app.art.special.label(&app.dir);
    let x = rect.center().x;
    let width = rect.width() - 32.0;
    centered(
        ui,
        pos2(x, rect.top() + 90.0),
        width,
        &name,
        bold(15.0),
        p.text,
    );
    let count = trf("{} items", &[&app.visible.len()]);
    let small = FontId::proportional(12.0);
    centered(
        ui,
        pos2(x, rect.top() + 116.0),
        width,
        &count,
        small,
        p.muted,
    );
}

/// The gallery's big area: preview with a caption below it.
pub fn gallery(app: &App, ui: &mut egui::Ui, rect: Rect, entry: &Entry) {
    let p = Palette::of(ui.ctx().theme());
    let picture = Rect::from_min_max(rect.min + vec2(24.0, 16.0), rect.max - vec2(24.0, 56.0));
    content(app, ui, picture, entry);
    let x = rect.center().x;
    centered(
        ui,
        pos2(x, rect.bottom() - 44.0),
        rect.width() - 24.0,
        &entry.name,
        bold(13.5),
        p.text,
    );
    let line = format!(
        "{} - {}",
        summary(app, entry),
        files::format_time(entry.modified, &app.zone)
    );
    let small = FontId::proportional(11.5);
    centered(
        ui,
        pos2(x, rect.bottom() - 22.0),
        rect.width() - 24.0,
        &line,
        small,
        p.muted,
    );
}

/// A floating panel over the window; arrows keep moving the selection below.
pub fn quick_look(app: &App, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if !app.quick_look {
        return;
    }
    let Some(entry) = app.focused() else {
        return;
    };
    let p = Palette::of(ctx.theme());
    let screen = ctx.content_rect();
    let size = (screen.size() * 0.72).min(vec2(900.0, 640.0));
    egui::Area::new(egui::Id::unique("quick look"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .corner_radius(16)
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_width(size.x);
                    ui.horizontal(|ui| {
                        if ui.button(tr("Close")).clicked() {
                            actions.push(Action::QuickLook);
                        }
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(RichText::new(&entry.name).font(bold(14.0)))
                                .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(tr("Open")).clicked() {
                                actions.push(Action::QuickLook);
                                actions.push(Action::Open(entry.path.clone()));
                            }
                        });
                    });
                    ui.add_space(8.0);
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(size.x, size.y - 80.0), Sense::hover());
                    content(app, ui, rect, entry);
                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(summary(app, entry)).size(11.5).color(p.muted));
                    });
                });
        });
}
