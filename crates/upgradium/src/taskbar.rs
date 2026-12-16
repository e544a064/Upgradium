use eframe::egui;

use crate::badge;

#[cfg(not(windows))]
use std::sync::Arc;

pub struct TaskbarBadge {
	applied: Option<usize>,
	#[cfg(windows)]
	taskbar: Option<windows::Win32::UI::Shell::ITaskbarList3>,
	#[cfg(windows)]
	icons: std::collections::HashMap<String, windows::Win32::UI::WindowsAndMessaging::HICON>,
	#[cfg(not(windows))]
	base_icon: Option<Arc<egui::IconData>>,
	#[cfg(not(windows))]
	badged_icon: Option<Arc<egui::IconData>>,
}

impl TaskbarBadge {
	pub fn new() -> Self {
		Self {
			applied: None,
			#[cfg(windows)]
			taskbar: None,
			#[cfg(windows)]
			icons: Default::default(),
			#[cfg(not(windows))]
			base_icon: None,
			#[cfg(not(windows))]
			badged_icon: None,
		}
	}

	pub fn update(
		&mut self,
		_ctx: &egui::Context,
		frame: &eframe::Frame,
		count: usize,
		force: bool,
	) {
		if !force && self.applied == Some(count) {
			return;
		}
		#[cfg(windows)]
		let applied = self.update_windows(frame, count);
		#[cfg(not(windows))]
		let applied = {
			let _ = frame;
			self.update_window_icon(_ctx, count);
			true
		};
		if applied {
			self.applied = Some(count);
		}
	}

	#[cfg(windows)]
	fn update_windows(&mut self, frame: &eframe::Frame, count: usize) -> bool {
		use raw_window_handle::{HasWindowHandle, RawWindowHandle};
		use windows::Win32::Foundation::HWND;
		use windows::Win32::System::Com::{
			CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
		};
		use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
		use windows::Win32::UI::WindowsAndMessaging::HICON;
		use windows::core::PCWSTR;

		let Ok(handle) = frame.window_handle() else {
			return false;
		};
		let RawWindowHandle::Win32(win32) = handle.as_raw() else {
			return false;
		};
		let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);

		if self.taskbar.is_none() {
			let taskbar = unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
				CoCreateInstance::<_, ITaskbarList3>(
					&TaskbarList,
					None,
					CLSCTX_INPROC_SERVER,
				)
			};
			match taskbar {
				Ok(taskbar) => {
					if let Err(error) = unsafe { taskbar.HrInit() } {
						log::debug!("taskbar list init failed: {error}");
						return true;
					}
					self.taskbar = Some(taskbar);
				}
				Err(error) => {
					log::debug!("taskbar list unavailable: {error}");
					return true;
				}
			}
		}
		let Some(taskbar) = &self.taskbar else {
			return true;
		};

		if count == 0 {
			let result = unsafe {
				taskbar.SetOverlayIcon(hwnd, HICON(std::ptr::null_mut()), PCWSTR::null())
			};
			if let Err(error) = result {
				log::debug!("cannot clear taskbar badge: {error}");
			}
			return true;
		}

		let label = if count > 9 {
			"9+".to_string()
		} else {
			count.to_string()
		};
		if !self.icons.contains_key(&label) {
			let image = badge::count_badge(count);
			let Some(icon) = hicon_from_rgba(&image) else {
				log::debug!("cannot create taskbar badge icon");
				return true;
			};
			self.icons.insert(label.clone(), icon);
		}
		let Some(icon) = self.icons.get(&label).copied() else {
			return true;
		};
		let description = if count == 1 {
			"1 update available".to_string()
		} else {
			format!("{count} updates available")
		};
		let wide: Vec<u16> = description.encode_utf16().chain(Some(0)).collect();
		let result = unsafe { taskbar.SetOverlayIcon(hwnd, icon, PCWSTR(wide.as_ptr())) };
		if let Err(error) = result {
			log::debug!("cannot set taskbar badge: {error}");
		}
		true
	}

	#[cfg(not(windows))]
	fn update_window_icon(&mut self, ctx: &egui::Context, count: usize) {
		let base = (
			self.base_icon
			. get_or_insert_with(|| Arc::new(embedded_icon(false)))
		);
		let icon = if count == 0 {
			Arc::clone(base)
		} else {
			Arc::clone(
				self.badged_icon
				. get_or_insert_with(|| Arc::new(embedded_icon(true))),
			)
		};
		ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(icon)));
	}
}

#[cfg(windows)]
impl Drop for TaskbarBadge {
	fn drop(&mut self) {
		use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
		for (_, icon) in self.icons.drain() {
			let _ = unsafe { DestroyIcon(icon) };
		}
	}
}

#[cfg(windows)]
fn hicon_from_rgba(
	image: &image::RgbaImage,
) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
	use windows::Win32::Graphics::Gdi::{
		BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
		DeleteObject, HGDIOBJ,
	};
	use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};
	use windows::core::BOOL;

	let width = image.width() as i32;
	let height = image.height() as i32;
	if width <= 0 || height <= 0 {
		return None;
	}
	let info = BITMAPINFO {
		bmiHeader: BITMAPINFOHEADER {
			biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
			biWidth: width,
			biHeight: -height,
			biPlanes: 1,
			biBitCount: 32,
			biCompression: BI_RGB.0,
			..Default::default()
		},
		..Default::default()
	};
	let mut bits = std::ptr::null_mut();
	let color = unsafe {
		CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?
	};
	if bits.is_null() {
		let _ = unsafe { DeleteObject(HGDIOBJ(color.0)) };
		return None;
	}
	let byte_len = width as usize * height as usize * 4;
	let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), byte_len) };
	for (target, source) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(image.pixels()) {
		target[0] = source[2];
		target[1] = source[1];
		target[2] = source[0];
		target[3] = source[3];
	}
	let mask_stride = ((width + 15) / 16 * 2) as usize;
	let mask_bits = vec![0u8; mask_stride * height as usize];
	let mask = unsafe {
		CreateBitmap(
			width,
			height,
			1,
			1,
			Some(mask_bits.as_ptr() as *const core::ffi::c_void),
		)
	};
	if mask.is_invalid() {
		let _ = unsafe { DeleteObject(HGDIOBJ(color.0)) };
		return None;
	}
	let icon_info = ICONINFO {
		fIcon: BOOL(1),
		xHotspot: 0,
		yHotspot: 0,
		hbmMask: mask,
		hbmColor: color,
	};
	let icon = unsafe { CreateIconIndirect(&icon_info).ok() };
	let _ = unsafe { DeleteObject(HGDIOBJ(mask.0)) };
	let _ = unsafe { DeleteObject(HGDIOBJ(color.0)) };
	icon
}

#[cfg(not(windows))]
fn embedded_icon(badged: bool) -> egui::IconData {
	let base = (
		image::load_from_memory(include_bytes!(concat!(
			env!("CARGO_MANIFEST_DIR"),
			"/../../assets/icons/upgradium-256.png"
		)))
		. expect("embedded icon")
		. to_rgba8()
	);
	let image = if badged {
		badge::with_dot(&base, false)
	} else {
		base
	};
	let (width, height) = image.dimensions();
	egui::IconData {
		rgba: image.into_raw(),
		width,
		height,
	}
}
