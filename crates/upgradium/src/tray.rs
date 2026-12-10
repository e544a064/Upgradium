use tray_icon::TrayIcon;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

pub enum TrayAction {
	Open,
	CheckNow,
	TogglePause,
	Quit,
}

pub struct Tray {
	tray: TrayIcon,
	open: MenuItem,
	updates: MenuItem,
	check: MenuItem,
	pause: MenuItem,
	quit: MenuItem,
	update_count: usize,
	paused: bool,
}

impl Tray {
	pub fn create(icon: Icon) -> Option<Self> {
		let menu = Menu::new();
		let open = MenuItem::new("Open Upgradium", true, None);
		let updates = MenuItem::new("No updates available", false, None);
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
			. with_icon(icon)
			. with_menu_on_left_click(false)
		);

		#[cfg(target_os = "macos")]
		{
			builder = builder.with_icon_as_template(true);
		}

		match builder.build() {
			Ok(tray) => Some(Self {
				tray,
				open,
				updates,
				check,
				pause,
				quit,
				update_count: usize::MAX,
				paused: false,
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

pub fn icon_from_png(bytes: &[u8]) -> Option<Icon> {
	let image = image::load_from_memory(bytes).ok()?.to_rgba8();
	let (width, height) = image.dimensions();
	Icon::from_rgba(image.into_raw(), width, height).ok()
}
