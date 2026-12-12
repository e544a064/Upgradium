use std::fs;
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

#[cfg(target_os = "macos")]
use upgradium_core::archive::{self, ExtractOptions};
use upgradium_core::config::{self, AppConfig, AppsFile, LatestRelease, APPS_SCHEMA, StateFile};
use upgradium_core::direct;
use upgradium_core::github::{self, RateLimit};
use upgradium_core::install::{self, InstallRequest};
use upgradium_core::paths::Paths;
use upgradium_core::process;
use upgradium_core::select;
use upgradium_core::self_update;
use upgradium_core::util::{format_bytes, now_unix};
use upgradium_core::{download, platform};

pub enum Command {
	SetConfig {
		settings: config::Settings,
		apps: Vec<AppConfig>,
	},
	CheckAll,
	Check {
		id: String,
	},
	Install {
		id: String,
	},
	InstallAll,
	SetPaused(bool),
	Shutdown,
}

#[derive(Debug)]
pub enum Event {
	CheckStarted {
		id: String,
	},
	CheckFinished {
		id: String,
		latest: Option<LatestRelease>,
		error: Option<String>,
		checked_at: u64,
	},
	DownloadProgress {
		id: String,
		done: u64,
		total: Option<u64>,
	},
	DownloadFinished {
		id: String,
		path: Option<PathBuf>,
		error: Option<String>,
		automatic: bool,
	},
	InstallStarted {
		id: String,
	},
	InstallFinished {
		id: String,
		version: String,
		error: Option<String>,
		relaunched: bool,
	},
	SelfUpdateReady {
		id: String,
		version: String,
		/// New binary to launch (Windows/Linux).
		target: Option<PathBuf>,
		/// Staged and current app bundles (macOS).
		staged_bundle: Option<PathBuf>,
		target_bundle: Option<PathBuf>,
	},
	BatchFinished {
		updated: usize,
		failed: Vec<(String, String)>,
	},
	Notify {
		title: String,
		body: String,
	},
	Rate {
		rate: RateLimit,
	},
}

pub struct WorkerHandle {
	pub tx: Sender<Command>,
	pub events: Receiver<Event>,
	pub cancel: Arc<AtomicBool>,
}

impl WorkerHandle {
	pub fn send(&self, command: Command) {
		let _ = self.tx.send(command);
	}

	pub fn cancel_current(&self) {
		self.cancel.store(true, Ordering::SeqCst);
	}
}

pub fn spawn(
	paths: Paths,
	settings: config::Settings,
	apps: Vec<AppConfig>,
	state: StateFile,
) -> WorkerHandle {
	let (command_tx, command_rx) = mpsc::channel();
	let (event_tx, event_rx) = mpsc::channel();
	let cancel = Arc::new(AtomicBool::new(false));

	let thread_cancel = cancel.clone();
	let thread = (
		std::thread::Builder::new()
		. name("upgradium-worker".to_string())
		. spawn(move || {
			let mut worker = Worker::new(paths, settings, apps, state, event_tx, thread_cancel);
			worker.run(command_rx);
		})
	);
	if let Err(error) = thread {
		log::error!("cannot start worker thread: {error}");
	}

	WorkerHandle {
		tx: command_tx,
		events: event_rx,
		cancel,
	}
}

struct Worker {
	paths: Paths,
	settings: config::Settings,
	apps: Vec<AppConfig>,
	state: StateFile,
	client: github::Client,
	events: Sender<Event>,
	cancel: Arc<AtomicBool>,
	paused: bool,
	last_auto_check: u64,
}

impl Worker {
	fn new(
		paths: Paths,
		settings: config::Settings,
		apps: Vec<AppConfig>,
		state: StateFile,
		events: Sender<Event>,
		cancel: Arc<AtomicBool>,
	) -> Self {
		let client =
			github::Client::new(settings.token().map(str::to_string)).unwrap_or_else(|error| {
				log::error!("cannot build HTTP client: {error}");
				github::Client::new(None).expect("HTTP client without token")
			});

		let newest_check = (
			state.apps
			. values()
			. filter_map(|app| app.last_checked)
			. max()
			. unwrap_or(0)
		);
		let mut last_auto_check = newest_check;
		if last_auto_check == 0 && !settings.check_on_start {
			last_auto_check = now_unix();
		}

		Self {
			paths,
			settings,
			apps,
			state,
			client,
			events,
			cancel,
			paused: false,
			last_auto_check,
		}
	}

	fn run(&mut self, commands: Receiver<Command>) {
		loop {
			let timeout = self.timeout();
			match commands.recv_timeout(timeout) {
				Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
				Ok(command) => self.handle(command),
				Err(RecvTimeoutError::Timeout) => {
					if self.should_auto_check() {
						self.last_auto_check = now_unix();
						self.check_all();
					}
				}
			}
		}
		self.save_state();
		log::info!("worker stopped");
	}

	fn handle(&mut self, command: Command) {
		match command {
			Command::SetConfig { settings, apps } => {
				if settings.token() != self.settings.token() {
					match github::Client::new(settings.token().map(str::to_string)) {
						Ok(client) => self.client = client,
						Err(error) => log::warn!("cannot update HTTP client: {error}"),
					}
				}
				self.settings = settings;
				self.apps = apps;
				self.state.retain_apps(&self.apps);
				let newest = (
					self.state.apps
					. values()
					. filter_map(|app| app.last_checked)
					. max()
					. unwrap_or(0)
				);
				self.last_auto_check = self.last_auto_check.max(newest);
			}
			Command::CheckAll => {
				self.check_all();
			}
			Command::Check { id } => {
				if let Some(app) = self.apps.iter().find(|app| app.id == id).cloned() {
					self.check_one(&app);
					self.finish_notifications();
					self.predownload_available();
				}
			}
			Command::Install { id } => {
				self.cancel.store(false, Ordering::SeqCst);
				let _ = self.install_one(&id, false);
			}
			Command::InstallAll => {
				self.install_all();
			}
			Command::SetPaused(paused) => {
				self.paused = paused;
				log::info!("automatic checks paused: {paused}");
			}
			Command::Shutdown => {}
		}
	}

	fn timeout(&self) -> Duration {
		if self.paused {
			return Duration::from_secs(30);
		}
		let Some(interval) = self.settings.interval_seconds() else {
			return Duration::from_secs(300);
		};
		if self.last_auto_check == 0 {
			return Duration::from_secs(2);
		}
		let now = now_unix();
		let due = self.last_auto_check.saturating_add(interval);
		if due <= now {
			Duration::from_secs(1)
		} else {
			Duration::from_secs((due - now).min(300))
		}
	}

	fn should_auto_check(&self) -> bool {
		if self.paused || self.apps.is_empty() {
			return false;
		}
		let Some(interval) = self.settings.interval_seconds() else {
			return false;
		};
		if self.last_auto_check == 0 {
			return self.settings.check_on_start;
		}
		now_unix() >= self.last_auto_check.saturating_add(interval)
	}

	fn check_all(&mut self) {
		if self.apps.is_empty() {
			return;
		}
		self.cancel.store(false, Ordering::SeqCst);
		log::info!("checking {} apps", self.apps.len());
		let apps = self.apps.clone();
		for app in &apps {
			self.check_one(app);
		}
		self.last_auto_check = now_unix();
		self.finish_notifications();
		self.predownload_available();
		self.save_state();
	}

	fn check_one(&mut self, app: &AppConfig) {
		let _ = self.events.send(Event::CheckStarted { id: app.id.clone() });
		if app.is_direct() {
			self.check_direct(app);
			return;
		}
		let etag = (
			self.state.apps
			. get(&app.id)
			. and_then(|state| state.etag.clone())
		);

		let fetched = (
			self.client
			. fetch_releases(&app.owner, &app.repo, etag.as_deref())
		);

		let now = now_unix();
		let mut outcome_latest: Option<LatestRelease> = None;
		let mut outcome_error: Option<String> = None;

		match fetched {
			Ok(fetched) => {
				let _ = self.events.send(Event::Rate {
					rate: fetched.rate.clone(),
				});

				let entry = self.state.apps.entry(app.id.clone()).or_default();
				entry.last_checked = Some(now);
				if let Some(etag) = fetched.etag.clone() {
					entry.etag = Some(etag);
				}

				if fetched.not_modified {
					outcome_latest = entry.latest.clone();
					outcome_error = entry.last_error.clone();
				} else {
					match select::select(&fetched.releases, app) {
						Ok(Some(selection)) => {
							let latest = github::latest_from_release(
								selection.release,
								selection.asset,
							);
							if entry.latest.as_ref().map(|old| &old.tag) != Some(&latest.tag) {
								entry.downloaded = None;
							}
							entry.latest = Some(latest.clone());
							entry.last_error = None;
							outcome_latest = Some(latest);
						}
						Ok(None) => {
							entry.latest = None;
							entry.downloaded = None;
							entry.last_error = None;
						}
						Err(error) => {
							let message = error.to_string();
							log::warn!("{}: {message}", app.display_name());
							entry.last_error = Some(message.clone());
							outcome_error = Some(message);
							outcome_latest = entry.latest.clone();
						}
					}
				}
			}
			Err(error) => {
				let message = error.to_string();
				log::warn!("{}: {message}", app.display_name());
				let entry = self.state.apps.entry(app.id.clone()).or_default();
				entry.last_checked = Some(now);
				entry.last_error = Some(message.clone());
				outcome_error = Some(message);
				outcome_latest = entry.latest.clone();
			}
		}

		let _ = self.events.send(Event::CheckFinished {
			id: app.id.clone(),
			latest: outcome_latest,
			error: outcome_error,
			checked_at: now,
		});
		self.save_state();
	}

	fn check_direct(&mut self, app: &AppConfig) {
		let cached = (
			self
			. state
			. apps
			. get(&app.id)
			. and_then(|entry| entry.latest.clone())
		);
		// Only send the validator when there is a release to fall back on.
		let etag = cached.as_ref().and_then(|_| {
			self
			. state
			. apps
			. get(&app.id)
			. and_then(|entry| entry.etag.clone())
		});
		let now = now_unix();
		let mut outcome_latest = None;
		let mut outcome_error = None;

		match direct::check(self.client.http(), app, etag.as_deref()) {
			Ok(checked) => {
				let entry = self.state.apps.entry(app.id.clone()).or_default();
				entry.last_checked = Some(now);
				if let Some(etag) = checked.etag {
					entry.etag = Some(etag);
				}
				if checked.not_modified {
					outcome_latest = entry.latest.clone();
					outcome_error = entry.last_error.clone();
				} else if let Some(latest) = checked.latest {
					if entry.latest.as_ref().map(|old| &old.tag) != Some(&latest.tag) {
						entry.downloaded = None;
					}
					entry.latest = Some(latest.clone());
					entry.last_error = None;
					outcome_latest = Some(latest);
				} else {
					entry.latest = None;
					entry.downloaded = None;
					entry.last_error = None;
				}
			}
			Err(error) => {
				let message = error.to_string();
				log::warn!("{}: {message}", app.display_name());
				let entry = self.state.apps.entry(app.id.clone()).or_default();
				entry.last_checked = Some(now);
				entry.last_error = Some(message.clone());
				outcome_error = Some(message);
				outcome_latest = entry.latest.clone();
			}
		}

		let _ = self.events.send(Event::CheckFinished {
			id: app.id.clone(),
			latest: outcome_latest,
			error: outcome_error,
			checked_at: now,
		});
		self.save_state();
	}

	fn finish_notifications(&mut self) {
		if !self.settings.notifications {
			return;
		}

		let mut newly: Vec<(String, String, String)> = Vec::new();
		for app in &self.apps {
			let Some(state) = self.state.apps.get(&app.id) else {
				continue;
			};
			let Some(latest) = &state.latest else {
				continue;
			};
			if !latest.is_newer_than(&app.installed_version) {
				continue;
			}
			let already_notified = state.notified_tag.as_deref() == Some(latest.tag.as_str());
			if self.settings.notify_only_new && already_notified {
				continue;
			}
			newly.push((app.id.clone(), latest.tag.clone(), app.display_name()));
		}

		if newly.is_empty() {
			return;
		}

		let count = newly.len();
		let title = if count == 1 {
			"1 new update".to_string()
		} else {
			format!("{count} new updates")
		};
		let names: Vec<String> = (
			newly
			. iter()
			. take(4)
			. map(|(_, _, name)| name.clone())
			. collect()
		);
		let body = if count <= 4 {
			names.join(", ")
		} else {
			format!("{} and {} more", names.join(", "), count - 4)
		};
		let _ = self.events.send(Event::Notify { title, body });

		for (id, tag, _) in newly {
			if let Some(state) = self.state.apps.get_mut(&id) {
				state.notified_tag = Some(tag);
			}
		}
		self.save_state();
	}

	fn predownload_available(&mut self) {
		let apps = self.apps.clone();
		for app in &apps {
			if !app.predownload(&self.settings) {
				continue;
			}
			let Some(latest) = (
				self
				. state
				. apps
				. get(&app.id)
				. and_then(|state| state.latest.clone())
			) else {
				continue;
			};
			if !latest.is_newer_than(&app.installed_version) {
				continue;
			}
			let already_downloaded = (
				self
				. state
				. apps
				. get(&app.id)
				. and_then(|state| state.downloaded.as_ref())
				. is_some_and(|downloaded| {
					downloaded.tag == latest.tag && downloaded.path.exists()
				})
			);
			if already_downloaded {
				continue;
			}
			let _ = self.download_asset(app, &latest, true);
		}
	}

	fn download_asset(
		&mut self,
		app: &AppConfig,
		latest: &LatestRelease,
		automatic: bool,
	) -> Option<PathBuf> {
		let safe_tag = sanitize(&latest.tag);
		let safe_asset = sanitize(&latest.asset_name);
		let destination = (
			self
			. paths
			. app_cache_dir(&app.id)
			. join(safe_tag)
			. join(safe_asset)
		);

		let _ = self.events.send(Event::DownloadProgress {
			id: app.id.clone(),
			done: 0,
			total: Some(latest.asset_size),
		});

		let sender = self.events.clone();
		let id = app.id.clone();
		let mut last_report = 0u64;
		// Never send the GitHub token to a direct third-party URL.
		let token = if app.is_direct() {
			None
		} else {
			self.client.token()
		};
		let result = download::download_to(
			self.client.http(),
			token,
			&latest.asset_url,
			&destination,
			&self.cancel,
			&mut |done, total| {
				if done.saturating_sub(last_report) > 256 * 1024 || done == total.unwrap_or(0) {
					last_report = done;
					let _ = sender.send(Event::DownloadProgress {
						id: id.clone(),
						done,
						total,
					});
				}
			},
		);

		match result {
			Ok(size) => {
				let state = self.state.apps.entry(app.id.clone()).or_default();
				state.downloaded = Some(config::DownloadedAsset {
					tag: latest.tag.clone(),
					asset_name: latest.asset_name.clone(),
					path: destination.clone(),
					size,
					downloaded_at: now_unix(),
				});
				let _ = self.events.send(Event::DownloadFinished {
					id: app.id.clone(),
					path: Some(destination.clone()),
					error: None,
					automatic,
				});
				self.save_state();
				log::info!("downloaded {} ({})", latest.asset_name, format_bytes(size));
				Some(destination)
			}
			Err(error) => {
				let message = error.to_string();
				log::warn!("download failed for {}: {message}", app.display_name());
				let _ = self.events.send(Event::DownloadFinished {
					id: app.id.clone(),
					path: None,
					error: Some(message.clone()),
					automatic,
				});
				None
			}
		}
	}

	fn install_one(&mut self, app_id: &str, quiet: bool) -> Result<String, String> {
		let app = (
			self
			. apps
			. iter()
			. find(|app| app.id == app_id)
			. cloned()
			. ok_or_else(|| "app no longer configured".to_string())?
		);
		let latest = (
			self
			. state
			. apps
			. get(&app.id)
			. and_then(|state| state.latest.clone())
			. ok_or_else(|| "no release information yet; check for updates first".to_string())?
		);

		if !latest.is_newer_than(&app.installed_version) {
			return Err("already up to date".to_string());
		}

		let Some(kind) = select::AssetKind::from_name(&latest.asset_name) else {
			let message = format!(
				"`{}` is not a .zip, .exe or .AppImage asset",
				latest.asset_name,
			);
			let _ = self.events.send(Event::InstallFinished {
				id: app.id.clone(),
				version: latest.tag.clone(),
				error: Some(message.clone()),
				relaunched: false,
			});
			return Err(message);
		};

		let is_self = self_update::is_self_app(&app);
		if is_self && !self_update::self_asset_allowed(kind) {
			let message = format!(
				"`{}` cannot replace Upgradium on this platform; check the asset pattern",
				latest.asset_name,
			);
			let _ = self.events.send(Event::InstallFinished {
				id: app.id.clone(),
				version: latest.tag.clone(),
				error: Some(message.clone()),
				relaunched: false,
			});
			return Err(message);
		}

		let _ = (
			self.events
			. send(Event::InstallStarted { id: app.id.clone() })
		);

		let cached = (
			self.state.apps
			. get(&app.id)
			. and_then(|state| state.downloaded.clone())
			. filter(|downloaded| {
				downloaded.tag == latest.tag
				&& downloaded.path.exists()
				&& (latest.asset_size == 0 || downloaded.size == latest.asset_size)
			})
		);

		let asset_path = match cached {
			Some(downloaded) => downloaded.path,
			None => match self.download_asset(&app, &latest, false) {
				Some(path) => path,
				None => {
					let message = "download failed".to_string();
					let _ = self.events.send(Event::InstallFinished {
						id: app.id.clone(),
						version: latest.tag.clone(),
						error: Some(message.clone()),
						relaunched: false,
					});
					return Err(message);
				}
			},
		};

		#[cfg(target_os = "macos")]
		if is_self {
			match self.stage_macos_self(&app, &latest, &asset_path) {
				Ok(()) => return Ok(latest.tag),
				Err(message) => {
					let _ = self.events.send(Event::InstallFinished {
						id: app.id.clone(),
						version: latest.tag.clone(),
						error: Some(message.clone()),
						relaunched: false,
					});
					return Err(message);
				}
			}
		}

		let running = process::processes_using(&app.install_dir);
		if !running.is_empty() {
			let names = process_names(&running);
			let closed = if app.allow_graceful_close {
				log::info!("asking {} to close before updating", names);
				process::request_close(&running);
				process::wait_until_closed(&app.install_dir, Duration::from_secs(10)).is_empty()
			} else {
				false
			};
			if !closed {
				let message = format!("{names} is still running; close it and retry");
				let _ = self.events.send(Event::InstallFinished {
					id: app.id.clone(),
					version: latest.tag.clone(),
					error: Some(message.clone()),
					relaunched: false,
				});
				return Err(message);
			}
		}

		install::cleanup_staging(&app.install_dir);

		let request = InstallRequest {
			install_dir: &app.install_dir,
			version: &latest.tag,
			source: &app.source(),
			asset_name: &latest.asset_name,
			basename: app.install_basename.as_deref(),
			clean_install: app.clean_install,
			backup_sets: self.settings.backup_sets,
			strip_root: app.strip_root,
			include: &app.include,
			exclude: &app.exclude,
		};

		let result = install::install_asset(
			&asset_path, &request, &self.cancel, &mut |_done, _total| {}
		);

		match result {
			Ok(report) => {
				log::info!(
					"installed {} {} ({} files, {})",
					app.display_name(),
					latest.tag,
					report.files,
					format_bytes(report.bytes)
				);

				if let Some(configured) = self.apps.iter_mut().find(|item| item.id == app.id) {
					configured.installed_version = latest.tag.clone();
				}
				let apps_file = AppsFile {
					schema: APPS_SCHEMA,
					apps: self.apps.clone(),
				};
				if let Err(error) = config::save_apps(&self.paths, &apps_file) {
					log::warn!("cannot persist installed version: {error}");
				}

				if let Some(state) = self.state.apps.get_mut(&app.id) {
					state.notified_tag = Some(latest.tag.clone());
					state.downloaded = None;
				}

				let _ = fs::remove_file(&asset_path);
				if let Some(parent) = asset_path.parent() {
					let _ = fs::remove_dir(parent);
				}
				self.save_state();

				let mut relaunched = false;
				if app.relaunch && !is_self {
					let candidate = report.launch.clone().or_else(|| {
						platform::launch_candidate(&app.install_dir, &app.display_name())
					});
					if let Some(candidate) = candidate {
						relaunched = platform::launch_detached(&candidate).is_ok();
					}
				}

				if !quiet && self.settings.notifications && !is_self {
					let _ = self.events.send(Event::Notify {
						title: format!("{} updated", app.display_name()),
						body: format!("{} is now {}.", app.display_name(), latest.tag),
					});
				}

				let _ = self.events.send(Event::InstallFinished {
					id: app.id.clone(),
					version: latest.tag.clone(),
					error: None,
					relaunched,
				});

				if is_self {
					// `report.launch` is the newly written file when the asset
					// was renamed (for example a versioned AppImage). Fall back
					// to the running executable for zip installs.
					let target = (
						report
						. launch
						. clone()
						. or_else(self_update::current_launch_path)
					);
					if let Some(target) = target {
						let _ = self.events.send(Event::SelfUpdateReady {
							id: app.id.clone(),
							version: latest.tag.clone(),
							target: Some(target),
							staged_bundle: None,
							target_bundle: None,
						});
					}
				}
				Ok(latest.tag)
			}
			Err(error) => {
				let message = error.to_string();
				log::warn!("install failed for {}: {message}", app.display_name());
				let _ = self.events.send(Event::InstallFinished {
					id: app.id.clone(),
					version: latest.tag.clone(),
					error: Some(message.clone()),
					relaunched: false,
				});
				Err(message)
			}
		}
	}

	#[cfg(target_os = "macos")]
	fn stage_macos_self(
		&mut self,
		app: &AppConfig,
		latest: &LatestRelease,
		asset_path: &Path,
	) -> std::result::Result<(), String> {
		let staging = (
			self
			. paths
			. cache_dir()
			. join("self-update")
			. join(sanitize(&latest.tag))
		);
		let _ = fs::remove_dir_all(&staging);
		fs::create_dir_all(&staging).map_err(|error| error.to_string())?;

		archive::extract_zip(
			asset_path,
			&staging,
			&ExtractOptions {
				strip_root: false,
				include: Vec::new(),
				exclude: Vec::new(),
			},
			&self.cancel,
		)
		. map_err(|error| error.to_string())?;

		let bundle = (
			fs::read_dir(&staging)
			. map_err(|error| error.to_string())?
			. flatten()
			. map(|entry| entry.path())
			. find(|path| {
				path.is_dir() && (
					path
					. extension()
					. is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
				)
			})
		)
		. ok_or_else(|| "the update archive does not contain an .app bundle".to_string())?;

		if !bundle.join("Contents/MacOS/upgradium").exists() {
			return Err("the update bundle is missing its executable".to_string());
		}
		let target_bundle = (
			self_update::current_bundle()
			. ok_or_else(|| "cannot locate the running Upgradium.app".to_string())?
		);

		let _ = fs::remove_file(asset_path);
		if let Some(parent) = asset_path.parent() {
			let _ = fs::remove_dir(parent);
		}
		if let Some(state) = self.state.apps.get_mut(&app.id) {
			state.notified_tag = Some(latest.tag.clone());
			state.downloaded = None;
		}
		self.save_state();

		log::info!(
			"staged Upgradium {} for a bundle swap at {}",
			latest.tag,
			target_bundle.display()
		);
		let _ = self.events.send(Event::SelfUpdateReady {
			id: app.id.clone(),
			version: latest.tag.clone(),
			target: None,
			staged_bundle: Some(bundle),
			target_bundle: Some(target_bundle),
		});
		Ok(())
	}

	fn install_all(&mut self) {
		self.cancel.store(false, Ordering::SeqCst);
		let candidates: Vec<String> = (
			self.apps
			. iter()
			. filter(|app| {
				!self_update::is_self_app(app) && (
					self.state.apps
					. get(&app.id)
					. is_some_and(|state| state.update_available(app))
				)
			})
			. map(|app| app.id.clone())
			. collect()
		);

		if candidates.is_empty() {
			let _ = self.events.send(Event::BatchFinished {
				updated: 0,
				failed: Vec::new(),
			});
			return;
		}

		log::info!("installing {} updates", candidates.len());
		let mut updated = 0usize;
		let mut failures: Vec<(String, String)> = Vec::new();

		for id in candidates {
			let name = (
				self.apps
				. iter()
				. find(|app| app.id == id)
				. map(AppConfig::display_name)
				. unwrap_or_else(|| id.clone())
			);
			match self.install_one(&id, true) {
				Ok(_) => updated += 1,
				Err(error) => failures.push((name, error)),
			}
		}

		if self.settings.notifications {
			let (title, body) = if failures.is_empty() {
				(
					if updated == 1 {
						"1 update installed".to_string()
					} else {
						format!("{updated} updates installed")
					},
					"Everything is up to date.".to_string(),
				)
			} else {
				let names: Vec<&str> = (
					failures
					. iter()
					. take(3)
					. map(|(name, _)| name.as_str())
					. collect()
				);
				(
					format!("{updated} installed, {} failed", failures.len()),
					format!("Could not update: {}", names.join(", ")),
				)
			};
			let _ = self.events.send(Event::Notify { title, body });
		}

		let _ = self.events.send(Event::BatchFinished {
			updated,
			failed: failures,
		});
		self.save_state();
	}

	fn save_state(&self) {
		if let Err(error) = config::save_state(&self.paths, &self.state) {
			log::warn!("cannot save state: {error}");
		}
	}
}

fn process_names(processes: &[process::RunningProcess]) -> String {
	processes
	. iter()
	. take(3)
	. map(|process| process.display_name().to_string())
	. collect::<Vec<_>>()
	. join(", ")
}

fn sanitize(value: &str) -> String {
	let mut safe: String = (
		value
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
	safe.truncate(80);
	if safe.is_empty() {
		safe.push_str("asset");
	}
	safe
}
