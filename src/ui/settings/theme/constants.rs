use eframe::egui::Color32;

#[cfg(target_os = "macos")]
pub(super) const METRICS: (f32, f32, u8) = (13., 24., 6);
#[cfg(windows)]
pub(super) const METRICS: (f32, f32, u8) = (14., 32., 4);
#[cfg(target_os = "linux")]
pub(super) const METRICS: (f32, f32, u8) = (15., 34., 7);

#[cfg(target_os = "macos")]
pub(super) const SURFACES: [Color32; 2] = [
    Color32::from_rgb(246, 246, 246),
    Color32::from_rgb(40, 40, 40),
];
#[cfg(windows)]
pub(super) const SURFACES: [Color32; 2] = [Color32::from_gray(243), Color32::from_gray(32)];
#[cfg(target_os = "linux")]
pub(super) const SURFACES: [Color32; 2] = [Color32::from_gray(250), Color32::from_gray(36)];
