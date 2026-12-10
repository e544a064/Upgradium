use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::paths::Paths;
use crate::util::{load_json, save_json};
use crate::{Result, version};

pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
	System,
	Light,
	#[default]
	Dark,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
	pub schema: u32,
	/// Minutes between automatic checks. `0` disables automatic checks.
	pub interval_minutes: u32,
	pub check_on_start: bool,
	pub start_at_login: bool,
	pub start_hidden: bool,
	pub notifications: bool,
	/// Only announce an update once per app+version.
	pub notify_only_new: bool,
	pub predownload: bool,
	pub theme: Theme,
	pub github_token: Option<String>,
	pub onboarding_done: bool,
	pub backup_sets: u32,
	pub fetch_icons: bool,
	pub log_level: String,
}

impl Default for Settings {
	fn default() -> Self {
		Self {
			schema: SCHEMA,
			interval_minutes: 360,
			check_on_start: true,
			start_at_login: false,
			start_hidden: true,
			notifications: true,
			notify_only_new: true,
			predownload: false,
			theme: Theme::Dark,
			github_token: None,
			onboarding_done: false,
			backup_sets: 1,
			fetch_icons: true,
			log_level: "info".to_string(),
		}
	}
}

impl Settings {
	pub fn normalized(mut self) -> Self {
		if self.interval_minutes != 0 {
			self.interval_minutes = self.interval_minutes.max(5);
		}
		self.backup_sets = self.backup_sets.min(10);
		self
	}

	pub fn interval_seconds(&self) -> Option<u64> {
		(self.interval_minutes > 0).then(|| u64::from(self.interval_minutes) * 60)
	}

	pub fn token(&self) -> Option<&str> {
		self.github_token
		. as_deref()
		. map(str::trim)
		. filter(|token| !token.is_empty())
	}
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
	pub id: String,
	pub name: String,
	pub owner: String,
	pub repo: String,
	pub install_dir: PathBuf,
	/// Regex applied to release asset file names. Empty means "any .zip or .exe".
	pub asset_regex: String,
	pub allow_prerelease: bool,
	/// Regex a release tag or name must match. Empty disables the filter.
	pub tag_include: String,
	/// Regex a release tag or name must not match. Empty disables the filter.
	pub tag_exclude: String,
	/// Remove unrelated files from the install directory instead of merging.
	pub clean_install: bool,
	/// Strip a shared top-level folder from the archive.
	pub strip_root: bool,
	/// Regexes on archive relative paths; empty include means "everything".
	pub include: Vec<String>,
	pub exclude: Vec<String>,
	/// Allow sending a polite close request to the app before updating.
	pub allow_graceful_close: bool,
	pub relaunch: bool,
	/// `None` follows the global setting.
	pub predownload: Option<bool>,
	/// Version currently installed; kept in sync after updates, editable by hand.
	pub installed_version: String,
	/// Optional base name for single-file assets; the asset extension is kept.
	pub install_basename: Option<String>,
	/// Accent colour used for the card icon fallback.
	pub color: Option<String>,
}

impl Default for AppConfig {
	fn default() -> Self {
		Self {
			id: String::new(),
			name: String::new(),
			owner: String::new(),
			repo: String::new(),
			install_dir: PathBuf::new(),
			asset_regex: String::new(),
			allow_prerelease: false,
			tag_include: String::new(),
			tag_exclude: String::new(),
			clean_install: false,
			strip_root: true,
			include: Vec::new(),
			exclude: Vec::new(),
			allow_graceful_close: true,
			relaunch: false,
			predownload: None,
			installed_version: String::new(),
			install_basename: None,
			color: None,
		}
	}
}

impl AppConfig {
	pub fn source(&self) -> String {
		format!("{}/{}", self.owner, self.repo)
	}

	pub fn display_name(&self) -> String {
		if self.name.trim().is_empty() {
			self.repo.clone()
		} else {
			self.name.clone()
		}
	}

	pub fn asset_pattern(&self) -> &str {
		let pattern = self.asset_regex.trim();
		if pattern.is_empty() {
			r"(?i)\.(zip|exe)$"
		} else {
			pattern
		}
	}

	pub fn predownload(&self, settings: &Settings) -> bool {
		self.predownload.unwrap_or(settings.predownload)
	}

	pub fn validate(&self) -> Result<()> {
		if self.owner.trim().is_empty() || self.repo.trim().is_empty() {
			return Err(crate::Error::config("a GitHub repository is required"));
		}
		if self.install_dir.as_os_str().is_empty() {
			return Err(crate::Error::config("an installation folder is required"));
		}
		if let Some(basename) = (
			self
			. install_basename
			. as_deref()
			. filter(|value| !value.trim().is_empty())
		) {
			crate::util::normalize_basename(basename)?;
		}
		if !regex::Regex::new(self.asset_pattern()).is_ok() {
			return Err(crate::Error::config("asset pattern is not a valid regex"));
		}
		for (label, pattern) in [
			("tag include", &self.tag_include),
			("tag exclude", &self.tag_exclude),
		] {
			if !pattern.trim().is_empty() && regex::Regex::new(pattern).is_err() {
				return Err(crate::Error::config(format!(
					"{label} pattern is not a valid regex"
				)));
			}
		}
		for pattern in self.include.iter().chain(self.exclude.iter()) {
			if regex::Regex::new(pattern).is_err() {
				return Err(crate::Error::config(format!(
					"path pattern `{pattern}` is not a valid regex"
				)));
			}
		}
		Ok(())
	}
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppsFile {
	pub schema: u32,
	pub apps: Vec<AppConfig>,
}

impl Default for AppsFile {
	fn default() -> Self {
		Self {
			schema: SCHEMA,
			apps: Vec::new(),
		}
	}
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct LatestRelease {
	pub tag: String,
	pub name: String,
	pub published_at: String,
	pub html_url: String,
	pub asset_name: String,
	pub asset_url: String,
	pub asset_size: u64,
	pub asset_digest: Option<String>,
}

impl LatestRelease {
	pub fn is_newer_than(&self, installed: &str) -> bool {
		let installed = installed.trim();
		installed.is_empty() || version::is_newer(&self.tag, installed)
	}
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DownloadedAsset {
	pub tag: String,
	pub asset_name: String,
	pub path: PathBuf,
	pub size: u64,
	pub downloaded_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppState {
	/// ETag of the last successful (or 304) releases response.
	pub etag: Option<String>,
	pub last_checked: Option<u64>,
	pub latest: Option<LatestRelease>,
	pub last_error: Option<String>,
	/// Last tag we told the user about, used to avoid repeat notifications.
	pub notified_tag: Option<String>,
	pub downloaded: Option<DownloadedAsset>,
}

impl AppState {
	pub fn update_available(&self, app: &AppConfig) -> bool {
		self.latest
			.as_ref()
			.is_some_and(|latest| latest.is_newer_than(&app.installed_version))
	}
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StateFile {
	pub schema: u32,
	pub apps: BTreeMap<String, AppState>,
}

impl Default for StateFile {
	fn default() -> Self {
		Self {
			schema: SCHEMA,
			apps: BTreeMap::new(),
		}
	}
}

impl StateFile {
	pub fn state(&self, app_id: &str) -> Option<&AppState> {
		self.apps.get(app_id)
	}

	pub fn app_mut(&mut self, app_id: &str) -> &mut AppState {
		self.apps.entry(app_id.to_string()).or_default()
	}

	pub fn retain_apps(&mut self, apps: &[AppConfig]) {
		self.apps
		. retain(|id, _| apps.iter().any(|app| &app.id == id));
	}
}

pub fn load_settings(paths: &Paths) -> Result<Settings> {
	Ok(load_json::<Settings>(&paths.settings_file())?.unwrap_or_default())
}

pub fn save_settings(paths: &Paths, settings: &Settings) -> Result<()> {
	save_json(&paths.settings_file(), settings)
}

pub fn load_apps(paths: &Paths) -> Result<AppsFile> {
	Ok(load_json::<AppsFile>(&paths.apps_file())?.unwrap_or_default())
}

pub fn save_apps(paths: &Paths, apps: &AppsFile) -> Result<()> {
	save_json(&paths.apps_file(), apps)
}

pub fn load_state(paths: &Paths) -> Result<StateFile> {
	Ok(load_json::<StateFile>(&paths.state_file())?.unwrap_or_default())
}

pub fn save_state(paths: &Paths, state: &StateFile) -> Result<()> {
	save_json(&paths.state_file(), state)
}
