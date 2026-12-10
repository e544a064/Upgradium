use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Result;

pub fn now_unix() -> u64 {
	SystemTime::now()
	. duration_since(UNIX_EPOCH)
	. map(|d| d.as_secs())
	. unwrap_or(0)
}

pub fn now_unix_millis() -> u128 {
	SystemTime::now()
	. duration_since(UNIX_EPOCH)
	. map(|d| d.as_millis())
	. unwrap_or(0)
}

/// Short random-ish identifier, good enough for local app records.
pub fn new_id() -> String {
	let nanos = (
		SystemTime::now()
		. duration_since(UNIX_EPOCH)
		. map(|d| d.as_nanos())
		. unwrap_or(0)
	);
	static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	format!(
		"{:x}{:04x}{:x}",
		now_unix(),
		std::process::id() & 0xffff,
		nanos ^ u128::from(n)
	)
}

/// Write a file by writing a sibling temp file and renaming it into place.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent)?;
	}
	let file_name = (
		path
		. file_name()
		. and_then(|name| name.to_str())
		. unwrap_or("file")
	);
	let tmp = path.with_file_name(format!(
		".{file_name}.tmp-{}-{}",
		std::process::id(),
		now_unix_millis()
	));
	{
		let mut file = fs::File::create(&tmp)?;
		file.write_all(bytes)?;
		file.sync_all()?;
	}
	match fs::rename(&tmp, path) {
		Ok(()) => Ok(()),
		Err(rename_error) => {
			// Windows cannot rename over an existing file.
			if path.exists() {
				fs::remove_file(path)?;
				fs::rename(&tmp, path)?;
				Ok(())
			} else {
				let _ = fs::remove_file(&tmp);
				Err(rename_error)
			}
		}
	}
}

pub fn load_json<T>(path: &Path) -> Result<Option<T>>
where T: serde::de::DeserializeOwned,
{
	match fs::read(path) {
		Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
		Err(error) => Err(error.into()),
	}
}

pub fn save_json<T>(path: &Path, value: &T) -> Result<()>
where T: serde::Serialize,
{
	let bytes = serde_json::to_vec_pretty(value)?;
	atomic_write(path, &bytes)?;
	Ok(())
}

pub fn is_writable_dir(dir: &Path) -> bool {
	if fs::create_dir_all(dir).is_err() {
		return false;
	}
	let probe = dir.join(format!(".upgradium-write-test-{}", std::process::id()));
	match fs::write(&probe, b"ok") {
		Ok(()) => {
			let _ = fs::remove_file(&probe);
			true
		}
		Err(_) => false,
	}
}

pub fn path_to_string(path: &Path) -> String {
	path.to_string_lossy().into_owned()
}

/// Normalise a path for comparisons (lowercase + separators on Windows).
pub fn comparable_path(path: &Path) -> String {
	let text = path.to_string_lossy().replace('\\', "/");
	if cfg!(windows) {
		text.to_ascii_lowercase()
	} else {
		text
	}
}

pub fn is_descendant_of(path: &Path, parent: &Path) -> bool {
	let path = comparable_path(path);
	let mut parent = comparable_path(parent);
	if !parent.ends_with('/') {
		parent.push('/');
	}
	path.starts_with(&parent)
}

pub fn format_bytes(bytes: u64) -> String {
	const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
	let mut value = bytes as f64;
	let mut unit = 0;
	while value >= 1000.0 && unit < UNITS.len() - 1 {
		value /= 1024.0;
		unit += 1;
	}
	if unit == 0 {
		format!("{bytes} B")
	} else {
		format!("{value:.1} {}", UNITS[unit])
	}
}

pub fn format_age(seconds: u64) -> String {
	if seconds < 60 {
		"just now".to_string()
	} else if seconds < 3_600 {
		format!("{} min ago", seconds / 60)
	} else if seconds < 86_400 {
		format!("{} h ago", seconds / 3_600)
	} else {
		format!("{} d ago", seconds / 86_400)
	}
}

pub fn home_dir() -> Option<PathBuf> {
	#[allow(deprecated)]
	std::env::home_dir()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn descendant_check() {
		assert!(is_descendant_of(
			Path::new("C:/Apps/Foo/bin/foo.exe"),
			Path::new("C:/Apps/Foo")
		));
		assert!(!is_descendant_of(
			Path::new("C:/Apps/Foobar/foo.exe"),
			Path::new("C:/Apps/Foo")
		));
	}

	#[test]
	fn byte_format() {
		assert_eq!(format_bytes(999), "999 B");
		assert_eq!(format_bytes(2048), "2.0 KB");
	}
}
