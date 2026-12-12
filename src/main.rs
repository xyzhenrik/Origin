//! Origin - a fast native Linux file manager.

mod app;
mod apps;
mod details;
mod dnd;
mod drives;
mod filemanager;
mod files;
mod i18n;
mod icons;
mod listings;
mod ops;
mod picker;
mod places;
mod portal;
mod prof;
mod search;
mod sizes;
mod system;
mod theme;
mod thumbs;
mod views;

use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `origin --portal-service`: the invisible file chooser service.
    if args.first().is_some_and(|a| a == "--portal-service") {
        std::process::exit(portal::serve());
    }
    // `origin --pick open|save …`: the chooser window.
    let spec = args
        .first()
        .filter(|a| *a == "--pick")
        .map(|_| portal::Spec::from_args(&args[1..]));

    // `origin [folder]`: open the given folder, otherwise the home folder.
    let start = match &spec {
        Some(spec) => picker::start_folder(spec),
        None => std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .and_then(|p| std::path::absolute(p).ok())
            .filter(|p| p.is_dir())
            .unwrap_or_else(places::home_dir),
    };
    let title = spec
        .as_ref()
        .map_or("Origin".to_string(), |s| s.title.clone());

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(title)
        // Must match the .desktop file name so the compositor finds the icon.
        .with_app_id("origin")
        .with_inner_size([1100.0, 720.0])
        .with_min_inner_size([820.0, 440.0])
        // Origin draws its own window buttons and rounded corners.
        .with_decorations(false)
        .with_transparent(true);
    if spec.is_some() {
        // A chooser must not hide behind the window that asked for it.
        viewport = viewport
            .with_always_on_top()
            .with_inner_size([980.0, 660.0]);
    }
    if let Ok(icon) = eframe::icon_data::from_png_bytes(icons::APP_ICON_PNG) {
        viewport = viewport.with_icon(icon);
    }

    eframe::run_native(
        "Origin",
        eframe::NativeOptions {
            viewport,
            wgpu_options: render_setup(),
            ..Default::default()
        },
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, start, spec)))),
    )
}

/// Rendering setup. The usual vsync mode (`Fifo`) ran at about 19 frames per
/// second with Vulkan on an NVIDIA GPU under Wayland, however little was drawn.
/// `AutoNoVsync` picks the best mode the driver supports (mailbox or immediate)
/// and the window system still shows whole frames, so nothing tears.
/// `ORIGIN_PRESENT=fifo` brings the old mode back.
fn render_setup() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{wgpu::PresentMode, WgpuConfiguration};
    let mut config = WgpuConfiguration::default();
    config.surface.present_mode = match std::env::var("ORIGIN_PRESENT").as_deref() {
        Ok("fifo") => PresentMode::Fifo,
        _ => PresentMode::AutoNoVsync,
    };
    config
}
