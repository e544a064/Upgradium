use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use upgradium_core::autostart;
use upgradium_core::config::{
	self, AppConfig, AppsFile, DataIssue, LatestRelease, APPS_SCHEMA, SETTINGS_SCHEMA, Settings,
	StateFile, STATE_SCHEMA, Theme,
};
use upgradium_core::github::RateLimit;
use upgradium_core::paths::Paths;
use upgradium_core::platform;
use upgradium_core::self_update;
use upgradium_core::util::{format_age, now_unix};

use crate::single_instance::InstanceGuard;
use crate::taskbar::TaskbarBadge;
use crate::tray::{Tray, TrayAction};
use crate::ui::edit::EditForm;
use crate::ui::{self, theme, widgets::IconCache};
use crate::worker::{self, Command, Event, WorkerHandle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
	Library,
	Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStatus {
	Idle,
	Checking,
	Downloading,
	Installing,
	UpToDate,
	UpdateAvailable,
	Error,
	RestartRequired,
}

pub struct AppRow {
	pub config: AppConfig,
	pub status: RowStatus,
	pub latest: Option<LatestRelease>,
	pub error: Option<String>,
	pub checked_at: Option<u64>,
	pub progress: Option<(u64, Option<u64>)>,
}

impl AppRow {
	pub fn from_config(config: AppConfig, state: &StateFile) -> Self {
		let cached = state.state(&config.id);
		let latest = cached.and_then(|state| state.latest.clone());
		let error = cached.and_then(|state| state.last_error.clone());
		let checked_at = cached.and_then(|state| state.last_checked);
		let status = status_for(latest.as_ref(), &config.installed_version, error.as_deref());
		Self {
			config,
			status,
			latest,
			error,
			checked_at,
			progress: None,
		}
	}

	pub fn update_available(&self) -> bool {
		self.latest
		. as_ref()
		. is_some_and(|latest| latest.is_newer_than(&self.config.installed_version))
	}

	fn recompute_status(&mut self) {
		self.status = status_for(
			self.latest.as_ref(),
			&self.config.installed_version,
			self.error.as_deref(),
		);
	}

	fn refresh_status_if_idle(&mut self) {
		if matches!(
			self.status,
			RowStatus::Checking | RowStatus::Downloading | RowStatus::Installing
		) {
			return;
		}
		self.recompute_status();
	}

	fn finish_check(
		&mut self,
		latest: Option<LatestRelease>,
		error: Option<String>,
		checked_at: u64,
	) {
		self.latest = latest;
		self.error = error;
		self.checked_at = Some(checked_at);
		self.progress = None;
		self.recompute_status();
	}

	fn finish_automatic_download(&mut self) {
		self.progress = None;
		self.recompute_status();
	}
}

fn status_for(latest: Option<&LatestRelease>, installed: &str, error: Option<&str>) -> RowStatus {
	let available = latest.is_some_and(|latest| latest.is_newer_than(installed));
	if available {
		RowStatus::UpdateAvailable
	} else if error.is_some() {
		RowStatus::Error
	} else if latest.is_some() {
		RowStatus::UpToDate
	} else {
		RowStatus::Idle
	}
}

pub struct Toast {
	pub text: String,
	pub error: bool,
	pub created: Instant,
}

#[derive(Debug, Clone)]
pub struct PendingSelfUpdate {
	pub version: String,
	pub target: Option<PathBuf>,
	pub staged_bundle: Option<PathBuf>,
	pub target_bundle: Option<PathBuf>,
}

pub struct App {
	pub paths: Paths,
	pub settings: Settings,
	pub apps: Vec<AppRow>,
	pub state: StateFile,
	pub view: View,
	pub search: String,
	pub updates_only: bool,
	pub edit: Option<EditForm>,
	pub confirm_remove: Option<(String, String)>,
	pub worker: WorkerHandle,
	pub tray: Option<Tray>,
	pub instance: Option<InstanceGuard>,
	pub toast: Option<Toast>,
	pub rate: RateLimit,
	pub paused: bool,
	pub icons: IconCache,
	pub palette: theme::Palette,
	pub logo: egui::TextureHandle,
	pub quitting: bool,
	pub about_open: bool,
	applied_theme: Theme,
	start_hidden: bool,
	hid_once: bool,
	frames: u64,
	taskbar_badge: TaskbarBadge,
	taskbar_dirty: bool,
	pending_show: bool,
	pending_quit: bool,
	data_issues: Vec<DataIssue>,
	pub pending_self_update: Option<PendingSelfUpdate>,
	self_update_prompt: bool,
}

pub struct AppInit {
	pub paths: Paths,
	pub settings: Settings,
	pub apps: Vec<AppConfig>,
	pub state: StateFile,
	pub instance: Option<InstanceGuard>,
	pub start_hidden: bool,
	pub data_issues: Vec<DataIssue>,
}

impl App {
	pub fn new(cc: &eframe::CreationContext<'_>, init: AppInit) -> Self {
		let settings = init.settings.normalized();
		theme::install_fonts(&cc.egui_ctx);
		theme::apply(&cc.egui_ctx, settings.theme);
		let palette = theme::palette(settings.theme);
		let applied_theme = settings.theme;

		let rows: Vec<AppRow> = (
			init.apps
			. into_iter()
			. map(|config| AppRow::from_config(config, &init.state))
			. collect()
		);

		let worker = worker::spawn(
			init.paths.clone(),
			settings.clone(),
			rows.iter().map(|row| row.config.clone()).collect(),
			init.state.clone(),
		);
		let has_data_issues = !init.data_issues.is_empty();
		if has_data_issues {
			worker.send(Command::SetPaused(true));
		}

		let icon_bytes: &[u8] = if cfg!(target_os = "macos") {
			include_bytes!(concat!(
				env!("CARGO_MANIFEST_DIR"),
				"/../../assets/icons/tray-template.png"
			))
		} else {
			include_bytes!(concat!(
				env!("CARGO_MANIFEST_DIR"),
				"/../../assets/icons/tray.png"
			))
		};
		let tray = Tray::create_from_png(icon_bytes);
		if tray.is_none() {
			log::warn!("no tray icon available; window will still open on launch");
		}
		// Without a tray icon a hidden start would leave no way to show the
		// window, so fall back to a normal visible launch.
		let start_hidden = init.start_hidden && tray.is_some();

		Self {
			icons: IconCache::new(init.paths.icons_dir()),
			paths: init.paths,
			settings,
			apps: rows,
			state: init.state,
			view: View::Library,
			search: String::new(),
			updates_only: false,
			edit: None,
			confirm_remove: None,
			worker,
			tray,
			instance: init.instance,
			toast: None,
			rate: RateLimit::default(),
			paused: false,
			palette,
			logo: ui::widgets::logo_texture(&cc.egui_ctx),
			quitting: false,
			about_open: false,
			applied_theme,
			start_hidden,
			hid_once: false,
			frames: 0,
			taskbar_badge: TaskbarBadge::new(),
			taskbar_dirty: true,
			pending_show: false,
			pending_quit: false,
			data_issues: init.data_issues,
			pending_self_update: None,
			self_update_prompt: false,
		}
	}

	pub fn toast(&mut self, text: impl Into<String>, error: bool) {
		self.toast = Some(Toast {
			text: text.into(),
			error,
			created: Instant::now(),
		});
	}

	pub fn show_window(&mut self) {
		self.pending_show = true;
		self.taskbar_dirty = true;
	}

	pub fn update_count(&self) -> usize {
		self.apps
		. iter()
		. filter(|row| {
			row.update_available()
			&& !self_update::is_self_app(&row.config)
		})
		. count()
	}

	pub fn check_now(&mut self) {
		self.worker.send(Command::CheckAll);
		self.toast("Checking for updates…", false);
	}

	pub fn update_all(&mut self) {
		self.worker.send(Command::InstallAll);
		self.toast("Updating all available apps…", false);
	}

	pub fn install(&mut self, id: &str) {
		if let Some(row) = self.apps.iter_mut().find(|row| row.config.id == id) {
			row.status = RowStatus::Downloading;
			row.progress = Some((0, None));
		}
		self.worker.send(Command::Install { id: id.to_string() });
	}

	pub fn toggle_pause(&mut self) {
		self.paused = !self.paused;
		self.worker.send(Command::SetPaused(self.paused));
		if let Some(tray) = &mut self.tray {
			tray.set_paused(self.paused);
		}
		self.toast(
			if self.paused {
				"Automatic checks paused"
			} else {
				"Automatic checks resumed"
			},
			false,
		);
	}

	pub fn apply_recovery(&mut self, fresh: bool) {
		if let Err(error) = config::backup_data_files(&self.paths) {
			log::warn!("cannot back up data before recovery: {error}");
		}
		if fresh {
			self.settings = Settings::default();
			self.apps.clear();
			self.state = StateFile::default();
			self.edit = None;
			self.view = View::Library;
		}
		self.settings = self.settings.clone().normalized();
		self.settings.schema = SETTINGS_SCHEMA;
		self.state.schema = STATE_SCHEMA;
		let apps_file = AppsFile {
			schema: APPS_SCHEMA,
			apps: self.apps.iter().map(|row| row.config.clone()).collect(),
		};
		let saved = (
			config::save_settings(&self.paths, &self.settings)
			. and_then(|_| config::save_apps(&self.paths, &apps_file))
			. and_then(|_| config::save_state(&self.paths, &self.state))
		);
		if let Err(error) = saved {
			self.toast(format!("Cannot save recovered data: {error}"), true);
		}
		if let Err(error) = autostart::set_autostart(
			self.settings.start_at_login, self.settings.start_hidden
		) {
			log::warn!("cannot update autostart after recovery: {error}");
		}
		self.data_issues.clear();
		self.worker.send(Command::SetPaused(false));
		self.sync_worker();
		self.toast(
			if fresh {
				"Started with fresh data"
			} else {
				"Kept the data that could be read"
			},
			false,
		);
	}

	pub fn restart_for_self_update(&mut self) {
		let Some(pending) = self.pending_self_update.clone() else {
			return;
		};
		let result = if let (Some(staged), Some(target_bundle)) = (
			pending.staged_bundle.as_deref(),
			pending.target_bundle.as_deref(),
		) {
			#[cfg(target_os = "macos")]
			{
				self_update::spawn_bundle_swap(staged, target_bundle, &self.paths.data_dir)
			}
			#[cfg(not(target_os = "macos"))]
			{
				let _ = (staged, target_bundle);
				Err(upgradium_core::Error::other(
					"bundle swap is only supported on macOS",
				))
			}
		} else if let Some(target) = &pending.target {
			self_update::spawn_relaunch(target, std::process::id(), &self.paths.data_dir)
		} else {
			Err(upgradium_core::Error::other(
				"no restart target is available for this update",
			))
		};

		match result {
			Ok(()) => {
				self.self_update_prompt = false;
				self.quitting = true;
				self.pending_quit = true;
				self.worker.send(Command::Shutdown);
			}
			Err(error) => self.toast(format!("Cannot restart: {error}"), true),
		}
	}

	fn draw_self_update_modal(&mut self, ctx: &egui::Context) {
		if !self.self_update_prompt {
			return;
		}
		let Some(pending) = self.pending_self_update.clone() else {
			self.self_update_prompt = false;
			return;
		};
		let palette = self.palette;
		let mut restart = false;
		let mut later = false;

		egui::Modal::new(egui::Id::unique("self_update")).show(ctx, |ui| {
			ui.set_max_width(460.0);
			ui.label(
				egui::RichText::new("Restart to finish updating")
				. font(theme::semibold(20.0)),
			);
			ui.add_space(4.0);
			ui.label(format!(
				"Upgradium {} is ready. The running version keeps working until you restart.",
				pending.version
			));
			ui.add_space(10.0);
			ui.horizontal(|ui| {
				if (
					ui
					. add(ui::widgets::primary_button("Restart now", palette))
					. clicked()
				) {
					restart = true;
				}
				if (
					ui
					. add(ui::widgets::secondary_button("Later", palette))
					. clicked()
				) {
					later = true;
				}
			});
		});

		if restart {
			self.restart_for_self_update();
		} else if later {
			self.self_update_prompt = false;
		}
	}

	fn draw_recovery_modal(&mut self, ctx: &egui::Context) {
		if self.data_issues.is_empty() {
			return;
		}
		let palette = self.palette;
		let mut choice: Option<bool> = None;
		egui::Modal::new(egui::Id::unique("data_recovery")).show(ctx, |ui| {
			ui.set_max_width(560.0);
			ui.label(
				egui::RichText::new("Data could not be loaded normally")
				. font(theme::semibold(20.0)),
			);
			ui.add_space(4.0);
			ui.label(
				egui::RichText::new("This can happen after a downgrade or if the data files were corrupted.")
				. size(12.5)
				. color(palette.muted),
			);
			ui.add_space(8.0);
			egui::ScrollArea::vertical()
			. max_height(140.0)
			. show(ui, |ui| {
				for issue in &self.data_issues {
					ui.label(
						egui::RichText::new(format!("{}: {}", issue.file, issue.detail))
						. size(11.5)
						. color(palette.warn),
					);
				}
			});
			ui.add_space(10.0);
			ui.horizontal(|ui| {
				if (
					ui
					. add(ui::widgets::primary_button(
						"Best effort (keep what can be read)",
						palette,
					))
					. clicked()
				) {
					choice = Some(false);
				}
				if (
					ui
					. add(
						egui::Button::new(
							egui::RichText::new("Start from scratch").color(palette.danger),
						)
						. fill(palette.surface_2)
						. stroke(egui::Stroke::new(1.0, palette.danger))
						. corner_radius(egui::CornerRadius::same(8)),
					)
					. clicked()
				) {
					choice = Some(true);
				}
			});
			ui.add_space(6.0);
			ui.label(
				egui::RichText::new("Best effort immediately rewrites the files in the current format. A backup is kept in data/backups.")
				. size(10.5)
				. color(palette.muted),
			);
		});
		if let Some(fresh) = choice {
			self.apply_recovery(fresh);
		}
	}

	pub fn persist_config(&mut self) {		let apps_file = AppsFile {
			schema: APPS_SCHEMA,
			apps: self.apps.iter().map(|row| row.config.clone()).collect(),
		};
		if let Err(error) = config::save_apps(&self.paths, &apps_file) {
			self.toast(format!("Cannot save apps: {error}"), true);
		}
		if let Err(error) = config::save_settings(&self.paths, &self.settings) {
			self.toast(format!("Cannot save settings: {error}"), true);
		}
		self.sync_worker();
	}

	pub fn persist_apps_only(&mut self) {
		let apps_file = AppsFile {
			schema: APPS_SCHEMA,
			apps: self.apps.iter().map(|row| row.config.clone()).collect(),
		};
		if let Err(error) = config::save_apps(&self.paths, &apps_file) {
			self.toast(format!("Cannot save apps: {error}"), true);
		}
	}

	pub fn sync_worker(&self) {
		self.worker.send(Command::SetConfig {
			settings: self.settings.clone(),
			apps: self.apps.iter().map(|row| row.config.clone()).collect(),
		});
	}

	pub fn apply_settings(&mut self) {
		self.settings = self.settings.clone().normalized();

		let autostart_result = autostart::set_autostart(
			self.settings.start_at_login,
			self.settings.start_hidden,
		);
		if let Err(error) = autostart_result {
			self.toast(format!("Cannot update autostart: {error}"), true);
		}

		if self.settings.theme != self.applied_theme {
			self.applied_theme = self.settings.theme;
			self.palette = theme::palette(self.settings.theme);
		}
		self.persist_config();
		self.toast("Settings saved", false);
	}

	pub fn apply_edit(&mut self, form: EditForm) {
		let is_new = form.is_new();
		match form.build() {
			Ok(config) => {
				if is_new {
					self.apps
					. push(AppRow::from_config(config.clone(), &self.state));
				} else {
					let existing = self
						.apps
						. iter_mut()
						. find(|row| row.config.id == config.id);
					if let Some(row) = existing {
						row.config = config.clone();
						row.refresh_status_if_idle();
					}
				}
				self.settings.onboarding_done = true;
				self.persist_config();
				self.worker.send(Command::Check {
					id: config.id.clone(),
				});
				self.edit = None;
				self.view = View::Library;
				self.toast(if is_new { "App added" } else { "Changes saved" }, false);
			}
			Err(error) => {
				let mut form = form;
				form.error = Some(error);
				self.edit = Some(form);
			}
		}
	}

	pub fn remove_app(&mut self, id: &str) {
		let name = (
			self.apps
			. iter()
			. find(|row| row.config.id == id)
			. map(|row| row.config.display_name())
			. unwrap_or_else(|| "App".to_string())
		);
		self.apps.retain(|row| row.config.id != id);
		self.state.apps.remove(id);
		self.confirm_remove = None;
		self.persist_config();
		self.toast(format!("{name} was removed from the list"), false);
	}

	pub fn open_folder(&mut self, id: &str) {
		if let Some(row) = self.apps.iter().find(|row| row.config.id == id) {
			let result = platform::open_path(&row.config.install_dir);
			if let Err(error) = result {
				self.toast(error.to_string(), true);
			}
		}
	}

	pub fn last_checked(&self) -> Option<u64> {
		self.apps.iter().filter_map(|row| row.checked_at).max()
	}

	pub fn status_line(&self) -> String {
		if let Some(pending) = &self.pending_self_update {
			return format!(
				"Upgradium {} is ready · restart to apply",
				pending.version
			);
		}
		let updates = self.update_count();
		let updated = match self.last_checked() {
			Some(when) => format!("checked {}", format_age(now_unix().saturating_sub(when))),
			None => "not checked yet".to_string(),
		};
		match updates {
			0 => format!("Up to date · {updated}"),
			1 => format!("1 update available · {updated}"),
			count => format!("{count} updates available · {updated}"),
		}
	}

	fn poll_worker_events(&mut self) {
		while let Ok(event) = self.worker.events.try_recv() {
			match event {
				Event::CheckStarted { id } => {
					if let Some(row) = self.apps.iter_mut().find(|row| row.config.id == id) {
						row.status = RowStatus::Checking;
					}
				}
				Event::CheckFinished {
					id,
					latest,
					error,
					checked_at,
				} => {
					if let Some(row) = self.apps.iter_mut().find(|row| row.config.id == id) {
						row.finish_check(latest.clone(), error.clone(), checked_at);
						if (
							self.pending_self_update.is_some()
							&& self_update::is_self_app(&row.config)
						) {
							row.status = RowStatus::RestartRequired;
						}
					}
					let state = self.state.apps.entry(id).or_default();
					state.latest = latest;
					state.last_checked = Some(checked_at);
					state.last_error = error;
				}
				Event::DownloadProgress { id, done, total } => {
					if let Some(row) = self.apps.iter_mut().find(|row| row.config.id == id) {
						row.status = RowStatus::Downloading;
						row.progress = Some((done, total));
					}
				}
				Event::DownloadFinished {
					id,
					path,
					error,
					automatic,
				} => {
					if let Some(row) = self.apps.iter_mut().find(|row| row.config.id == id) {
						if automatic {
							row.finish_automatic_download();
							if let Some(error) = error {
								log::debug!(
									"pre-download failed for {}: {error}",
									row.config.display_name()
								);
							}
						} else if let Some(error) = error {
							row.progress = None;
							row.status = RowStatus::Error;
							row.error = Some(error.clone());
							self.toast(format!("Download failed: {error}"), true);
						} else if path.is_some() {
							row.progress = None;
							row.status = RowStatus::Installing;
						}
					}
				}
				Event::InstallStarted { id } => {
					if let Some(row) = self.apps.iter_mut().find(|row| row.config.id == id) {
						row.status = RowStatus::Installing;
						row.progress = None;
					}
				}
				Event::InstallFinished {
					id,
					version,
					error,
					relaunched,
				} => {
					let name = (
						self.apps
						. iter()
						. find(|row| row.config.id == id)
						. map(|row| row.config.display_name())
						. unwrap_or_else(|| id.clone())
					);
					if let Some(row) = self.apps.iter_mut().find(|row| row.config.id == id) {
						row.progress = None;
						match &error {
							None => {
								row.config.installed_version = version.clone();
								row.error = None;
								row.status = RowStatus::UpToDate;
								self.toast(
									if relaunched {
										format!("{name} updated to {version} and restarted")
									} else {
										format!("{name} updated to {version}")
									},
									false,
								);
							}
							Some(message) => {
								row.error = Some(message.clone());
								row.status = RowStatus::Error;
								self.toast(format!("{name}: {message}"), true);
							}
						}
					}
					self.persist_apps_only();
					if let Some(state) = self.state.apps.get_mut(&id) {
						state.downloaded = None;
					}
				}
				Event::SelfUpdateReady {
					id,
					version,
					target,
					staged_bundle,
					target_bundle,
				} => {
					if let Some(row) = self.apps.iter_mut().find(|row| row.config.id == id) {
						row.progress = None;
						row.status = RowStatus::RestartRequired;
					}
					self.pending_self_update = Some(PendingSelfUpdate {
						version: version.clone(),
						target,
						staged_bundle,
						target_bundle,
					});
					self.self_update_prompt = true;
					if self.settings.notifications {
						crate::notify::show(
							"Upgradium update ready",
							&format!("Restart to apply {version}."),
						);
					}
				}
				Event::BatchFinished { updated, failed } => {
					if failed.is_empty() {
						if updated > 0 {
							self.toast(
								if updated == 1 {
									"1 update installed".to_string()
								} else {
									format!("{updated} updates installed")
								},
								false,
							);
						} else {
							self.toast("No updates to install", false);
						}
					} else {
						let names: Vec<&str> = (
							failed
							. iter()
							. take(3)
							. map(|(name, _)| name.as_str())
							. collect()
						);
						self.toast(
							format!(
								"{} updated, {} failed: {}",
								updated,
								failed.len(),
								names.join(", ")
							),
							true,
						);
					}
				}
				Event::Notify { title, body } => {
					crate::notify::show(&title, &body);
					self.toast(format!("{title} — {body}"), false);
				}
				Event::Rate { rate } => {
					self.rate = rate;
				}
			}
		}
	}

	fn poll_tray(&mut self) {
		let Some(tray) = &self.tray else {
			return;
		};
		let actions = tray.poll();
		for action in actions {
			match action {
				TrayAction::Open => self.show_window(),
				TrayAction::CheckNow => self.check_now(),
				TrayAction::TogglePause => self.toggle_pause(),
				TrayAction::Restart => self.restart_for_self_update(),
				TrayAction::Quit => {
					self.quitting = true;
					self.pending_quit = true;
					self.worker.send(Command::Shutdown);
				}
			}
		}
	}

	fn update_tray(&mut self, count: usize) {
		let paused = self.paused;
		let pending = (
			self
			. pending_self_update
			. as_ref()
			. map(|pending| pending.version.clone())
		);
		if let Some(tray) = &mut self.tray {
			tray.set_updates(count);
			tray.set_paused(paused);
			tray.set_restart_pending(pending.as_deref());
		}
	}

	fn draw_toast(&mut self, ui: &mut egui::Ui) {
		let Some(toast) = &self.toast else {
			return;
		};
		if toast.created.elapsed() > Duration::from_secs(7) {
			self.toast = None;
			return;
		}

		let palette = self.palette;
		egui::Panel::bottom("toast_panel")
		. frame(
			egui::Frame::new()
			. fill(egui::Color32::TRANSPARENT)
			. inner_margin(egui::Margin::symmetric(0, 16)),
		)
		. show(ui, |ui| {
			ui.vertical_centered(|ui| {
				let fill = if toast.error {
					palette.danger.gamma_multiply(0.18)
				} else {
					palette.surface_2
				};
				let stroke = if toast.error {
					palette.danger
				} else {
					palette.border
				};
				egui::Frame::new()
				. fill(fill)
				. stroke(egui::Stroke::new(1.0, stroke))
				. corner_radius(egui::CornerRadius::same(10))
				. inner_margin(egui::Margin::symmetric(16, 10))
				. show(ui, |ui| {
					ui.label(egui::RichText::new(&toast.text).size(12.5).color(
						if toast.error {
							palette.danger
						} else {
							palette.text
						},
					));
				});
				ui.ctx().request_repaint_after(Duration::from_millis(250));
			});
		});
	}
}

impl eframe::App for App {
	fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
		self.frames += 1;

		// eframe shows the window once after the first painted frame. Cloak it
		// first so a hidden start is never composited.
		if self.start_hidden && !self.hid_once {
			set_window_cloaked(&*frame, true);
		}

		if (
			self.instance
			. as_ref()
			. is_some_and(|guard| guard.take_show_request())
		) {
			self.show_window();
		}

		if self.settings.theme != self.applied_theme {
			self.applied_theme = self.settings.theme;
			self.palette = theme::palette(self.settings.theme);
			theme::apply(ctx, self.settings.theme);
		}

		self.poll_worker_events();
		self.poll_tray();
		let update_count = self.update_count();
		self.update_tray(update_count);
		let force_taskbar = (
			std::mem::take(&mut self.taskbar_dirty) || self.frames <= 3
		);
		self.taskbar_badge.update(ctx, &*frame, update_count, force_taskbar);

		// Scroll animations need regular frames; the idle timer would make
		// them advance in slow, chunky steps.
		let interacting = ctx.input(|input| input.is_scrolling() || input.pointer.any_down());
		if interacting {
			ctx.request_repaint();
		} else {
			ctx.request_repaint_after(Duration::from_millis(300));
		}
	}

	fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
		let ctx = ui.ctx().clone();

		if self.pending_quit {
			self.pending_quit = false;
			ctx.send_viewport_cmd(egui::ViewportCommand::Close);
		} else {
			if self.pending_show {
				self.pending_show = false;
				self.taskbar_dirty = true;
				set_window_cloaked(&*frame, false);
				ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
				ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
				ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
			}

			// eframe forces the window visible after the first painted frame,
			// so the initial hide has to happen one frame later.
			if self.start_hidden && !self.hid_once && self.frames >= 2 {
				self.hid_once = true;
				ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
			}

			if (
				ctx.input(|input| input.viewport().close_requested())
				&& !self.quitting
				&& self.tray.is_some()
			) {
				ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
				ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
			}
		}

		ui::library::header(self, ui);
		self.draw_toast(ui);
		match self.view {
			View::Library => ui::library::show(self, ui),
			View::Settings => ui::settings::show(self, ui),
		}
		ui::edit::show(self, &ctx);

		self.draw_remove_confirmation(&ctx);
		self.draw_about(&ctx);
		self.draw_self_update_modal(&ctx);
		self.draw_recovery_modal(&ctx);
	}
}

/// Hide a window from the compositor without changing its native visibility.
/// eframe shows the window once after the first painted frame, so cloaking it
/// first keeps a hidden start from flashing on screen.
#[cfg(windows)]
fn set_window_cloaked(handle: &impl raw_window_handle::HasWindowHandle, cloaked: bool) {
	use raw_window_handle::RawWindowHandle;
	use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};

	let Ok(window) = handle.window_handle() else {
		return;
	};
	let RawWindowHandle::Win32(win32) = window.as_raw() else {
		return;
	};
	let value: i32 = if cloaked { 1 } else { 0 };
	unsafe {
		DwmSetWindowAttribute(
			win32.hwnd.get() as _,
			DWMWA_CLOAK as u32,
			&value as *const i32 as *const _,
			std::mem::size_of::<i32>() as u32,
		);
	}
}

#[cfg(not(windows))]
fn set_window_cloaked(_handle: &impl raw_window_handle::HasWindowHandle, _cloaked: bool) {}

impl App {
	fn draw_remove_confirmation(&mut self, ctx: &egui::Context) {
		let Some((id, name)) = self.confirm_remove.clone() else {
			return;
		};
		let palette = self.palette;
		let mut open = true;
		let mut remove = false;
		egui::Window::new("Remove app")
		. collapsible(false)
		. resizable(false)
		. anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
		. open(&mut open)
		. show(ctx, |ui| {
			ui.label(format!(
				"Stop tracking {name}? The installation folder is left untouched."
			));
			ui.add_space(8.0);
			ui.horizontal(|ui| {
				if (
					ui
					. add(ui::widgets::secondary_button("Cancel", palette))
					. clicked()
				) {
					remove = false;
				}
				if (
					ui
					. add(
						egui::Button::new(
							egui::RichText::new("Remove").color(palette.accent_text),
						)
						. fill(palette.danger)
						. corner_radius(egui::CornerRadius::same(8)),
					)
					. clicked()
				) {
					remove = true;
				}
			});
		});
		if remove {
			self.remove_app(&id);
		} else if !open {
			self.confirm_remove = None;
		}
	}

	fn draw_about(&mut self, ctx: &egui::Context) {
		if !self.about_open {
			return;
		}
		let palette = self.palette;
		let mut open = true;
		egui::Window::new("About Upgradium")
		. collapsible(false)
		. resizable(false)
		. open(&mut open)
		. anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
		. show(ctx, |ui| {
			ui.label(
				egui::RichText::new(format!("Upgradium {}", env!("CARGO_PKG_VERSION")))
				. font(theme::semibold(18.0)),
			);
			ui.label(
				egui::RichText::new("Portable update tracker for desktop apps")
				. color(palette.muted)
				. size(12.5),
			);
			ui.add_space(8.0);
			ui.label("Licensed under the GNU General Public License v3.0 or later.");
			ui.add_space(4.0);
			ui.hyperlink_to(
				"github.com/upgradium/upgradium",
				"https://github.com/upgradium/upgradium",
			);
			ui.add_space(8.0);
			ui.label(
				egui::RichText::new(format!("Data folder: {}", self.paths.display()))
				. color(palette.muted)
				. size(11.5),
			);
		});
		if !open {
			self.about_open = false;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn release(tag: &str) -> LatestRelease {
		LatestRelease {
			tag: tag.to_string(),
			name: tag.to_string(),
			published_at: String::new(),
			html_url: String::new(),
			asset_name: "app.zip".to_string(),
			asset_url: String::new(),
			asset_size: 1,
			asset_digest: None,
		}
	}

	fn row(installed: &str) -> AppRow {
		AppRow {
			config: AppConfig {
				installed_version: installed.to_string(),
				..AppConfig::default()
			},
			status: RowStatus::Idle,
			latest: None,
			error: None,
			checked_at: None,
			progress: None,
		}
	}

	#[test]
	fn check_finish_replaces_checking_with_update() {
		let mut row = row("1.0.0");
		row.status = RowStatus::Checking;
		row.progress = Some((0, None));
		row.finish_check(Some(release("v1.2.0")), None, 1);
		assert_eq!(row.status, RowStatus::UpdateAvailable);
		assert!(row.progress.is_none());
	}

	#[test]
	fn check_finish_up_to_date() {
		let mut row = row("1.2.0");
		row.status = RowStatus::Checking;
		row.finish_check(Some(release("v1.2.0")), None, 1);
		assert_eq!(row.status, RowStatus::UpToDate);
	}

	#[test]
	fn check_finish_error_without_release() {
		let mut row = row("1.0.0");
		row.status = RowStatus::Checking;
		row.finish_check(None, Some("rate limited".to_string()), 1);
		assert_eq!(row.status, RowStatus::Error);
	}

	#[test]
	fn automatic_download_returns_to_terminal_state() {
		let mut row = row("1.0.0");
		row.status = RowStatus::Downloading;
		row.latest = Some(release("v1.2.0"));
		row.progress = Some((10, Some(10)));
		row.finish_automatic_download();
		assert_eq!(row.status, RowStatus::UpdateAvailable);
		assert!(row.progress.is_none());
	}
}
