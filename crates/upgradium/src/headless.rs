use std::io::Write;

use upgradium_core::config::{self, load_apps, load_settings, load_state};
use upgradium_core::github::{self, Client};
use upgradium_core::paths::Paths;
use upgradium_core::select;

/// Headless `--check` used for smoke tests and cron-like usage.
pub fn run(paths: &Paths) -> i32 {
	let settings = match load_settings(paths) {
		Ok(settings) => settings.normalized(),
		Err(error) => {
			eprintln!("Cannot read settings: {error}");
			return 1;
		}
	};
	let apps = match load_apps(paths) {
		Ok(apps) => apps,
		Err(error) => {
			eprintln!("Cannot read apps: {error}");
			return 1;
		}
	};
	let mut state = match load_state(paths) {
		Ok(state) => state,
		Err(error) => {
			eprintln!("Cannot read state: {error}");
			return 1;
		}
	};

	if apps.apps.is_empty() {
		println!(
			"No apps configured. Run Upgradium normally to add one (data folder: {}).",
			paths.display()
		);
		return 0;
	}

	let client = match Client::new(settings.token().map(str::to_string)) {
		Ok(client) => client,
		Err(error) => {
			eprintln!("Cannot create HTTP client: {error}");
			return 1;
		}
	};

	println!(
		"Upgradium {} — checking {} app(s)",
		env!("CARGO_PKG_VERSION"),
		apps.apps.len()
	);

	let mut failures = 0usize;
	for app in &apps.apps {
		print!("  {:<28} ", app.display_name());
		let _ = std::io::stdout().flush();

		let etag = state.state(&app.id).and_then(|state| state.etag.clone());
		match client.fetch_releases(&app.owner, &app.repo, etag.as_deref()) {
			Ok(fetched) => {
				let latest = if fetched.not_modified {
					state.state(&app.id).and_then(|state| state.latest.clone())
				} else {
					match select::select(&fetched.releases, app) {
						Ok(Some(selection)) => {
							let latest = github::latest_from_release(
								selection.release,
								selection.asset,
							);
							let entry = state.app_mut(&app.id);
							entry.latest = Some(latest.clone());
							entry.last_error = None;
							entry.downloaded = None;
							Some(latest)
						}
						Ok(None) => {
							let entry = state.app_mut(&app.id);
							entry.latest = None;
							entry.last_error = None;
							None
						}
						Err(error) => {
							let message = error.to_string();
							eprintln!("error: {message}");
							state.app_mut(&app.id).last_error = Some(message);
							failures += 1;
							continue;
						}
					}
				};

				let entry = state.app_mut(&app.id);
				entry.etag = fetched.etag.clone().or(entry.etag.clone());
				entry.last_checked = Some(upgradium_core::util::now_unix());

				match latest {
					Some(latest) if latest.is_newer_than(&app.installed_version) => {
						println!(
							"update available: {} ({}, {})",
							latest.tag,
							latest.asset_name,
							upgradium_core::util::format_bytes(latest.asset_size)
						);
					}
					Some(latest) => println!("up to date ({})", latest.tag),
					None => println!("no matching release"),
				}
			}
			Err(error) => {
				failures += 1;
				println!("error: {error}");
				let entry = state.app_mut(&app.id);
				entry.last_checked = Some(upgradium_core::util::now_unix());
				entry.last_error = Some(error.to_string());
			}
		}
	}

	if let Err(error) = config::save_state(paths, &state) {
		eprintln!("Cannot save state: {error}");
	}
	let rate = client.rate_limit();
	if rate.limit > 0 {
		println!(
			"GitHub API: {}/{} requests left (resets {})",
			rate.remaining,
			rate.limit,
			rate.reset_label()
		);
	}

	i32::from(failures > 0)
}
