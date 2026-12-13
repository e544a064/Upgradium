use std::sync::Arc;

use eframe::egui::{
	self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke,
	TextStyle, Visuals,
};
use upgradium_core::config::Theme;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
	pub bg: Color32,
	pub surface: Color32,
	pub surface_2: Color32,
	pub surface_3: Color32,
	pub border: Color32,
	pub text: Color32,
	pub muted: Color32,
	pub accent: Color32,
	pub accent_text: Color32,
	pub warn: Color32,
	pub danger: Color32,
	pub info: Color32,
}

pub const DARK: Palette = Palette {
	bg: Color32::from_rgb(0x0F, 0x13, 0x18),
	surface: Color32::from_rgb(0x19, 0x1F, 0x27),
	surface_2: Color32::from_rgb(0x22, 0x29, 0x33),
	surface_3: Color32::from_rgb(0x2C, 0x35, 0x42),
	border: Color32::from_rgb(0x30, 0x3A, 0x47),
	text: Color32::from_rgb(0xE9, 0xEE, 0xF4),
	muted: Color32::from_rgb(0x93, 0xA1, 0xB3),
	accent: Color32::from_rgb(0x3D, 0xDC, 0x97),
	accent_text: Color32::from_rgb(0x06, 0x1B, 0x12),
	warn: Color32::from_rgb(0xF2, 0xBE, 0x6A),
	danger: Color32::from_rgb(0xF0, 0x72, 0x72),
	info: Color32::from_rgb(0x74, 0xB3, 0xFF),
};

pub const LIGHT: Palette = Palette {
	bg: Color32::from_rgb(0xF3, 0xF6, 0xF9),
	surface: Color32::from_rgb(0xFF, 0xFF, 0xFF),
	surface_2: Color32::from_rgb(0xEC, 0xF0, 0xF5),
	surface_3: Color32::from_rgb(0xE0, 0xE7, 0xEF),
	border: Color32::from_rgb(0xD3, 0xDB, 0xE5),
	text: Color32::from_rgb(0x1B, 0x22, 0x2B),
	muted: Color32::from_rgb(0x5C, 0x69, 0x79),
	accent: Color32::from_rgb(0x0E, 0x9F, 0x6E),
	accent_text: Color32::from_rgb(0xFF, 0xFF, 0xFF),
	warn: Color32::from_rgb(0xB2, 0x74, 0x0B),
	danger: Color32::from_rgb(0xC0, 0x39, 0x39),
	info: Color32::from_rgb(0x25, 0x6D, 0xD8),
};

pub fn palette(theme: Theme) -> Palette {
	match theme {
		Theme::Light => LIGHT,
		_ => DARK,
	}
}

pub fn install_fonts(ctx: &egui::Context) {
	let mut fonts = FontDefinitions::default();

	fonts.font_data.insert(
		"inter".to_string(),
		Arc::new(FontData::from_static(include_bytes!(concat!(
			env!("CARGO_MANIFEST_DIR"),
			"/../../assets/fonts/Inter-Regular.ttf"
		)))),
	);
	fonts.font_data.insert(
		"inter-medium".to_string(),
		Arc::new(FontData::from_static(include_bytes!(concat!(
			env!("CARGO_MANIFEST_DIR"),
			"/../../assets/fonts/Inter-Medium.ttf"
		)))),
	);
	fonts.font_data.insert(
		"inter-semibold".to_string(),
		Arc::new(FontData::from_static(include_bytes!(concat!(
			env!("CARGO_MANIFEST_DIR"),
			"/../../assets/fonts/Inter-SemiBold.ttf"
		)))),
	);
	fonts.font_data.insert(
		"upgradium-icons".to_string(),
		Arc::new(FontData::from_static(include_bytes!(concat!(
			env!("CARGO_MANIFEST_DIR"),
			"/../../assets/fonts/upgradium-icons.ttf"
		)))),
	);

	if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
		family.insert(0, "inter".to_string());
	}
	fonts.families.insert(
		FontFamily::Name("Upgradium SemiBold".into()),
		vec!["inter-semibold".to_string(), "inter".to_string()],
	);
	fonts.families.insert(
		FontFamily::Name("Upgradium Medium".into()),
		vec!["inter-medium".to_string(), "inter".to_string()],
	);
	fonts.families.insert(
		FontFamily::Name("Upgradium Icons".into()),
		vec!["upgradium-icons".to_string()],
	);

	ctx.set_fonts(fonts);
}

pub fn semibold(size: f32) -> FontId {
	FontId::new(size, FontFamily::Name("Upgradium SemiBold".into()))
}

pub fn medium(size: f32) -> FontId {
	FontId::new(size, FontFamily::Name("Upgradium Medium".into()))
}

pub fn icon(size: f32) -> FontId {
	FontId::new(size, FontFamily::Name("Upgradium Icons".into()))
}

pub fn apply(ctx: &egui::Context, theme: Theme) {
	let palette = palette(theme);
	let mut visuals = if matches!(theme, Theme::Light) {
		Visuals::light()
	} else {
		Visuals::dark()
	};

	visuals.panel_fill = palette.bg;
	visuals.window_fill = palette.surface;
	visuals.extreme_bg_color = palette.surface_2;
	visuals.faint_bg_color = palette.surface_2;
	visuals.hyperlink_color = palette.accent;
	visuals.warn_fg_color = palette.warn;
	visuals.error_fg_color = palette.danger;
	visuals.selection.bg_fill = palette.accent.gamma_multiply(0.35);
	visuals.selection.stroke = Stroke::new(1.0, palette.accent);
	visuals.window_stroke = Stroke::new(1.0, palette.border);
	visuals.window_corner_radius = CornerRadius::same(14);
	visuals.menu_corner_radius = CornerRadius::same(10);

	visuals.widgets.noninteractive.bg_fill = palette.surface;
	visuals.widgets.noninteractive.weak_bg_fill = palette.surface;
	visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.border);
	visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text);

	visuals.widgets.inactive.bg_fill = palette.surface_2;
	visuals.widgets.inactive.weak_bg_fill = palette.surface_2;
	visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, palette.border);
	visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, palette.text);

	visuals.widgets.hovered.bg_fill = palette.surface_3;
	visuals.widgets.hovered.weak_bg_fill = palette.surface_3;
	visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, palette.accent.gamma_multiply(0.7));
	visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, palette.text);

	visuals.widgets.active.bg_fill = palette.surface_3;
	visuals.widgets.active.weak_bg_fill = palette.surface_3;
	visuals.widgets.active.bg_stroke = Stroke::new(1.0, palette.accent);
	visuals.widgets.active.fg_stroke = Stroke::new(1.0, palette.text);

	ctx.set_visuals(visuals);

	ctx.all_styles_mut(|style| {
		style.spacing.item_spacing = egui::vec2(10.0, 10.0);
		style.spacing.button_padding = egui::vec2(12.0, 6.0);
		style.spacing.window_margin = Margin::same(18);
		style.spacing.menu_margin = Margin::same(8);
		style.text_styles = std::collections::BTreeMap::from([
			(TextStyle::Heading, semibold(24.0)),
			(TextStyle::Body, FontId::proportional(14.0)),
			(TextStyle::Button, FontId::proportional(14.0)),
			(TextStyle::Small, FontId::proportional(11.5)),
			(TextStyle::Monospace, FontId::monospace(12.0)),
		]);
	});
}
