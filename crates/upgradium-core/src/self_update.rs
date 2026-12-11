use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use sysinfo::{Pid, ProcessesToUpdate, System};

use crate::config::{AppConfig, AppsFile};
use crate::select::AssetKind;
use crate::util::comparable_path;
use crate::Result;

/// Path this process should restart from. AppImages expose their source path
/// through `$APPIMAGE`; otherwise this is the running executable.
pub fn current_launch_path() -> Option<PathBuf> {
	if let Some(appimage) = std::env::var_os("APPIMAGE") {
		return Some(PathBuf::from(appimage));
	}
	std::env::current_exe().ok()
}

/// The `.app` bundle containing this executable (macOS only).
#[cfg(target_os = "macos")]
pub fn current_bundle() -> Option<PathBuf> {
	let exe = std::env::current_exe().ok()?;
	exe
	. ancestors()
	. find(|path| path.extension().is_some_and(|extension| extension == "app"))
	. map(Path::to_path_buf)
}

#[cfg(not(target_os = "macos"))]
pub fn current_bundle() -> Option<PathBuf> {
	None
}

fn normalized(path: &Path) -> PathBuf {
	path
	. canonicalize()
	. unwrap_or_else(|_| path.to_path_buf())
}

fn same_path(left: &Path, right: &Path) -> bool {
	comparable_path(&normalized(left)) == comparable_path(&normalized(right))
}

/// True when `install_dir` is this running Upgradium installation.
pub fn is_self_install(install_dir: &Path) -> bool {
	#[cfg(target_os = "macos")]
	{
		let Some(bundle) = current_bundle() else {
			return false;
		};
		if same_path(install_dir, &bundle) {
			return true;
		}
		// The app may be configured with the folder that holds the bundle
		// (for example `/Applications`). Match the bundle itself, not just
		// any install folder, so other apps in the same folder stay untouched.
		bundle
		. file_name()
		. is_some_and(|name| same_path(&install_dir.join(name), &bundle))
	}

	#[cfg(not(target_os = "macos"))]
	{
		let Some(launch) = current_launch_path() else {
			return false;
		};
		launch
		. parent()
		. is_some_and(|parent| same_path(install_dir, parent))
	}
}

/// True when the configured app *is* this running Upgradium installation.
/// The folder must match and the entry must identify itself as Upgradium, so
/// another app installed into the same folder is never mistaken for self.
pub fn is_self_app(app: &AppConfig) -> bool {
	is_self_install(&app.install_dir) && (
		[&app.name, &app.owner, &app.repo, &app.id]
		. iter()
		. any(|value| value.to_ascii_lowercase().contains("upgradium"))
	)
}

/// True when an asset kind can replace this running installation. Refusing
/// foreign artifacts early keeps a bad regex from overwriting Upgradium with a
/// binary this platform cannot launch.
pub fn self_asset_allowed(kind: AssetKind) -> bool {
	if cfg!(windows) {
		matches!(kind, AssetKind::Zip | AssetKind::Exe)
	} else if cfg!(target_os = "macos") {
		matches!(kind, AssetKind::Zip)
	} else if cfg!(target_os = "linux") {
		matches!(kind, AssetKind::AppImage)
	} else {
		false
	}
}

/// Wait until the old process exits before the restarted instance proceeds.
pub fn wait_for_pid_exit(pid: u32, timeout: Duration) {
	let Ok(mut system) = System::new() else {
		return;
	};
	system.refresh_processes(ProcessesToUpdate::All, true);
	let deadline = Instant::now() + timeout;
	while system.process(Pid::from_u32(pid)).is_some() && Instant::now() < deadline {
		std::thread::sleep(Duration::from_millis(150));
		system.refresh_processes(ProcessesToUpdate::All, true);
	}
	if system.process(Pid::from_u32(pid)).is_none() {
		// Give the old process a moment to drop its single-instance lock.
		std::thread::sleep(Duration::from_millis(250));
	}
}

/// Start the newly installed binary after the current process exits.
pub fn spawn_relaunch(target: &Path, pid: u32, data_dir: &Path) -> Result<()> {
	Command::new(target)
	. arg("--relaunch-after")
	. arg(pid.to_string())
	. arg("--data-dir")
	. arg(data_dir)
	. stdin(Stdio::null())
	. stdout(Stdio::null())
	. stderr(Stdio::null())
	. spawn()
	. map(|_| ())
	. map_err(|error| crate::Error::other(format!("cannot restart Upgradium: {error}")))
}

/// On macOS the new app cannot run until the bundle is swapped, so a small
/// shell helper waits for this process to exit, swaps the bundle and reopens it.
#[cfg(target_os = "macos")]
pub fn spawn_bundle_swap(staged_bundle: &Path, target_bundle: &Path, data_dir: &Path) -> Result<()> {
	let pid = std::process::id();
	let name = (
		target_bundle
		. file_name()
		. map(|name| name.to_string_lossy().into_owned())
		. unwrap_or_else(|| "Upgradium.app".to_string())
	);
	let backup = target_bundle.with_file_name(format!("{name}.old-{}", crate::util::now_unix()));

	let script = r#"pid="$1"
staged="$2"
target="$3"
backup="$4"
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
sleep 0.3
mv "$target" "$backup" || exit 1
if mv "$staged" "$target"; then
	open "$target" --args --data-dir "$5"
else
	mv "$backup" "$target"
	open "$target" --args --data-dir "$5"
fi
"#;

	Command::new("/bin/sh")
	. arg("-c")
	. arg(script)
	. arg("upgradium-self-update")
	. arg(pid.to_string())
	. arg(staged_bundle)
	. arg(target_bundle)
	. arg(&backup)
	. arg(data_dir)
	. stdin(Stdio::null())
	. stdout(Stdio::null())
	. stderr(Stdio::null())
	. spawn()
	. map(|_| ())
	. map_err(|error| crate::Error::other(format!("cannot schedule bundle swap: {error}")))
}

/// Update the stored version of the self app after a restart, so the new
/// binary does not immediately offer to install itself again.
pub fn reconcile_self_version(apps: &mut AppsFile, running_version: &str) -> bool {
	let mut changed = false;
	for app in &mut apps.apps {
		if !is_self_app(app) {
			continue;
		}
		let installed = app.installed_version.trim();
		if installed.is_empty() || crate::version::is_newer(running_version, installed) {
			app.installed_version = running_version.to_string();
			changed = true;
		}
	}
	changed
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn detects_the_running_installation_folder() {
		#[cfg(target_os = "macos")]
		{
			let Some(bundle) = current_bundle() else {
				return;
			};
			assert!(is_self_install(&bundle));
			if let Some(parent) = bundle.parent() {
				assert!(is_self_install(parent));
			}
			return;
		}

		#[cfg(not(target_os = "macos"))]
		{
			let exe = std::env::current_exe().unwrap();
			assert!(is_self_install(exe.parent().unwrap()));
		}
	}

	#[test]
	fn ignores_unrelated_folders() {
		let dir = std::env::temp_dir().join(format!(
			"upgradium-self-{}",
			crate::util::new_id()
		));
		std::fs::create_dir_all(&dir).unwrap();
		assert!(!is_self_install(&dir));
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[cfg(not(target_os = "macos"))]
	#[test]
	fn reconciles_only_the_running_installation() {
		use crate::config::AppConfig;

		let exe = std::env::current_exe().unwrap();
		let self_dir = exe.parent().unwrap().to_path_buf();
		let other_dir = std::env::temp_dir().join(format!(
			"upgradium-other-{}",
			crate::util::new_id()
		));

		let mut apps = AppsFile {
			schema: crate::config::APPS_SCHEMA,
			apps: vec![
				AppConfig {
					id: "self".to_string(),
					name: "Upgradium".to_string(),
					install_dir: self_dir.clone(),
					installed_version: "0.0.1".to_string(),
					..AppConfig::default()
				},
				AppConfig {
					id: "other".to_string(),
					install_dir: other_dir,
					installed_version: "0.0.1".to_string(),
					..AppConfig::default()
				},
				AppConfig {
					id: "neighbour".to_string(),
					name: "Other tool".to_string(),
					install_dir: self_dir,
					installed_version: "0.0.1".to_string(),
					..AppConfig::default()
				},
			],
		};

		assert!(reconcile_self_version(&mut apps, "9.9.9"));
		assert_eq!(apps.apps[0].installed_version, "9.9.9");
		assert_eq!(apps.apps[1].installed_version, "0.0.1");
		assert_eq!(apps.apps[2].installed_version, "0.0.1");

		// A second reconcile with the same version is a no-op.
		assert!(!reconcile_self_version(&mut apps, "9.9.9"));
	}

	#[test]
	fn accepts_only_the_platform_self_update_assets() {
		if cfg!(windows) {
			assert!(self_asset_allowed(AssetKind::Zip));
			assert!(self_asset_allowed(AssetKind::Exe));
			assert!(!self_asset_allowed(AssetKind::AppImage));
		} else if cfg!(target_os = "macos") {
			assert!(self_asset_allowed(AssetKind::Zip));
			assert!(!self_asset_allowed(AssetKind::Exe));
			assert!(!self_asset_allowed(AssetKind::AppImage));
		} else if cfg!(target_os = "linux") {
			assert!(self_asset_allowed(AssetKind::AppImage));
			assert!(!self_asset_allowed(AssetKind::Zip));
			assert!(!self_asset_allowed(AssetKind::Exe));
		}
	}

	#[test]
	fn waiting_for_an_absent_process_returns() {
		let started = Instant::now();
		wait_for_pid_exit(u32::MAX, Duration::from_millis(250));
		assert!(started.elapsed() < Duration::from_secs(5));
	}
}
