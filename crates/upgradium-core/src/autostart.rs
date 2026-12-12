use std::path::PathBuf;

use crate::{Error, Result};

#[cfg(not(windows))]
use crate::util::atomic_write;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::util::home_dir;
#[cfg(not(windows))]
use std::fs;

pub const AUTOSTART_NAME: &str = "Upgradium";

/// The file that autostart should launch. For AppImages this is the `.AppImage`
/// itself, not the read-only mount point returned by `current_exe`.
pub fn launch_target() -> PathBuf {
	if let Some(appimage) = std::env::var_os("APPIMAGE") {
		return PathBuf::from(appimage);
	}
	std::env::current_exe().unwrap_or_else(|_| PathBuf::from("upgradium"))
}

pub fn autostart_enabled() -> bool {
	#[cfg(windows)]
	{
		use winreg::RegKey;
		use winreg::enums::HKEY_CURRENT_USER;
		let hkcu = RegKey::predef(HKEY_CURRENT_USER);
		return (
			hkcu
			. open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
			. and_then(|key| key.get_value::<String, _>(AUTOSTART_NAME))
			. is_ok()
		);
	}

	#[cfg(target_os = "linux")]
	{
		return linux_desktop_file().is_some_and(|path| path.exists());
	}

	#[cfg(target_os = "macos")]
	{
		return macos_plist().is_some_and(|path| path.exists());
	}

	#[allow(unreachable_code)]
	false
}

pub fn set_autostart(enabled: bool, hidden: bool) -> Result<()> {
	#[allow(unused_variables)]
	let hidden_arg = if hidden { " --hidden" } else { "" };
	#[cfg(windows)]
	{
		use winreg::RegKey;
		use winreg::enums::HKEY_CURRENT_USER;
		let hkcu = RegKey::predef(HKEY_CURRENT_USER);
		if enabled {
			let (key, _) = (
				hkcu
				. create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
				. map_err(|error| Error::Other(format!("cannot update registry: {error}")))?
			);
			let command = format!("\"{}\"{hidden_arg}", launch_target().display());
			(
				key
				. set_value(AUTOSTART_NAME, &command)
				. map_err(|error| Error::Other(format!("cannot update registry: {error}")))?
			);
		} else if let Ok((key, _)) = (
			hkcu.create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
		) {
			match key.delete_value(AUTOSTART_NAME) {
				Ok(()) => log::info!("autostart entry removed"),
				Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
				Err(error) => log::warn!("cannot remove autostart entry: {error}"),
			}
		}
		return Ok(());
	}

	#[cfg(target_os = "linux")]
	{
		let path = (
			linux_desktop_file()
			. ok_or_else(|| Error::Other("cannot locate the config directory".to_string()))?
		);
		if enabled {
			let exec = shell_quote(&launch_target().display().to_string());
			let content = format!(
				"[Desktop Entry]\nType=Application\nName=Upgradium\nComment=Update portable apps from their GitHub releases\nExec={exec}{hidden_arg}\nTerminal=false\nX-GNOME-Autostart-enabled=true\nStartupNotify=false\n"
			);
			atomic_write(&path, content.as_bytes())?;
		} else if path.exists() {
			fs::remove_file(path)?;
		}
		return Ok(());
	}

	#[cfg(target_os = "macos")]
	{
		let path = macos_plist()
			.ok_or_else(|| Error::Other("cannot locate the LaunchAgents directory".to_string()))?;
		if enabled {
			let exe = escape_xml(&launch_target().display().to_string());
			let hidden_xml = if hidden {
				"<string>--hidden</string>"
			} else {
				""
			};
			let content = format!(
r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key><string>dev.upgradium.Upgradium</string>
	<key>ProgramArguments</key>
	<array>
		<string>{exe}</string>
		{hidden_xml}
	</array>
	<key>RunAtLoad</key><true/>
	<key>KeepAlive</key><false/>
	<key>ProcessType</key><string>Background</string>
</dict>
</plist>
"#
			);
			atomic_write(&path, content.as_bytes())?;
		} else if path.exists() {
			fs::remove_file(path)?;
		}
		return Ok(());
	}

	#[allow(unreachable_code)]
	Err(Error::Other(
		"autostart is not supported on this platform".to_string(),
	))
}

#[cfg(target_os = "linux")]
fn linux_desktop_file() -> Option<PathBuf> {
	let base = (
		std::env::var_os("XDG_CONFIG_HOME")
		. map(PathBuf::from)
		. or_else(|| home_dir().map(|home| home.join(".config")))?
	);
	Some(base.join("autostart").join("upgradium.desktop"))
}

#[cfg(target_os = "macos")]
fn macos_plist() -> Option<PathBuf> {
	Some(
		home_dir()?
		. join("Library")
		. join("LaunchAgents")
		. join("dev.upgradium.Upgradium.plist"),
	)
}

#[cfg(target_os = "linux")]
fn shell_quote(value: &str) -> String {
	if value.contains(char::is_whitespace) || value.contains('"') {
		format!("\"{}\"", value.replace('"', "\\\""))
	} else {
		value.to_string()
	}
}

#[cfg(target_os = "macos")]
fn escape_xml(value: &str) -> String {
	value
	. replace('&', "&amp;")
	. replace('<', "&lt;")
	. replace('>', "&gt;")
	. replace('"', "&quot;")
}
