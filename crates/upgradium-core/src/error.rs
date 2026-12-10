use std::path::PathBuf;

/// Errors surfaced to the user. Anything unexpected becomes [`Error::Other`].
#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("I/O error: {0}")]
	Io(#[from] std::io::Error),

	#[error("invalid JSON: {0}")]
	Json(#[from] serde_json::Error),

	#[error("network error: {0}")]
	Http(#[from] reqwest::Error),

	#[error("{0}")]
	Config(String),

	#[error("GitHub API: {0}")]
	Github(String),

	#[error("GitHub rate limit reached; resets at {resets_at}")]
	RateLimit { resets_at: String },

	#[error("no release matched the configured filters")]
	NoRelease,

	#[error("no asset matched `{pattern}` in release {tag}")]
	NoAsset { pattern: String, tag: String },

	#[error("archive entry `{entry}` is unsafe")]
	UnsafeEntry { entry: String },

	#[error("archive is too large: {0}")]
	ArchiveTooLarge(String),

	#[error("unsupported archive: {0}")]
	UnsupportedArchive(String),

	#[error("another install is already in progress")]
	Busy,

	#[error("`{name}` is running; close it and retry")]
	AppRunning { name: String },

	#[error("update failed: {0}")]
	Install(String),

	#[error("`{}` is not a directory", .0.display())]
	NotADirectory(PathBuf),

	#[error("{0}")]
	Other(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
	pub fn other(message: impl Into<String>) -> Self {
		Self::Other(message.into())
	}

	pub fn config(message: impl Into<String>) -> Self {
		Self::Config(message.into())
	}
}

impl From<anyhow::Error> for Error {
	fn from(value: anyhow::Error) -> Self {
		Self::Other(value.to_string())
	}
}
