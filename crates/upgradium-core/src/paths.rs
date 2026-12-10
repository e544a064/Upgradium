use std::path::{Path, PathBuf};

use crate::util::{home_dir, is_writable_dir};

/// Resolved on-disk locations. Portable by default: data lives next to the
/// executable (or next to the AppImage), falling back to the OS data dir when
/// that location is read-only.
#[derive(Debug, Clone)]
pub struct Paths {
	pub data_dir: PathBuf,
	pub portable: bool,
}

impl Paths {
	pub fn resolve(override_dir: Option<PathBuf>) -> Self {
		if let Some(dir) = override_dir {
			return Self {
				data_dir: dir,
				portable: true,
			};
		}

		// AppImages mount the executable read-only, so store data beside the
		// .AppImage file instead.
		if let Some(appimage) = std::env::var_os("APPIMAGE").map(PathBuf::from) {
			if let Some(parent) = appimage.parent() {
				let candidate = parent.join("Upgradium.data");
				if is_writable_dir(&candidate) {
					return Self {
						data_dir: candidate,
						portable: true,
					};
				}
			}
			return Self {
				data_dir: os_data_dir(),
				portable: false,
			};
		}

		let exe_dir = (
			std::env::current_exe()
			. ok()
			. and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
		);
		if let Some(dir) = exe_dir.as_deref() {
			// Never scatter data inside a macOS .app bundle.
			let inside_bundle = cfg!(target_os = "macos") && (
				dir
				. ancestors()
				. any(|part| part.extension().is_some_and(|ext| ext == "app"))
			);
			if !inside_bundle {
				let candidate = dir.join("data");
				if is_writable_dir(&candidate) {
					return Self {
						data_dir: candidate,
						portable: true,
					};
				}
			}
		}

		Self {
			data_dir: os_data_dir(),
			portable: false,
		}
	}

	pub fn ensure(&self) -> std::io::Result<()> {
		std::fs::create_dir_all(&self.data_dir)?;
		std::fs::create_dir_all(self.cache_dir())?;
		std::fs::create_dir_all(self.logs_dir())?;
		Ok(())
	}

	pub fn settings_file(&self) -> PathBuf {
		self.data_dir.join("settings.json")
	}

	pub fn apps_file(&self) -> PathBuf {
		self.data_dir.join("apps.json")
	}

	pub fn state_file(&self) -> PathBuf {
		self.data_dir.join("state.json")
	}

	pub fn cache_dir(&self) -> PathBuf {
		self.data_dir.join("cache")
	}

	pub fn logs_dir(&self) -> PathBuf {
		self.data_dir.join("logs")
	}

	pub fn app_cache_dir(&self, id: &str) -> PathBuf {
		self.cache_dir().join(id)
	}

	pub fn icons_dir(&self) -> PathBuf {
		self.data_dir.join("icons")
	}

	pub fn display(&self) -> String {
		self.data_dir.display().to_string()
	}
}

fn os_data_dir() -> PathBuf {
	#[cfg(windows)]
	{
		if let Some(appdata) = std::env::var_os("APPDATA") {
			return PathBuf::from(appdata).join("Upgradium");
		}
	}

	#[cfg(target_os = "macos")]
	{
		if let Some(home) = home_dir() {
			return home
				.join("Library")
				.join("Application Support")
				.join("Upgradium");
		}
	}

	if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
		return PathBuf::from(xdg).join("upgradium");
	}
	if let Some(home) = home_dir() {
		return home.join(".local").join("share").join("upgradium");
	}
	Path::new(".").join("upgradium-data")
}
