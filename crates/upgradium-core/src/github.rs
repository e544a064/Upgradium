use std::sync::Mutex;
use std::time::Duration;

use regex::Regex;
use reqwest::StatusCode;
use reqwest::blocking::Client as HttpClient;
use reqwest::header::{ACCEPT, AUTHORIZATION, ETAG, IF_NONE_MATCH, USER_AGENT};
use serde::{Deserialize, Serialize};

use crate::config::LatestRelease;
use crate::{Error, Result};

const API_ROOT: &str = "https://api.github.com";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
	pub id: u64,
	pub name: String,
	pub size: u64,
	#[serde(default, deserialize_with = "null_as_default")]
	pub content_type: String,
	pub browser_download_url: String,
	#[serde(default)]
	pub digest: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
	#[serde(default)]
	pub id: u64,
	pub tag_name: String,
	#[serde(default, deserialize_with = "null_as_default")]
	pub name: String,
	#[serde(default, deserialize_with = "null_as_default")]
	pub body: String,
	pub draft: bool,
	pub prerelease: bool,
	#[serde(default)]
	pub published_at: Option<String>,
	#[serde(default, deserialize_with = "null_as_default")]
	pub html_url: String,
	#[serde(default, deserialize_with = "null_as_default")]
	pub assets: Vec<Asset>,
}

/// GitHub occasionally returns `null` for fields that are normally strings or
/// arrays. `#[serde(default)]` only covers missing fields, so map `null` to the
/// type's default instead.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
	D: serde::Deserializer<'de>,
	T: Deserialize<'de> + Default,
{
	Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

impl Release {
	pub fn display_name(&self) -> &str {
		if self.name.trim().is_empty() {
			&self.tag_name
		} else {
			&self.name
		}
	}

	pub fn published_at(&self) -> &str {
		self.published_at.as_deref().unwrap_or("")
	}
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RateLimit {
	pub limit: u64,
	pub remaining: u64,
	/// Unix timestamp at which the quota resets.
	pub reset: u64,
}

impl RateLimit {
	pub fn reset_label(&self) -> String {
		if self.reset == 0 {
			return "unknown".to_string();
		}
		let now = crate::util::now_unix();
		if self.reset <= now {
			"now".to_string()
		} else {
			let minutes = (self.reset - now) / 60 + 1;
			format!("in {minutes} min")
		}
	}
}

#[derive(Debug, Clone)]
pub struct Fetched {
	pub releases: Vec<Release>,
	pub etag: Option<String>,
	pub not_modified: bool,
	pub rate: RateLimit,
}

pub struct Client {
	http: HttpClient,
	token: Option<String>,
	rate: Mutex<RateLimit>,
}

impl Client {
	pub fn new(token: Option<String>) -> Result<Self> {
		let http = (
			HttpClient::builder()
			. user_agent(format!("Upgradium/{}", env!("CARGO_PKG_VERSION")))
			. connect_timeout(Duration::from_secs(20))
			. timeout(Duration::from_secs(45))
			. build()?
		);
		Ok(Self {
			http,
			token: token
			. map(|t| t.trim().to_string())
			. filter(|t| !t.is_empty()),
			rate: Mutex::new(RateLimit::default()),
		})
	}

	pub fn http(&self) -> &HttpClient {
		&self.http
	}

	pub fn token(&self) -> Option<&str> {
		self.token.as_deref()
	}

	pub fn rate_limit(&self) -> RateLimit {
		self.rate.lock().map(|r| r.clone()).unwrap_or_default()
	}

	pub fn fetch_releases(&self, owner: &str, repo: &str, etag: Option<&str>) -> Result<Fetched> {
		let url = format!("{API_ROOT}/repos/{owner}/{repo}/releases?per_page=30");
		let mut request = (
			self.http
			. get(&url)
			. header(ACCEPT, "application/vnd.github+json")
			. header(
				USER_AGENT,
				format!("Upgradium/{}", env!("CARGO_PKG_VERSION")),
			)
			. header("X-GitHub-Api-Version", "2022-11-28")
		);

		if let Some(token) = &self.token {
			request = request.header(AUTHORIZATION, format!("Bearer {token}"));
		}
		if let Some(etag) = etag.filter(|value| !value.is_empty()) {
			request = request.header(IF_NONE_MATCH, etag);
		}

		let response = request.send()?;
		let status = response.status();
		let rate = RateLimit {
			limit: header_u64(&response, "x-ratelimit-limit"),
			remaining: header_u64(&response, "x-ratelimit-remaining"),
			reset: header_u64(&response, "x-ratelimit-reset"),
		};
		if let Ok(mut stored) = self.rate.lock()
			&& rate.limit > 0
		{
			*stored = rate.clone();
		}

		if status == StatusCode::NOT_MODIFIED {
			return Ok(Fetched {
				releases: Vec::new(),
				etag: etag.map(str::to_string),
				not_modified: true,
				rate,
			});
		}

		if status == StatusCode::NOT_FOUND {
			return Err(Error::Github(format!(
				"{owner}/{repo} was not found (is the repository public?)"
			)));
		}

		if status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS {
			if rate.remaining == 0 && rate.reset > 0 {
				return Err(Error::RateLimit {
					resets_at: rate.reset_label(),
				});
			}
			let body = response.text().unwrap_or_default();
			return Err(Error::Github(format!(
				"request rejected (HTTP {status}): {}",
				first_line(&body)
			)));
		}

		if !status.is_success() {
			let body = response.text().unwrap_or_default();
			return Err(Error::Github(format!(
				"HTTP {status}: {}",
				first_line(&body)
			)));
		}

		let etag = (
			response
			. headers()
			. get(ETAG)
			. and_then(|value| value.to_str().ok())
			. map(str::to_string)
		);
		let releases: Vec<Release> = response.json()?;

		Ok(Fetched {
			releases,
			etag,
			not_modified: false,
			rate,
		})
	}
}

fn header_u64(response: &reqwest::blocking::Response, name: &str) -> u64 {
	response
	. headers()
	. get(name)
	. and_then(|value| value.to_str().ok())
	. and_then(|value| value.parse().ok())
	. unwrap_or(0)
}

fn first_line(body: &str) -> String {
	let line = body.lines().next().unwrap_or("").trim();
	if line.is_empty() {
		"no response body".to_string()
	} else {
		line.chars().take(200).collect()
	}
}

/// Accepts `owner/repo`, `github.com/owner/repo`, and full GitHub URLs with
/// trailing paths, `.git` suffix, query or fragment.
pub fn parse_repo(input: &str) -> Result<(String, String)> {
	let mut text = input.trim();
	if text.is_empty() {
		return Err(Error::config("enter a GitHub repository URL"));
	}

	if let Some(rest) = (
		text
		. strip_prefix("https://")
		. or_else(|| text.strip_prefix("http://"))
	) {
		text = rest;
	}
	if let Some(rest) = text.strip_prefix("www.") {
		text = rest;
	}
	if let Some(rest) = (
		text
		. strip_prefix("github.com/")
		. or_else(|| text.strip_prefix("github.com"))
	) {
		text = rest.trim_start_matches('/');
	} else if text.contains("://") || text.starts_with("git@") {
		return Err(Error::config("only github.com repositories are supported"));
	}

	// Anything left that starts with a hostname (dots in the first segment)
	// is not a GitHub repository path.
	if (
		text
		. split('/')
		. next()
		. is_some_and(|first| first.contains('.') && !first.eq_ignore_ascii_case("github.com"))
	) {
		return Err(Error::config("only github.com repositories are supported"));
	}

	if let Some(pos) = text.find(['?', '#']) {
		text = &text[..pos];
	}
	text = text.trim_end_matches('/');
	if let Some(stripped) = text.strip_suffix(".git") {
		text = stripped;
	}

	let mut parts = text.split('/').filter(|part| !part.is_empty());
	let owner = (
		parts
		. next()
		. ok_or_else(|| Error::config("missing repository owner"))?
	);
	let repo = (
		parts
		. next()
		. ok_or_else(|| Error::config("missing repository name"))?
	);

	let valid = Regex::new(r"^[A-Za-z0-9_.-]+$").expect("static regex");
	if !valid.is_match(owner) || !valid.is_match(repo) {
		return Err(Error::config("invalid GitHub repository URL"));
	}
	if owner.starts_with('.') || repo.starts_with('.') {
		return Err(Error::config("invalid GitHub repository URL"));
	}

	Ok((owner.to_string(), repo.to_string()))
}

/// Download a GitHub avatar for an owner into `dest` (PNG).
pub fn fetch_avatar(owner: &str, dest: &std::path::Path) -> Result<()> {
	let url = format!("https://github.com/{owner}.png?size=96");
	let client = (
		HttpClient::builder()
		. user_agent(format!("Upgradium/{}", env!("CARGO_PKG_VERSION")))
		. timeout(Duration::from_secs(20))
		. build()?
	);
	let response = client.get(&url).send()?;
	if !response.status().is_success() {
		return Err(Error::Github(format!(
			"avatar request failed (HTTP {})",
			response.status()
		)));
	}
	let bytes = response.bytes()?;
	if bytes.len() > 2 * 1024 * 1024 {
		return Err(Error::Other("avatar is unexpectedly large".to_string()));
	}
	if let Some(parent) = dest.parent() {
		std::fs::create_dir_all(parent)?;
	}
	crate::util::atomic_write(dest, &bytes)?;
	Ok(())
}

pub fn latest_from_release(release: &Release, asset: &Asset) -> LatestRelease {
	LatestRelease {
		tag: release.tag_name.clone(),
		name: release.display_name().to_string(),
		published_at: release.published_at().to_string(),
		html_url: release.html_url.clone(),
		asset_name: asset.name.clone(),
		asset_url: asset.browser_download_url.clone(),
		asset_size: asset.size,
		asset_digest: asset.digest.clone(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_repo_inputs() {
		for input in [
			"owner/repo",
			"https://github.com/owner/repo",
			"https://github.com/owner/repo/",
			"https://github.com/owner/repo.git",
			"https://github.com/owner/repo/releases/latest",
			"github.com/owner/repo",
			"http://www.github.com/owner/repo?tab=readme",
		] {
			assert_eq!(
				parse_repo(input).unwrap(),
				("owner".to_string(), "repo".to_string()),
				"{input}"
			);
		}
	}

	#[test]
	fn rejects_other_hosts() {
		assert!(parse_repo("https://gitlab.com/owner/repo").is_err());
		assert!(parse_repo("").is_err());
	}

	#[test]
	fn tolerates_null_release_fields() {
		let json = r#"[
			{
				"tag_name": "v0.4.1-dev.53",
				"name": null,
				"body": null,
				"draft": false,
				"prerelease": false,
				"html_url": null,
				"assets": null
			},
			{
				"tag_name": "v0.4.0-dev.52",
				"name": "Rustman",
				"body": "notes",
				"draft": false,
				"prerelease": false,
				"html_url": "https://github.com/rust-man-org/rustman/releases/tag/v0.4.0-dev.52",
				"assets": [
					{
						"id": 1,
						"name": "rustman-windows-x86_64.zip",
						"size": 10,
						"content_type": null,
						"browser_download_url": "https://example.invalid/rustman-windows-x86_64.zip"
					}
				]
			}
		]"#;
		let releases: Vec<Release> = serde_json::from_str(json).unwrap();
		assert_eq!(releases.len(), 2);
		assert_eq!(releases[0].display_name(), "v0.4.1-dev.53");
		assert_eq!(releases[0].body, "");
		assert_eq!(releases[0].html_url, "");
		assert!(releases[0].assets.is_empty());
		assert_eq!(releases[1].assets[0].content_type, "");
	}
}
