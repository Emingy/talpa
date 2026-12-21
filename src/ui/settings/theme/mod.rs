mod constants;
#[cfg(test)]
mod tests;
mod utils;

use eframe::egui::{Context, ThemePreference};

pub(super) fn apply(ctx: &Context) {
    ctx.set_theme(ThemePreference::System);
    #[cfg(target_os = "macos")]
    let (paths, accent): ([std::path::PathBuf; 2], _) = (
        [
            "/System/Library/Fonts/SFNS.ttf".into(),
            "/System/Library/Fonts/SFNSMono.ttf".into(),
        ],
        utils::mac_accent(),
    );
    #[cfg(windows)]
    let (paths, accent) = {
        let fonts = std::path::PathBuf::from(
            std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()),
        )
        .join("Fonts");
        (
            [fonts.join("segoeui.ttf"), fonts.join("consola.ttf")],
            utils::windows_accent(),
        )
    };
    #[cfg(target_os = "linux")]
    let (paths, accent) = utils::linux_preferences();
    ctx.set_fonts(utils::fonts(paths.map(std::fs::read).map(Result::ok)));
    ctx.all_styles_mut(|style| utils::style_controls(style, accent));
}
