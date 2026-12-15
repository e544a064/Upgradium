use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::Path;
use std::time::Duration;

use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use regex::Regex;
use reqwest::blocking::{Client, Response};
use reqwest::header::{ACCEPT, AUTHORIZATION, USER_AGENT};
use serde::Deserialize;

use crate::{Error, Result};

const ICON_SIZE: u32 = 128;
const MAX_ICON_BYTES: u64 = 4 * 1024 * 1024;
const MAX_README_BYTES: u64 = 512 * 1024;
const MAX_CANDIDATES: usize = 8;

const README_PATHS: &[&str] = &[
	"README.md",
	"readme.md",
	"Readme.md",
	"README.MD",
	"README.rst",
	"README.txt",
	"README",
	".github/README.md",
	"docs/README.md",
];

const BADGE_HOSTS: &[&str] = &[
	"img.shields.io",
	"shields.io",
	"badgen.net",
	"badge.fury.io",
	"codecov.io",
	"coveralls.io",
	"travis-ci.org",
	"travis-ci.com",
	"circleci.com",
	"app.netlify.com",
	"api.netlify.com",
	"api.codeclimate.com",
	"opencollective.com",
	"img.buymeacoffee.com",
	"ko-fi.com",
	"readthedocs.org",
	"readthedocs.io",
	"gitter.im",
	"discord.com",
	"discordapp.com",
	"matrix.to",
	"crates.io",
	"docs.rs",
	"deps.rs",
	"repology.org",
	"snyk.io",
	"securityscorecards.dev",
	"bestpractices.dev",
	"hits.seeyoufarm.com",
	"komarev.com",
	"wakatime.com",
	"star-history.com",
	"contrib.rocks",
	"gitpod.io",
	"deepwiki.com",
	"codescene.io",
	"sonarcloud.io",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
	url: String,
	strong: bool,
}

#[derive(Debug, Deserialize)]
struct TreeResponse {
	tree: Vec<TreeEntry>,
}

#[derive(Debug, Deserialize)]
struct TreeEntry {
	path: String,
	#[serde(rename = "type")]
	kind: String,
}

/// Fetch a project's own icon for a GitHub repository into `dest` (PNG).
/// Order: README image, repository icon/logo files, then the owner avatar.
pub fn fetch_project_icon(
	owner: &str,
	repo: &str,
	dest: &Path,
	token: Option<&str>,
) -> Result<()> {
	let owner = owner.trim();
	let repo = repo.trim();
	if owner.is_empty() || repo.is_empty() {
		return Err(Error::config("owner and repository are required"));
	}

	let http = (
		Client::builder()
		. user_agent(format!("Upgradium/{}", env!("CARGO_PKG_VERSION")))
		. connect_timeout(Duration::from_secs(10))
		. timeout(Duration::from_secs(30))
		. build()?
	);

	let image = (
		readme_icon(&http, owner, repo, token, true)
		. or_else(|| tree_icon(&http, owner, repo, token))
		. or_else(|| readme_icon(&http, owner, repo, token, false))
		. or_else(|| owner_avatar(&http, owner))
	);
	let Some(image) = image else {
		return Err(Error::other(format!("no icon found for {owner}/{repo}")));
	};
	save_icon(&image, dest)
}

fn readme_icon(
	http: &Client,
	owner: &str,
	repo: &str,
	token: Option<&str>,
	strong_only: bool,
) -> Option<DynamicImage> {
	let repo_root = (
		reqwest::Url::parse(&format!(
			"https://raw.githubusercontent.com/{owner}/{repo}/HEAD/"
		))
		. ok()?
	);
	for path in README_PATHS {
		let url = raw_url(owner, repo, path);
		let Ok(response) = github_get(http, &url, token).send() else {
			continue;
		};
		if !response.status().is_success() {
			continue;
		}
		let Ok(Some(bytes)) = read_limited(response, MAX_README_BYTES) else {
			continue;
		};
		let Ok(readme_url) = reqwest::Url::parse(&url) else {
			continue;
		};
		let text = String::from_utf8_lossy(&bytes);
		let candidates = readme_candidates(&text, &readme_url, &repo_root);
		for candidate in candidates.into_iter().take(MAX_CANDIDATES) {
			if strong_only && !candidate.strong {
				continue;
			}
			if let Some(image) = fetch_image(http, &candidate.url, candidate.strong, token) {
				return Some(image);
			}
		}
	}
	None
}

fn tree_icon(
	http: &Client,
	owner: &str,
	repo: &str,
	token: Option<&str>,
) -> Option<DynamicImage> {
	let paths = fetch_tree_paths(http, owner, repo, token)?;
	let mut scored: Vec<(i32, String)> = (
		paths
		. into_iter()
		. filter_map(|path| score_tree_path(&path).map(|score| (score, path)))
		. collect()
	);
	scored.sort_by(|left, right| {
		right
		. 0
		. cmp(&left.0)
		. then_with(|| left.1.cmp(&right.1))
	});
	for (_, path) in scored.into_iter().take(MAX_CANDIDATES) {
		if let Some(image) = fetch_image(http, &raw_url(owner, repo, &path), true, token) {
			return Some(image);
		}
	}
	None
}

fn fetch_tree_paths(
	http: &Client,
	owner: &str,
	repo: &str,
	token: Option<&str>,
) -> Option<Vec<String>> {
	let url = format!("https://api.github.com/repos/{owner}/{repo}/git/trees/HEAD?recursive=1");
	let request = (
		github_get(http, &url, token)
		. header(ACCEPT, "application/vnd.github+json")
		. header(
			USER_AGENT,
			format!("Upgradium/{}", env!("CARGO_PKG_VERSION")),
		)
		. header("X-GitHub-Api-Version", "2022-11-28")
	);
	let response = request.send().ok()?;
	if !response.status().is_success() {
		return None;
	}
	let tree: TreeResponse = response.json().ok()?;
	Some(
		tree
		. tree
		. into_iter()
		. filter(|entry| entry.kind == "blob")
		. map(|entry| entry.path)
		. collect(),
	)
}

fn owner_avatar(http: &Client, owner: &str) -> Option<DynamicImage> {
	let url = format!("https://github.com/{owner}.png?size=256");
	fetch_image(http, &url, true, None)
}

/// Send the GitHub token only to GitHub-owned hosts, never to third-party image
/// hosts referenced by a README.
fn github_get(
	http: &Client,
	url: &str,
	token: Option<&str>,
) -> reqwest::blocking::RequestBuilder {
	let mut request = http.get(url);
	if let Some(token) = token.map(str::trim).filter(|token| !token.is_empty())
		&& let Ok(parsed) = reqwest::Url::parse(url)
		&& let Some(host) = parsed.host_str()
		&& matches!(host, "raw.githubusercontent.com" | "api.github.com")
	{
		request = request.header(AUTHORIZATION, format!("Bearer {token}"));
	}
	request
}

fn raw_url(owner: &str, repo: &str, path: &str) -> String {
	let mut url =
		reqwest::Url::parse("https://raw.githubusercontent.com/").expect("static raw base URL");
	if let Ok(mut segments) = url.path_segments_mut() {
		segments.pop_if_empty();
		segments.push(owner);
		segments.push(repo);
		segments.push("HEAD");
		for part in path.split('/').filter(|part| !part.is_empty()) {
			segments.push(part);
		}
	}
	url.to_string()
}

fn read_limited(response: Response, limit: u64) -> Result<Option<Vec<u8>>> {
	if response.content_length().is_some_and(|length| length > limit) {
		return Ok(None);
	}
	let mut bytes = Vec::new();
	response.take(limit + 1).read_to_end(&mut bytes)?;
	if bytes.len() as u64 > limit {
		return Ok(None);
	}
	Ok(Some(bytes))
}

fn fetch_image(
	http: &Client,
	url: &str,
	strong: bool,
	token: Option<&str>,
) -> Option<DynamicImage> {
	let response = github_get(http, url, token).send().ok()?;
	if !response.status().is_success() {
		return None;
	}
	let bytes = match read_limited(response, MAX_ICON_BYTES) {
		Ok(Some(bytes)) => bytes,
		_ => return None,
	};
	decode_icon(&bytes, strong)
}

fn decode_icon(bytes: &[u8], strong: bool) -> Option<DynamicImage> {
	if looks_like_svg(bytes) {
		return decode_svg_icon(bytes, strong);
	}
	let format = image::guess_format(bytes).ok()?;
	if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg) {
		return None;
	}
	let dimensions = (
		image::ImageReader::new(Cursor::new(bytes))
		. with_guessed_format()
		. ok()?
		. into_dimensions()
		. ok()?
	);
	let (width, height) = dimensions;
	if width < 32 || height < 32 {
		return None;
	}
	let ratio = width.max(height) as f32 / width.min(height) as f32;
	if strong && ratio > 4.0 {
		return None;
	}
	if !strong && (ratio > 1.3 || width < 64 || height < 64) {
		return None;
	}
	image::load_from_memory_with_format(bytes, format).ok()
}

fn looks_like_svg(bytes: &[u8]) -> bool {
	let Ok(text) = std::str::from_utf8(bytes) else {
		return false;
	};
	let trimmed = text.trim_start_matches('\u{feff}').trim_start();
	let prefix: String = trimmed.chars().take(512).collect::<String>().to_ascii_lowercase();
	prefix.starts_with("<svg")
		|| (
			(prefix.starts_with("<?xml") || prefix.starts_with("<!doctype"))
			&& prefix.contains("<svg")
		)
}

fn decode_svg_icon(bytes: &[u8], strong: bool) -> Option<DynamicImage> {
	let tree = (
		resvg::usvg::Tree::from_data_nested(
			bytes,
			&resvg::usvg::Options::default(),
			&resvg::usvg::Resolvers::default(),
		)
		. ok()?
	);
	let size = tree.size();
	let (width, height) = (size.width(), size.height());
	if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
		return None;
	}
	let ratio = width.max(height) / width.min(height);
	if strong && ratio > 4.0 {
		return None;
	}
	if !strong && ratio > 1.3 {
		return None;
	}
	let scale = ICON_SIZE as f32 / width.max(height);
	let target_width = ((width * scale).ceil().max(1.0) as u32).min(ICON_SIZE);
	let target_height = ((height * scale).ceil().max(1.0) as u32).min(ICON_SIZE);
	let mut pixmap = resvg::tiny_skia::Pixmap::new(target_width, target_height)?;
	let transform = resvg::tiny_skia::Transform::from_scale(scale, scale);
	resvg::render(&tree, transform, &mut pixmap.as_mut());
	let image = RgbaImage::from_raw(target_width, target_height, pixmap.take_demultiplied())?;
	Some(DynamicImage::ImageRgba8(image))
}

fn readme_candidates(
	text: &str,
	readme_url: &reqwest::Url,
	repo_root: &reqwest::Url,
) -> Vec<Candidate> {
	let mut definitions: HashMap<String, String> = HashMap::new();
	let definition_re = (
		Regex::new(r"(?m)^\s{0,3}\[([^\]]+)\]:\s*(?:<([^>]+)>|(\S+))")
		. expect("static regex")
	);
	for captures in definition_re.captures_iter(text) {
		let id = (
			captures
			. get(1)
			. map(|m| m.as_str().to_ascii_lowercase())
			. unwrap_or_default()
		);
		let url = (
			captures
			. get(2)
			. or_else(|| captures.get(3))
			. map(|m| m.as_str())
			.unwrap_or("")
		);
		if !id.is_empty() && !url.is_empty() {
			definitions.entry(id).or_insert_with(|| url.to_string());
		}
	}

	let mut candidates = Vec::new();
	let mut seen = HashSet::new();
	let mut add = |alt: &str, raw: &str| {
		let Some(url) = resolve_image_url(raw, readme_url, repo_root) else {
			return;
		};
		if is_badge_or_unsupported(&url) {
			return;
		}
		let url = url.to_string();
		if !seen.insert(url.clone()) {
			return;
		}
		let haystack = format!("{alt} {url}").to_ascii_lowercase();
		let strong = (
			["logo", "icon", "brand", "mascot"]
			. iter()
			. any(|keyword| haystack.contains(keyword))
		);
		candidates.push(Candidate { url, strong });
	};

	let markdown_re = (
		Regex::new(r#"!\[([^\]]*)\]\(\s*(?:<([^>]+)>|([^)\s]+))(?:\s+["'][^"']*["'])?\s*\)"#)
		. expect("static regex")
	);
	for captures in markdown_re.captures_iter(text) {
		let alt = captures.get(1).map(|m| m.as_str()).unwrap_or("");
		let raw = (
			captures
			. get(2)
			. or_else(|| captures.get(3))
			. map(|m| m.as_str())
			.unwrap_or("")
		);
		add(alt, raw);
	}

	let reference_re = Regex::new(r"!\[([^\]]*)\]\[([^\]]*)\]").expect("static regex");
	for captures in reference_re.captures_iter(text) {
		let alt = captures.get(1).map(|m| m.as_str()).unwrap_or("");
		let id = captures.get(2).map(|m| m.as_str()).unwrap_or("");
		let key = if id.is_empty() { alt } else { id }.to_ascii_lowercase();
		if let Some(raw) = definitions.get(&key) {
			add(alt, raw);
		}
	}

	let img_re = Regex::new(r"(?is)<img\b([^>]*)>").expect("static regex");
	let attr_re = (
		Regex::new(r#"(?is)\b(src|alt)\s*=\s*(?:"([^"]*)"|'([^']*)')"#)
		. expect("static regex")
	);
	for captures in img_re.captures_iter(text) {
		let attrs = captures.get(1).map(|m| m.as_str()).unwrap_or("");
		let mut src = None;
		let mut alt = String::new();
		for attr in attr_re.captures_iter(attrs) {
			let key = (
				attr
				. get(1)
				. map(|m| m.as_str().to_ascii_lowercase())
				.unwrap_or_default()
			);
			let value = (
				attr
				. get(2)
				. or_else(|| attr.get(3))
				. map(|m| m.as_str())
				.unwrap_or("")
			);
			if key == "src" {
				src = Some(value.to_string());
			} else if key == "alt" {
				alt = value.to_string();
			}
		}
		if let Some(src) = src {
			add(&alt, &src);
		}
	}

	let source_re = Regex::new(r"(?is)<source\b([^>]*)>").expect("static regex");
	let srcset_re = (
		Regex::new(r#"(?is)\bsrcset\s*=\s*(?:"([^"]*)"|'([^']*)')"#)
		. expect("static regex")
	);
	for captures in source_re.captures_iter(text) {
		let attrs = captures.get(1).map(|m| m.as_str()).unwrap_or("");
		if let Some(srcset) = srcset_re.captures(attrs) {
			let value = (
				srcset
				. get(1)
				.or_else(|| srcset.get(2))
				.map(|m| m.as_str())
				.unwrap_or("")
			);
			for part in value.split(',') {
				if let Some(raw) = part.split_whitespace().next() {
					add("", raw);
				}
			}
		}
	}

	candidates.sort_by_key(|candidate| !candidate.strong);
	candidates
}

fn resolve_image_url(
	raw: &str,
	readme_url: &reqwest::Url,
	repo_root: &reqwest::Url,
) -> Option<reqwest::Url> {
	let raw = raw.trim().trim_matches(|c| c == '<' || c == '>');
	if raw.is_empty() || raw.starts_with("data:") || raw.starts_with('#') {
		return None;
	}
	let url = if raw.starts_with("http://") || raw.starts_with("https://") {
		reqwest::Url::parse(raw).ok()?
	} else if let Some(rest) = raw.strip_prefix("//") {
		reqwest::Url::parse(&format!("https://{rest}")).ok()?
	} else if let Some(rest) = raw.strip_prefix('/') {
		repo_root.join(rest).ok()?
	} else {
		readme_url.join(raw).ok()?
	};
	if matches!(url.scheme(), "http" | "https") {
		Some(url)
	} else {
		None
	}
}

fn is_badge_or_unsupported(url: &reqwest::Url) -> bool {
	let host = url.host_str().unwrap_or("").to_ascii_lowercase();
	if BADGE_HOSTS
	. iter()
	. any(|badge| host == *badge || host.ends_with(&format!(".{badge}")))
	{
		return true;
	}
	let path = url.path().to_ascii_lowercase();
	if host == "github.com" && url.path().contains("/workflows/") && path.ends_with(".svg") {
		return true;
	}
	if path.contains("screenshot") {
		return true;
	}
	if [".ico", ".gif", ".webp", ".bmp"]
	. iter()
	. any(|extension| path.ends_with(extension))
	{
		return true;
	}
	if path.contains("/badge") {
		return true;
	}
	false
}

fn score_tree_path(path: &str) -> Option<i32> {
	let lower = path.to_ascii_lowercase();
	let file = lower.rsplit('/').next().unwrap_or(&lower);
	let extension = (
		file
		. rsplit_once('.')
		. map(|(_, extension)| extension)
		. unwrap_or("")
	);
	if !matches!(extension, "png" | "jpg" | "jpeg" | "svg") {
		return None;
	}
	for segment in lower.split('/') {
		if matches!(
			segment,
			"node_modules"
			| "target"
			| "vendor"
			| "test"
			| "tests"
			| "example"
			| "examples"
			| "fixture"
			| "fixtures"
			| "screenshot"
			| "screenshots"
			| "sample"
			| "samples"
			| "demo"
			| "demos"
			| "coverage"
			| ".git"
		) {
			return None;
		}
	}
	let tauri = lower.starts_with("src-tauri/icons/");
	let name_is_icon = (
		["icon", "logo", "brand", "mascot"]
		. iter()
		. any(|keyword| file.contains(keyword))
	);
	if !tauri && !name_is_icon {
		return None;
	}
	if (
		file.contains("square")
		|| file.contains("storelogo")
		|| file.contains("tile")
		|| file.contains("tray")
		|| file.contains("screenshot")
		|| file.contains("preview")
		|| file.contains("banner")
		|| file.contains("cover")
		|| file.contains("demo")
	) {
		return None;
	}

	let mut score = 0;
	if !lower.contains('/') {
		score += 10;
	}
	if (
		lower.starts_with("assets/")
		|| lower.starts_with("static/")
		|| lower.starts_with("resources/")
		|| lower.starts_with("public/")
		|| lower.starts_with("images/")
		|| lower.starts_with("img/")
	) {
		score += 6;
	}
	if tauri {
		score += 8;
	}
	if (
		lower.starts_with("build/")
		|| lower.starts_with("packaging/")
		|| lower.starts_with("app/")
	) {
		score += 4;
	}
	if file.contains("logo") {
		score += 5;
	}
	if file.contains("icon") {
		score += 5;
	}
	if file.contains("brand") || file.contains("mascot") {
		score += 3;
	}
	if extension == "png" {
		score += 2;
	} else if extension == "svg" {
		score += 1;
	}
	if file == "icon.png" {
		score += 5;
	}
	if file.starts_with("128x128") {
		score += 3;
	}
	if file.contains("favicon") {
		score -= 2;
	}
	if lower.matches('/').count() > 4 {
		score -= 2;
	}
	Some(score)
}

fn save_icon(image: &DynamicImage, dest: &Path) -> Result<()> {
	let resized = image.resize(ICON_SIZE, ICON_SIZE, FilterType::Lanczos3);
	let mut canvas = RgbaImage::from_pixel(ICON_SIZE, ICON_SIZE, Rgba([0, 0, 0, 0]));
	let x = (i64::from(ICON_SIZE) - i64::from(resized.width())) / 2;
	let y = (i64::from(ICON_SIZE) - i64::from(resized.height())) / 2;
	image::imageops::overlay(&mut canvas, &resized.to_rgba8(), x, y);
	let mut bytes = Vec::new();
	(
		DynamicImage::ImageRgba8(canvas)
		. write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
		. map_err(|error| Error::other(format!("cannot encode icon: {error}")))?
	);
	if let Some(parent) = dest.parent() {
		std::fs::create_dir_all(parent)?;
	}
	crate::util::atomic_write(dest, &bytes)?;
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn test_urls() -> (reqwest::Url, reqwest::Url) {
		(
			reqwest::Url::parse("https://raw.githubusercontent.com/acme/app/HEAD/README.md")
			.unwrap(),
			reqwest::Url::parse("https://raw.githubusercontent.com/acme/app/HEAD/").unwrap(),
		)
	}

	#[test]
	fn extracts_readme_images() {
		let (readme, root) = test_urls();
		let text = r#"
# App
![build](https://img.shields.io/badge/build-passing-green)
![logo](assets/logo.png)
<img src="/static/icon.png" alt="App icon">
![diagram](docs/diagram.png)
![vector](assets/logo.svg)
![combo](https://raw.githubusercontent.com/bitwarden/brand/main/screenshots/apps-combo-logo.png)
"#;
		let candidates = readme_candidates(text, &readme, &root);
		assert_eq!(candidates.len(), 4);
		assert_eq!(
			candidates[0].url,
			"https://raw.githubusercontent.com/acme/app/HEAD/assets/logo.png"
		);
		assert!(candidates[0].strong);
		assert_eq!(
			candidates[1].url,
			"https://raw.githubusercontent.com/acme/app/HEAD/assets/logo.svg"
		);
		assert!(candidates[1].strong);
		assert_eq!(
			candidates[2].url,
			"https://raw.githubusercontent.com/acme/app/HEAD/static/icon.png"
		);
		assert!(candidates[2].strong);
		assert_eq!(
			candidates[3].url,
			"https://raw.githubusercontent.com/acme/app/HEAD/docs/diagram.png"
		);
		assert!(!candidates[3].strong);
	}

	#[test]
	fn resolves_reference_images() {
		let (readme, root) = test_urls();
		let text = "![logo][brand]\n\n[brand]: https://cdn.example.com/logo.png\n";
		let candidates = readme_candidates(text, &readme, &root);
		assert_eq!(candidates.len(), 1);
		assert_eq!(candidates[0].url, "https://cdn.example.com/logo.png");
		assert!(candidates[0].strong);
	}

	#[test]
	fn scores_icon_paths() {
		assert!(
			score_tree_path("src-tauri/icons/icon.png").unwrap()
			> score_tree_path("assets/logo.png").unwrap()
		);
		assert!(score_tree_path("assets/logo.png").is_some());
		assert!(score_tree_path("tests/icon.png").is_none());
		assert!(score_tree_path("node_modules/pkg/logo.png").is_none());
		assert!(score_tree_path("src-tauri/icons/Square44x44Logo.png").is_none());
		assert!(score_tree_path("assets/logo.svg").is_some());
		assert!(
			score_tree_path("assets/logo.png").unwrap()
			> score_tree_path("assets/logo.svg").unwrap()
		);
		assert!(score_tree_path("tests/icon.svg").is_none());
		assert!(score_tree_path("README.md").is_none());
	}

	#[test]
	fn decodes_svg_icons() {
		let square = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100"><rect width="100" height="100" fill="#ff0000"/></svg>"##;
		let decoded = decode_icon(square.as_bytes(), true).unwrap().to_rgba8();
		assert_eq!(decoded.dimensions(), (128, 128));
		assert_eq!(decoded.get_pixel(64, 64), &Rgba([255, 0, 0, 255]));

		let wide = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="50" viewBox="0 0 200 50"><rect width="200" height="50" fill="#00ff00"/></svg>"##;
		assert!(decode_icon(wide.as_bytes(), false).is_none());
		let wide_decoded = decode_icon(wide.as_bytes(), true).unwrap().to_rgba8();
		assert_eq!(wide_decoded.dimensions(), (128, 32));
		assert_eq!(wide_decoded.get_pixel(64, 16), &Rgba([0, 255, 0, 255]));
	}

	#[test]
	fn normalizes_icon_to_square() {
		let dir = (
			std::env::temp_dir().join(format!("upgradium-icon-{}", crate::util::new_id()))
		);
		std::fs::create_dir_all(&dir).unwrap();
		let dest = dir.join("icon.png");
		let image = (
			DynamicImage::ImageRgba8(RgbaImage::from_pixel(
				200,
				100,
				Rgba([255, 0, 0, 255]),
			))
		);
		save_icon(&image, &dest).unwrap();
		let loaded = image::open(&dest).unwrap().to_rgba8();
		assert_eq!(loaded.dimensions(), (ICON_SIZE, ICON_SIZE));
		assert_eq!(loaded.get_pixel(0, 0)[3], 0);
		let center = loaded.get_pixel(ICON_SIZE / 2, ICON_SIZE / 2);
		assert_eq!(center[0], 255);
		assert_eq!(center[3], 255);
		let _ = std::fs::remove_dir_all(dir);
	}
}
