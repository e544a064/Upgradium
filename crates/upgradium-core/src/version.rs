use std::cmp::Ordering;
use std::sync::LazyLock;

use regex::Regex;
use semver::Version;

static VERSION_REGEX: LazyLock<Regex> = LazyLock::new(|| {
	Regex::new(r"(?i)(\d+(?:\.\d+){0,3}(?:-[0-9A-Za-z]+(?:[.-][0-9A-Za-z]+)*)?)")
	. expect("static version regex")
});

/// Parse a release tag into a semver version, tolerating `v` prefixes,
/// prefixes such as `release-1.2.3`, and shortened versions like `1.2`.
pub fn parse_version(tag: &str) -> Option<Version> {
	let tag = tag.trim();
	if tag.is_empty() {
		return None;
	}

	let candidate = (
		VERSION_REGEX
		. captures(tag)
		. and_then(|captures| captures.get(1))
		. map(|m| m.as_str())?
	);

	let parts: Vec<&str> = candidate.splitn(2, '-').collect();
	let core = parts[0];
	let pre = parts.get(1).copied();

	let mut numbers: Vec<&str> = core.split('.').collect();
	while numbers.len() < 3 {
		numbers.push("0");
	}
	if numbers.len() > 3 {
		return None;
	}

	let mut normalized = numbers.join(".");
	if let Some(pre) = pre {
		normalized.push('-');
		normalized.push_str(pre);
	}
	Version::parse(&normalized).ok()
}

/// True when `candidate` is newer than `installed`. If either side cannot be
/// parsed as semver, numeric components are compared so versions such as
/// `1.2.3.4` still order correctly.
pub fn is_newer(candidate: &str, installed: &str) -> bool {
	match (parse_version(candidate), parse_version(installed)) {
		(Some(candidate), Some(installed)) => candidate > installed,
		_ => {
			let candidate = candidate.trim();
			let installed = installed.trim();
			if candidate == installed {
				return false;
			}
			let candidate_parts = numeric_parts(candidate);
			let installed_parts = numeric_parts(installed);
			if candidate_parts.is_empty() || installed_parts.is_empty() {
				return candidate != installed;
			}
			compare_numeric(&candidate_parts, &installed_parts) == Ordering::Greater
		}
	}
}

/// All runs of decimal digits in a version-like string.
fn numeric_parts(value: &str) -> Vec<u64> {
	let mut parts = Vec::new();
	let mut current: Option<u64> = None;
	for byte in value.bytes() {
		if byte.is_ascii_digit() {
			let digit = u64::from(byte - b'0');
			current = Some(current.unwrap_or(0).saturating_mul(10).saturating_add(digit));
		} else if let Some(part) = current.take() {
			parts.push(part);
		}
	}
	if let Some(part) = current {
		parts.push(part);
	}
	parts
}

fn compare_numeric(left: &[u64], right: &[u64]) -> Ordering {
	for index in 0..left.len().max(right.len()) {
		let ordering = (
			left
			. get(index)
			. copied()
			. unwrap_or(0)
			. cmp(&right.get(index).copied().unwrap_or(0))
		);
		if ordering != Ordering::Equal {
			return ordering;
		}
	}
	Ordering::Equal
}

/// Order two releases by tag version, falling back to publication date.
pub fn compare_releases(
	left_tag: &str,
	left_published: &str,
	right_tag: &str,
	right_published: &str,
) -> Ordering {
	match (parse_version(left_tag), parse_version(right_tag)) {
		(Some(left), Some(right)) => left.cmp(&right),
		_ => left_published.cmp(right_published),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_common_tags() {
		assert_eq!(parse_version("v1.2.3").unwrap().to_string(), "1.2.3");
		assert_eq!(parse_version("1.2").unwrap().to_string(), "1.2.0");
		assert_eq!(
			parse_version("release-2.0.0-beta.1").unwrap().to_string(),
			"2.0.0-beta.1"
		);
		assert!(parse_version("nightly").is_none());
	}

	#[test]
	fn compares_versions() {
		assert!(is_newer("v1.3.0", "1.2.9"));
		assert!(!is_newer("1.2.9", "v1.3.0"));
		assert!(!is_newer("v1.2.3", "1.2.3"));
		assert!(is_newer("v1.2.4", "1.2.3"));
	}

	#[test]
	fn prerelease_is_older_than_release() {
		assert!(is_newer("1.2.3", "1.2.3-rc.1"));
		assert!(!is_newer("1.2.3-rc.2", "1.2.3"));
	}

	#[test]
	fn unparsable_falls_back_to_inequality() {
		assert!(is_newer("nightly-2024-01-02", "nightly-2024-01-01"));
		assert!(!is_newer("same", "same"));
	}

	#[test]
	fn compares_four_part_versions() {
		assert!(is_newer("1.2.3.4", "1.2.3.3"));
		assert!(!is_newer("1.2.3.3", "1.2.3.4"));
		assert!(is_newer("131.0.6778.86", "131.0.6778.85"));
		assert!(!is_newer("131.0.6778.86", "131.0.6778.86"));
	}
}
