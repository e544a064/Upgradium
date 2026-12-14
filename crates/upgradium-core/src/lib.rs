//! Headless update engine for Upgradium.
//!
//! This crate deliberately knows nothing about the GUI, the tray or the
//! command line. It owns configuration persistence, GitHub release discovery,
//! asset selection, downloads, process detection and the zip installer.
#![allow(unused_parens)]

pub mod archive;
pub mod autostart;
pub mod config;
pub mod direct;
pub mod download;
pub mod error;
pub mod github;
pub mod icon;
pub mod install;
pub mod paths;
pub mod platform;
pub mod process;
pub mod select;
pub mod self_update;
pub mod util;
pub mod version;

pub use config::{
	APPS_SCHEMA, AppConfig, AppsFile, DataIssue, Loaded, SETTINGS_SCHEMA, STATE_SCHEMA, Settings,
	StateFile, Theme,
};
pub use error::{Error, Result};
pub use github::{Asset, Client as GithubClient, Release};
pub use select::{AssetKind, Selection};
