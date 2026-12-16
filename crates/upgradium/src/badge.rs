use image::{Rgba, RgbaImage};

const DOT_FILL: Rgba<u8> = Rgba([0xFF, 0x6B, 0x4A, 0xFF]);
const DOT_RING: Rgba<u8> = Rgba([0xF5, 0xF7, 0xFA, 0xFF]);
#[cfg(any(windows, test))]
const BADGE_FILL: Rgba<u8> = Rgba([0xFF, 0x6B, 0x4A, 0xFF]);
#[cfg(any(windows, test))]
const BADGE_RING: Rgba<u8> = Rgba([0xF5, 0xF7, 0xFA, 0xFF]);
#[cfg(any(windows, test))]
const BADGE_TEXT: Rgba<u8> = Rgba([0xFF, 0xFF, 0xFF, 0xFF]);

pub fn with_dot(base: &RgbaImage, template: bool) -> RgbaImage {
	let mut out = base.clone();
	let (width, height) = out.dimensions();
	let scale = width.min(height) as f32;
	let cx = width as f32 * 0.8125;
	let cy = height as f32 * 0.203125;
	if template {
		fill_circle(&mut out, cx, cy, scale * 0.17, Rgba([0, 0, 0, 255]));
	} else {
		fill_circle(&mut out, cx, cy, scale * 0.18, DOT_RING);
		fill_circle(&mut out, cx, cy, scale * 0.14, DOT_FILL);
	}
	out
}

#[cfg(any(windows, test))]
pub fn count_badge(count: usize) -> RgbaImage {
	let size = 32;
	let mut image = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
	fill_rounded_rect(&mut image, 1.0, 1.0, 31.0, 31.0, 9.0, BADGE_RING);
	fill_rounded_rect(&mut image, 2.5, 2.5, 29.5, 29.5, 7.5, BADGE_FILL);
	let label = if count > 9 {
		"9+".to_string()
	} else {
		count.to_string()
	};
	draw_label(&mut image, &label);
	image
}

#[cfg(any(windows, test))]
fn draw_label(image: &mut RgbaImage, label: &str) {
	let scale = 4;
	let glyph_width = 3 * scale;
	let glyph_height = 5 * scale;
	let gap = scale;
	let chars: Vec<char> = label.chars().collect();
	if chars.is_empty() {
		return;
	}
	let total_width = (
		chars.len() as i32 * glyph_width + (chars.len() as i32 - 1) * gap
	);
	let start_x = (image.width() as i32 - total_width) / 2;
	let start_y = (image.height() as i32 - glyph_height) / 2;
	for (index, ch) in chars.into_iter().enumerate() {
		let Some(rows) = glyph(ch) else {
			continue;
		};
		let origin_x = start_x + index as i32 * (glyph_width + gap);
		for (row, line) in rows.iter().enumerate() {
			for (col, cell) in line.bytes().enumerate() {
				if cell != b'1' {
					continue;
				}
				let x = origin_x + col as i32 * scale;
				let y = start_y + row as i32 * scale;
				for py in y..y + scale {
					for px in x..x + scale {
						if (
							px >= 0
							&& py >= 0
							&& px < image.width() as i32
							&& py < image.height() as i32
						) {
							image.put_pixel(px as u32, py as u32, BADGE_TEXT);
						}
					}
				}
			}
		}
	}
}

#[cfg(any(windows, test))]
fn glyph(ch: char) -> Option<[&'static str; 5]> {
	match ch {
		'0' => Some(["111", "101", "101", "101", "111"]),
		'1' => Some(["010", "110", "010", "010", "111"]),
		'2' => Some(["111", "001", "111", "100", "111"]),
		'3' => Some(["111", "001", "111", "001", "111"]),
		'4' => Some(["101", "101", "111", "001", "001"]),
		'5' => Some(["111", "100", "111", "001", "111"]),
		'6' => Some(["111", "100", "111", "101", "111"]),
		'7' => Some(["111", "001", "010", "010", "010"]),
		'8' => Some(["111", "101", "111", "101", "111"]),
		'9' => Some(["111", "101", "111", "001", "111"]),
		'+' => Some(["000", "010", "111", "010", "000"]),
		_ => None,
	}
}

fn fill_circle(image: &mut RgbaImage, cx: f32, cy: f32, radius: f32, color: Rgba<u8>) {
	let width = image.width() as i32;
	let height = image.height() as i32;
	let x0 = ((cx - radius - 1.0).floor() as i32).max(0);
	let y0 = ((cy - radius - 1.0).floor() as i32).max(0);
	let x1 = ((cx + radius + 1.0).ceil() as i32).min(width);
	let y1 = ((cy + radius + 1.0).ceil() as i32).min(height);
	for y in y0..y1 {
		for x in x0..x1 {
			let dx = x as f32 + 0.5 - cx;
			let dy = y as f32 + 0.5 - cy;
			let distance = (dx * dx + dy * dy).sqrt();
			let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
			if coverage > 0.0 {
				blend_pixel(image, x as u32, y as u32, color, coverage);
			}
		}
	}
}

#[cfg(any(windows, test))]
fn fill_rounded_rect(
	image: &mut RgbaImage,
	left: f32,
	top: f32,
	right: f32,
	bottom: f32,
	radius: f32,
	color: Rgba<u8>,
) {
	let width = image.width() as i32;
	let height = image.height() as i32;
	let x0 = ((left - 1.0).floor() as i32).max(0);
	let y0 = ((top - 1.0).floor() as i32).max(0);
	let x1 = ((right + 1.0).ceil() as i32).min(width);
	let y1 = ((bottom + 1.0).ceil() as i32).min(height);
	let cx = (left + right) * 0.5;
	let cy = (top + bottom) * 0.5;
	let half_width = (right - left) * 0.5;
	let half_height = (bottom - top) * 0.5;
	let inner_x = (half_width - radius).max(0.0);
	let inner_y = (half_height - radius).max(0.0);
	for y in y0..y1 {
		for x in x0..x1 {
			let px = x as f32 + 0.5 - cx;
			let py = y as f32 + 0.5 - cy;
			let qx = px.abs() - inner_x;
			let qy = py.abs() - inner_y;
			let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
			let inside = qx.max(qy).min(0.0);
			let distance = outside + inside - radius;
			let coverage = (0.5 - distance).clamp(0.0, 1.0);
			if coverage > 0.0 {
				blend_pixel(image, x as u32, y as u32, color, coverage);
			}
		}
	}
}

fn blend_pixel(image: &mut RgbaImage, x: u32, y: u32, color: Rgba<u8>, coverage: f32) {
	let source_alpha = (color[3] as f32 / 255.0) * coverage.clamp(0.0, 1.0);
	if source_alpha <= 0.0 {
		return;
	}
	let pixel = image.get_pixel_mut(x, y);
	let dest_alpha = pixel[3] as f32 / 255.0;
	let out_alpha = source_alpha + dest_alpha * (1.0 - source_alpha);
	if out_alpha <= 0.0 {
		*pixel = Rgba([0, 0, 0, 0]);
		return;
	}
	for channel in 0..3 {
		let source = color[channel] as f32;
		let dest = pixel[channel] as f32;
		pixel[channel] = (
			(source * source_alpha + dest * dest_alpha * (1.0 - source_alpha)) / out_alpha
		).round() as u8;
	}
	pixel[3] = (out_alpha * 255.0).round() as u8;
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn adds_dot_to_tray_icon() {
		let base = RgbaImage::from_pixel(64, 64, Rgba([20, 25, 32, 255]));
		let badged = with_dot(&base, false);
		assert_ne!(base, badged);
		let dot = badged.get_pixel(52, 13);
		assert_eq!(*dot, DOT_FILL);
		let template = with_dot(&base, true);
		assert_eq!(template.get_pixel(52, 13)[3], 255);
	}

	#[test]
	fn renders_count_badges() {
		let one = count_badge(1);
		let two = count_badge(2);
		let many = count_badge(42);
		assert_eq!(one.dimensions(), (32, 32));
		assert_ne!(one, two);
		assert_eq!(many, count_badge(10));
		assert_eq!(one.get_pixel(0, 0)[3], 0);
		assert!(one.pixels().any(|pixel| *pixel == BADGE_FILL));
		assert!(one.pixels().any(|pixel| *pixel == BADGE_TEXT));
	}
}
