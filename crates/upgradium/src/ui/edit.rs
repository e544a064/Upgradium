use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::{self, Align, Layout, Margin, RichText, Stroke};
use upgradium_core::config::AppConfig;
use upgradium_core::github::{self, Client};
use upgradium_core::select::{self, Platform};
use upgradium_core::util::new_id;

use crate::app::App;
use crate::ui::{theme, widgets};

pub struct Preview {
	pub tag: String,
	pub name: String,
	pub asset: String,
	pub matched: Vec<String>,
	pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
	Github,
	Direct,
}

static NEXT_SCROLL_ID: AtomicU64 = AtomicU64::new(1);

fn next_scroll_id() -> u64 {
	NEXT_SCROLL_ID.fetch_add(1, Ordering::Relaxed)
}

pub struct EditForm {
	pub original_id: Option<String>,
	pub kind: SourceKind,
	pub name: String,
	pub source: String,
	pub version_regex: String,
	pub version_url: String,
	pub install_dir: String,
	pub asset_regex: String,
	pub allow_prerelease: bool,
	pub tag_include: String,
	pub tag_exclude: String,
	pub clean_install: bool,
	pub strip_root: bool,
	pub allow_graceful_close: bool,
	pub relaunch: bool,
	pub predownload: Option<bool>,
	pub installed_version: String,
	pub install_basename: String,
	pub include: String,
	pub exclude: String,
	pub color: Option<String>,
	pub error: Option<String>,
	preview: Option<Preview>,
	preview_rx: Option<Receiver<Preview>>,
	previewing: bool,
	scroll_id: u64,
}

impl EditForm {
	pub fn new() -> Self {
		Self {
			scroll_id: next_scroll_id(),
			original_id: None,
			kind: SourceKind::Github,
			name: String::new(),
			source: String::new(),
			version_regex: String::new(),
			version_url: String::new(),
			install_dir: String::new(),
			asset_regex: String::new(),
			allow_prerelease: false,
			tag_include: String::new(),
			tag_exclude: String::new(),
			clean_install: false,
			strip_root: true,
			allow_graceful_close: true,
			relaunch: false,
			predownload: None,
			installed_version: String::new(),
			install_basename: String::new(),
			include: String::new(),
			exclude: String::new(),
			color: None,
			error: None,
			preview: None,
			preview_rx: None,
			previewing: false,
		}
	}

	pub fn from_config(config: &AppConfig) -> Self {
		let direct = config.is_direct();
		Self {
			scroll_id: next_scroll_id(),
			original_id: Some(config.id.clone()),
			kind: if direct {
				SourceKind::Direct
			} else {
				SourceKind::Github
			},
			name: config.name.clone(),
			source: if direct {
				config.download_url.clone()
			} else {
				format!("{}/{}", config.owner, config.repo)
			},
			version_regex: config.version_regex.clone(),
			version_url: config.version_url.clone(),
			install_dir: config.install_dir.display().to_string(),
			asset_regex: config.asset_regex.clone(),
			allow_prerelease: config.allow_prerelease,
			tag_include: config.tag_include.clone(),
			tag_exclude: config.tag_exclude.clone(),
			clean_install: config.clean_install,
			strip_root: config.strip_root,
			allow_graceful_close: config.allow_graceful_close,
			relaunch: config.relaunch,
			predownload: config.predownload,
			installed_version: config.installed_version.clone(),
			install_basename: config.install_basename.clone().unwrap_or_default(),
			include: config.include.join("\n"),
			exclude: config.exclude.join("\n"),
			color: config.color.clone(),
			error: None,
			preview: None,
			preview_rx: None,
			previewing: false,
		}
	}

	pub fn is_new(&self) -> bool {
		self.original_id.is_none()
	}

	pub fn build(&self) -> Result<AppConfig, String> {
		let source = self.source.trim().to_string();
		let (owner, repo, download_url, version_url, version_regex) = match self.kind {
			SourceKind::Github => {
				let (owner, repo) = (
					github::parse_repo(&source).map_err(|error| error.to_string())?
				);
				(
					owner,
					repo,
					String::new(),
					String::new(),
					String::new(),
				)
			}
			SourceKind::Direct => (
				String::new(),
				String::new(),
				source.clone(),
				self.version_url.trim().to_string(),
				self.version_regex.trim().to_string(),
			),
		};
		let install_dir = self.install_dir.trim().trim_matches('"').trim().to_string();
		if install_dir.is_empty() {
			return Err("An installation folder is required.".to_string());
		}

		let split = |value: &str| -> Vec<String> {
			value
			. split([',', '\n'])
			. map(str::trim)
			. filter(|part| !part.is_empty())
			. map(str::to_string)
			. collect()
		};

		let config = AppConfig {
			id: self.original_id.clone().unwrap_or_else(new_id),
			name: if self.name.trim().is_empty() {
				if self.kind == SourceKind::Direct {
					(
						upgradium_core::config::url_host(&source)
						. unwrap_or_else(|| source.clone())
					)
				} else {
					repo.clone()
				}
			} else {
				self.name.trim().to_string()
			},
			owner,
			repo,
			download_url,
			version_url,
			version_regex,
			install_dir: install_dir.into(),
			asset_regex: self.asset_regex.trim().to_string(),
			allow_prerelease: self.allow_prerelease,
			tag_include: self.tag_include.trim().to_string(),
			tag_exclude: self.tag_exclude.trim().to_string(),
			clean_install: self.clean_install,
			strip_root: self.strip_root,
			allow_graceful_close: self.allow_graceful_close,
			relaunch: self.relaunch,
			predownload: self.predownload,
			installed_version: self.installed_version.trim().to_string(),
			install_basename: if self.install_basename.trim().is_empty() {
				None
			} else {
				Some(self.install_basename.trim().to_string())
			},
			include: split(&self.include),
			exclude: split(&self.exclude),
			color: self.color.clone(),
		};
		config.validate().map_err(|error| error.to_string())?;
		Ok(config)
	}

	fn start_preview(&mut self, token: Option<String>) {
		self.poll_preview();
		self.previewing = true;
		self.preview = None;
		self.error = None;

		let source = self.source.trim().to_string();
		let version_regex = self.version_regex.trim().to_string();
		let version_url = self.version_url.trim().to_string();
		let github_template = if self.kind == SourceKind::Github {
			match github::parse_repo(&source) {
				Ok((owner, repo)) => Some(AppConfig {
					owner,
					repo,
					asset_regex: self.asset_regex.clone(),
					allow_prerelease: self.allow_prerelease,
					tag_include: self.tag_include.clone(),
					tag_exclude: self.tag_exclude.clone(),
					..AppConfig::default()
				}),
				Err(error) => {
					self.previewing = false;
					self.error = Some(error.to_string());
					return;
				}
			}
		} else {
			None
		};
		let (sender, receiver) = mpsc::channel();
		self.preview_rx = Some(receiver);

		std::thread::spawn(move || {
			let preview = (|| -> Result<Preview, String> {
				let client = Client::new(token).map_err(|error| error.to_string())?;
				if let Some(template) = github_template {
					let fetched = (
						client
						. fetch_releases(&template.owner, &template.repo, None)
						. map_err(|error| error.to_string())?
					);
					let release = (
						select::pick_release(&fetched.releases, &template)
						. map_err(|error| error.to_string())?
						. ok_or_else(|| "No release matched the tag filters.".to_string())?
					);
					let (asset, matched) = (
						select::pick_asset(release, template.asset_pattern(), Platform::current())
						. map_err(|error| error.to_string())?
					);
					return Ok(Preview {
						tag: release.tag_name.clone(),
						name: release.display_name().to_string(),
						asset: (
							asset
							. map(|asset| {
								format!(
									"{} ({})",
									asset.name,
									upgradium_core::util::format_bytes(asset.size)
								)
							})
							. unwrap_or_else(|| "no asset matched".to_string())
						),
						matched: matched.iter().map(|asset| asset.name.clone()).collect(),
						error: None,
					});
				}

				let template = AppConfig {
					download_url: source,
					version_regex,
					version_url,
					..AppConfig::default()
				};
				let checked = (
					upgradium_core::direct::check(client.http(), &template, None)
					. map_err(|error| error.to_string())?
				);
				let latest = (
					checked
					. latest
					. ok_or_else(|| "the URL reported no download".to_string())?
				);
				Ok(Preview {
					tag: latest.tag.clone(),
					name: "latest download".to_string(),
					asset: format!(
						"{} ({})",
						latest.asset_name,
						upgradium_core::util::format_bytes(latest.asset_size)
					),
					matched: Vec::new(),
					error: None,
				})
			})()
			. unwrap_or_else(|error| Preview {
				tag: String::new(),
				name: String::new(),
				asset: String::new(),
				matched: Vec::new(),
				error: Some(error),
			});
			let _ = sender.send(preview);
		});
	}

	fn poll_preview(&mut self) {
		let Some(receiver) = &self.preview_rx else {
			return;
		};
		match receiver.try_recv() {
			Ok(preview) => {
				self.preview = Some(preview);
				self.previewing = false;
				self.preview_rx = None;
			}
			Err(TryRecvError::Empty) => {}
			Err(TryRecvError::Disconnected) => {
				self.previewing = false;
				self.preview_rx = None;
			}
		}
	}
}

pub fn show(app: &mut App, ctx: &egui::Context) {
	let Some(mut form) = app.edit.take() else {
		return;
	};
	let palette = app.palette;
	let token = app.settings.token().map(str::to_string);
	form.poll_preview();

	let mut open = true;
	let mut save = false;
	let mut cancel = false;
	let mut ask_remove = false;

	egui::Window::new(if form.is_new() { "Add app" } else { "Edit app" })
	. open(&mut open)
	. collapsible(false)
	. resizable(false)
	. fixed_size([760.0, 660.0])
	. anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
	. show(ctx, |ui| {
		egui::ScrollArea::vertical()
		. id_salt(("edit-form-scroll", form.scroll_id))
		. max_height(560.0)
		. auto_shrink([false, true])
		. show(ui, |ui| {
			ui.label(
				RichText::new(if form.is_new() {
					"Track an app"
				} else {
					"Update this app's configuration"
				})
				. font(theme::semibold(18.0)),
			);
			ui.label(
				RichText::new(
					"Portable zip, .exe and .AppImage downloads are supported.",
				)
				. size(12.0)
				. color(palette.muted),
			);

			ui.add_space(12.0);
			section_frame(ui, "Source", palette, |ui| {
				ui.horizontal(|ui| {
					ui.selectable_value(
						&mut form.kind,
						SourceKind::Github,
						"GitHub releases",
					);
					ui.selectable_value(
						&mut form.kind,
						SourceKind::Direct,
						"Direct download URL",
					);
				});
				ui.add_space(6.0);

				if form.kind == SourceKind::Direct {
					widgets::field_label(
						ui,
						"Download URL",
						Some("link to the latest file"),
						palette,
					);
					let _ = widgets::text_field(
						ui,
						&mut form.source,
						"https://code.visualstudio.com/sha/download?build=stable&os=win32-x64-archive",
					);
					ui.add_space(6.0);
					widgets::field_label(
						ui,
						"Version URL",
						Some("optional; latest version as text or JSON"),
						palette,
					);
					let _ = widgets::text_field(
						ui,
						&mut form.version_url,
						"https://product-details.mozilla.org/1.0/firefox_versions.json",
					);
					ui.add_space(6.0);
					let has_version_url = !form.version_url.trim().is_empty();
					widgets::field_label(
						ui,
						"Version pattern",
						Some(if has_version_url {
							"regex on the version URL response"
						} else {
							"regex on the file name or final URL"
						}),
						palette,
					);
					let pattern_hint = if has_version_url {
						r#""LATEST_FIREFOX_VERSION"\s*:\s*"([^"]+)""#
					} else {
						r"(\d+\.\d+(?:\.\d+)*)"
					};
					let _ = widgets::text_field(ui, &mut form.version_regex, pattern_hint);
					ui.label(
						RichText::new(if has_version_url {
							"The first capture group is read from the version URL response; an empty pattern uses the trimmed body."
						} else {
							"The first capture group is read from the response file name, then the final URL."
						})
						. size(10.5)
						. color(palette.muted),
					);
				} else {
					widgets::field_label(
						ui,
						"GitHub repository",
						Some("URL or owner/repo"),
						palette,
					);
					let _ = widgets::text_field(
						ui,
						&mut form.source,
						"https://github.com/owner/repo",
					);
				}

				ui.add_space(4.0);
				widgets::field_label(ui, "Display name", Some("optional"), palette);
				widgets::text_field(
					ui,
					&mut form.name,
					if form.kind == SourceKind::Direct {
						"Defaults to the URL host"
					} else {
						"Defaults to the repository name"
					},
				);

				ui.add_space(8.0);
				ui.horizontal(|ui| {
					let detect = if form.kind == SourceKind::Direct {
						"Check URL"
					} else {
						"Detect release"
					};
					if (
						ui
						. add(widgets::secondary_button(detect, palette))
						. clicked()
					) {
						form.start_preview(token.clone());
					}
					if form.previewing {
						ui.spinner();
						let text = if form.kind == SourceKind::Direct {
							"Checking the URL…"
						} else {
							"Looking up releases…"
						};
						ui.label(RichText::new(text).size(11.5).color(palette.muted));
					}
				});

				form.poll_preview();
				if let Some(preview) = &form.preview {
					ui.add_space(6.0);
					egui::Frame::new()
					. fill(palette.surface_2)
					. stroke(Stroke::new(1.0, palette.border))
					. corner_radius(egui::CornerRadius::same(8))
					. inner_margin(Margin::same(10))
					. show(ui, |ui| {
						if let Some(error) = &preview.error {
							ui.label(
								RichText::new(error).size(11.5).color(palette.danger),
							);
						} else {
							ui.label(
								RichText::new(format!(
									"{} — {}",
									preview.tag, preview.name
								))
								. font(theme::medium(12.5)),
							);
							ui.label(
								RichText::new(format!("Asset: {}", preview.asset))
								. size(11.5)
								. color(palette.muted),
							);
							if preview.matched.len() > 1 {
								ui.label(
									RichText::new(format!(
										"{} matching assets; the platform-best one is used",
										preview.matched.len()
									))
									. size(10.5)
									. color(palette.muted),
								);
							}
						}
					});
				}
			});

			ui.add_space(10.0);
			section_frame(ui, "Installation", palette, |ui| {
				widgets::field_label(
					ui,
					"Installation folder",
					Some("required"),
					palette,
				);
				ui.allocate_ui_with_layout(
					egui::vec2(ui.available_width(), 0.0),
					Layout::right_to_left(Align::Center),
					|ui| {
						if (
							ui
							. add(widgets::secondary_button("Browse…", palette))
							. clicked()
						) {
							let folder = (
								rfd::FileDialog::new()
								. set_title("Choose the installation folder")
								. pick_folder()
							);
							if let Some(folder) = folder {
								form.install_dir = folder.display().to_string();
							}
						}
						ui.add(
							egui::TextEdit::singleline(&mut form.install_dir)
							. hint_text("C:\\Apps\\MyApp")
							. desired_width(ui.available_width()),
						);
					},
				);
				ui.label(
					RichText::new("Archives are extracted here; single .exe or .AppImage assets are copied in. Clean install only applies to archives.")
					. size(10.5)
					. color(palette.muted),
				);

				ui.add_space(6.0);
				widgets::field_label(
					ui,
					"Currently installed version",
					Some("used to decide whether an update is available"),
					palette,
				);
				widgets::text_field(
					ui,
					&mut form.installed_version,
					"e.g. v1.4.2 (leave empty for unknown)",
				);

				ui.add_space(6.0);
				widgets::field_label(
					ui,
					"Executable name",
					Some("optional; only for single .exe or .AppImage assets, extension is preserved"),
					palette,
				);
				widgets::text_field(
					ui,
					&mut form.install_basename,
					"e.g. yt-dlp (leave empty to keep the asset name)",
				);
			});

			if form.kind == SourceKind::Github {
				ui.add_space(10.0);
				section_frame(ui, "Release filter", palette, |ui| {
					widgets::field_label(
						ui,
						"Asset pattern",
						Some("regex on the asset file name; empty = any .zip, .exe or .AppImage"),
						palette,
					);
					widgets::text_field(
						ui,
						&mut form.asset_regex,
						r"(?i)x86_64.*\.(zip|exe|AppImage)$",
					);

					ui.add_space(4.0);
					ui.checkbox(
						&mut form.allow_prerelease,
						"Allow pre-releases and release candidates",
					);

					ui.add_space(6.0);
					widgets::field_label(
						ui,
						"Tag include",
						Some("regex; empty disables"),
						palette,
					);
					widgets::text_field(ui, &mut form.tag_include, "^v?\\d");

					ui.add_space(4.0);
					widgets::field_label(
						ui,
						"Tag exclude",
						Some("regex, e.g. nightly|beta"),
						palette,
					);
					widgets::text_field(ui, &mut form.tag_exclude, "nightly|beta|rc");
				});
			}

			ui.add_space(10.0);
			section_frame(ui, "Install behaviour", palette, |ui| {
				ui.checkbox(&mut form.strip_root, "Strip a shared top-level folder")
				. on_hover_text("Most zips wrap everything in one folder; this removes it.");
				ui.checkbox(&mut form.allow_graceful_close, "Ask the app to close before updating")
				. on_hover_text("Sends a polite close request; the update is cancelled if the app stays open.");
				ui.checkbox(&mut form.relaunch, "Relaunch the app after updating");
				ui.checkbox(&mut form.clean_install, "Clean install")
				. on_hover_text("Remove files that are not part of the new release. A backup is kept.");
				if form.clean_install {
					ui.label(
						RichText::new("Clean install can remove user files stored in the installation folder.")
						. size(10.5)
						. color(palette.warn),
					);
				}

				ui.add_space(6.0);
				widgets::field_label(ui, "Pre-download", None, palette);
				let selected = match form.predownload {
					None => "Use global setting",
					Some(true) => "Always pre-download",
					Some(false) => "Never pre-download",
				};
				egui::ComboBox::from_id_salt("predownload")
				. selected_text(selected)
				. show_ui(ui, |ui| {
					if (
						ui
						. selectable_label(form.predownload.is_none(), "Use global setting")
						. clicked()
					) {
						form.predownload = None;
					}
					if (
						ui
						. selectable_label(form.predownload == Some(true), "Always pre-download")
						. clicked()
					) {
						form.predownload = Some(true);
					}
					if (
						ui
						. selectable_label(form.predownload == Some(false), "Never pre-download")
						. clicked()
					) {
						form.predownload = Some(false);
					}
				});
			});

			ui.add_space(10.0);
			section_frame(ui, "File selection", palette, |ui| {
				widgets::field_label(
					ui,
					"Include paths",
					Some("regexes, one per line; empty = all files"),
					palette,
				);
				ui.add(
					egui::TextEdit::multiline(&mut form.include)
					. hint_text("(?i)\\.exe$\n(?i)^resources/")
					. desired_rows(2)
					. desired_width(f32::INFINITY),
				);
				ui.add_space(4.0);
				widgets::field_label(
					ui,
					"Exclude paths",
					Some("regexes, one per line"),
					palette,
				);
				ui.add(
					egui::TextEdit::multiline(&mut form.exclude)
					. hint_text("(?i)\\.pdb$\n(?i)^docs/")
					. desired_rows(2)
					. desired_width(f32::INFINITY),
				);
			});

			if let Some(error) = &form.error {
				ui.add_space(8.0);
				egui::Frame::new()
				. fill(palette.danger.gamma_multiply(0.12))
				. stroke(Stroke::new(1.0, palette.danger.gamma_multiply(0.5)))
				. corner_radius(egui::CornerRadius::same(8))
				. inner_margin(Margin::same(10))
				. show(ui, |ui| {
					ui.label(
						RichText::new(error).size(12.0).color(palette.danger),
					);
				});
			}
		});

		ui.add_space(10.0);
		ui.separator();
		ui.horizontal(|ui| {
			if !form.is_new() && (
				ui
				. add(
					egui::Button::new(
						RichText::new("Remove app").color(palette.danger),
					)
					. fill(egui::Color32::TRANSPARENT)
					. stroke(Stroke::new(1.0, palette.danger.gamma_multiply(0.5)))
					. corner_radius(egui::CornerRadius::same(8)),
				)
				. clicked()
			) {
				ask_remove = true;
			}

			ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
				let can_save = (
					!form.source.trim().is_empty()
					&& !form.install_dir.trim().is_empty()
				);
				if (
					ui
					. add_enabled(
						can_save,
						widgets::primary_button(
							if form.is_new() { "Add app" } else { "Save changes" },
							palette,
						),
					)
					. clicked()
				) {
					save = true;
				}
				if (
					ui
					. add(widgets::secondary_button("Cancel", palette))
					. clicked()
				) {
					save = false;
					cancel = true;
				}
			});
		});
	});

	if ask_remove {
		if let Some(id) = form.original_id.clone() {
			let name = if form.name.trim().is_empty() {
				"this app".to_string()
			} else {
				form.name.clone()
			};
			app.confirm_remove = Some((id, name));
		}
		app.edit = None;
		return;
	}

	if save {
		app.apply_edit(form);
	} else if open && !cancel {
		app.edit = Some(form);
	} else {
		app.edit = None;
	}
}

fn section_frame(
	ui: &mut egui::Ui,
	title: &str,
	palette: crate::ui::theme::Palette,
	add: impl FnOnce(&mut egui::Ui),
) {
	ui.label(
		RichText::new(title)
		. font(theme::medium(11.0))
		. color(palette.muted),
	);
	ui.add_space(2.0);
	egui::Frame::new()
	. fill(palette.surface_2.gamma_multiply(0.65))
	. stroke(Stroke::new(1.0, palette.border))
	. corner_radius(egui::CornerRadius::same(10))
	. inner_margin(Margin::same(12))
	. show(ui, |ui| {
		ui.set_width(ui.available_width());
		add(ui);
	});
	ui.add_space(2.0);
}

#[allow(dead_code)]
fn _unused() {}
