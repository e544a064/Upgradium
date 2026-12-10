use std::fs::{File, OpenOptions};
use std::io;
use std::path::PathBuf;

use upgradium_core::paths::Paths;

/// Keeps the single-instance lock file held for the lifetime of the process.
pub struct InstanceGuard {
	_lock: File,
	request_path: PathBuf,
}

impl InstanceGuard {
	/// Returns `true` once if another launch asked us to show the window.
	pub fn take_show_request(&self) -> bool {
		if self.request_path.exists() {
			let _ = std::fs::remove_file(&self.request_path);
			return true;
		}
		false
	}
}

pub enum Instance {
	Primary(InstanceGuard),
	Secondary,
}

pub fn acquire(paths: &Paths) -> io::Result<Instance> {
	std::fs::create_dir_all(&paths.data_dir)?;
	let lock_path = paths.data_dir.join("upgradium.lock");
	let request_path = paths.data_dir.join("show.request");

	let lock = (
		OpenOptions::new()
		. read(true)
		. write(true)
		. create(true)
		. truncate(false)
		. open(&lock_path)?
	);

	match lock.try_lock() {
		Ok(()) => {
			let _ = std::fs::remove_file(&request_path);
			Ok(Instance::Primary(InstanceGuard {
				_lock: lock,
				request_path,
			}))
		}
		Err(_) => {
			// Another instance owns the lock: ask it to surface its window.
			let _ = std::fs::write(&request_path, b"show");
			Ok(Instance::Secondary)
		}
	}
}
