use regex::Regex;
use semver::Version;

use crate::config::AppConfig;
use crate::github::{Asset, Release};
use crate::version;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
	Windows,
	Linux,
	MacOs,
}

impl Platform {
	pub fn current() -> Self {
		if cfg!(windows) {
			Self::Windows
		} else if cfg!(target_os = "macos") {
			Self::MacOs
		} else {
			Self::Linux
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			Self::Windows => "Windows",
			Self::Linux => "Linux",
			Self::MacOs => "macOS",
		}
	}
}

#[derive(Debug)]
pub struct Selection<'a> {
	pub release: &'a Release,
	pub asset: &'a Asset,
	pub matched_assets: Vec<&'a Asset>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
	Zip,
	Exe,
	AppImage,
}

impl AssetKind {
	pub fn from_name(name: &str) -> Option<Self> {
		let name = name.to_ascii_lowercase();
		if name.ends_with(".zip") {
			Some(Self::Zip)
		} else if name.ends_with(".exe") {
			Some(Self::Exe)
		} else if name.ends_with(".appimage") {
			Some(Self::AppImage)
		} else {
			None
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			Self::Zip => "zip archive",
			Self::Exe => "single executable",
			Self::AppImage => "AppImage executable",
		}
	}
}

/// Apply tag/prerelease filters and pick the newest remaining release.
pub fn pick_release<'a>(releases: &'a [Release], app: &AppConfig) -> Result<Option<&'a Release>> {
	let include = compile_optional(&app.tag_include)?;
	let exclude = compile_optional(&app.tag_exclude)?;

	let filtered: Vec<&Release> = (
		releases
		. iter()
		. filter(|release| !release.draft)
		. filter(|release| app.allow_prerelease || !release.prerelease)
		. filter(|release| match &include {
			Some(regex) => regex.is_match(&release.tag_name) || regex.is_match(&release.name),
			None => true,
		})
		. filter(|release| match &exclude {
			Some(regex) => !(regex.is_match(&release.tag_name) || regex.is_match(&release.name)),
			None => true,
		})
		. collect()
	);

	if filtered.is_empty() {
		return Ok(None);
	}

	Ok(filtered.into_iter().max_by(|left, right| {
		version::compare_releases(
			&left.tag_name,
			left.published_at(),
			&right.tag_name,
			right.published_at(),
		)
	}))
}

fn compile_optional(pattern: &str) -> Result<Option<Regex>> {
	if pattern.trim().is_empty() {
		return Ok(None);
	}
	Regex::new(pattern)
	. map(Some)
	. map_err(|error| Error::config(format!("invalid regex `{pattern}`: {error}")))
}

/// Pick the best asset matching the configured regex. When several assets
/// match, platform and architecture keywords decide the winner.
pub fn pick_asset<'a>(
	release: &'a Release,
	pattern: &str,
	platform: Platform,
) -> Result<(Option<&'a Asset>, Vec<&'a Asset>)> {
	let regex = Regex::new(pattern)
		.map_err(|error| Error::config(format!("invalid asset pattern `{pattern}`: {error}")))?;
	let mut matched: Vec<&Asset> = (
		release.assets
		. iter()
		. filter(|asset| !asset.name.ends_with(".sha256"))
		. filter(|asset| regex.is_match(&asset.name))
		. collect()
	);

	if matched.is_empty() {
		return Ok((None, matched));
	}

	matched.sort_by(|left, right| {
		asset_score(right, platform)
		. cmp(&asset_score(left, platform))
		. then_with(|| left.name.cmp(&right.name))
	});
	Ok((Some(matched[0]), matched))
}

pub fn select<'a>(releases: &'a [Release], app: &AppConfig) -> Result<Option<Selection<'a>>> {
	let Some(release) = pick_release(releases, app)? else {
		return Ok(None);
	};
	let (asset, matched) = pick_asset(release, app.asset_pattern(), Platform::current())?;
	match asset {
		Some(asset) => Ok(Some(Selection {
			release,
			asset,
			matched_assets: matched,
		})),
		None => Err(Error::NoAsset {
			pattern: app.asset_pattern().to_string(),
			tag: release.tag_name.clone(),
		}),
	}
}

/// Heuristic scoring used only to disambiguate between matching assets.
pub fn asset_score(asset: &Asset, platform: Platform) -> i32 {
	let name = asset.name.to_ascii_lowercase();
	let mut score = 0;

	let platform_tokens: &[&str] = match platform {
		Platform::Windows => &["windows", "win64", "win32", "win-", "_win", "-win", "win."],
		Platform::Linux => &["linux", "appimage", "x86_64", "amd64", "ubuntu", "debian"],
		Platform::MacOs => &["macos", "macosx", "osx", "darwin", "universal", "mac."],
	};
	let foreign_tokens: &[&str] = match platform {
		Platform::Windows => &[
			"linux", "macos", "darwin", "osx", "appimage", "arm64", "aarch64",
		],
		Platform::Linux => &["windows", "win64", "macos", "darwin", "osx", ".exe", ".msi"],
		Platform::MacOs => &["windows", "win64", "linux", "appimage", ".exe", ".msi"],
	};

	for token in platform_tokens {
		if name.contains(token) {
			score += 20;
		}
	}
	for token in foreign_tokens {
		if name.contains(token) {
			score -= 40;
		}
	}

	match platform {
		Platform::Windows => {
			if name.contains("x64") || name.contains("x86_64") || name.contains("amd64") {
				score += 10;
			}
			if name.contains("arm64") || name.contains("aarch64") {
				score -= 15;
			}
		}
		Platform::Linux => {
			if name.contains("x86_64") || name.contains("amd64") {
				score += 10;
			}
			if name.contains("aarch64") || name.contains("arm64") {
				score -= 15;
			}
		}
		Platform::MacOs => {
			if name.contains("universal") {
				score += 15;
			}
			if cfg!(target_arch = "aarch64") {
				if name.contains("aarch64") || name.contains("arm64") {
					score += 10;
				}
				if name.contains("x64") || name.contains("x86_64") || name.contains("intel") {
					score -= 10;
				}
			} else {
				if name.contains("x64") || name.contains("x86_64") || name.contains("intel") {
					score += 10;
				}
				if name.contains("aarch64") || name.contains("arm64") {
					score -= 10;
				}
			}
		}
	}

	// Prefer portable archives over single-file assets.
	if name.ends_with(".zip") {
		score += 10;
	} else if name.ends_with(".appimage") {
		if matches!(platform, Platform::Linux) {
			score += 10;
		}
	} else if name.ends_with(".exe") {
		score += 5;
	} else if name.ends_with(".tar.gz") || name.ends_with(".tar.xz") {
		score -= 5;
	}

	score
}

pub fn version_of(tag: &str) -> Option<Version> {
	version::parse_version(tag)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::github::Asset;

	fn asset(name: &str) -> Asset {
		Asset {
			id: 0,
			name: name.to_string(),
			size: 1,
			content_type: "application/zip".to_string(),
			browser_download_url: "https://example.invalid/a.zip".to_string(),
			digest: None,
		}
	}

	fn release(tag: &str, prerelease: bool) -> Release {
		Release {
			id: 0,
			tag_name: tag.to_string(),
			name: tag.to_string(),
			body: String::new(),
			draft: false,
			prerelease,
			published_at: Some("2024-01-01T00:00:00Z".to_string()),
			html_url: String::new(),
			assets: vec![
				asset("app-linux-x86_64.zip"),
				asset("app-windows-x64.zip"),
				asset("app-macos-universal.zip"),
			],
		}
	}

	#[test]
	fn picks_newest_release() {
		let releases = vec![
			release("v1.0.0", false),
			release("v1.2.0", false),
			release("v1.1.0", false),
		];
		let app = AppConfig::default();
		let picked = pick_release(&releases, &app).unwrap().unwrap();
		assert_eq!(picked.tag_name, "v1.2.0");
	}

	#[test]
	fn filters_prereleases() {
		let releases = vec![release("v2.0.0-beta.1", true), release("v1.9.0", false)];
		let app = AppConfig::default();
		assert_eq!(
			pick_release(&releases, &app).unwrap().unwrap().tag_name,
			"v1.9.0"
		);

		let app = AppConfig {
			allow_prerelease: true,
			..AppConfig::default()
		};
		assert_eq!(
			pick_release(&releases, &app).unwrap().unwrap().tag_name,
			"v2.0.0-beta.1"
		);
	}

	#[test]
	fn applies_tag_filters() {
		let releases = vec![
			release("nightly-2024-01-01", false),
			release("v1.0.0", false),
		];
		let app = AppConfig {
			tag_exclude: "nightly".to_string(),
			..AppConfig::default()
		};
		assert_eq!(
			pick_release(&releases, &app).unwrap().unwrap().tag_name,
			"v1.0.0"
		);
	}

	#[test]
	fn prefers_matching_platform() {
		let release = release("v1.0.0", false);
		let (asset, _) = pick_asset(&release, r"(?i)\.zip$", Platform::Windows).unwrap();
		assert_eq!(asset.unwrap().name, "app-windows-x64.zip");
	}

	#[test]
	fn custom_asset_regex() {
		let release = release("v1.0.0", false);
		let (asset, matched) = pick_asset(&release, r"linux", Platform::Linux).unwrap();
		assert_eq!(asset.unwrap().name, "app-linux-x86_64.zip");
		assert_eq!(matched.len(), 1);
	}

	#[test]
	fn default_pattern_supports_zip_and_exe() {
		let app = AppConfig::default();
		let mut both = release("v1.0.0", false);
		both.assets.push(asset("app-windows-x64.exe"));
		let (picked, _) = pick_asset(&both, app.asset_pattern(), Platform::Windows).unwrap();
		assert_eq!(picked.unwrap().name, "app-windows-x64.zip");

		let exe_only = Release {
			assets: vec![asset("tool-1.2.3.exe")],
			..release("v1.0.0", false)
		};
		let (picked, _) = pick_asset(&exe_only, app.asset_pattern(), Platform::Windows).unwrap();
		assert_eq!(picked.unwrap().name, "tool-1.2.3.exe");
	}

	#[test]
	fn recognizes_asset_kinds() {
		assert_eq!(AssetKind::from_name("a.zip"), Some(AssetKind::Zip));
		assert_eq!(AssetKind::from_name("A.EXE"), Some(AssetKind::Exe));
		assert_eq!(
			AssetKind::from_name("A.AppImage"),
			Some(AssetKind::AppImage)
		);
		assert_eq!(
			AssetKind::from_name("a.appimage"),
			Some(AssetKind::AppImage)
		);
		assert_eq!(AssetKind::from_name("a.msi"), None);
	}

	#[test]
	fn default_pattern_supports_appimage() {
		let mut release = release("v1.0.0", false);
		release.assets = vec![
			asset("app-linux-x86_64.AppImage"),
			asset("app-windows-x64.zip"),
			asset("app-macos-universal.zip"),
		];
		let app = AppConfig::default();

		let (picked, _) = pick_asset(&release, app.asset_pattern(), Platform::Linux).unwrap();
		assert_eq!(picked.unwrap().name, "app-linux-x86_64.AppImage");

		let (picked, _) = pick_asset(&release, app.asset_pattern(), Platform::Windows).unwrap();
		assert_eq!(picked.unwrap().name, "app-windows-x64.zip");
	}
}
