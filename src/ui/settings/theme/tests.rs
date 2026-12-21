use super::*;
use eframe::egui::{Color32, FontDefinitions, Theme};

#[test]
fn unavailable_fonts_keep_builtin_fallbacks() {
    let fonts = utils::fonts([None, Some(vec![0, 1, 2])]);
    assert_eq!(fonts.families, FontDefinitions::default().families);
}

#[test]
fn both_appearances_preserve_system_accent() {
    let accent = Color32::from_rgb(134, 82, 177);
    for theme in [Theme::Light, Theme::Dark] {
        let mut style = theme.default_style();
        utils::style_controls(&mut style, Some(accent));
        assert_eq!(style.visuals.selection.stroke.color, accent);
        assert_eq!(
            style.visuals.panel_fill,
            constants::SURFACES[usize::from(theme == Theme::Dark)]
        );
    }
}
