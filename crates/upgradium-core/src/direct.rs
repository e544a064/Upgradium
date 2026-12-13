use std::io::Read;

use regex::Regex;
use reqwest::StatusCode;
use reqwest::blocking::{Client, Response};
use reqwest::header::{CONTENT_DISPOSITION, ETAG, IF_NONE_MATCH};

use crate::config::{AppConfig, LatestRelease};
use crate::select::AssetKind;
use crate::{Error, Result};

/// Result of checking a direct latest-download URL.
#[derive(Debug, Clone)]
pub struct Checked {
	pub latest: Option<LatestRelease>,
	pub etag: Option<String>,
	pub not_modified: bool,
}

/// Resolve the latest download for a direct URL. Only response headers are
/// read; the file body is never downloaded here.
pub fn check(http: &Client, app: &AppConfig, etag: Option<&str>) -> Result<Checked> {
	let url = (
		reqwest::Url::parse(app.download_url.trim())
		. map_err(|error| Error::config(format!("invalid download URL: {error}")))?
	);
	if !matches!(url.scheme(), "http" | "https") {
		return Err(Error::config(
			"the download URL must start with http:// or https://",
		));
	}

	// A version URL is the authority, so always read the artifact headers:
	// a cached 304 must not skip the version check.
	let validator = if app.version_url.trim().is_empty() {
		etag
	} else {
		None
	};

	let mut response = send(http, &url, validator, reqwest::Method::HEAD)?;
	let mut status = response.status();
	let mut final_url = response.url().clone();
	let mut filename = if status.is_success() {
		filename_from_response(&response)
	} else {
		None
	};

	let retry = (
		status == StatusCode::METHOD_NOT_ALLOWED
		|| status == StatusCode::NOT_IMPLEMENTED
		|| (status.is_success() && filename.is_none())
	);
	if retry {
		response = send(http, &url, validator, reqwest::Method::GET)?;
		status = response.status();
		final_url = response.url().clone();
		filename = if status.is_success() {
			filename_from_response(&response)
		} else {
			None
		};
	}

	if status == StatusCode::NOT_MODIFIED {
		return Ok(Checked {
			latest: None,
			etag: validator.map(str::to_string),
			not_modified: true,
		});
	}
	if !status.is_success() {
		return Err(Error::other(format!(
			"download check failed (HTTP {status})"
		)));
	}

	let filename = (
		filename
		. or_else(|| filename_from_url(&final_url))
		. ok_or_else(|| {
			Error::other("the server did not return a file name; use a URL that ends with one")
		})?
	);
	if AssetKind::from_name(&filename).is_none() {
		return Err(Error::other(format!(
			"`{filename}` is not a .zip, .exe or .AppImage file"
		)));
	}

	let version = if app.version_url.trim().is_empty() {
		extract_version(app, &filename, &final_url)?
	} else {
		fetch_version(http, app)?
	};
	let latest = LatestRelease {
		tag: version,
		name: filename.clone(),
		published_at: header(&response, "last-modified").unwrap_or_default(),
		html_url: app.download_url.trim().to_string(),
		asset_name: filename,
		asset_url: app.download_url.trim().to_string(),
		asset_size: content_length(&response),
		asset_digest: None,
	};

	Ok(Checked {
		latest: Some(latest),
		etag: header(&response, ETAG.as_str()),
		not_modified: false,
	})
}

fn send(
	http: &Client,
	url: &reqwest::Url,
	etag: Option<&str>,
	method: reqwest::Method,
) -> Result<Response> {
	let mut request = http.request(method, url.clone());
	if let Some(etag) = etag.filter(|value| !value.trim().is_empty()) {
		request = request.header(IF_NONE_MATCH, etag);
	}
	Ok(request.send()?)
}

fn filename_from_response(response: &Response) -> Option<String> {
	response
	. headers()
	. get(CONTENT_DISPOSITION)
	. and_then(|value| value.to_str().ok())
	. and_then(filename_from_disposition)
}

/// Parse a `Content-Disposition` value, preferring the RFC 5987 `filename*`.
pub fn filename_from_disposition(value: &str) -> Option<String> {
	let mut plain = None;
	let mut extended = None;
	for part in value.split(';').skip(1) {
		let Some((key, raw)) = part.split_once('=') else {
			continue;
		};
		match key.trim().to_ascii_lowercase().as_str() {
			"filename*" => extended = decode_extended(raw.trim()),
			"filename" => plain = Some(unquote(raw.trim())),
			_ => {}
		}
	}
	extended.filter(|value| !value.is_empty()).or(plain)
}

fn decode_extended(value: &str) -> Option<String> {
	let value = value.trim().trim_matches('"');
	let encoded = value
	. rsplit_once('\'')
	. map(|(_, rest)| rest)
	. unwrap_or(value);
	Some(percent_decode(encoded))
}

fn unquote(value: &str) -> String {
	if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
		value[1..value.len() - 1].to_string()
	} else {
		value.to_string()
	}
}

fn filename_from_url(url: &reqwest::Url) -> Option<String> {
	let last = url.path_segments()?.rfind(|segment| !segment.is_empty())?;
	let name = percent_decode(last);
	(!name.is_empty()).then_some(name)
}

fn header(response: &Response, name: &str) -> Option<String> {
	response
	. headers()
	. get(name)
	. and_then(|value| value.to_str().ok())
	. map(str::to_string)
}

fn content_length(response: &Response) -> u64 {
	header(response, "content-length")
	. and_then(|value| value.parse().ok())
	. unwrap_or(0)
}

pub fn version_pattern(app: &AppConfig) -> &str {
	let pattern = app.version_regex.trim();
	if pattern.is_empty() {
		r"(?i)(\d+(?:\.\d+){1,3})"
	} else {
		pattern
	}
}

fn extract_version(app: &AppConfig, filename: &str, final_url: &reqwest::Url) -> Result<String> {
	let regex = (
		Regex::new(version_pattern(app))
		. map_err(|error| Error::config(format!("version pattern is not a valid regex: {error}")))?
	);
	for text in [filename, final_url.as_str()] {
		if let Some(captures) = regex.captures(text)
			&& let Some(value) = captures.get(1).or_else(|| captures.get(0))
		{
			let value = value.as_str().trim();
			if !value.is_empty() {
				return Ok(value.to_string());
			}
		}
	}
	Err(Error::other(format!(
		"could not find a version in `{filename}`; set a version pattern"
	)))
}

const MAX_VERSION_BODY: u64 = 1024 * 1024;

fn fetch_version(http: &Client, app: &AppConfig) -> Result<String> {
	let url = (
		reqwest::Url::parse(app.version_url.trim())
		. map_err(|error| Error::config(format!("invalid version URL: {error}")))?
	);
	if !matches!(url.scheme(), "http" | "https") {
		return Err(Error::config(
			"the version URL must start with http:// or https://",
		));
	}

	let response = http.get(url).send()?;
	let status = response.status();
	if !status.is_success() {
		return Err(Error::other(format!(
			"version check failed (HTTP {status})"
		)));
	}

	let mut body = String::new();
	response.take(MAX_VERSION_BODY + 1).read_to_string(&mut body)?;
	if body.len() as u64 > MAX_VERSION_BODY {
		return Err(Error::other("the version URL response is too large"));
	}
	extract_version_from_body(app, &body)
}

fn extract_version_from_body(app: &AppConfig, body: &str) -> Result<String> {
	let pattern = app.version_regex.trim();
	if pattern.is_empty() {
		let value = body.trim();
		if value.is_empty() {
			return Err(Error::other("the version URL returned an empty response"));
		}
		return Ok(value.to_string());
	}

	let regex = (
		Regex::new(pattern)
		. map_err(|error| Error::config(format!("version pattern is not a valid regex: {error}")))?
	);
	if let Some(captures) = regex.captures(body)
		&& let Some(value) = captures.get(1).or_else(|| captures.get(0))
	{
		let value = value.as_str().trim();
		if !value.is_empty() {
			return Ok(value.to_string());
		}
	}
	Err(Error::other(
		"could not find a version in the version URL response",
	))
}

fn percent_decode(value: &str) -> String {
	let bytes = value.as_bytes();
	let mut output = Vec::with_capacity(bytes.len());
	let mut index = 0;
	while index < bytes.len() {
		if bytes[index] == b'%'
			&& index + 2 < bytes.len()
			&& let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
		{
			output.push(high * 16 + low);
			index += 3;
		} else {
			output.push(bytes[index]);
			index += 1;
		}
	}
	String::from_utf8_lossy(&output).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
	match byte {
		b'0'..=b'9' => Some(byte - b'0'),
		b'a'..=b'f' => Some(byte - b'a' + 10),
		b'A'..=b'F' => Some(byte - b'A' + 10),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_content_disposition() {
		assert_eq!(
			filename_from_disposition(
				"attachment; filename=VSCode-win32-x64-1.150.0.zip; filename*=UTF-8''VSCode-win32-x64-1.150.0.zip"
			)
			. as_deref(),
			Some("VSCode-win32-x64-1.150.0.zip")
		);
		assert_eq!(
			filename_from_disposition("attachment; filename=\"My App 1.2.3.zip\"").as_deref(),
			Some("My App 1.2.3.zip")
		);
		assert_eq!(
			filename_from_disposition("attachment; filename*=UTF-8''My%20App-1.2.3.zip").as_deref(),
			Some("My App-1.2.3.zip")
		);
	}

	#[test]
	fn extracts_version_from_filename() {
		let app = AppConfig::default();
		let url = reqwest::Url::parse("https://example.com/latest").unwrap();
		assert_eq!(
			extract_version(&app, "VSCode-win32-x64-1.150.0.zip", &url).unwrap(),
			"1.150.0"
		);
		assert_eq!(
			extract_version(&app, "tool-2024.01.zip", &url).unwrap(),
			"2024.01"
		);
	}

	#[test]
	fn honours_custom_version_pattern() {
		let app = AppConfig {
			version_regex: r"build-(\d+)".to_string(),
			..AppConfig::default()
		};
		let url = reqwest::Url::parse("https://example.com/latest").unwrap();
		assert_eq!(
			extract_version(&app, "tool-build-42.zip", &url).unwrap(),
			"42"
		);
	}

	#[test]
	fn extracts_version_from_body() {
		let json = r#"{"LATEST_FIREFOX_VERSION":"162.0"}"#;
		let app = AppConfig {
			version_regex: r#""LATEST_FIREFOX_VERSION"\s*:\s*"([^"]+)""#.to_string(),
			..AppConfig::default()
		};
		assert_eq!(extract_version_from_body(&app, json).unwrap(), "162.0");

		let plain = AppConfig::default();
		assert_eq!(
			extract_version_from_body(&plain, " 1.2.3\n").unwrap(),
			"1.2.3"
		);
		assert!(extract_version_from_body(&app, "{}").is_err());
	}

	#[test]
	fn extracts_filename_from_url() {
		let url =
			reqwest::Url::parse("https://example.com/files/App-1.2.3.zip?token=1").unwrap();
		assert_eq!(filename_from_url(&url).as_deref(), Some("App-1.2.3.zip"));
	}
}
