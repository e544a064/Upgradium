use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use reqwest::header::ACCEPT;

use crate::{Error, Result};

/// Download `url` into `dest` atomically (`.part` file + rename). The progress
/// callback receives `(bytes_written, total_size_if_known)`.
pub fn download_to(
	http: &reqwest::blocking::Client,
	token: Option<&str>,
	url: &str,
	dest: &Path,
	cancel: &AtomicBool,
	progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<u64> {
	if let Some(parent) = dest.parent() {
		fs::create_dir_all(parent)?;
	}

	let part = dest.with_extension("part");
	let _ = fs::remove_file(&part);

	let mut request = (
		http
		. get(url)
		. timeout(Duration::from_secs(60 * 60))
		. header(ACCEPT, "application/octet-stream")
	);
	if let Some(token) = token {
		request = request.header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
	}

	let mut response = request.send()?;
	let status = response.status();
	if !status.is_success() {
		let body = response.text().unwrap_or_default();
		let snippet: String = (
			body
			. lines()
			. next()
			. unwrap_or("")
			. chars()
			. take(160)
			. collect()
		);
		return Err(Error::other(format!(
			"download failed (HTTP {status}): {snippet}"
		)));
	}

	let total = response.content_length().filter(|size| *size > 0);
	let mut file = File::create(&part)?;
	let mut buffer = vec![0u8; 128 * 1024];
	let mut written: u64 = 0;

	loop {
		if cancel.load(Ordering::Relaxed) {
			drop(file);
			let _ = fs::remove_file(&part);
			return Err(Error::other("download cancelled"));
		}
		let read = match response.read(&mut buffer) {
			Ok(read) => read,
			Err(error) => {
				drop(file);
				let _ = fs::remove_file(&part);
				return Err(error.into());
			}
		};
		if read == 0 {
			break;
		}
		file.write_all(&buffer[..read])?;
		written = written.saturating_add(read as u64);
		progress(written, total);
	}

	file.sync_all()?;
	drop(file);

	if let Some(total) = total && written != total {
		let _ = fs::remove_file(&part);
		return Err(Error::Install(format!(
			"download ended early ({written} of {total} bytes)"
		)));
	}

	if dest.exists() {
		let _ = fs::remove_file(dest);
	}
	fs::rename(&part, dest)?;
	Ok(written)
}
