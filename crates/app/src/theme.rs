use eframe::egui::Color32;
use engineng_core::drivetrain::Block;

pub const ACCENT: Color32 = Color32::from_rgb(235, 140, 52);
pub const TORQUE: Color32 = ACCENT;
pub const POWER: Color32 = Color32::from_rgb(86, 156, 230);
pub const DETAIL: Color32 = Color32::from_rgb(82, 178, 140);
pub const GOOD: Color32 = Color32::from_rgb(96, 186, 120);
pub const WARN: Color32 = Color32::from_rgb(226, 178, 70);
pub const BAD: Color32 = Color32::from_rgb(232, 106, 92);
pub const PANEL: Color32 = Color32::from_rgb(27, 29, 32);
pub const CANVAS: Color32 = Color32::from_rgb(18, 20, 23);
pub const BLOCK: Color32 = Color32::from_rgb(40, 43, 48);
pub const MUTED: Color32 = Color32::from_rgb(150, 154, 160);

pub fn block_color(b: &Block) -> Color32 {
    match b {
        Block::Engine(_) => ACCENT,
        Block::Clutch | Block::Converter { .. } => Color32::from_rgb(214, 190, 92),
        Block::Gearbox { .. } => POWER,
        Block::Transfer { .. } => Color32::from_rgb(170, 128, 214),
        Block::Diff { .. } => DETAIL,
        _ => Color32::from_rgb(176, 182, 190),
    }
}
