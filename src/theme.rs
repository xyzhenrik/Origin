//! Colours, fonts and widget style.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke, Theme,
};

/// Font family for headings and section labels.
pub const BOLD: &str = "bold";

#[derive(Clone, Copy)]
pub struct Palette {
    pub window: Color32,
    pub sidebar: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// Toolbar symbols.
    pub icon: Color32,
    pub line: Color32,
    pub stripe: Color32,
    pub hover: Color32,
    pub field: Color32,
    pub accent: Color32,
    /// Fill of selected rows and name labels.
    pub selection: Color32,
    pub on_accent: Color32,
}

impl Palette {
    pub fn of(theme: Theme) -> Palette {
        let gray = Color32::from_gray;
        match theme {
            Theme::Dark => Palette {
                window: Color32::from_rgb(30, 30, 30),
                sidebar: Color32::from_rgb(40, 40, 42),
                text: gray(232),
                muted: gray(145),
                icon: gray(184),
                line: Color32::from_rgb(54, 54, 56),
                stripe: Color32::from_rgb(40, 40, 40),
                hover: Color32::from_rgb(58, 58, 61),
                field: Color32::from_rgb(48, 48, 50),
                accent: Color32::from_rgb(0, 145, 255),
                selection: Color32::from_rgb(0, 88, 208),
                on_accent: Color32::WHITE,
            },
            Theme::Light => Palette {
                window: Color32::WHITE,
                sidebar: Color32::from_rgb(236, 236, 238),
                text: gray(30),
                muted: gray(120),
                icon: gray(96),
                line: Color32::from_rgb(222, 222, 224),
                stripe: Color32::from_rgb(244, 245, 245),
                hover: Color32::from_rgb(220, 220, 223),
                field: Color32::from_rgb(240, 240, 242),
                accent: Color32::from_rgb(0, 136, 255),
                selection: Color32::from_rgb(0, 100, 225),
                on_accent: Color32::WHITE,
            },
        }
    }
}

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.options_mut(|options| {
        // A relaxed double click, and Ctrl +/- zooms the files, not the app.
        options.input_options.max_double_click_delay = 0.6;
        options.zoom_with_keyboard = false;
    });
    for theme in [Theme::Dark, Theme::Light] {
        let p = Palette::of(theme);
        ctx.style_mut_of(theme, |style| {
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
            style.spacing.menu_margin = egui::Margin::same(6);
            style.interaction.selectable_labels = false;
            let v = &mut style.visuals;
            v.panel_fill = p.window;
            v.window_fill = p.window;
            v.window_stroke = Stroke::new(1.0, p.line);
            v.window_corner_radius = CornerRadius::same(12);
            v.menu_corner_radius = CornerRadius::same(10);
            v.extreme_bg_color = p.field;
            v.override_text_color = Some(p.text);
            v.selection.bg_fill = p.accent.gamma_multiply(0.55);
            v.selection.stroke = Stroke::new(1.0, p.accent);
            // A slim neutral text cursor instead of the blue one.
            v.text_cursor.stroke = Stroke::new(1.3, p.text);
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
            v.widgets.inactive.weak_bg_fill = p.field;
            v.widgets.inactive.bg_fill = p.field;
            v.widgets.hovered.weak_bg_fill = p.hover;
            v.widgets.hovered.bg_fill = p.hover;
            v.widgets.hovered.bg_stroke = Stroke::NONE;
            for w in [
                &mut v.widgets.noninteractive,
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
                &mut v.widgets.open,
            ] {
                w.corner_radius = CornerRadius::same(6);
                w.expansion = 0.0;
            }
        });
    }
}

/// Uses the system's Inter (or Noto Sans) if present, egui's font otherwise.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    // (file, face index inside a .ttc collection)
    let regular = [
        ("/usr/share/fonts/inter/Inter.ttc", 0),
        ("/usr/share/fonts/noto/NotoSans-Regular.ttf", 0),
        ("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf", 0),
    ];
    let bold = [
        ("/usr/share/fonts/inter/Inter.ttc", 12),
        ("/usr/share/fonts/noto/NotoSans-SemiBold.ttf", 0),
        ("/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf", 0),
    ];
    let mut load = |name: &str, candidates: &[(&str, u32)]| -> bool {
        for &(file, index) in candidates {
            if let Ok(bytes) = std::fs::read(file) {
                let mut data = FontData::from_owned(bytes);
                data.index = index;
                fonts.font_data.insert(name.into(), data.into());
                return true;
            }
        }
        false
    };
    let has_regular = load("ui", &regular);
    let has_bold = load(BOLD, &bold);
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    if has_regular {
        proportional.insert(0, "ui".into());
    }
    let mut bold_family = proportional.clone();
    if has_bold {
        bold_family.insert(0, BOLD.into());
    }
    fonts
        .families
        .insert(FontFamily::Name(BOLD.into()), bold_family);
    ctx.set_fonts(fonts);
}
