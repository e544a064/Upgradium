use eframe::egui::{self, Align, Layout, Margin, RichText, Stroke};
use upgradium_core::config::Theme;

use crate::app::App;
use crate::ui::{theme, widgets};
pub fn show(app: &mut App, ui: &mut egui::Ui) {
	let palette = app.palette;
	let rate = app.rate.clone();
	let mut save = false;
	let mut check_now = false;
	let mut open_data = false;

	egui::CentralPanel::default()
	. frame(
		egui::Frame::new()
		. fill(palette.bg)
		. inner_margin(Margin::symmetric(20, 18)),
	)
	. show(ui, |ui| {
		egui::ScrollArea::vertical()
		. auto_shrink([false, false])
		. show(ui, |ui| {
			ui.set_max_width(760.0);

			ui.label(RichText::new("Settings").font(theme::semibold(24.0)));
			ui.label(
				RichText::new("Everything is stored in the data folder shown below.")
				. size(12.0)
				. color(palette.muted),
			);
			ui.add_space(14.0);

			group(ui, "Checking", palette, |ui| {
				ui.horizontal(|ui| {
					ui.label(RichText::new("Check interval").size(13.0));
					ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
						let presets: [(u32, &str); 7] = [
							(0, "Manual only"),
							(15, "15 minutes"),
							(60, "1 hour"),
							(180, "3 hours"),
							(360, "6 hours"),
							(720, "12 hours"),
							(1440, "24 hours"),
						];
						let selected = (
							presets
							. iter()
							. find(|(minutes, _)| *minutes == app.settings.interval_minutes)
							. map(|(_, label)| *label)
							. unwrap_or("Custom")
						);
						egui::ComboBox::from_id_salt("interval")
						. selected_text(selected)
						. show_ui(ui, |ui| {
							for (minutes, label) in presets {
								if (
									ui
									. selectable_label(
										app.settings.interval_minutes == minutes,
										label,
									)
									. clicked()
								) {
									app.settings.interval_minutes = minutes;
								}
							}
						});
					});
				});
				if !matches!(
					app.settings.interval_minutes,
					0 | 15 | 60 | 180 | 360 | 720 | 1440
				) {
					ui.horizontal(|ui| {
						ui.label(RichText::new("Custom minutes").size(12.0));
						ui.add(
							egui::DragValue::new(&mut app.settings.interval_minutes)
							. range(5..=10080)
							. speed(5.0),
						);
					});
				}
				ui.checkbox(
					&mut app.settings.check_on_start,
					"Check for updates when Upgradium starts",
				);

				ui.add_space(6.0);
				ui.horizontal(|ui| {
					if (
						ui
						. add(widgets::secondary_button("Check now", palette))
						. clicked()
					) {
						check_now = true;
					}
					if let Some(checked) = app.last_checked() {
						ui.label(
							RichText::new(format!(
								"Last check {}",
								upgradium_core::util::format_age(
									upgradium_core::util::now_unix()
									. saturating_sub(checked)
								)
							))
							. size(11.0)
							. color(palette.muted),
						);
					}
				});
			});

			ui.add_space(10.0);
			group(ui, "Startup", palette, |ui| {
				if (
					ui
					. checkbox(
						&mut app.settings.start_at_login,
						"Start Upgradium when I log in",
					)
					. changed()
					&& !app.settings.start_at_login
				) {
					// Turning off is harmless even before saving.
				}
				ui.add_enabled(
					app.settings.start_at_login,
					egui::Checkbox::new(
						&mut app.settings.start_hidden,
						"Start hidden in the tray at login",
					),
				);
				ui.label(
					RichText::new("The window opens when Upgradium is launched manually.")
					. size(10.5)
					. color(palette.muted),
				);
			});

			ui.add_space(10.0);
			group(ui, "Updates & notifications", palette, |ui| {
				ui.checkbox(
					&mut app.settings.notifications,
					"Show desktop notifications",
				);
				ui.add_enabled(
					app.settings.notifications,
					egui::Checkbox::new(
						&mut app.settings.notify_only_new,
						"Notify once per update (recommended)",
					),
				);
				ui.checkbox(
					&mut app.settings.predownload,
					"Pre-download updates in the background",
				);
				ui.label(
					RichText::new(
						"Pre-downloaded archives are installed only after you click Update.",
					)
					. size(10.5)
					. color(palette.muted),
				);
			});

			ui.add_space(10.0);
			group(ui, "Appearance", palette, |ui| {
				ui.horizontal(|ui| {
					ui.label(RichText::new("Theme").size(13.0));
					ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
						egui::ComboBox::from_id_salt("theme")
						. selected_text(match app.settings.theme {
							Theme::Dark => "Dark",
							Theme::Light => "Light",
							Theme::System => "System",
						})
						. show_ui(ui, |ui| {
							if (
								ui
								. selectable_label(
									app.settings.theme == Theme::Dark,
									"Dark",
								)
								. clicked()
							) {
								app.settings.theme = Theme::Dark;
							}
							if (
								ui
								. selectable_label(
									app.settings.theme == Theme::Light,
									"Light",
								)
								. clicked()
							) {
								app.settings.theme = Theme::Light;
							}
							if (
								ui
								. selectable_label(
									app.settings.theme == Theme::System,
									"System (uses dark)",
								)
								. clicked()
							) {
								app.settings.theme = Theme::System;
							}
						});
					});
				});
				ui.checkbox(&mut app.settings.fetch_icons, "Download repository icons")
				. on_hover_text(
					"Fetches a project's logo from its README or repository, falling back to the owner's GitHub avatar, and caches it locally.",
				);
			});

			ui.add_space(10.0);
			group(ui, "GitHub", palette, |ui| {
				widgets::field_label(
					ui,
					"Personal access token",
					Some("optional, required for private repos and high app counts"),
					palette,
				);
				let mut token = app.settings.github_token.clone().unwrap_or_default();
				let response = ui.add(
					egui::TextEdit::singleline(&mut token)
					. password(true)
					. hint_text("ghp_… (stored locally in settings.json)")
					. desired_width(f32::INFINITY),
				);
				if response.changed() {
					app.settings.github_token = if token.trim().is_empty() {
						None
					} else {
						Some(token.trim().to_string())
					};
				}
				ui.label(
					RichText::new(if rate.limit > 0 {
						format!(
							"{}/{} API requests left, resets {}",
							rate.remaining,
							rate.limit,
							rate.reset_label()
						)
					} else {
						"No API usage recorded yet.".to_string()
					})
					. size(10.5)
					. color(palette.muted),
				);
			});

			ui.add_space(10.0);
			group(ui, "Storage", palette, |ui| {
				widgets::field_label(ui, "Data folder", None, palette);
				ui.horizontal(|ui| {
					ui.add(
						egui::Label::new(
							RichText::new(app.paths.display()).size(11.5).monospace(),
						)
						. truncate(),
					);
					if ui.add(widgets::secondary_button("Open", palette)).clicked() {
						open_data = true;
					}
				});
				ui.label(
					RichText::new(format!(
						"Portable: {}",
						if app.paths.portable {
							"yes, data lives next to the app"
						} else {
							"no, using the OS data folder"
						}
					))
					. size(10.5)
					. color(palette.muted),
				);

				ui.add_space(6.0);
				ui.horizontal(|ui| {
					ui.label(RichText::new("Backups to keep").size(13.0));
					ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
						ui.add(
							egui::DragValue::new(&mut app.settings.backup_sets)
							. range(1..=10),
						);
					});
				});
			});

			ui.add_space(10.0);
			group(ui, "Advanced", palette, |ui| {
				ui.horizontal(|ui| {
					ui.label(RichText::new("Log level").size(13.0));
					ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
						egui::ComboBox::from_id_salt("log_level")
						. selected_text(app.settings.log_level.clone())
						. show_ui(ui, |ui| {
							for level in ["error", "warn", "info", "debug"] {
								if (
									ui
									. selectable_label(
										app.settings.log_level == level,
										level,
									)
									. clicked()
								) {
									app.settings.log_level = level.to_string();
								}
							}
						});
					});
				});
				ui.label(
					RichText::new("Log level changes apply on the next launch.")
					. size(10.5)
					. color(palette.muted),
				);
				if (
					ui
					. add(widgets::ghost_button("About Upgradium", palette))
					. clicked()
				) {
					app.about_open = true;
				}
			});

			ui.add_space(18.0);
			ui.horizontal(|ui| {
				if (
					ui
					. add(widgets::primary_button("Save settings", palette))
					. clicked()
				) {
					save = true;
				}
				ui.label(
					RichText::new("Changes to the theme and autostart apply after saving.")
					. size(10.5)
					. color(palette.muted),
				);
			});
			ui.add_space(30.0);
		});
	});

	if check_now {
		app.check_now();
	}
	if open_data {
		let result = upgradium_core::platform::open_path(&app.paths.data_dir);
		if let Err(error) = result {
			app.toast(error.to_string(), true);
		}
	}
	if save {
		app.apply_settings();
	}
}

fn group(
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
	. fill(palette.surface)
	. stroke(Stroke::new(1.0, palette.border))
	. corner_radius(egui::CornerRadius::same(12))
	. inner_margin(Margin::same(14))
	. show(ui, |ui| {
		ui.set_width(ui.available_width());
		add(ui);
	});
	ui.add_space(2.0);
}
