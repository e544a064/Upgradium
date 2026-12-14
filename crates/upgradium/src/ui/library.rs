use eframe::egui::{
	self, Align, Color32, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Vec2,
};
use upgradium_core::util::{format_age, now_unix};

use crate::app::{App, RowStatus, View};
use crate::ui::edit::EditForm;
use crate::ui::theme::{self, Palette};
use crate::ui::widgets;

enum BookAction {
	Update(String),
	Edit(String),
	Check(String),
	Cancel,
	OpenFolder(String),
	Remove(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceKind {
	Github,
	Direct,
}

struct CardData {
	id: String,
	name: String,
	source: String,
	source_kind: SourceKind,
	source_url: Option<String>,
	owner: String,
	repo: String,
	is_self: bool,
	installed: String,
	latest_tag: String,
	latest_name: String,
	asset_name: String,
	status: RowStatus,
	error: Option<String>,
	progress: Option<(u64, Option<u64>)>,
	checked_at: Option<u64>,
	update_available: bool,
}

pub fn header(app: &mut App, ui: &mut egui::Ui) {
	let palette = app.palette;
	egui::Panel::top("header")
	. frame(
		egui::Frame::new()
		. fill(palette.surface)
		. stroke(Stroke::new(1.0, palette.border))
		. inner_margin(Margin::symmetric(18, 9)),
	)
	. show(ui, |ui| {
		ui.horizontal(|ui| {
			if app.view == View::Settings {
				if ui.add(widgets::ghost_button("< Back", palette)).clicked() {
					app.view = View::Library;
				}
				ui.label(RichText::new("Settings").font(theme::semibold(20.0)));
				ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
					if (
						ui
						. add(widgets::secondary_button("Check now", palette))
						. clicked()
					) {
						app.check_now();
					}
				});
				return;
			}

			ui.image((app.logo.id(), Vec2::splat(34.0)));
			ui.add_space(4.0);
			ui.vertical(|ui| {
				ui.label(RichText::new("Upgradium").font(theme::semibold(19.0)));
				ui.label(
					RichText::new(app.status_line())
					. size(11.5)
					. color(palette.muted),
				);
			});

			ui.add_space(20.0);
			let search = ui.add(
				egui::TextEdit::singleline(&mut app.search)
				. hint_text("Search apps")
				. desired_width(200.0),
			);
			if search.changed() {
				// No side effects; the list is filtered while drawing.
			}

			ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
				if (
					ui
					. add(widgets::primary_button("+  Add app", palette))
					. clicked()
				) {
					app.edit = Some(EditForm::new());
					app.view = View::Library;
				}

				let gear = (
					ui
					. add(widgets::ghost_button("Settings", palette))
					. on_hover_text("Settings")
				);
				if gear.clicked() {
					app.view = View::Settings;
				}

				let pause = (
					ui
					. add(widgets::ghost_button(
						if app.paused { "Resume" } else { "Pause" },
						palette,
					))
					. on_hover_text(if app.paused {
						"Resume automatic checks"
					} else {
						"Pause automatic checks"
					})
				);
				if pause.clicked() {
					app.toggle_pause();
				}

				let refresh = (
					ui
					. add(widgets::ghost_button("Refresh", palette))
					. on_hover_text("Check for updates now")
				);
				if refresh.clicked() {
					app.check_now();
				}

				let count = app.update_count();
				let filter_text = if count > 0 {
					format!("Updates only ({count})")
				} else {
					"Updates only".to_string()
				};
				let mut selected = app.updates_only;
				if ui.selectable_label(selected, filter_text).clicked() {
					selected = !selected;
					app.updates_only = selected;
				}
			});
		});
	});
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
	let palette = app.palette;
	let ctx = ui.ctx().clone();
	egui::CentralPanel::default()
	. frame(
		egui::Frame::new()
		. fill(palette.bg)
		. inner_margin(Margin::symmetric(20, 18)),
	)
	. show(ui, |ui| {
		if app.apps.is_empty() {
			empty_state(app, ui);
			return;
		}

		let update_count = app.update_count();
		if app.updates_only && update_count > 0 {
			update_all_bar(app, ui, update_count);
			ui.add_space(12.0);
		}

		if let Some(pending) = app.pending_self_update.clone() {
			self_update_bar(app, ui, &pending.version);
			ui.add_space(12.0);
		}

		let query = app.search.trim().to_lowercase();
		let mut cards: Vec<CardData> = (
			app.apps
			. iter()
			. filter(|row| {
				if app.updates_only && !row.update_available() {
					return false;
				}
				if query.is_empty() {
					return true;
				}
				row.config.display_name().to_lowercase().contains(&query)
				|| row.config.source().to_lowercase().contains(&query)
			})
			. map(|row| CardData {
				id: row.config.id.clone(),
				name: row.config.display_name(),
				source: row.config.source_label(),
				source_kind: if row.config.is_direct() {
					SourceKind::Direct
				} else {
					SourceKind::Github
				},
				source_url: row.config.web_url(),
				owner: row.config.owner.clone(),
				repo: row.config.repo.clone(),
				is_self: upgradium_core::self_update::is_self_app(&row.config),
				installed: row.config.installed_version.clone(),
				latest_tag: (
					row.latest
					. as_ref()
					. map(|latest| latest.tag.clone())
					. unwrap_or_default()
				),
				latest_name: (
					row.latest
					. as_ref()
					. map(|latest| latest.name.clone())
					. unwrap_or_default()
				),
				asset_name: (
					row.latest
					. as_ref()
					. map(|latest| latest.asset_name.clone())
					. unwrap_or_default()
				),
				status: row.status,
				error: row.error.clone(),
				progress: row.progress,
				checked_at: row.checked_at,
				update_available: row.update_available(),
			})
			. collect()
		);

		cards.sort_by(|left, right| {
			right.update_available
			. cmp(&left.update_available)
			. then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
		});

		let token = app.settings.token().map(str::to_string);
		let fetch_icons = app.settings.fetch_icons;
		let mut actions: Vec<BookAction> = Vec::new();
		egui::ScrollArea::vertical()
		. auto_shrink([false, false])
		. show(ui, |ui| {
			if cards.is_empty() {
				ui.add_space(60.0);
				ui.vertical_centered(|ui| {
					ui.label(
						RichText::new(if app.updates_only {
							"All caught up"
						} else {
							"No matching apps"
						})
						. font(theme::semibold(20.0)),
					);
					ui.label(
						RichText::new(if app.updates_only {
							"No tracked app has a pending update."
						} else {
							"Try a different search term."
						})
						. color(palette.muted),
					);
				});
				return;
			}

			let gap = 14.0;
			let available = ui.available_width();
			let columns = (((available + gap) / (320.0 + gap)).floor() as usize).clamp(1, 4);
			let width = (available - gap * (columns.saturating_sub(1) as f32)) / columns as f32;

			for chunk in cards.chunks(columns) {
				ui.horizontal_top(|ui| {
					for card in chunk {
						let texture = app.icons.get(
							&ctx,
							&card.owner,
							&card.repo,
							token.as_deref(),
							fetch_icons,
						);
						ui.allocate_ui_with_layout(
							Vec2::new(width, 0.0),
							Layout::top_down(Align::Min),
							|ui| {
								ui.set_width(width);
								if let Some(action) = card_ui(ui, card, texture.as_ref(), palette) {
									actions.push(action);
								}
							},
						);
					}
				});
				ui.add_space(gap);
			}
			ui.add_space(4.0);
		});

		for action in actions {
			match action {
				BookAction::Update(id) => app.install(&id),
				BookAction::Edit(id) => {
					if let Some(row) = app.apps.iter().find(|row| row.config.id == id) {
						app.edit = Some(EditForm::from_config(&row.config));
						app.view = View::Library;
					}
				}
				BookAction::Check(id) => {
					app.worker.send(crate::worker::Command::Check { id });
				}
				BookAction::OpenFolder(id) => app.open_folder(&id),
				BookAction::Cancel => {
					app.worker.cancel_current();
					app.toast("Cancelling…", false);
				}
				BookAction::Remove(id) => {
					let name = (
						app.apps
						. iter()
						. find(|row| row.config.id == id)
						. map(|row| row.config.display_name())
						. unwrap_or_else(|| "this app".to_string())
					);
					app.confirm_remove = Some((id, name));
				}
			}
		}
	});
}

fn empty_state(app: &mut App, ui: &mut egui::Ui) {
	let palette = app.palette;
	ui.add_space(50.0);
	ui.vertical_centered(|ui| {
		ui.image((app.logo.id(), Vec2::splat(84.0)));
		ui.add_space(14.0);
		ui.label(RichText::new("Track your first app").font(theme::semibold(26.0)));
		ui.add_space(4.0);
		ui.label(
			RichText::new("Point Upgradium at a GitHub repository and a folder.\nIt will watch releases and install the portable zip for you.")
			. size(13.0)
			. color(palette.muted),
		);
		ui.add_space(18.0);
		if (
			ui
			. add(widgets::primary_button("＋  Add app", palette))
			. clicked()
		) {
			app.edit = Some(EditForm::new());
		}
		ui.add_space(10.0);
		ui.label(
			RichText::new("Updates are downloaded and applied only when you approve them.")
			. size(11.0)
			. color(palette.muted),
		);
	});
}

fn update_all_bar(app: &mut App, ui: &mut egui::Ui, count: usize) {
	let palette = app.palette;
	egui::Frame::new()
	. fill(palette.accent.gamma_multiply(0.12))
	. stroke(Stroke::new(1.0, palette.accent.gamma_multiply(0.4)))
	. corner_radius(CornerRadius::same(10))
	. inner_margin(Margin::symmetric(14, 10))
	. show(ui, |ui| {
		ui.horizontal(|ui| {
			ui.label(
				RichText::new(if count == 1 {
					"1 update ready to install".to_string()
				} else {
					format!("{count} updates ready to install")
				})
				. font(theme::medium(13.5))
				. color(palette.text),
			);
			ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
				if (
					ui
					. add(widgets::primary_button("Update all", palette))
					. clicked()
				) {
					app.update_all();
				}
			});
		});
	});
}

fn self_update_bar(app: &mut App, ui: &mut egui::Ui, version: &str) {
	let palette = app.palette;
	egui::Frame::new()
	. fill(palette.accent.gamma_multiply(0.12))
	. stroke(Stroke::new(1.0, palette.accent.gamma_multiply(0.4)))
	. corner_radius(CornerRadius::same(10))
	. inner_margin(Margin::symmetric(14, 10))
	. show(ui, |ui| {
		ui.horizontal(|ui| {
			ui.label(
				RichText::new(format!("Upgradium {version} is ready to apply"))
				. font(theme::medium(13.5))
				. color(palette.text),
			);
			ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
				if (
					ui
					. add(widgets::primary_button("Restart now", palette))
					. clicked()
				) {
					app.restart_for_self_update();
				}
			});
		});
	});
}

fn card_ui(
	ui: &mut egui::Ui,
	card: &CardData,
	texture: Option<&egui::TextureHandle>,
	palette: Palette,
) -> Option<BookAction> {
	let mut action = None;

	widgets::card(ui, palette, |ui| {
		ui.set_width(ui.available_width());
		ui.horizontal(|ui| {
			let avatar = if card.owner.is_empty() {
				&card.source
			} else {
				&card.owner
			};
			widgets::avatar(ui, texture, avatar, palette);
			ui.add_space(2.0);
			ui.vertical(|ui| {
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 4.0;
					let reserve = if card.source_url.is_some() { 26.0 } else { 0.0 };
					let available = (ui.available_width() - reserve).max(40.0);
					let text_width = (
						ui.painter()
						. layout_no_wrap(
							card.name.clone(),
							theme::semibold(15.0),
							palette.text,
						)
						. size()
						. x
					);
					let title_width = text_width.min(available).max(40.0);
					let title = ui.add_sized(
						egui::vec2(title_width, ui.spacing().interact_size.y),
						egui::Label::new(
							RichText::new(&card.name)
							. font(theme::semibold(15.0))
							. color(palette.text),
						)
						. sense(Sense::click())
						. truncate(),
					);
					if title.clicked() {
						action = Some(BookAction::Edit(card.id.clone()));
					}
					if title.hovered() {
						ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
					}
					if let Some(url) = &card.source_url {
						let button = widgets::icon_button(
							ui,
							widgets::EXTERNAL_ICON,
							palette,
							"Open on GitHub",
						);
						if button.clicked() {
							ui.ctx().open_url(egui::OpenUrl::new_tab(url.clone()));
						}
					}
				});
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 4.0;
					let (glyph, tooltip) = match card.source_kind {
						SourceKind::Github => (widgets::GITHUB_ICON, "GitHub release"),
						SourceKind::Direct => (widgets::GLOBE_ICON, "Direct download"),
					};
					widgets::source_icon(ui, glyph, palette).on_hover_text(tooltip);
					ui.label(RichText::new(&card.source).size(11.5).color(palette.muted));
					if card.is_self {
						ui.label(
							RichText::new("Upgradium")
							. size(10.0)
							. color(palette.accent),
						);
					}
				});
			});
			ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
				ui.menu_button("...", |ui| {
					if ui.button("Edit app").clicked() {
						action = Some(BookAction::Edit(card.id.clone()));
						ui.close();
					}
					if ui.button("Check now").clicked() {
						action = Some(BookAction::Check(card.id.clone()));
						ui.close();
					}
					if ui.button("Open install folder").clicked() {
						action = Some(BookAction::OpenFolder(card.id.clone()));
						ui.close();
					}
					ui.separator();
					if ui.button("Remove from list").clicked() {
						action = Some(BookAction::Remove(card.id.clone()));
						ui.close();
					}
				});
			});
		});

		ui.add_space(10.0);

		ui.horizontal(|ui| {
			let installed = if card.installed.trim().is_empty() {
				"not set".to_string()
			} else {
				card.installed.clone()
			};
			let latest = if card.latest_tag.is_empty() {
				"—".to_string()
			} else {
				card.latest_tag.clone()
			};
			ui.label(
				RichText::new(format!("{installed}  →  {latest}"))
				. font(theme::medium(12.5))
				. color(if card.update_available {
					palette.accent
				} else {
					palette.muted
				}),
			)
			. on_hover_text(if card.latest_name.is_empty() {
				format!("Installed {installed}, latest {latest}")
			} else {
				format!("Latest release: {}", card.latest_name)
			});
		});

		ui.add_space(8.0);

		ui.horizontal(|ui| {
			status_chip(ui, card, palette);
			ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
				if (
					card.update_available
					&& !matches!(
						card.status,
						RowStatus::Downloading
						| RowStatus::Installing
						| RowStatus::Checking
						| RowStatus::RestartRequired
					)
					&& ui.add(widgets::primary_button("Update", palette)).clicked()
				) {
					action = Some(BookAction::Update(card.id.clone()));
				}
				if matches!(card.status, RowStatus::Downloading) {
					if ui.add(widgets::ghost_button("Cancel", palette)).clicked() {
						action = Some(BookAction::Cancel);
					}
					ui.spinner();
				}
			});
		});

		if let Some((done, total)) = card.progress {
			ui.add_space(6.0);
			let fraction = match total {
				Some(total) if total > 0 => (done as f32 / total as f32).clamp(0.0, 1.0),
				_ => 0.0,
			};
			let text = match total {
				Some(total) if total > 0 => format!(
					"{} / {}",
					upgradium_core::util::format_bytes(done),
					upgradium_core::util::format_bytes(total)
				),
				_ => upgradium_core::util::format_bytes(done),
			};
			let bar_width = ui.available_width().max(1.0);
			ui.add(
				egui::ProgressBar::new(fraction)
				. desired_width(bar_width)
				. text(RichText::new(text).size(10.5)),
			);
		}

		if let Some(error) = &card.error {
			ui.add_space(6.0);
			let truncated: String = error.chars().take(110).collect();
			ui.label(
				RichText::new(if error.chars().count() > 110 {
					format!("{truncated}…")
				} else {
					truncated
				})
				. size(10.5)
				. color(palette.danger),
			)
			. on_hover_text(error);
		}

		if let (false, Some(checked_at)) = (card.update_available, card.checked_at) {
			ui.add_space(4.0);
			ui.label(
				RichText::new(format!(
					"Last checked {}",
					format_age(now_unix().saturating_sub(checked_at))
				))
				. size(10.0)
				. color(palette.muted),
			);
		}
	});

	action
}

fn status_chip(ui: &mut egui::Ui, card: &CardData, palette: Palette) {
	let (label, fg, bg) = match card.status {
		RowStatus::UpdateAvailable => (
			"Update available".to_string(),
			palette.accent,
			palette.accent.gamma_multiply(0.14),
		),
		RowStatus::UpToDate => ("Up to date".to_string(), palette.muted, palette.surface_3),
		RowStatus::Checking => (
			"Checking…".to_string(),
			palette.info,
			palette.info.gamma_multiply(0.14),
		),
		RowStatus::Downloading => (
			"Downloading".to_string(),
			palette.info,
			palette.info.gamma_multiply(0.14),
		),
		RowStatus::Installing => (
			"Installing…".to_string(),
			palette.warn,
			palette.warn.gamma_multiply(0.14),
		),
		RowStatus::Error => (
			"Error".to_string(),
			palette.danger,
			palette.danger.gamma_multiply(0.14),
		),
		RowStatus::RestartRequired => (
			"Restart to apply".to_string(),
			palette.accent,
			palette.accent.gamma_multiply(0.16),
		),
		RowStatus::Idle => ("Not checked".to_string(), palette.muted, palette.surface_2),
	};
	let response = widgets::chip(ui, label, fg, bg);
	if let Some(error) = &card.error {
		response.on_hover_text(error);
	} else if !card.asset_name.is_empty() {
		response.on_hover_text(format!("Asset: {}", card.asset_name));
	}
}

#[allow(dead_code)]
fn _color_alpha(color: Color32, alpha: f32) -> Color32 {
	Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (alpha * 255.0) as u8)
}
