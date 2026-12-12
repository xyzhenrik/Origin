//! All artwork: folders, file types, sidebar symbols and toolbar glyphs.
//! Every PNG is scaled down to the exact number of screen pixels it covers, so
//! icons stay sharp at any zoom level.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use eframe::egui::{
    self, pos2, vec2, Color32, Painter, Pos2, Rect, Shape, Stroke, TextureHandle, Theme,
};

use crate::files::{Category, Entry};
use crate::places::{FolderKind, SpecialFolders};
use crate::thumbs::Thumbs;

pub const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icons/folder_dark_256.png");

macro_rules! folder {
    ($name:literal) => {
        include_bytes!(concat!("../assets/icons/folders/", $name, "_256.png"))
    };
}
macro_rules! file {
    ($name:literal) => {
        include_bytes!(concat!("../assets/icons/files/", $name, "_256.png"))
    };
}
/// Language logos on the file sheet (`assets/icons/build_logos.py`).
macro_rules! lang {
    ($name:literal) => {
        include_bytes!(concat!("../assets/icons/lang/", $name, "_256.png"))
    };
}
macro_rules! system {
    ($name:literal) => {
        include_bytes!(concat!("../assets/icons/system/", $name, "_256.png"))
    };
}
macro_rules! glyph {
    ($name:literal) => {
        include_bytes!(concat!("../assets/icons/glyphs/", $name, ".png"))
    };
}
macro_rules! window {
    ($name:literal) => {
        include_bytes!(concat!("../assets/icons/window/", $name, ".png"))
    };
}

type Cache = HashMap<(usize, u32), TextureHandle>;

thread_local! {
    /// Scaled textures by source image and pixel size (UI thread only).
    static CACHE: RefCell<Cache> = RefCell::default();
}

/// Paints an embedded PNG into `rect`, scaled with a good filter first.
fn paint_png(painter: &Painter, png: &'static [u8], rect: Rect, tint: Color32) {
    let ctx = painter.ctx();
    let pixels = (rect.width() * ctx.pixels_per_point())
        .round()
        .clamp(8.0, 256.0) as u32;
    let texture = CACHE.with_borrow_mut(|cache| {
        if cache.len() > 600 {
            cache.clear();
        }
        cache
            .entry((png.as_ptr() as usize, pixels))
            .or_insert_with(|| {
                let source = image::load_from_memory(png).expect("embedded icon is a PNG");
                let scaled = if source.width() > pixels {
                    source.resize_exact(pixels, pixels, image::imageops::FilterType::Lanczos3)
                } else {
                    source
                };
                let rgba = scaled.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                ctx.load_texture("icon", image, egui::TextureOptions::LINEAR)
            })
            .clone()
    });
    // Whole pixels keep edges crisp.
    let scale = ctx.pixels_per_point();
    let min = pos2(
        (rect.min.x * scale).round() / scale,
        (rect.min.y * scale).round() / scale,
    );
    let rect = Rect::from_min_size(min, rect.size());
    painter.image(texture.id(), rect, full_uv(), tint);
}

fn full_uv() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

fn folder_art(kind: FolderKind, theme: Theme) -> &'static [u8] {
    match kind {
        FolderKind::Plain if theme == Theme::Light => folder!("plain_light"),
        FolderKind::Plain => folder!("plain_dark"),
        FolderKind::Home => folder!("home"),
        FolderKind::Desktop => folder!("desktop"),
        FolderKind::Documents => folder!("documents"),
        FolderKind::Downloads => folder!("downloads"),
        FolderKind::Pictures => folder!("pictures"),
        FolderKind::Music => folder!("music"),
        FolderKind::Videos => folder!("videos"),
        FolderKind::Public => folder!("public"),
        FolderKind::Templates => folder!("templates"),
        FolderKind::Applications => folder!("applications"),
    }
}

fn file_art(ext: &str) -> &'static [u8] {
    match ext {
        "py" | "pyw" | "pyc" | "ipynb" => lang!("python"),
        "rs" => lang!("rust"),
        "java" | "class" => lang!("java"),
        "jar" | "war" => lang!("jar"),
        "js" | "mjs" | "cjs" => lang!("javascript"),
        "ts" => lang!("typescript"),
        "jsx" | "tsx" => lang!("react"),
        "c" | "h" => lang!("c"),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => lang!("cpp"),
        "cs" => lang!("csharp"),
        "go" => lang!("go"),
        "lua" | "luau" => lang!("lua"),
        "sh" | "bash" | "zsh" | "fish" => file!("shell"),
        "ps1" | "bat" | "cmd" => lang!("powershell"),
        "html" | "htm" => file!("html"),
        "css" | "scss" | "sass" | "less" => lang!("css"),
        "json" | "jsonc" | "json5" => file!("json"),
        "yaml" | "yml" => file!("yaml"),
        "toml" => file!("toml"),
        "xml" | "plist" | "ui" => file!("xml"),
        "md" | "markdown" => file!("markdown"),
        "php" => lang!("php"),
        "rb" => lang!("ruby"),
        "swift" => lang!("swift"),
        "kt" | "kts" => lang!("kotlin"),
        "sql" => file!("sql"),
        "zig" => lang!("zig"),
        "ini" | "conf" | "cfg" | "properties" | "env" | "desktop" | "service" => file!("config"),
        "log" => file!("log"),
        "lock" => file!("lockfile"),
        "deb" | "rpm" | "flatpak" | "flatpakref" | "snap" | "pkg" => file!("package"),
        "appimage" => file!("appimage"),
        "apk" | "aab" => file!("android"),
        "torrent" => file!("torrent"),
        "db" | "sqlite" | "sqlite3" => file!("database"),
        "pem" | "crt" | "cer" | "key" | "p12" | "pfx" | "asc" | "gpg" => file!("certificate"),
        "srt" | "vtt" | "ass" | "sub" => file!("subtitle"),
        "epub" | "mobi" | "azw3" => file!("ebook"),
        "svg" | "ai" | "eps" => file!("vector"),
        "psd" | "xcf" | "kra" => file!("design"),
        "obj" | "stl" | "fbx" | "gltf" | "glb" | "blend" | "3mf" => file!("model3d"),
        "zip" => file!("archive_zip"),
        "iso" | "img" | "dmg" => file!("disk_image"),
        "xls" | "xlsx" | "ods" | "csv" => file!("spreadsheet"),
        "ppt" | "pptx" | "odp" => file!("presentation"),
        "doc" | "docx" | "odt" | "rtf" => file!("word"),
        "ttf" | "otf" | "ttc" | "woff" | "woff2" => file!("font"),
        "exe" | "msi" | "run" => file!("executable"),
        _ => match Category::of(ext) {
            Category::Image => file!("image"),
            Category::Video => file!("video"),
            Category::Audio => file!("audio"),
            Category::Archive => file!("archive"),
            Category::Code => file!("code"),
            Category::Text => file!("text"),
            Category::Pdf => file!("pdf"),
            Category::Other => file!("document"),
        },
    }
}

/// What is needed to draw the icon of a file or folder.
pub struct Art {
    pub special: SpecialFolders,
    pub thumbs: Thumbs,
}

impl Art {
    pub fn load(ctx: &egui::Context) -> Art {
        Art {
            special: SpecialFolders::load(),
            thumbs: Thumbs::new(ctx),
        }
    }

    /// The folder icon of a place, as in the sidebar.
    pub fn paint_place(&self, ui: &egui::Ui, path: &Path, rect: Rect) {
        let art = folder_art(self.special.kind(path), ui.ctx().theme());
        paint_png(ui.painter(), art, rect, Color32::WHITE);
    }
}

/// Icon of an entry inside the square `rect`: folder artwork, with pictures on
/// folders that contain some, a preview for images, videos and PDFs, or the
/// icon of the file type.
pub fn paint_entry(
    painter: &Painter,
    art: &Art,
    entry: &Entry,
    rect: Rect,
    theme: Theme,
    faded: bool,
) {
    let faded = faded || entry.is_hidden();
    let tint = if faded {
        Color32::from_white_alpha(120)
    } else {
        Color32::WHITE
    };
    if entry.is_dir {
        let kind = art.special.kind(&entry.path);
        paint_png(painter, folder_art(kind, theme), rect, tint);
        if rect.width() >= 40.0 {
            paint_folder_pictures(painter, &art.thumbs.get(entry), rect, tint);
        }
    } else if let Some(preview) = art.thumbs.get(entry).first() {
        paint_preview(painter, preview, rect, tint);
    } else {
        // Some files are known by their whole name.
        let art: &'static [u8] = match entry.name.as_str() {
            "Dockerfile" | "Containerfile" => lang!("docker"),
            ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitconfig" => lang!("git"),
            _ => file_art(&entry.extension()),
        };
        paint_png(painter, art, rect, tint);
    }
    if entry.is_symlink {
        // Small arrow badge in the lower left corner.
        let s = rect.width() * 0.34;
        let badge = Rect::from_min_size(pos2(rect.left(), rect.bottom() - s), vec2(s, s));
        painter.rect_filled(badge, s * 0.25, Color32::WHITE);
        let stroke = Stroke::new((s * 0.12).max(1.0), Color32::from_gray(40));
        let a = badge.min + vec2(s * 0.28, s * 0.72);
        let b = badge.min + vec2(s * 0.72, s * 0.28);
        painter.line_segment([a, b], stroke);
        painter.line_segment([b, b + vec2(-s * 0.32, 0.0)], stroke);
        painter.line_segment([b, b + vec2(0.0, s * 0.32)], stroke);
    }
}

/// Outline of a squircle, the continuous corner Apple uses: points with their
/// outward directions, clockwise around `half`-sized rectangle at the origin.
fn squircle_outline(half: egui::Vec2, radius: f32) -> Vec<(egui::Vec2, egui::Vec2)> {
    const STEPS: usize = 12;
    // A superellipse corner needs more length than a circle of the same look.
    let extent = (radius * 1.45).min(half.x).min(half.y);
    let mut points = Vec::with_capacity(4 * (STEPS + 1));
    // Bottom right, bottom left, top left, top right (y points down).
    for (quarter, sign) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .into_iter()
        .enumerate()
        .map(|(q, (x, y))| (q, vec2(x, y)))
    {
        for step in 0..=STEPS {
            let mut t = step as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
            if quarter % 2 == 1 {
                t = std::f32::consts::FRAC_PI_2 - t;
            }
            let (sin, cos) = (t.sin().max(0.0), t.cos().max(0.0));
            let corner = vec2(cos.sqrt(), sin.sqrt());
            let at = (half - egui::Vec2::splat(extent) + corner * extent) * sign;
            // Gradient of x^4 + y^4.
            let normal = (vec2(corner.x.powi(3), corner.y.powi(3)) * sign).normalized();
            points.push((at, normal));
        }
    }
    points
}

/// A smooth-edged squircle, filled with a colour or a part of a texture, and
/// optionally rotated about its centre.
pub fn paint_squircle(
    painter: &Painter,
    rect: Rect,
    radius: f32,
    texture: Option<(egui::TextureId, Rect)>,
    color: Color32,
    angle: f32,
) {
    let (id, uv) = texture.unwrap_or((
        egui::TextureId::default(),
        Rect::from_min_max(egui::epaint::WHITE_UV, egui::epaint::WHITE_UV),
    ));
    let center = rect.center();
    let half = rect.size() / 2.0;
    let rotate = egui::emath::Rot2::from_angle(angle);
    let feather = 0.5 / painter.ctx().pixels_per_point();
    let outline = squircle_outline(half, radius);
    let count = outline.len() as u32;

    let mut mesh = egui::Mesh::with_texture(id);
    let mut vertex = |local: egui::Vec2, color: Color32| {
        let relative = (local + half) / rect.size();
        mesh.vertices.push(egui::epaint::Vertex {
            pos: center + rotate * local,
            uv: uv.lerp_inside(relative.clamp(egui::Vec2::ZERO, egui::Vec2::splat(1.0))),
            color,
        });
    };
    vertex(egui::Vec2::ZERO, color);
    // The inner ring is opaque, the outer one transparent: a soft edge.
    for &(at, normal) in &outline {
        vertex(at - normal * feather, color);
    }
    for &(at, normal) in &outline {
        vertex(at + normal * feather, Color32::TRANSPARENT);
    }
    for i in 0..count {
        let next = (i + 1) % count;
        let (inner, inner_next) = (1 + i, 1 + next);
        let (outer, outer_next) = (inner + count, inner_next + count);
        mesh.indices.extend([0, inner, inner_next]);
        mesh.indices.extend([inner, outer, outer_next]);
        mesh.indices.extend([inner, outer_next, inner_next]);
    }
    painter.add(Shape::mesh(mesh));
}

/// Corner radius of a picture of this size.
pub fn picture_radius(size: egui::Vec2) -> f32 {
    (size.min_elem() * 0.12).clamp(2.0, 18.0)
}

/// A picture fitted into `rect` with its aspect ratio. No frame or backing, so
/// transparent areas stay transparent.
pub fn paint_preview(painter: &Painter, texture: &TextureHandle, rect: Rect, tint: Color32) {
    let size = texture.size_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let picture = Rect::from_center_size(rect.center(), size * scale);
    let radius = picture_radius(picture.size());
    let source = Some((texture.id(), full_uv()));
    paint_squircle(painter, picture, radius, source, tint, 0.0);
}

/// Up to four tilted snapshots on the front of a folder.
fn paint_folder_pictures(painter: &Painter, pictures: &[TextureHandle], rect: Rect, tint: Color32) {
    // (x, y) of the centre, edge length and tilt, relative to the folder.
    let layout: &[(f32, f32, f32, f32)] = match pictures.len() {
        0 => return,
        1 => &[(0.50, 0.575, 0.46, -0.06)],
        2 => &[(0.37, 0.57, 0.38, -0.12), (0.63, 0.59, 0.38, 0.10)],
        3 => &[
            (0.31, 0.49, 0.32, -0.12),
            (0.69, 0.50, 0.32, 0.10),
            (0.50, 0.66, 0.34, -0.03),
        ],
        _ => &[
            (0.33, 0.47, 0.30, -0.10),
            (0.67, 0.47, 0.30, 0.08),
            (0.34, 0.69, 0.30, 0.07),
            (0.66, 0.69, 0.30, -0.08),
        ],
    };
    for (texture, &(x, y, edge, tilt)) in pictures.iter().zip(layout) {
        let center = rect.min + vec2(x, y) * rect.size();
        let size = texture.size_vec2();
        let edge = edge * rect.width();
        // Snapshots keep their shape, within limits.
        let aspect = (size.x / size.y).clamp(0.75, 1.35);
        let half = vec2(edge * aspect.sqrt(), edge / aspect.sqrt()) / 2.0;
        // Crop the middle of the picture to that shape.
        let source = size.x / size.y;
        let uv_half = if source > aspect {
            vec2(aspect / source, 1.0) / 2.0
        } else {
            vec2(1.0, source / aspect) / 2.0
        };
        let uv = Rect::from_center_size(pos2(0.5, 0.5), uv_half * 2.0);
        let border = (rect.width() * 0.02).max(1.5);
        let card = |extra: f32, color: Color32, source| {
            let half = half + egui::Vec2::splat(extra);
            let area = Rect::from_center_size(center, half * 2.0);
            let radius = picture_radius(half * 2.0) * 1.2;
            paint_squircle(painter, area, radius, source, color, tilt);
        };
        card(border * 1.7, Color32::from_black_alpha(55), None);
        card(border, tint, None);
        card(0.0, tint, Some((texture.id(), uv)));
    }
}

/// The Origin icon, as the symbol of alerts.
pub fn paint_app_icon(ui: &egui::Ui, rect: Rect) {
    paint_png(ui.painter(), APP_ICON_PNG, rect, Color32::WHITE);
}

/// Colourful sidebar symbols.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol {
    TrashEmpty,
    TrashFull,
    Drive,
    DriveLocked,
    DriveRemovable,
    Network,
    RecentFiles,
    RecentPlaces,
}

pub fn paint_symbol(ui: &egui::Ui, symbol: Symbol, rect: Rect) {
    let art: &'static [u8] = match symbol {
        Symbol::TrashEmpty => system!("trash_empty"),
        Symbol::TrashFull => system!("trash_full"),
        Symbol::Drive => system!("drive"),
        Symbol::DriveLocked => system!("drive_locked"),
        Symbol::DriveRemovable => system!("drive_removable"),
        Symbol::Network => system!("network"),
        Symbol::RecentFiles => system!("recent_files"),
        Symbol::RecentPlaces => system!("recent_places"),
    };
    // The drawings leave a margin, so they get a little more room.
    paint_png(ui.painter(), art, rect.expand(1.0), Color32::WHITE);
}

/// Monochrome line icons, tinted when drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Back,
    Forward,
    Grid,
    List,
    Columns,
    Gallery,
    Search,
    Close,
    Eject,
    ChevronRight,
}

pub fn paint_glyph(ui: &egui::Ui, glyph: Glyph, center: Pos2, color: Color32) {
    let (art, size): (&'static [u8], f32) = match glyph {
        Glyph::Back => (glyph!("back"), 18.0),
        Glyph::Forward => (glyph!("forward"), 18.0),
        Glyph::Grid => (glyph!("view_icons"), 18.0),
        Glyph::List => (glyph!("view_list"), 18.0),
        Glyph::Columns => (glyph!("view_columns"), 18.0),
        Glyph::Gallery => (glyph!("view_gallery"), 18.0),
        Glyph::Search => (glyph!("search"), 18.0),
        Glyph::Close => (glyph!("close"), 19.0),
        Glyph::Eject => (glyph!("eject"), 15.0),
        Glyph::ChevronRight => (glyph!("chevron_right"), 13.0),
    };
    let rect = Rect::from_center_size(center, egui::Vec2::splat(size));
    paint_png(ui.painter(), art, rect, color);
}

/// Symbols inside the window buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowGlyph {
    Close,
    Minimize,
    Zoom,
    Restore,
}

pub fn paint_window_glyph(
    ui: &egui::Ui,
    glyph: WindowGlyph,
    center: Pos2,
    size: f32,
    color: Color32,
) {
    let art: &'static [u8] = match glyph {
        WindowGlyph::Close => window!("window-close"),
        WindowGlyph::Minimize => window!("window-minimize"),
        WindowGlyph::Zoom => window!("zoom-arrows"),
        WindowGlyph::Restore => window!("restore-arrows"),
    };
    // An even number of pixels, so that the symbol is centred exactly.
    let scale = ui.ctx().pixels_per_point();
    let even = (size * scale / 2.0).round() * 2.0 / scale;
    let rect = Rect::from_center_size(center, egui::Vec2::splat(even));
    paint_png(ui.painter(), art, rect, color);
}
