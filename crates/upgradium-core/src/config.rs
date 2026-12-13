use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths::Paths;
use crate::util::{now_unix, save_json};
use crate::{Result, version};

pub const SETTINGS_SCHEMA: u32 = 1;
pub const APPS_SCHEMA: u32 = 1;
pub const STATE_SCHEMA: u32 = 1;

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
			schema: SETTINGS_SCHEMA,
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
	/// Direct latest-download URL. Empty means a GitHub release source.
	pub download_url: String,
	/// Regex used to pull the version out of a direct download's file name or
	/// final URL. Empty uses the built-in pattern.
	pub version_regex: String,
	/// Optional URL that returns the latest version (plain text or JSON) for a
	/// direct download. Empty reads the version from the file name or URL.
	pub version_url: String,
	pub install_dir: PathBuf,
	/// Regex applied to release asset file names. Empty means "any .zip, .exe or .AppImage".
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
			download_url: String::new(),
			version_regex: String::new(),
			version_url: String::new(),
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
	pub fn is_direct(&self) -> bool {
		!self.download_url.trim().is_empty()
	}

	pub fn source(&self) -> String {
		if self.is_direct() {
			self.download_url.trim().to_string()
		} else {
			format!("{}/{}", self.owner, self.repo)
		}
	}

	/// Short label for cards: the URL host for direct sources.
	pub fn source_label(&self) -> String {
		if self.is_direct() {
			return (
				url_host(&self.download_url)
				. unwrap_or_else(|| self.download_url.trim().to_string())
			);
		}
		format!("{}/{}", self.owner, self.repo)
	}

	/// Public web page for the source, when there is one.
	pub fn web_url(&self) -> Option<String> {
		if self.is_direct() {
			return None;
		}
		Some(format!("https://github.com/{}/{}", self.owner, self.repo))
	}

	pub fn display_name(&self) -> String {
		if !self.name.trim().is_empty() {
			return self.name.clone();
		}
		if self.is_direct() {
			return self.source_label();
		}
		self.repo.clone()
	}

	pub fn asset_pattern(&self) -> &str {
		let pattern = self.asset_regex.trim();
		if pattern.is_empty() {
			r"(?i)\.(zip|exe|appimage)$"
		} else {
			pattern
		}
	}

	pub fn predownload(&self, settings: &Settings) -> bool {
		self.predownload.unwrap_or(settings.predownload)
	}

	pub fn validate(&self) -> Result<()> {
		if self.is_direct() {
			let url = (
				reqwest::Url::parse(self.download_url.trim())
				. map_err(|error| crate::Error::config(format!("invalid download URL: {error}")))?
			);
			if !matches!(url.scheme(), "http" | "https") {
				return Err(crate::Error::config(
					"the download URL must start with http:// or https://",
				));
			}
			if url.host_str().is_none() {
				return Err(crate::Error::config("the download URL has no host"));
			}
			if !self.version_url.trim().is_empty() {
				let url = (
					reqwest::Url::parse(self.version_url.trim())
					. map_err(|error| {
						crate::Error::config(format!("invalid version URL: {error}"))
					})?
				);
				if !matches!(url.scheme(), "http" | "https") {
					return Err(crate::Error::config(
						"the version URL must start with http:// or https://",
					));
				}
				if url.host_str().is_none() {
					return Err(crate::Error::config("the version URL has no host"));
				}
			}
			if !self.version_regex.trim().is_empty() {
				regex::Regex::new(self.version_regex.trim())
				. map_err(|error| {
					crate::Error::config(format!(
						"version pattern is not a valid regex: {error}"
					))
				})?;
			}
		} else {
			if self.owner.trim().is_empty() || self.repo.trim().is_empty() {
				return Err(crate::Error::config("a GitHub repository is required"));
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

/// Host of an `http(s)` URL, used for compact display of direct sources.
pub fn url_host(value: &str) -> Option<String> {
	let url = reqwest::Url::parse(value.trim()).ok()?;
	url.host_str().map(str::to_string)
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
			schema: APPS_SCHEMA,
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
			schema: STATE_SCHEMA,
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

#[derive(Debug, Clone)]
pub struct DataIssue {
	pub file: String,
	pub detail: String,
}

impl DataIssue {
	fn newer(file: &str, found: u32, expected: u32) -> Self {
		Self {
			file: file.to_string(),
			detail: format!(
				"written by a newer Upgradium (schema {found}; this version supports {expected})"
			),
		}
	}

	fn corrupt(file: &str, detail: impl Into<String>) -> Self {
		Self {
			file: file.to_string(),
			detail: detail.into(),
		}
	}
}

#[derive(Debug, Clone)]
pub struct Loaded<T> {
	pub value: T,
	pub issues: Vec<DataIssue>,
}

fn read_value(path: &Path) -> std::result::Result<Option<Value>, String> {
	match fs::read(path) {
		Ok(bytes) => (
			serde_json::from_slice(&bytes)
			. map(Some)
			. map_err(|error| error.to_string())
		),
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
		Err(error) => Err(error.to_string()),
	}
}

fn schema_of(value: &Value) -> u32 {
	value
	. get("schema")
	. and_then(Value::as_u64)
	. map(|value| value as u32)
	. unwrap_or(1)
	. max(1)
}

fn backup_dir(paths: &Paths, label: &str) -> Result<PathBuf> {
	let dir = (
		paths
		. data_dir
		. join("backups")
		. join(format!("{label}-{}-{}", now_unix(), std::process::id()))
	);
	fs::create_dir_all(&dir)?;
	Ok(dir)
}

fn backup_file(paths: &Paths, path: &Path, label: &str) -> Result<PathBuf> {
	let dir = backup_dir(paths, label)?;
	let name = (
		path
		. file_name()
		. ok_or_else(|| crate::Error::other("invalid data file name"))?
	);
	fs::copy(path, dir.join(name))?;
	Ok(dir)
}

/// Copy settings, apps and state aside before overwriting them.
pub fn backup_data_files(paths: &Paths) -> Result<PathBuf> {
	let dir = backup_dir(paths, "recovery")?;
	for name in ["settings.json", "apps.json", "state.json"] {
		let path = paths.data_dir.join(name);
		if path.exists() {
			fs::copy(&path, dir.join(name))?;
		}
	}
	Ok(dir)
}

fn migrate_settings(mut value: Value, from: u32) -> Value {
	let _ = from;
	value["schema"] = Value::from(SETTINGS_SCHEMA);
	value
}

fn migrate_apps(mut value: Value, from: u32) -> Value {
	let _ = from;
	value["schema"] = Value::from(APPS_SCHEMA);
	value
}

fn best_effort_apps(value: &Value) -> AppsFile {
	let mut apps = Vec::new();
	if let Some(items) = value.get("apps").and_then(Value::as_array) {
		for item in items {
			if let Ok(app) = serde_json::from_value::<AppConfig>(item.clone()) {
				apps.push(app);
			}
		}
	}
	AppsFile {
		schema: APPS_SCHEMA,
		apps,
	}
}

pub fn load_settings_recovering(paths: &Paths) -> Loaded<Settings> {
	let path = paths.settings_file();
	let mut issues = Vec::new();
	let value = match read_value(&path) {
		Ok(Some(value)) => value,
		Ok(None) => {
			return Loaded {
				value: Settings::default(),
				issues,
			};
		}
		Err(error) => {
			issues.push(DataIssue::corrupt("settings.json", error));
			return Loaded {
				value: Settings::default(),
				issues,
			};
		}
	};

	let schema = schema_of(&value);
	if schema > SETTINGS_SCHEMA {
		issues.push(DataIssue::newer(
			"settings.json",
			schema,
			SETTINGS_SCHEMA,
		));
		let value = serde_json::from_value::<Settings>(value).unwrap_or_default();
		return Loaded { value, issues };
	}
	if schema < SETTINGS_SCHEMA {
		if let Err(error) = backup_file(paths, &path, "pre-migration-settings") {
			issues.push(DataIssue::corrupt(
				"settings.json",
				format!("could not back up before migration: {error}"),
			));
			return Loaded {
				value: Settings::default(),
				issues,
			};
		}
		let value = migrate_settings(value, schema);
		match serde_json::from_value::<Settings>(value) {
			Ok(mut settings) => {
				settings.schema = SETTINGS_SCHEMA;
				let _ = save_settings(paths, &settings);
				return Loaded {
					value: settings,
					issues,
				};
			}
			Err(error) => {
				issues.push(DataIssue::corrupt("settings.json", error.to_string()));
				return Loaded {
					value: Settings::default(),
					issues,
				};
			}
		}
	}

	match serde_json::from_value::<Settings>(value) {
		Ok(settings) => Loaded {
			value: settings,
			issues,
		},
		Err(error) => {
			issues.push(DataIssue::corrupt("settings.json", error.to_string()));
			Loaded {
				value: Settings::default(),
				issues,
			}
		}
	}
}

pub fn load_apps_recovering(paths: &Paths) -> Loaded<AppsFile> {
	let path = paths.apps_file();
	let mut issues = Vec::new();
	let value = match read_value(&path) {
		Ok(Some(value)) => value,
		Ok(None) => {
			return Loaded {
				value: AppsFile::default(),
				issues,
			};
		}
		Err(error) => {
			issues.push(DataIssue::corrupt("apps.json", error));
			return Loaded {
				value: AppsFile::default(),
				issues,
			};
		}
	};

	let schema = schema_of(&value);
	if schema > APPS_SCHEMA {
		issues.push(DataIssue::newer("apps.json", schema, APPS_SCHEMA));
		return Loaded {
			value: best_effort_apps(&value),
			issues,
		};
	}
	if schema < APPS_SCHEMA {
		if let Err(error) = backup_file(paths, &path, "pre-migration-apps") {
			issues.push(DataIssue::corrupt(
				"apps.json",
				format!("could not back up before migration: {error}"),
			));
			return Loaded {
				value: AppsFile::default(),
				issues,
			};
		}
		let value = migrate_apps(value, schema);
		match serde_json::from_value::<AppsFile>(value) {
			Ok(mut apps) => {
				apps.schema = APPS_SCHEMA;
				let _ = save_apps(paths, &apps);
				return Loaded {
					value: apps,
					issues,
				};
			}
			Err(error) => {
				issues.push(DataIssue::corrupt("apps.json", error.to_string()));
				return Loaded {
					value: AppsFile::default(),
					issues,
				};
			}
		}
	}

	match serde_json::from_value::<AppsFile>(value.clone()) {
		Ok(apps) => Loaded {
			value: apps,
			issues,
		},
		Err(error) => {
			issues.push(DataIssue::corrupt("apps.json", error.to_string()));
			Loaded {
				value: best_effort_apps(&value),
				issues,
			}
		}
	}
}

/// State is only a cache: on any schema or parse problem it is discarded.
pub fn load_state_recovering(paths: &Paths) -> StateFile {
	let path = paths.state_file();
	let Ok(Some(value)) = read_value(&path) else {
		return StateFile::default();
	};
	if schema_of(&value) > STATE_SCHEMA {
		log::warn!("state.json was written by a newer Upgradium; discarding cached state");
		return StateFile::default();
	}
	let mut state = serde_json::from_value::<StateFile>(value).unwrap_or_default();
	state.schema = STATE_SCHEMA;
	state
}

pub fn save_settings(paths: &Paths, settings: &Settings) -> Result<()> {
	let mut settings = settings.clone();
	settings.schema = SETTINGS_SCHEMA;
	save_json(&paths.settings_file(), &settings)
}

pub fn save_apps(paths: &Paths, apps: &AppsFile) -> Result<()> {
	let mut apps = apps.clone();
	apps.schema = APPS_SCHEMA;
	save_json(&paths.apps_file(), &apps)
}

pub fn save_state(paths: &Paths, state: &StateFile) -> Result<()> {
	let mut state = state.clone();
	state.schema = STATE_SCHEMA;
	save_json(&paths.state_file(), &state)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn temp_paths(label: &str) -> Paths {
		let dir = std::env::temp_dir().join(format!(
			"upgradium-config-{label}-{}",
			crate::util::new_id()
		));
		fs::create_dir_all(&dir).unwrap();
		Paths {
			data_dir: dir,
			portable: true,
		}
	}

	#[test]
	fn additive_app_fields_use_defaults() {
		let paths = temp_paths("additive");
		fs::write(
			paths.apps_file(),
			r#"{"schema":1,"apps":[{"id":"x","name":"X","owner":"o","repo":"r","install_dir":"C:/Apps/X","installed_version":""}]}"#,
		)
		. unwrap();
		let loaded = load_apps_recovering(&paths);
		assert!(loaded.issues.is_empty());
		assert_eq!(loaded.value.apps.len(), 1);
		assert!(loaded.value.apps[0].install_basename.is_none());
		assert!(loaded.value.apps[0].download_url.is_empty());
		assert!(loaded.value.apps[0].version_regex.is_empty());
		assert!(loaded.value.apps[0].version_url.is_empty());
		let _ = fs::remove_dir_all(paths.data_dir);
	}

	#[test]
	fn direct_source_is_validated() {
		let mut app = AppConfig {
			download_url: "https://code.visualstudio.com/sha/download?build=stable".to_string(),
			install_dir: PathBuf::from("C:/Apps/X"),
			..AppConfig::default()
		};
		assert!(app.is_direct());
		assert_eq!(app.source(), "https://code.visualstudio.com/sha/download?build=stable");
		assert_eq!(app.source_label(), "code.visualstudio.com");
		assert!(app.validate().is_ok());

		app.download_url = "file:///tmp/app.zip".to_string();
		assert!(app.validate().is_err());

		app.download_url = "https://example.com/latest".to_string();
		app.version_regex = "(".to_string();
		assert!(app.validate().is_err());

		app.version_regex = String::new();
		app.version_url = "file:///tmp/version".to_string();
		assert!(app.validate().is_err());
		app.version_url = "https://example.com/version".to_string();
		assert!(app.validate().is_ok());
	}

	#[test]
	fn newer_schema_is_reported() {
		let paths = temp_paths("newer");
		fs::write(
			paths.settings_file(),
			r#"{"schema":99,"interval_minutes":42}"#,
		)
		. unwrap();
		let loaded = load_settings_recovering(&paths);
		assert_eq!(loaded.issues.len(), 1);
		assert!(loaded.issues[0].detail.contains("newer"));
		assert_eq!(loaded.value.interval_minutes, 42);
		let _ = fs::remove_dir_all(paths.data_dir);
	}

	#[test]
	fn corrupt_settings_are_reported() {
		let paths = temp_paths("corrupt");
		fs::write(paths.settings_file(), "{ not json").unwrap();
		let loaded = load_settings_recovering(&paths);
		assert_eq!(loaded.issues.len(), 1);
		assert_eq!(loaded.value.interval_minutes, 360);
		let _ = fs::remove_dir_all(paths.data_dir);
	}

	#[test]
	fn best_effort_keeps_valid_apps() {
		let paths = temp_paths("salvage");
		fs::write(
			paths.apps_file(),
			r#"{"schema":99,"apps":[{"id":"good","name":"G","owner":"o","repo":"r","install_dir":"C:/G"},42]}"#,
		)
		. unwrap();
		let loaded = load_apps_recovering(&paths);
		assert_eq!(loaded.issues.len(), 1);
		assert_eq!(loaded.value.apps.len(), 1);
		assert_eq!(loaded.value.apps[0].id, "good");
		let _ = fs::remove_dir_all(paths.data_dir);
	}

	#[test]
	fn saves_use_current_schema() {
		let paths = temp_paths("schema-save");
		let settings = Settings {
			schema: 99,
			..Settings::default()
		};
		save_settings(&paths, &settings).unwrap();
		let raw = fs::read_to_string(paths.settings_file()).unwrap();
		let value: Value = serde_json::from_str(&raw).unwrap();
		assert_eq!(schema_of(&value), SETTINGS_SCHEMA);
		let _ = fs::remove_dir_all(paths.data_dir);
	}

	#[test]
	fn backup_copies_data_files() {
		let paths = temp_paths("backup");
		fs::write(paths.settings_file(), "{}").unwrap();
		fs::write(paths.apps_file(), "{}").unwrap();
		let dir = backup_data_files(&paths).unwrap();
		assert!(dir.join("settings.json").exists());
		assert!(dir.join("apps.json").exists());
		let _ = fs::remove_dir_all(paths.data_dir);
	}
}
