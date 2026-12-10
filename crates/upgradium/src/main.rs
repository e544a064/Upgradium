#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod headless;
mod logging;
mod notify;
mod single_instance;
mod tray;
mod ui;
mod worker;

use std::path::PathBuf;

use eframe::egui;
use upgradium_core::autostart;
use upgradium_core::config::{load_apps, load_settings, load_state};
use upgradium_core::paths::Paths;

use crate::app::{App, AppInit};
use crate::single_instance::Instance;

fn main() {
	let args = parse_args();

	if args.help {
		print_help();
		return;
	}
	if args.version {
		println!("Upgradium {}", env!("CARGO_PKG_VERSION"));
		return;
	}

	let paths = Paths::resolve(args.data_dir.clone());
	if let Err(error) = paths.ensure() {
		eprintln!("Cannot create data folder {}: {error}", paths.display());
		return;
	}
	let settings = load_settings(&paths).unwrap_or_default().normalized();
	if !paths.settings_file().exists() {
		let result = upgradium_core::config::save_settings(&paths, &settings);
		if let Err(error) = result {
			eprintln!("Cannot write default settings: {error}");
		}
	}
	logging::init(&paths, &settings.log_level);
	log::info!(
		"Upgradium {} starting (data: {}, portable: {})",
		env!("CARGO_PKG_VERSION"),
		paths.display(),
		paths.portable
	);

	if args.check {
		let code = headless::run(&paths);
		std::process::exit(code);
	}

	let instance = match single_instance::acquire(&paths) {
		Ok(Instance::Primary(guard)) => Some(guard),
		Ok(Instance::Secondary) => {
			log::info!("another instance is running; asking it to show the window");
			return;
		}
		Err(error) => {
			log::warn!("single-instance lock unavailable: {error}");
			None
		}
	};

	let apps = match load_apps(&paths) {
		Ok(apps) => apps,
		Err(error) => {
			log::error!("cannot read apps: {error}");
			eprintln!("Cannot read apps.json: {error}");
			return;
		}
	};
	let state = match load_state(&paths) {
		Ok(state) => state,
		Err(error) => {
			log::warn!("cannot read state: {error}");
			Default::default()
		}
	};

	if settings.start_at_login {
		if let Err(error) = autostart::set_autostart(true, settings.start_hidden) {
			log::warn!("cannot refresh autostart entry: {error}");
		}
	} else if let Err(error) = autostart::set_autostart(false, settings.start_hidden) {
		log::warn!("cannot remove autostart entry: {error}");
	}

	if settings.fetch_icons {
		let _ = std::fs::create_dir_all(paths.icons_dir());
	}

	let visible = !args.hidden || apps.apps.is_empty() || !settings.onboarding_done;
	if !visible {
		log::info!("starting hidden in the tray");
	}

	notify::init();

	let init = AppInit {
		paths: paths.clone(),
		settings,
		apps: apps.apps,
		state,
		instance,
		start_hidden: !visible,
	};

	let options = eframe::NativeOptions {
		viewport: egui::ViewportBuilder::default()
			.with_title("Upgradium")
			.with_app_id("upgradium")
			.with_inner_size([1120.0, 760.0])
			.with_min_inner_size([860.0, 580.0])
			.with_icon(window_icon())
			.with_visible(visible),
		centered: true,
		..Default::default()
	};

	if let Err(error) = eframe::run_native(
		"Upgradium",
		options,
		Box::new(move |cc| Ok(Box::new(App::new(cc, init)))),
	) {
		log::error!("GUI failed: {error}");
		eprintln!("Upgradium could not start: {error}");
	}

	log::info!("Upgradium exiting");
}

fn window_icon() -> egui::IconData {
	let image = (
		image::load_from_memory(include_bytes!(concat!(
			env!("CARGO_MANIFEST_DIR"),
			"/../../assets/icons/upgradium-256.png"
		)))
		. expect("embedded icon")
		. to_rgba8()
	);
	egui::IconData {
		rgba: image.clone().into_raw(),
		width: image.width(),
		height: image.height(),
	}
}

struct Args {
	data_dir: Option<PathBuf>,
	hidden: bool,
	check: bool,
	version: bool,
	help: bool,
}

fn parse_args() -> Args {
	let mut args = Args {
		data_dir: None,
		hidden: false,
		check: false,
		version: false,
		help: false,
	};
	let mut iter = std::env::args().skip(1);
	while let Some(arg) = iter.next() {
		match arg.as_str() {
			"--hidden" | "--minimized" => args.hidden = true,
			"--check" => args.check = true,
			"--version" | "-V" => args.version = true,
			"--help" | "-h" => args.help = true,
			"--data-dir" => {
				args.data_dir = iter.next().map(PathBuf::from);
			}
			other if other.starts_with("--data-dir=") => {
				args.data_dir = other.split_once('=').map(|(_, value)| PathBuf::from(value));
			}
			_ => {}
		}
	}
	args
}

fn print_help() {
	let help = format!(
		"Upgradium {} — portable app updates from GitHub releases\n\nUsage: upgradium [OPTIONS]\n\nOptions:\n  --hidden			 Start in the tray without opening the window\n  --check			  Check for updates and exit (no GUI, no notifications)\n  --data-dir <PATH>	Use a custom data folder\n  -V, --version		Print the version and exit\n  -h, --help		   Print this help and exit",
		env!("CARGO_PKG_VERSION")
	);
	println!("{help}");
}
