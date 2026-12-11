use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{Error, Result};

/// Open a folder in the platform file manager.
pub fn open_path(path: &Path) -> Result<()> {
	#[cfg(windows)]
	let mut command = {
		let mut command = Command::new("explorer.exe");
		command.arg(path);
		command
	};

	#[cfg(target_os = "linux")]
	let mut command = {
		let mut command = Command::new("xdg-open");
		command.arg(path);
		command
	};

	#[cfg(target_os = "macos")]
	let mut command = {
		let mut command = Command::new("open");
		command.arg(path);
		command
	};

	#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
	let mut command = {
		let _ = path;
		return Err(Error::Other("opening folders is not supported".to_string()));
	};

	command
	. stdin(Stdio::null())
	. stdout(Stdio::null())
	. stderr(Stdio::null())
	. spawn()
	. map_err(|error| Error::Other(format!("cannot open folder: {error}")))?;
	Ok(())
}

/// Best-effort guess at the program to start after a successful update.
pub fn launch_candidate(install_dir: &Path, app_name: &str) -> Option<PathBuf> {
	#[cfg(windows)]
	{
		let mut executables: Vec<PathBuf> = (
			std::fs::read_dir(install_dir)
			. ok()?
			. flatten()
			. map(|entry| entry.path())
			. filter(|path| {
				path.is_file() && (
					path
					. extension()
					. is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
				)
			})
			. collect()
		);
		executables.sort_by_key(|path| std::cmp::Reverse(path.file_size().unwrap_or(0)));
		let normalized = app_name.to_ascii_lowercase().replace(' ', "");
		if let Some(preferred) = executables.iter().find(|path| {
			path.file_stem()
			. and_then(|stem| stem.to_str())
			. map(|stem| stem.to_ascii_lowercase().replace(' ', ""))
			. is_some_and(|stem| stem.contains(&normalized) || normalized.contains(&stem))
		}) {
			return Some(preferred.clone());
		}
		return executables.into_iter().next();
	}

	#[cfg(target_os = "linux")]
	{
		let _ = app_name;
		return (
			std::fs::read_dir(install_dir)
			. ok()?
			. flatten()
			. map(|entry| entry.path())
			. find(|path| {
				path.is_file() && (
					path
					. extension()
					. is_some_and(|extension| extension.eq_ignore_ascii_case("AppImage"))
				)
			})
		)
	}

	#[cfg(target_os = "macos")]
	{
		let _ = app_name;
		return (
			std::fs::read_dir(install_dir)
			. ok()?
			. flatten()
			. map(|entry| entry.path())
			. find(|path| path.extension().is_some_and(|extension| extension == "app"))
		)
	}

	#[allow(unreachable_code)]
	None
}

pub fn launch_detached(path: &Path) -> Result<()> {
	#[cfg(target_os = "macos")]
	{
		if path.extension().is_some_and(|extension| extension == "app") {
			return (
				Command::new("open")
				. arg(path)
				. stdin(Stdio::null())
				. stdout(Stdio::null())
				. stderr(Stdio::null())
				. spawn()
				. map(|_| ())
				. map_err(|error| Error::Other(format!("cannot launch app: {error}")))
			);
		}
	}

	Command::new(path)
	. stdin(Stdio::null())
	. stdout(Stdio::null())
	. stderr(Stdio::null())
	. spawn()
	. map(|_| ())
	. map_err(|error| Error::Other(format!("cannot launch app: {error}")))
}

#[cfg(windows)]
trait FileSize {
	fn file_size(&self) -> Option<u64>;
}

#[cfg(windows)]
impl FileSize for PathBuf {
	fn file_size(&self) -> Option<u64> {
		std::fs::metadata(self).ok().map(|metadata| metadata.len())
	}
}
