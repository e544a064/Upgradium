#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![allow(unused_parens)]

mod app;
mod badge;
mod headless;
mod logging;
mod notify;
mod single_instance;
mod taskbar;
mod tray;
mod ui;
mod worker;

use std::path::PathBuf;

use eframe::egui;
use upgradium_core::autostart;
use upgradium_core::config;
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
	let settings_loaded = config::load_settings_recovering(&paths);
	let settings = settings_loaded.value.normalized();
	if !paths.settings_file().exists() {
		let result = config::save_settings(&paths, &settings);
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

	if let Some(pid) = args.relaunch_after {
		log::info!("waiting for the previous Upgradium process ({pid}) to exit");
		upgradium_core::self_update::wait_for_pid_exit(pid, std::time::Duration::from_secs(30));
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

	let apps_loaded = config::load_apps_recovering(&paths);
	let state = config::load_state_recovering(&paths);
	let mut data_issues = settings_loaded.issues;
	data_issues.extend(apps_loaded.issues);
	if !data_issues.is_empty() {
		log::warn!(
			"{} data file(s) need recovery before normal use",
			data_issues.len()
		);
	}
	let mut apps = apps_loaded.value;
	if
		data_issues.is_empty()
		&& upgradium_core::self_update::reconcile_self_version(
			&mut apps,
			env!("CARGO_PKG_VERSION"),
		)
		&& let Err(error) = config::save_apps(&paths, &apps)
	{
		log::warn!("cannot persist self-update version: {error}");
	}

	if data_issues.is_empty() {
		if settings.start_at_login {
			if let Err(error) = autostart::set_autostart(true, settings.start_hidden) {
				log::warn!("cannot refresh autostart entry: {error}");
			}
		} else if let Err(error) = autostart::set_autostart(false, settings.start_hidden) {
			log::warn!("cannot remove autostart entry: {error}");
		}
	} else {
		log::warn!("skipping autostart sync until the data recovery choice is made");
	}

	if settings.fetch_icons {
		let _ = std::fs::create_dir_all(paths.icons_dir());
	}

	let startup_link = startup_shortcut();
	if let Some(link) = &startup_link {
		log::info!("started from a Startup shortcut: {}", link.display());
	}
	let visible = (
		!(args.hidden || startup_link.is_some())
		|| apps.apps.is_empty()
		|| !settings.onboarding_done
		|| !data_issues.is_empty()
	);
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
		data_issues,
	};

	let options = eframe::NativeOptions {
		viewport: (
			egui::ViewportBuilder::default()
			. with_title("Upgradium")
			. with_app_id("upgradium")
			. with_inner_size([1120.0, 760.0])
			. with_min_inner_size([860.0, 580.0])
			. with_icon(window_icon())
			. with_visible(visible)
			. with_active(visible)
		),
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
	relaunch_after: Option<u32>,
}

fn parse_args() -> Args {
	let mut args = Args {
		data_dir: None,
		hidden: false,
		check: false,
		version: false,
		help: false,
		relaunch_after: None,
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
			"--relaunch-after" => {
				args.relaunch_after = iter.next().and_then(|value| value.parse().ok());
			}
			other if other.starts_with("--relaunch-after=") => {
				args.relaunch_after = (
					other
					. split_once('=')
					. and_then(|(_, value)| value.parse().ok())
				);
			}
			_ => {}
		}
	}
	args
}

/// The Startup-folder shortcut that launched this process, if any.
///
/// The shell sets `STARTF_TITLEISLINKNAME` and puts the invoked `.lnk` path in
/// `lpTitle` when a shortcut starts the process, so a shortcut dropped into
/// `shell:startup` is detected without a dedicated command-line flag.
#[cfg(windows)]
fn startup_shortcut() -> Option<PathBuf> {
	use std::ffi::OsString;
	use std::os::windows::ffi::OsStringExt;
	use windows_sys::Win32::System::Threading::{
		GetStartupInfoW, STARTF_TITLEISLINKNAME, STARTUPINFOW,
	};

	let mut info: STARTUPINFOW = unsafe { std::mem::zeroed() };
	info.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
	unsafe { GetStartupInfoW(&mut info) };
	if (info.dwFlags & STARTF_TITLEISLINKNAME) == 0 || info.lpTitle.is_null() {
		return None;
	}
	let mut len = 0;
	while (unsafe { *info.lpTitle.add(len) }) != 0 {
		len += 1;
	}
	let title = unsafe { std::slice::from_raw_parts(info.lpTitle, len) };
	let link = PathBuf::from(OsString::from_wide(title));

	let mut folders = Vec::new();
	if let Some(appdata) = std::env::var_os("APPDATA") {
		folders.push(
			PathBuf::from(appdata)
			. join("Microsoft")
			. join("Windows")
			. join("Start Menu")
			. join("Programs")
			. join("Startup"),
		);
	}
	if let Some(programdata) = std::env::var_os("PROGRAMDATA") {
		folders.push(
			PathBuf::from(programdata)
			. join("Microsoft")
			. join("Windows")
			. join("Start Menu")
			. join("Programs")
			. join("Startup"),
		);
	}
	folders
	. iter()
	. any(|folder| upgradium_core::util::is_descendant_of(&link, folder))
	. then_some(link)
}

#[cfg(not(windows))]
fn startup_shortcut() -> Option<PathBuf> {
	None
}

fn print_help() {
	let help = format!(
		"Upgradium {} — portable app updates from GitHub releases\n\nUsage: upgradium [OPTIONS]\n\nOptions:\n  --hidden			 Start in the tray without opening the window\n  --check			  Check for updates and exit (no GUI, no notifications)\n  --data-dir <PATH>	Use a custom data folder\n  -V, --version		Print the version and exit\n  -h, --help		   Print this help and exit",
		env!("CARGO_PKG_VERSION")
	);
	println!("{help}");
}
