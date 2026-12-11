use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::archive::{self, ExtractOptions};
use crate::select::AssetKind;
use crate::util::{is_descendant_of, load_json, normalize_basename, now_unix, save_json};
use crate::{Error, Result};

pub const META_DIR: &str = ".upgradium";
const MANIFEST_NAME: &str = "manifest.json";
pub const MANIFEST_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Manifest {
	#[serde(default)]
	pub schema: u32,
	#[serde(default)]
	pub version: String,
	#[serde(default)]
	pub source: String,
	#[serde(default)]
	pub asset: String,
	#[serde(default)]
	pub kind: String,
	#[serde(default)]
	pub installed_at: u64,
	#[serde(default)]
	pub files: Vec<String>,
}

pub struct InstallRequest<'a> {
	pub install_dir: &'a Path,
	pub version: &'a str,
	pub source: &'a str,
	pub asset_name: &'a str,
	pub basename: Option<&'a str>,
	pub clean_install: bool,
	pub backup_sets: u32,
	pub strip_root: bool,
	pub include: &'a [String],
	pub exclude: &'a [String],
}

#[derive(Debug, Clone)]
pub struct InstallReport {
	pub files: usize,
	pub bytes: u64,
	pub backup: Option<PathBuf>,
	pub version: String,
	pub launch: Option<PathBuf>,
}

struct JournalEntry {
	target: PathBuf,
	backup: Option<PathBuf>,
}

pub fn manifest_path(install_dir: &Path) -> PathBuf {
	install_dir.join(META_DIR).join(MANIFEST_NAME)
}

pub fn read_manifest(install_dir: &Path) -> Result<Option<Manifest>> {
	let Some(manifest) = load_json::<Manifest>(&manifest_path(install_dir))? else {
		return Ok(None);
	};
	if manifest.schema > MANIFEST_SCHEMA {
		return Err(Error::Install(format!(
			"the installation manifest was written by a newer Upgradium (schema {})",
			manifest.schema
		)));
	}
	Ok(Some(manifest))
}

/// Extract the archive into a staging folder, move replaced files into a
/// backup folder, then apply the new files. Any failure rolls everything back.
pub fn install_zip(
	zip_path: &Path,
	request: &InstallRequest<'_>,
	cancel: &AtomicBool,
	progress: &mut dyn FnMut(usize, usize),
) -> Result<InstallReport> {
	let install_dir = request.install_dir;
	fs::create_dir_all(install_dir)?;
	if !install_dir.is_dir() {
		return Err(Error::NotADirectory(install_dir.to_path_buf()));
	}

	let meta = install_dir.join(META_DIR);
	let backups = meta.join("backups");
	fs::create_dir_all(&backups)?;

	let stamp = now_unix();
	let staging = meta.join(format!("staging-{stamp}-{}", std::process::id()));
	let _ = fs::remove_dir_all(&staging);

	let extracted = archive::extract_zip(
		zip_path,
		&staging,
		&ExtractOptions {
			strip_root: request.strip_root,
			include: request.include.to_vec(),
			exclude: request.exclude.to_vec(),
		},
		cancel,
	)?;

	let old_manifest = read_manifest(install_dir)?;
	let backup_name = format!("{stamp}-{}", safe_component(request.version));
	let backup_dir = backups.join(backup_name);

	let mut journal: Vec<JournalEntry> = Vec::new();
	let mut new_files: Vec<String> = Vec::new();
	let total = extracted.files.len();

	let result = (|| -> Result<()> {
		for (index, rel) in extracted.files.iter().enumerate() {
			if cancel.load(Ordering::Relaxed) {
				return Err(Error::other("cancelled"));
			}

			let target = install_dir.join(rel);
			if !is_descendant_of(&target, install_dir) {
				return Err(Error::UnsafeEntry {
					entry: rel.display().to_string(),
				});
			}
			if let Some(parent) = target.parent() {
				fs::create_dir_all(parent)?;
			}

			let backup = if target.exists() {
				let backup_path = backup_dir.join(rel);
				move_file(&target, &backup_path)?;
				Some(backup_path)
			} else {
				None
			};
			journal.push(JournalEntry {
				target: target.clone(),
				backup,
			});

			move_file(&staging.join(rel), &target)?;
			new_files.push(rel_string(rel));
			progress(index + 1, total);
		}

		if request.clean_install {
			for stale in (
				old_manifest
				. iter()
				. flat_map(|manifest| manifest.files.iter())
			) {
				if new_files.iter().any(|file| file == stale) {
					continue;
				}
				let target = install_dir.join(stale.replace('/', std::path::MAIN_SEPARATOR_STR));
				if !is_descendant_of(&target, install_dir) || !target.exists() {
					continue;
				}
				let backup_path = (
					backup_dir
					. join(stale.replace('/', std::path::MAIN_SEPARATOR_STR))
				);
				move_file(&target, &backup_path)?;
				journal.push(JournalEntry {
					target,
					backup: Some(backup_path),
				});
			}
		}

		let manifest = Manifest {
			schema: MANIFEST_SCHEMA,
			version: request.version.to_string(),
			source: request.source.to_string(),
			asset: request.asset_name.to_string(),
			kind: "zip".to_string(),
			installed_at: stamp,
			files: new_files.clone(),
		};
		save_json(&manifest_path(install_dir), &manifest)?;
		Ok(())
	})();

	match result {
		Ok(()) => {
			archive::remove_dir_quietly(&staging);
			let backup = if directory_has_files(&backup_dir) {
				Some(backup_dir.clone())
			} else {
				let _ = fs::remove_dir_all(&backup_dir);
				None
			};
			prune_backups(install_dir, request.backup_sets);
			Ok(InstallReport {
				files: new_files.len(),
				bytes: extracted.bytes,
				backup,
				version: request.version.to_string(),
				launch: None,
			})
		}
		Err(error) => {
			rollback(&journal);
			archive::remove_dir_quietly(&staging);
			let _ = fs::remove_dir_all(&backup_dir);
			Err(error)
		}
	}
}

/// Install a downloaded asset. Zip archives are extracted; single `.exe`
/// assets are copied into place (optionally renamed).
pub fn install_asset(
	asset_path: &Path,
	request: &InstallRequest<'_>,
	cancel: &AtomicBool,
	progress: &mut dyn FnMut(usize, usize),
) -> Result<InstallReport> {
	match AssetKind::from_name(request.asset_name) {
		Some(AssetKind::Zip) => install_zip(asset_path, request, cancel, progress),
		Some(AssetKind::Exe) | Some(AssetKind::AppImage) => {
			install_single_file(asset_path, request, cancel, progress)
		}
		None => Err(Error::UnsupportedArchive(format!(
			"`{}` is not a .zip, .exe or .AppImage asset",
			request.asset_name
		))),
	}
}

fn install_single_file(
	source: &Path,
	request: &InstallRequest<'_>,
	cancel: &AtomicBool,
	progress: &mut dyn FnMut(usize, usize),
) -> Result<InstallReport> {
	let install_dir = request.install_dir;
	fs::create_dir_all(install_dir)?;
	if !install_dir.is_dir() {
		return Err(Error::NotADirectory(install_dir.to_path_buf()));
	}

	let target_name = target_file_name(request.asset_name, request.basename)?;
	let target = install_dir.join(&target_name);
	if !is_descendant_of(&target, install_dir) {
		return Err(Error::UnsafeEntry {
			entry: target_name,
		});
	}

	let meta = install_dir.join(META_DIR);
	let backups = meta.join("backups");
	fs::create_dir_all(&backups)?;

	let stamp = now_unix();
	let staging = meta.join(format!("staging-{stamp}-{}", std::process::id()));
	let _ = fs::remove_dir_all(&staging);
	fs::create_dir_all(&staging)?;

	let staged = staging.join(&target_name);
	fs::copy(source, &staged)?;
	let bytes = fs::metadata(&staged)?.len();

	let old_manifest = read_manifest(install_dir)?;
	let backup_name = format!("{stamp}-{}", safe_component(request.version));
	let backup_dir = backups.join(backup_name);
	let mut journal: Vec<JournalEntry> = Vec::new();

	let result = (|| -> Result<()> {
		if cancel.load(Ordering::Relaxed) {
			return Err(Error::other("cancelled"));
		}

		let old_exe_files = (
			old_manifest
			. as_ref()
			. filter(|old| matches!(old.kind.as_str(), "exe" | "appimage"))
			. map(|old| old.files.as_slice())
			. unwrap_or(&[])
		);
		for stale in old_exe_files {
			if stale == &target_name {
				continue;
			}
			let stale_path = (
				install_dir.join(stale.replace('/', std::path::MAIN_SEPARATOR_STR))
			);
			if !is_descendant_of(&stale_path, install_dir) || !stale_path.exists() {
				continue;
			}
			let backup_path = (
				backup_dir.join(stale.replace('/', std::path::MAIN_SEPARATOR_STR))
			);
			move_file(&stale_path, &backup_path)?;
			journal.push(JournalEntry {
				target: stale_path,
				backup: Some(backup_path),
			});
		}

		let backup = if target.exists() {
			let backup_path = backup_dir.join(&target_name);
			move_file(&target, &backup_path)?;
			Some(backup_path)
		} else {
			None
		};
		journal.push(JournalEntry {
			target: target.clone(),
			backup,
		});

		move_file(&staged, &target)?;
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			fs::set_permissions(&target, fs::Permissions::from_mode(0o755))?;
		}
		progress(1, 1);

		let kind = match AssetKind::from_name(request.asset_name) {
			Some(AssetKind::AppImage) => "appimage",
			_ => "exe",
		};
		let manifest = Manifest {
			schema: MANIFEST_SCHEMA,
			version: request.version.to_string(),
			source: request.source.to_string(),
			asset: request.asset_name.to_string(),
			kind: kind.to_string(),
			installed_at: stamp,
			files: vec![target_name.clone()],
		};
		save_json(&manifest_path(install_dir), &manifest)?;
		Ok(())
	})();

	match result {
		Ok(()) => {
			archive::remove_dir_quietly(&staging);
			let backup = if directory_has_files(&backup_dir) {
				Some(backup_dir.clone())
			} else {
				let _ = fs::remove_dir_all(&backup_dir);
				None
			};
			prune_backups(install_dir, request.backup_sets);
			Ok(InstallReport {
				files: 1,
				bytes,
				backup,
				version: request.version.to_string(),
				launch: Some(target),
			})
		}
		Err(error) => {
			rollback(&journal);
			archive::remove_dir_quietly(&staging);
			let _ = fs::remove_dir_all(&backup_dir);
			Err(error)
		}
	}
}

fn target_file_name(asset_name: &str, basename: Option<&str>) -> Result<String> {
	if asset_name.chars().any(|c| c == '/' || c == '\\') {
		return Err(Error::UnsafeEntry {
			entry: asset_name.to_string(),
		});
	}

	let asset_path = Path::new(asset_name);
	let extension = (
		asset_path
		. extension()
		. and_then(|ext| ext.to_str())
		. filter(|ext| !ext.is_empty())
		. ok_or_else(|| Error::Install(format!("`{asset_name}` has no file extension")))?
	);

	let base = if let Some(value) = (
		basename
		. map(str::trim)
		. filter(|value| !value.is_empty())
	) {
		let mut base = normalize_basename(value)?;
		let suffix = format!(".{extension}");
		if (
			base
			. to_ascii_lowercase()
			. ends_with(&suffix.to_ascii_lowercase())
		) {
			base.truncate(base.len() - suffix.len());
		}
		base
	} else {
		asset_path
		. file_stem()
		. and_then(|stem| stem.to_str())
		. unwrap_or(asset_name)
		. to_string()
	};

	if base.is_empty() {
		return Err(Error::Install("the executable name is empty".to_string()));
	}
	Ok(format!("{base}.{extension}"))
}

fn rollback(journal: &[JournalEntry]) {
	for entry in journal.iter().rev() {
		if entry.target.exists() {
			let _ = fs::remove_file(&entry.target);
		}
		if let Some(backup) = &entry.backup
			&& backup.exists()
		{
			let _ = move_file(backup, &entry.target);
		}
	}
}

fn move_file(from: &Path, to: &Path) -> Result<()> {
	if let Some(parent) = to.parent() {
		fs::create_dir_all(parent)?;
	}
	if to.exists() {
		if to.is_dir() {
			fs::remove_dir_all(to)?;
		} else {
			fs::remove_file(to)?;
		}
	}
	match fs::rename(from, to) {
		Ok(()) => Ok(()),
		Err(_) => {
			// Different volume or a transient lock: fall back to copy+remove.
			fs::copy(from, to)?;
			fs::remove_file(from)?;
			Ok(())
		}
	}
}

fn safe_component(value: &str) -> String {
	let mut safe: String = (
		value
		. chars()
		. map(|c| {
			if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
				c
			} else {
				'_'
			}
		})
		. collect()
	);
	safe.truncate(48);
	if safe.is_empty() {
		safe.push_str("update");
	}
	safe
}

fn directory_has_files(dir: &Path) -> bool {
	fn walk(dir: &Path) -> bool {
		let Ok(entries) = fs::read_dir(dir) else {
			return false;
		};
		for entry in entries.flatten() {
			let path = entry.path();
			if path.is_dir() {
				if walk(&path) {
					return true;
				}
			} else {
				return true;
			}
		}
		false
	}
	walk(dir)
}

fn rel_string(path: &Path) -> String {
	path.components()
	. filter_map(|component| component.as_os_str().to_str())
	. collect::<Vec<_>>()
	. join("/")
}

pub fn prune_backups(install_dir: &Path, keep: u32) {
	let dir = install_dir.join(META_DIR).join("backups");
	let Ok(entries) = fs::read_dir(&dir) else {
		return;
	};
	let mut backups: Vec<PathBuf> = entries
		.flatten()
		.filter(|entry| entry.path().is_dir())
		.map(|entry| entry.path())
		.collect();
	backups.sort();
	let keep = keep.max(1) as usize;
	while backups.len() > keep {
		let oldest = backups.remove(0);
		let _ = fs::remove_dir_all(oldest);
	}
}

/// Remove leftover staging folders from crashed installs.
pub fn cleanup_staging(install_dir: &Path) {
	let meta = install_dir.join(META_DIR);
	let Ok(entries) = fs::read_dir(&meta) else {
		return;
	};
	for entry in entries.flatten() {
		let name = entry.file_name().to_string_lossy().to_string();
		if name.starts_with("staging-") {
			let _ = fs::remove_dir_all(entry.path());
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Write;
	use zip::write::SimpleFileOptions;

	fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
		let file = fs::File::create(path).unwrap();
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
	fn installs_and_replaces_files() {
		let dir = std::env::temp_dir().join(format!("upgradium-install-{}", crate::util::new_id()));
		let install = dir.join("app");
		fs::create_dir_all(&install).unwrap();
		fs::write(install.join("keep.txt"), b"keep me").unwrap();
		fs::write(install.join("app.exe"), b"old").unwrap();

		let zip_path = dir.join("update.zip");
		make_zip(&zip_path, &[("app.exe", b"new"), ("lib/data.bin", b"data")]);

		let request = InstallRequest {
			install_dir: &install,
			version: "1.2.0",
			source: "owner/repo",
			asset_name: "app.zip",
			basename: None,
			clean_install: false,
			backup_sets: 1,
			strip_root: true,
			include: &[],
			exclude: &[],
		};
		let report =
			install_zip(&zip_path, &request, &AtomicBool::new(false), &mut |_, _| {}).unwrap();

		assert_eq!(report.files, 2);
		assert_eq!(fs::read(install.join("app.exe")).unwrap(), b"new");
		assert_eq!(fs::read(install.join("keep.txt")).unwrap(), b"keep me");
		assert!(report.backup.is_some());

		let manifest = read_manifest(&install).unwrap().unwrap();
		assert_eq!(manifest.version, "1.2.0");
		assert_eq!(manifest.files.len(), 2);

		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn clean_install_removes_stale_files() {
		let dir = std::env::temp_dir().join(format!("upgradium-clean-{}", crate::util::new_id()));
		let install = dir.join("app");
		fs::create_dir_all(&install).unwrap();
		fs::write(install.join("stale.txt"), b"old").unwrap();

		let zip_path = dir.join("update.zip");
		make_zip(&zip_path, &[("fresh.txt", b"new")]);

		let request = InstallRequest {
			install_dir: &install,
			version: "2.0.0",
			source: "owner/repo",
			asset_name: "app.zip",
			basename: None,
			clean_install: true,
			backup_sets: 1,
			strip_root: true,
			include: &[],
			exclude: &[],
		};

		// First install records a manifest including the stale file.
		let mut first = request;
		first.version = "1.0.0";
		// Pretend the stale file was installed before.
		save_json(
			&manifest_path(&install),
			&Manifest {
				schema: MANIFEST_SCHEMA,
				version: "1.0.0".into(),
				source: "owner/repo".into(),
				asset: "old.zip".into(),
				kind: "zip".into(),
				installed_at: 0,
				files: vec!["stale.txt".into()],
			},
		)
		.unwrap();
		fs::remove_file(install.join("fresh.txt")).ok();

		install_zip(&zip_path, &first, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
		assert!(!install.join("stale.txt").exists());
		assert!(install.join("fresh.txt").exists());

		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn rollback_restores_original_file() {
		// A failure after replacing a file must restore the original.
		let dir = std::env::temp_dir().join(format!(
			"upgradium-rollback-{}",
			crate::util::new_id(),
		));
		let install = dir.join("app");
		fs::create_dir_all(&install).unwrap();
		fs::write(install.join("app.exe"), b"original").unwrap();

		// Build a zip with a symlinked entry is hard on Windows, so simulate
		// a failure by making the manifest path unwritable: create a directory
		// named like the manifest file.
		let zip_path = dir.join("update.zip");
		make_zip(&zip_path, &[("app.exe", b"replaced")]);
		fs::create_dir_all(manifest_path(&install)).unwrap();

		let request = InstallRequest {
			install_dir: &install,
			version: "9.0.0",
			source: "owner/repo",
			asset_name: "app.zip",
			basename: None,
			clean_install: false,
			backup_sets: 1,
			strip_root: true,
			include: &[],
			exclude: &[],
		};
		let result = install_zip(&zip_path, &request, &AtomicBool::new(false), &mut |_, _| {});
		assert!(result.is_err());
		assert_eq!(fs::read(install.join("app.exe")).unwrap(), b"original");

		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn installs_single_exe_with_constant_name() {
		let dir = std::env::temp_dir().join(format!("upgradium-exe-{}", crate::util::new_id()));
		let install = dir.join("app");
		fs::create_dir_all(&install).unwrap();
		let source = dir.join("tool-1.2.3.exe");
		fs::write(&source, b"binary").unwrap();

		let request = InstallRequest {
			install_dir: &install,
			version: "1.2.3",
			source: "owner/repo",
			asset_name: "tool-1.2.3.exe",
			basename: Some("tool"),
			clean_install: false,
			backup_sets: 1,
			strip_root: true,
			include: &[],
			exclude: &[],
		};
		let report =
			install_asset(&source, &request, &AtomicBool::new(false), &mut |_, _| {}).unwrap();

		assert_eq!(report.files, 1);
		assert_eq!(report.launch, Some(install.join("tool.exe")));
		assert_eq!(fs::read(install.join("tool.exe")).unwrap(), b"binary");
		assert!(!install.join("tool-1.2.3.exe").exists());

		let manifest = read_manifest(&install).unwrap().unwrap();
		assert_eq!(manifest.kind, "exe");
		assert_eq!(manifest.files, vec!["tool.exe".to_string()]);

		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn exe_basename_does_not_duplicate_extension() {
		let dir = std::env::temp_dir().join(format!("upgradium-exe-{}", crate::util::new_id()));
		let install = dir.join("app");
		fs::create_dir_all(&install).unwrap();
		let source = dir.join("tool-2.0.0.exe");
		fs::write(&source, b"binary").unwrap();

		let request = InstallRequest {
			install_dir: &install,
			version: "2.0.0",
			source: "owner/repo",
			asset_name: "tool-2.0.0.exe",
			basename: Some("tool.exe"),
			clean_install: false,
			backup_sets: 1,
			strip_root: true,
			include: &[],
			exclude: &[],
		};
		install_asset(&source, &request, &AtomicBool::new(false), &mut |_, _| {}).unwrap();

		assert!(install.join("tool.exe").exists());
		assert!(!install.join("tool.exe.exe").exists());

		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn installs_appimage_with_constant_name() {
		let dir = std::env::temp_dir().join(format!(
			"upgradium-appimage-{}",
			crate::util::new_id()
		));
		let install = dir.join("app");
		fs::create_dir_all(&install).unwrap();
		let source = dir.join("tool-1.2.3-x86_64.AppImage");
		fs::write(&source, b"binary").unwrap();

		let request = InstallRequest {
			install_dir: &install,
			version: "1.2.3",
			source: "owner/repo",
			asset_name: "tool-1.2.3-x86_64.AppImage",
			basename: Some("tool"),
			clean_install: false,
			backup_sets: 1,
			strip_root: true,
			include: &[],
			exclude: &[],
		};
		let report =
			install_asset(&source, &request, &AtomicBool::new(false), &mut |_, _| {}).unwrap();

		assert_eq!(report.launch, Some(install.join("tool.AppImage")));
		assert_eq!(fs::read(install.join("tool.AppImage")).unwrap(), b"binary");

		let manifest = read_manifest(&install).unwrap().unwrap();
		assert_eq!(manifest.kind, "appimage");
		assert_eq!(manifest.files, vec!["tool.AppImage".to_string()]);

		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			let mode = (
				fs::metadata(install.join("tool.AppImage"))
				. unwrap()
				. permissions()
				. mode()
			);
			assert_ne!(mode & 0o111, 0);
		}

		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn rejects_unsafe_exe_basename() {
		let dir = std::env::temp_dir().join(format!("upgradium-exe-{}", crate::util::new_id()));
		let install = dir.join("app");
		fs::create_dir_all(&install).unwrap();
		let source = dir.join("tool.exe");
		fs::write(&source, b"binary").unwrap();

		let request = InstallRequest {
			install_dir: &install,
			version: "1.0.0",
			source: "owner/repo",
			asset_name: "tool.exe",
			basename: Some("../escape"),
			clean_install: false,
			backup_sets: 1,
			strip_root: true,
			include: &[],
			exclude: &[],
		};
		let result = install_asset(
			&source, &request, &AtomicBool::new(false), &mut |_, _| {}
		);
		assert!(result.is_err());
		assert!(!dir.join("escape.exe").exists());

		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn replaces_previous_single_exe_name() {
		let dir = std::env::temp_dir().join(format!("upgradium-exe-{}", crate::util::new_id()));
		let install = dir.join("app");
		fs::create_dir_all(&install).unwrap();

		let first_source = dir.join("tool-1.0.0.exe");
		fs::write(&first_source, b"old").unwrap();
		let first = InstallRequest {
			install_dir: &install,
			version: "1.0.0",
			source: "owner/repo",
			asset_name: "tool-1.0.0.exe",
			basename: None,
			clean_install: false,
			backup_sets: 1,
			strip_root: true,
			include: &[],
			exclude: &[],
		};
		install_asset(&first_source, &first, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
		assert!(install.join("tool-1.0.0.exe").exists());

		let second_source = dir.join("tool-2.0.0.exe");
		fs::write(&second_source, b"new").unwrap();
		let second = InstallRequest {
			install_dir: &install,
			version: "2.0.0",
			source: "owner/repo",
			asset_name: "tool-2.0.0.exe",
			basename: Some("tool"),
			clean_install: false,
			backup_sets: 1,
			strip_root: true,
			include: &[],
			exclude: &[],
		};
		install_asset(&second_source, &second, &AtomicBool::new(false), &mut |_, _| {}).unwrap();

		assert!(!install.join("tool-1.0.0.exe").exists());
		assert_eq!(fs::read(install.join("tool.exe")).unwrap(), b"new");

		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn exe_install_keeps_files_from_previous_zip_manifest() {
		let dir = std::env::temp_dir().join(format!("upgradium-exe-{}", crate::util::new_id()));
		let install = dir.join("app");
		fs::create_dir_all(&install).unwrap();
		fs::write(install.join("old.txt"), b"keep").unwrap();
		save_json(
			&manifest_path(&install),
			&Manifest {
				schema: MANIFEST_SCHEMA,
				version: "1.0.0".into(),
				source: "owner/repo".into(),
				asset: "old.zip".into(),
				kind: "zip".into(),
				installed_at: 0,
				files: vec!["old.txt".into()],
			},
		)
		. unwrap();

		let source = dir.join("tool.exe");
		fs::write(&source, b"binary").unwrap();
		let request = InstallRequest {
			install_dir: &install,
			version: "2.0.0",
			source: "owner/repo",
			asset_name: "tool.exe",
			basename: None,
			clean_install: true,
			backup_sets: 1,
			strip_root: true,
			include: &[],
			exclude: &[],
		};
		install_asset(&source, &request, &AtomicBool::new(false), &mut |_, _| {}).unwrap();

		assert!(install.join("old.txt").exists());
		assert!(install.join("tool.exe").exists());

		let _ = fs::remove_dir_all(&dir);
	}
}
