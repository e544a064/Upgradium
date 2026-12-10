use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use regex::Regex;
use zip::ZipArchive;

use crate::{Error, Result};

const MAX_ENTRIES: usize = 10_000;
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const RESERVED_DIR: &str = ".upgradium";

#[derive(Debug, Clone, Default)]
pub struct ExtractOptions {
	/// Strip a top-level folder shared by every archive entry.
	pub strip_root: bool,
	/// Regexes on the final relative path. Empty means "everything".
	pub include: Vec<String>,
	pub exclude: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Extracted {
	pub files: Vec<PathBuf>,
	pub bytes: u64,
}

struct Entry {
	index: usize,
	rel: PathBuf,
	size: u64,
	#[cfg_attr(windows, allow(dead_code))]
	mode: Option<u32>,
}

/// Extract a zip archive into `dest`, validating every entry first. The
/// destination is expected to be a fresh staging directory.
pub fn extract_zip(
	zip_path: &Path,
	dest: &Path,
	options: &ExtractOptions,
	cancel: &AtomicBool,
) -> Result<Extracted> {
	let file = File::open(zip_path)?;
	let mut archive = (
		ZipArchive::new(file)
		.map_err(|error| Error::UnsupportedArchive(format!("cannot read zip: {error}")))?
	);

	if archive.len() > MAX_ENTRIES {
		return Err(Error::ArchiveTooLarge(format!(
			"more than {MAX_ENTRIES} entries"
		)));
	}

	let include = compile_patterns(&options.include)?;
	let exclude = compile_patterns(&options.exclude)?;

	let mut entries = Vec::new();
	let mut total: u64 = 0;

	for index in 0..archive.len() {
		let file = (
			archive
			. by_index(index)
			. map_err(|error| Error::UnsupportedArchive(error.to_string()))?
		);
		let raw_name = file.name().to_string();
		let is_dir = file.is_dir() || raw_name.ends_with('/');

		let mode = file.unix_mode();
		if is_symlink(mode) {
			return Err(Error::UnsafeEntry {
				entry: raw_name.clone(),
			});
		}

		let Some(mut rel) = sanitize_name(&raw_name)? else {
			continue;
		};

		// Never allow archives to write into Upgradium's own metadata folder.
		if (
			rel
			. components()
			. next()
			. and_then(|c| c.as_os_str().to_str())
			. is_some_and(|first| first.eq_ignore_ascii_case(RESERVED_DIR))
		) {
			return Err(Error::UnsafeEntry { entry: raw_name });
		}

		// Junk that macOS archives add; nothing useful to install.
		if (
			rel
			. components()
			. next()
			. and_then(|c| c.as_os_str().to_str())
			. is_some_and(|first| first == "__MACOSX")
		) {
			continue;
		}

		if is_dir {
			continue;
		}

		let size = file.size();
		if size > MAX_FILE_BYTES {
			return Err(Error::ArchiveTooLarge(format!(
				"entry `{raw_name}` is larger than 2 GiB"
			)));
		}
		total = total.saturating_add(size);
		if total > MAX_TOTAL_BYTES {
			return Err(Error::ArchiveTooLarge(format!(
				"uncompressed size exceeds {}",
				crate::util::format_bytes(MAX_TOTAL_BYTES)
			)));
		}

		let _ = &mut rel;
		entries.push(Entry {
			index,
			rel,
			size,
			mode,
		});
	}

	// Strip a common first path segment when every file lives under it.
	let strip = options.strip_root && should_strip_root(&entries);
	if strip {
		for entry in &mut entries {
			let mut components = entry.rel.components();
			components.next();
			entry.rel = components.as_path().to_path_buf();
		}
	}

	let mut extracted = Extracted::default();
	fs::create_dir_all(dest)?;

	for entry in entries {
		if cancel.load(Ordering::Relaxed) {
			let _ = fs::remove_dir_all(dest);
			return Err(Error::other("cancelled"));
		}

		let rel_text = path_string(&entry.rel);
		if !included(&rel_text, include.as_deref(), exclude.as_deref()) {
			continue;
		}

		let target = dest.join(&entry.rel);
		if !crate::util::is_descendant_of(&target, dest) {
			return Err(Error::UnsafeEntry { entry: rel_text });
		}
		if let Some(parent) = target.parent() {
			fs::create_dir_all(parent)?;
		}

		let mut source = archive
			.by_index(entry.index)
			.map_err(|error| Error::UnsupportedArchive(error.to_string()))?;
		let mut output = File::create(&target)?;
		let copied = copy_limited(&mut source, &mut output, entry.size)?;
		output.flush()?;

		if copied != entry.size && entry.size > 0 {
			return Err(Error::Install(format!(
				"`{}` was truncated while extracting",
				entry.rel.display()
			)));
		}

		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			let executable = entry.mode.is_some_and(|mode| mode & 0o111 != 0);
			let mode = if executable { 0o755 } else { 0o644 };
			let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode));
		}

		extracted.bytes += copied;
		extracted.files.push(entry.rel);
	}

	if extracted.files.is_empty() {
		return Err(Error::Install(
			"the archive contained no files matching the configured filters".to_string(),
		));
	}

	Ok(extracted)
}

fn copy_limited(source: &mut impl Read, output: &mut impl Write, declared: u64) -> Result<u64> {
	let mut buffer = vec![0u8; 128 * 1024];
	let mut written: u64 = 0;
	loop {
		let read = source.read(&mut buffer)?;
		if read == 0 {
			break;
		}
		written = written.saturating_add(read as u64);
		if written > declared.max(MAX_FILE_BYTES) {
			return Err(Error::ArchiveTooLarge(
				"entry grew while extracting".to_string(),
			));
		}
		output.write_all(&buffer[..read])?;
	}
	Ok(written)
}

fn sanitize_name(raw: &str) -> Result<Option<PathBuf>> {
	let name = raw.replace('\\', "/");
	let trimmed = name.trim_end_matches('/');
	if trimmed.is_empty() {
		return Ok(None);
	}
	if trimmed.starts_with('/') || trimmed.contains('\0') {
		return Err(Error::UnsafeEntry {
			entry: raw.to_string(),
		});
	}
	if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
		return Err(Error::UnsafeEntry {
			entry: raw.to_string(),
		});
	}

	let mut rel = PathBuf::new();
	for component in Path::new(trimmed).components() {
		match component {
			Component::Normal(part) => rel.push(part),
			Component::CurDir => {}
			_ => {
				return Err(Error::UnsafeEntry {
					entry: raw.to_string(),
				});
			}
		}
	}
	if rel.as_os_str().is_empty() {
		return Ok(None);
	}
	Ok(Some(rel))
}

fn is_symlink(mode: Option<u32>) -> bool {
	mode.is_some_and(|mode| mode & 0o170000 == 0o120000)
}

fn should_strip_root(entries: &[Entry]) -> bool {
	let mut root: Option<String> = None;
	for entry in entries {
		let mut components = entry.rel.components();
		let Some(first) = components.next() else {
			return false;
		};
		if components.next().is_none() {
			// A file at the archive root: do not strip anything.
			return false;
		}
		let first = first.as_os_str().to_string_lossy().to_string();
		match &root {
			Some(existing) if existing != &first => return false,
			None => root = Some(first),
			_ => {}
		}
	}
	root.is_some()
}

fn path_string(path: &Path) -> String {
	path.components()
	. filter_map(|component| component.as_os_str().to_str())
	. collect::<Vec<_>>()
	. join("/")
}

fn compile_patterns(patterns: &[String]) -> Result<Option<Vec<Regex>>> {
	let mut compiled = Vec::new();
	for pattern in patterns {
		if pattern.trim().is_empty() {
			continue;
		}
		compiled.push(
			Regex::new(pattern).map_err(|error| {
				Error::config(format!("invalid path regex `{pattern}`: {error}"))
			})?,
		);
	}
	Ok((!compiled.is_empty()).then_some(compiled))
}

fn included(path: &str, include: Option<&[Regex]>, exclude: Option<&[Regex]>) -> bool {
	let excluded = exclude.is_some_and(|patterns| {
		patterns
		. iter()
		. any(|regex| regex.is_match(path))
	});
	if excluded {
		return false;
	}
	match include {
		Some(include) => include.iter().any(|regex| regex.is_match(path)),
		None => true,
	}
}

/// Best-effort cleanup used when an install is aborted.
pub fn remove_dir_quietly(path: &Path) {
	let _ = fs::remove_dir_all(path);
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Write;
	use zip::write::SimpleFileOptions;

	fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
		let file = File::create(path).unwrap();
		let mut writer = zip::ZipWriter::new(file);
		let options =
			SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
		for (name, data) in entries {
			writer.start_file(*name, options).unwrap();
			writer.write_all(data).unwrap();
		}
		writer.finish().unwrap();
	}

	#[test]
	fn rejects_path_traversal() {
		let dir = std::env::temp_dir().join(format!("upgradium-zip-{}", crate::util::new_id()));
		fs::create_dir_all(&dir).unwrap();
		let zip_path = dir.join("bad.zip");
		make_zip(&zip_path, &[("../escape.txt", b"nope")]);
		let dest = dir.join("out");
		let result = extract_zip(
			&zip_path,
			&dest,
			&ExtractOptions::default(),
			&AtomicBool::new(false),
		);
		assert!(matches!(result, Err(Error::UnsafeEntry { .. })));
		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn strips_single_root_folder() {
		let dir = std::env::temp_dir().join(format!("upgradium-zip-{}", crate::util::new_id()));
		fs::create_dir_all(&dir).unwrap();
		let zip_path = dir.join("good.zip");
		make_zip(
			&zip_path,
			&[("App/app.exe", b"binary"), ("App/readme.txt", b"hi")],
		);
		let dest = dir.join("out");
		let result = (
			extract_zip(
				&zip_path,
				&dest,
				&ExtractOptions {
					strip_root: true,
					..Default::default()
				},
				&AtomicBool::new(false),
			)
			. unwrap()
		);
		assert!(dest.join("app.exe").exists());
		assert_eq!(result.files.len(), 2);
		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn applies_include_filters() {
		let dir = std::env::temp_dir().join(format!("upgradium-zip-{}", crate::util::new_id()));
		fs::create_dir_all(&dir).unwrap();
		let zip_path = dir.join("good.zip");
		make_zip(
			&zip_path,
			&[("app.exe", b"binary"), ("docs/readme.txt", b"hi")],
		);
		let dest = dir.join("out");
		let result = (
			extract_zip(
				&zip_path,
				&dest,
				&ExtractOptions {
					include: vec![r"(?i)\.exe$".to_string()],
					..Default::default()
				},
				&AtomicBool::new(false),
			)
			. unwrap()
		);
		assert_eq!(result.files, vec![PathBuf::from("app.exe")]);
		assert!(!dest.join("docs/readme.txt").exists());
		let _ = fs::remove_dir_all(&dir);
	}
}
