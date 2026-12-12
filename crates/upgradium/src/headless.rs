use std::io::Write;

use upgradium_core::config;
use upgradium_core::direct;
use upgradium_core::github::{self, Client};
use upgradium_core::paths::Paths;
use upgradium_core::select;

/// Headless `--check` used for smoke tests and cron-like usage.
pub fn run(paths: &Paths) -> i32 {
	let settings_loaded = config::load_settings_recovering(paths);
	let apps_loaded = config::load_apps_recovering(paths);
	let mut state = config::load_state_recovering(paths);
	let mut issues = settings_loaded.issues;
	issues.extend(apps_loaded.issues);
	let settings = settings_loaded.value.normalized();
	let apps = apps_loaded.value;

	if !issues.is_empty() {
		for issue in &issues {
			eprintln!("Data warning: {}: {}", issue.file, issue.detail);
		}
		eprintln!("Saving best-effort data in the current format.");
		if let Err(error) = config::backup_data_files(paths) {
			eprintln!("Cannot back up the current data: {error}");
			return 1;
		}
		let saved = (
			config::save_settings(paths, &settings)
			. and_then(|_| config::save_apps(paths, &apps))
			. and_then(|_| config::save_state(paths, &state))
		);
		if let Err(error) = saved {
			eprintln!("Cannot save recovered data: {error}");
			return 1;
		}
	}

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
		if app.is_direct() {
			match direct::check(client.http(), app, etag.as_deref()) {
				Ok(checked) => {
					let latest = if checked.not_modified {
						state.state(&app.id).and_then(|entry| entry.latest.clone())
					} else {
						let etag = checked.etag;
						let latest = checked.latest;
						let entry = state.app_mut(&app.id);
						entry.etag = etag.or(entry.etag.clone());
						entry.latest = latest.clone();
						entry.last_error = None;
						entry.downloaded = None;
						latest
					};
					state.app_mut(&app.id).last_checked =
						Some(upgradium_core::util::now_unix());
					report(latest, app);
				}
				Err(error) => {
					failures += 1;
					println!("error: {error}");
					let entry = state.app_mut(&app.id);
					entry.last_checked = Some(upgradium_core::util::now_unix());
					entry.last_error = Some(error.to_string());
				}
			}
			continue;
		}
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

				report(latest, app);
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

fn report(latest: Option<config::LatestRelease>, app: &config::AppConfig) {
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
