use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, CornerRadius, Margin, Response, RichText, Stroke, Vec2};

use crate::ui::theme::{Palette, icon, medium, semibold};

pub const GITHUB_ICON: &str = "\u{f3ed}";
pub const GLOBE_ICON: &str = "\u{f3ee}";
pub const EXTERNAL_ICON: &str = "\u{f1c5}";

pub fn source_icon(ui: &mut egui::Ui, glyph: &str, palette: Palette) -> Response {
	let (rect, response) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
	ui.painter().text(
		rect.center(),
		egui::Align2::CENTER_CENTER,
		glyph,
		icon(15.0),
		palette.muted,
	);
	response
}

pub fn icon_button(
	ui: &mut egui::Ui,
	glyph: &str,
	palette: Palette,
	tooltip: &str,
) -> Response {
	let size = Vec2::splat(20.0);
	let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
	if response.hovered() {
		ui.painter()
		. rect_filled(rect, CornerRadius::same(6), palette.surface_2);
		ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
	}
	let tint = if response.hovered() {
		palette.text
	} else {
		palette.muted
	};
	ui.painter().text(
		rect.center(),
		egui::Align2::CENTER_CENTER,
		glyph,
		icon(15.0),
		tint,
	);
	response.on_hover_text(tooltip)
}

pub fn card(ui: &mut egui::Ui, palette: Palette, add: impl FnOnce(&mut egui::Ui)) -> Response {
	egui::Frame::new()
	. fill(palette.surface)
	. stroke(Stroke::new(1.0, palette.border))
	. corner_radius(CornerRadius::same(12))
	. inner_margin(Margin::same(16))
	. show(ui, add)
	. response
}

pub fn chip(ui: &mut egui::Ui, text: impl Into<String>, fg: Color32, bg: Color32) -> Response {
	egui::Frame::new()
	. fill(bg)
	. corner_radius(CornerRadius::same(99))
	. inner_margin(Margin::symmetric(9, 3))
	. show(ui, |ui| {
		ui.label(RichText::new(text.into()).size(11.0).color(fg).strong());
	})
	. response
}

pub fn primary_button(text: impl Into<String>, palette: Palette) -> egui::Button<'static> {
	egui::Button::new(
		RichText::new(text.into())
		. color(palette.accent_text)
		. font(medium(13.5)),
	)
	. fill(palette.accent)
	. stroke(Stroke::new(0.0, Color32::TRANSPARENT))
	. corner_radius(CornerRadius::same(8))
}

pub fn secondary_button(text: impl Into<String>, palette: Palette) -> egui::Button<'static> {
	egui::Button::new(
		RichText::new(text.into())
		. color(palette.text)
		. font(medium(13.0)),
	)
	. fill(palette.surface_2)
	. stroke(Stroke::new(1.0, palette.border))
	. corner_radius(CornerRadius::same(8))
}

pub fn ghost_button(text: impl Into<String>, palette: Palette) -> egui::Button<'static> {
	egui::Button::new(RichText::new(text.into()).color(palette.muted).size(13.0))
	. fill(Color32::TRANSPARENT)
	. stroke(Stroke::new(0.0, Color32::TRANSPARENT))
	. corner_radius(CornerRadius::same(8))
}

pub fn field_label(ui: &mut egui::Ui, label: &str, hint: Option<&str>, palette: Palette) {
	ui.horizontal(|ui| {
		ui.label(RichText::new(label).font(medium(12.5)).color(palette.text));
		if let Some(hint) = hint {
			ui.label(RichText::new(hint).size(11.0).color(palette.muted));
		}
	});
}

pub fn text_field(ui: &mut egui::Ui, value: &mut String, hint: &str) -> Response {
	ui.add(
		egui::TextEdit::singleline(value)
		. hint_text(hint)
		. desired_width(f32::INFINITY),
	)
}

pub fn avatar(
	ui: &mut egui::Ui,
	texture: Option<&egui::TextureHandle>,
	owner: &str,
	palette: Palette,
) {
	let size = Vec2::splat(42.0);
	let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());

	if let Some(texture) = texture {
		let image = (
			egui::Image::new(texture)
			. fit_to_exact_size(size)
			. corner_radius(CornerRadius::same(10))
		);
		image.paint_at(ui, rect);
		return;
	}

	let color = owner_color(owner, palette);
	ui.painter()
	. rect_filled(rect, CornerRadius::same(10), color);
	let letter = (
		owner
		. chars()
		. find(|c| c.is_alphanumeric())
		. unwrap_or('?')
		. to_uppercase()
		. to_string()
	);
	ui.painter().text(
		rect.center(),
		egui::Align2::CENTER_CENTER,
		letter,
		semibold(18.0),
		Color32::from_rgb(0x0B, 0x14, 0x12),
	);
}

pub fn owner_color(owner: &str, palette: Palette) -> Color32 {
	let colors = [
		palette.accent,
		palette.info,
		Color32::from_rgb(0xC4, 0x9A, 0xFF),
		Color32::from_rgb(0xFF, 0xA8, 0x7B),
		Color32::from_rgb(0x7B, 0xE0, 0xE0),
		Color32::from_rgb(0xF2, 0xC0, 0x77),
	];
	let hash = owner.bytes().fold(0u32, |acc, byte| {
		acc.wrapping_mul(31).wrapping_add(u32::from(byte))
	});
	colors[(hash as usize) % colors.len()]
}

/// Simple round avatar for the tray/header logo.
pub fn logo_texture(ctx: &egui::Context) -> egui::TextureHandle {
	let image = (
			image::load_from_memory(include_bytes!(concat!(
			env!("CARGO_MANIFEST_DIR"),
			"/../../assets/icons/upgradium-128.png"
		)))
		.expect("embedded logo")
		.to_rgba8()
	);
	let size = [image.width() as usize, image.height() as usize];
	let color_image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
	ctx.load_texture("upgradium-logo", color_image, Default::default())
}

const ICON_CACHE_VERSION: &str = "2";

fn refresh_cache_version(dir: &Path) {
	let marker = dir.join(".version");
	if (
		std::fs::read_to_string(&marker)
		. ok()
		. as_deref()
		. map(str::trim)
		== Some(ICON_CACHE_VERSION)
	) {
		return;
	}
	let _ = std::fs::create_dir_all(dir);
	if let Ok(entries) = std::fs::read_dir(dir) {
		for entry in entries.flatten() {
			let path = entry.path();
			let is_png = (
				path
				. extension()
				. and_then(|extension| extension.to_str())
				. is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
			);
			if is_png {
				let _ = std::fs::remove_file(path);
			}
		}
	}
	let _ = std::fs::write(marker, ICON_CACHE_VERSION);
}

pub struct IconCache {
	dir: PathBuf,
	textures: std::cell::RefCell<std::collections::HashMap<String, egui::TextureHandle>>,
	requested: std::cell::RefCell<std::collections::HashSet<String>>,
	fetch_lock: Arc<Mutex<()>>,
}

impl IconCache {
	pub fn new(dir: PathBuf) -> Self {
		refresh_cache_version(&dir);
		Self {
			dir,
			textures: Default::default(),
			requested: Default::default(),
			fetch_lock: Arc::new(Mutex::new(())),
		}
	}

	pub fn get(
		&self,
		ctx: &egui::Context,
		owner: &str,
		repo: &str,
		token: Option<&str>,
		allow_fetch: bool,
	) -> Option<egui::TextureHandle> {
		let owner = owner.trim();
		let repo = repo.trim();
		if owner.is_empty() || repo.is_empty() {
			return None;
		}
		let safe: String = (
			format!("{owner}__{repo}")
			. chars()
			. map(|c| {
				if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
					c
				} else {
					'_'
				}
			})
			. collect()
		);
		let key = safe.to_ascii_lowercase();
		if let Some(texture) = self.textures.borrow().get(&key) {
			return Some(texture.clone());
		}

		let path = self.dir.join(format!("{key}.png"));
		if path.exists() {
			let loaded = (
				std::fs::read(&path)
				. ok()
				. and_then(|bytes| image::load_from_memory(&bytes).ok())
			);
			if let Some(image) = loaded {
				let image = image.to_rgba8();
				let size = [image.width() as usize, image.height() as usize];
				let color_image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
				let texture = ctx.load_texture(
					format!("avatar-{key}"),
					color_image,
					egui::TextureOptions::LINEAR,
				);
				self.textures
				. borrow_mut()
				. insert(key.clone(), texture.clone());
				return Some(texture);
			}
			let _ = std::fs::remove_file(&path);
		}

		if allow_fetch && self.requested.borrow_mut().insert(key.clone()) {
			let dir = self.dir.clone();
			let owner = owner.to_string();
			let repo = repo.to_string();
			let token = token.map(str::to_string);
			let ctx = ctx.clone();
			let key = key.clone();
			let lock = Arc::clone(&self.fetch_lock);
			std::thread::spawn(move || {
				let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
				let destination = dir.join(format!("{key}.png"));
				match upgradium_core::icon::fetch_project_icon(
					&owner,
					&repo,
					&destination,
					token.as_deref(),
				) {
					Ok(()) => ctx.request_repaint(),
					Err(error) => log::debug!("icon unavailable for {owner}/{repo}: {error}"),
				}
			});
		}

		None
	}
}
