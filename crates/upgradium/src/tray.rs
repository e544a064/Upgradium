use tray_icon::TrayIcon;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

use crate::badge;

pub enum TrayAction {
	Open,
	CheckNow,
	TogglePause,
	Restart,
	Quit,
}

pub struct Tray {
	tray: TrayIcon,
	open: MenuItem,
	updates: MenuItem,
	restart: MenuItem,
	check: MenuItem,
	pause: MenuItem,
	quit: MenuItem,
	icon_normal: Icon,
	icon_badged: Icon,
	badged: bool,
	update_count: usize,
	paused: bool,
	restart_version: Option<String>,
}

impl Tray {
	pub fn create_from_png(icon_bytes: &[u8]) -> Option<Self> {
		let base = image::load_from_memory(icon_bytes).ok()?.to_rgba8();
		let template = cfg!(target_os = "macos");
		let normal = icon_from_rgba(&base)?;
		let badged = icon_from_rgba(&badge::with_dot(&base, template))?;
		Self::create(normal, badged)
	}

	fn create(icon: Icon, icon_badged: Icon) -> Option<Self> {
		let menu = Menu::new();
		let open = MenuItem::new("Open Upgradium", true, None);
		let updates = MenuItem::new("No updates available", false, None);
		let restart = MenuItem::new("Restart to update", false, None);
		let check = MenuItem::new("Check now", true, None);
		let pause = MenuItem::new("Pause checking", true, None);
		let quit = MenuItem::new("Quit", true, None);
		let separator_one = PredefinedMenuItem::separator();
		let separator_two = PredefinedMenuItem::separator();

		if (
			menu
			. append_items(&[
				&open,
				&updates,
				&restart,
				&separator_one,
				&check,
				&pause,
				&separator_two,
				&quit,
			])
			. is_err()
		) {
			return None;
		}

		#[allow(unused_mut)]
		let mut builder = (
			TrayIconBuilder::new()
			. with_menu(Box::new(menu))
			. with_tooltip("Upgradium")
			. with_icon(icon.clone())
			. with_menu_on_left_click(false)
		);

		#[cfg(target_os = "macos")]
		{
			builder = builder.with_icon_templated(icon.clone());
		}

		match builder.build() {
			Ok(tray) => Some(Self {
				tray,
				open,
				updates,
				restart,
				check,
				pause,
				quit,
				icon_normal: icon,
				icon_badged,
				badged: false,
				update_count: usize::MAX,
				paused: false,
				restart_version: None,
			}),
			Err(error) => {
				log::warn!("cannot create tray icon: {error}");
				None
			}
		}
	}

	pub fn poll(&self) -> Vec<TrayAction> {
		let mut actions = Vec::new();

		while let Ok(event) = MenuEvent::receiver().try_recv() {
			let id = event.id();
			if id == self.open.id() {
				actions.push(TrayAction::Open);
			} else if id == self.check.id() {
				actions.push(TrayAction::CheckNow);
			} else if id == self.pause.id() {
				actions.push(TrayAction::TogglePause);
			} else if id == self.restart.id() {
				actions.push(TrayAction::Restart);
			} else if id == self.quit.id() {
				actions.push(TrayAction::Quit);
			}
		}

		while let Ok(event) = TrayIconEvent::receiver().try_recv() {
			if let TrayIconEvent::Click {
				button: MouseButton::Left,
				button_state: MouseButtonState::Up,
				..
			} = event {
				actions.push(TrayAction::Open);
			}
		}

		actions
	}

	pub fn set_updates(&mut self, count: usize) {
		if count == self.update_count {
			return;
		}
		self.update_count = count;
		let text = match count {
			0 => "No updates available".to_string(),
			1 => "1 update available".to_string(),
			count => format!("{count} updates available"),
		};
		self.updates.set_text(text);
		let tooltip = match count {
			0 => "Upgradium".to_string(),
			count => format!("Upgradium — {count} update(s) available"),
		};
		let _ = self.tray.set_tooltip(Some(tooltip));
		if (count > 0) != self.badged {
			self.badged = count > 0;
			let icon = if self.badged {
				self.icon_badged.clone()
			} else {
				self.icon_normal.clone()
			};
			#[cfg(target_os = "macos")]
			let result = self.tray.set_icon_templated(Some(icon));
			#[cfg(not(target_os = "macos"))]
			let result = self.tray.set_icon(Some(icon));
			if let Err(error) = result {
				log::debug!("cannot update tray icon: {error}");
			}
		}
	}

	pub fn set_restart_pending(&mut self, version: Option<&str>) {
		let version = version.map(str::to_string);
		if version == self.restart_version {
			return;
		}
		self.restart_version = version;
		let pending = self.restart_version.is_some();
		self.restart.set_enabled(pending);
		self.restart.set_text(match &self.restart_version {
			Some(version) => format!("Restart to update to {version}"),
			None => "Restart to update".to_string(),
		});
	}

	pub fn set_paused(&mut self, paused: bool) {
		if paused == self.paused {
			return;
		}
		self.paused = paused;
		self.pause.set_text(if paused {
			"Resume checking"
		} else {
			"Pause checking"
		});
	}
}

fn icon_from_rgba(image: &image::RgbaImage) -> Option<Icon> {
	let (width, height) = image.dimensions();
	Icon::from_rgba(image.as_raw().clone(), width, height).ok()
}
