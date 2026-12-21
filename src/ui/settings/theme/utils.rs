use super::constants::*;
use eframe::egui::{self, Color32, FontDefinitions, FontFamily, Stroke, Style, TextStyle};

#[cfg(target_os = "macos")]
pub(super) fn mac_accent() -> Option<Color32> {
    use objc2_app_kit::{NSColor, NSColorSpace};
    let color =
        NSColor::controlAccentColor().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    Some(
        egui::Rgba::from_rgb(
            color.redComponent() as f32,
            color.greenComponent() as f32,
            color.blueComponent() as f32,
        )
        .into(),
    )
}

#[cfg(windows)]
pub(super) fn windows_accent() -> Option<Color32> {
    let mut color = 0u32;
    let mut opaque = 0;
    let status = unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmGetColorizationColor(&mut color, &mut opaque)
    };
    let [_, r, g, b] = color.to_be_bytes();
    (status == 0).then(|| Color32::from_rgb(r, g, b))
}

#[cfg(target_os = "linux")]
pub(super) fn linux_preferences() -> ([std::path::PathBuf; 2], Option<Color32>) {
    use gtk::prelude::*;
    let (font, accent) = if gtk::init().is_ok() {
        let font = gtk::Settings::default().and_then(|s| s.gtk_font_name());
        let style = gtk::Label::new(None).style_context();
        let color = style
            .lookup_color("accent_bg_color")
            .or_else(|| style.lookup_color("theme_selected_bg_color"));
        (
            font,
            color.map(|c| {
                Color32::from(egui::Rgba::from_rgb(
                    c.red() as f32,
                    c.green() as f32,
                    c.blue() as f32,
                ))
            }),
        )
    } else {
        (None, None)
    };
    let family = font
        .as_deref()
        .and_then(|s| s.rsplit_once(' '))
        .map_or("sans-serif", |(name, _)| name);
    ([family, "monospace"].map(resolve_font), accent)
}

#[cfg(target_os = "linux")]
fn resolve_font(family: &str) -> std::path::PathBuf {
    std::process::Command::new("/usr/bin/fc-match")
        .args(["-f", "%{file}", "--", family])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| std::path::PathBuf::from(String::from_utf8_lossy(&o.stdout).as_ref()))
        .unwrap_or_default()
}

pub(super) fn fonts(files: [Option<Vec<u8>>; 2]) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    for (family, file) in [FontFamily::Proportional, FontFamily::Monospace]
        .into_iter()
        .zip(files)
    {
        let Some(data) = file.filter(|data| ab_glyph::FontRef::try_from_slice(data).is_ok()) else {
            continue;
        };
        let name = format!("system-{family:?}");
        fonts
            .font_data
            .insert(name.clone(), egui::FontData::from_owned(data).into());
        fonts.families.entry(family).or_default().insert(0, name);
    }
    fonts
}

pub(super) fn style_controls(style: &mut Style, accent: Option<Color32>) {
    let (size, height, _) = METRICS;
    style.spacing.interact_size.y = height;
    style.spacing.item_spacing = egui::vec2(8., 8.);
    style.spacing.button_padding = egui::vec2(12., 3.);
    for (kind, font) in &mut style.text_styles {
        font.size = match kind {
            TextStyle::Heading => size + 5.,
            TextStyle::Small => size - 1.,
            TextStyle::Monospace => 13.,
            _ => size,
        };
    }
    style_surfaces(
        &mut style.visuals,
        accent.unwrap_or(Color32::from_rgb(0, 112, 215)),
    );
}

fn style_surfaces(v: &mut egui::Visuals, accent: Color32) {
    let panel = SURFACES[usize::from(v.dark_mode)];
    let field = if v.dark_mode {
        Color32::from_gray(52)
    } else {
        Color32::WHITE
    };
    let edge = Stroke::new(
        1.0_f32,
        if v.dark_mode {
            Color32::from_gray(83)
        } else {
            Color32::from_gray(205)
        },
    );
    v.panel_fill = panel;
    v.window_fill = panel;
    v.extreme_bg_color = field;
    v.text_edit_bg_color = Some(field);
    v.selection.bg_fill = field.lerp_to_gamma(accent, 0.35);
    v.selection.stroke = Stroke::new(2.0_f32, accent);
    style_widgets(&mut v.widgets, field, edge, accent);
}

fn style_widgets(w: &mut egui::style::Widgets, field: Color32, edge: Stroke, accent: Color32) {
    w.noninteractive.bg_stroke = edge;
    for (widget, tint) in [
        (&mut w.inactive, 0.),
        (&mut w.hovered, 0.09),
        (&mut w.active, 0.19),
        (&mut w.open, 0.12),
    ] {
        widget.corner_radius = METRICS.2.into();
        widget.bg_stroke = if tint == 0. {
            edge
        } else {
            Stroke::new(1.0_f32, accent)
        };
        widget.weak_bg_fill = field.lerp_to_gamma(accent, tint);
        widget.bg_fill = widget.weak_bg_fill;
    }
}
