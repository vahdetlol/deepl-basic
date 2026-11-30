#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod account;
mod appearance;
mod clipboard;
mod config;
mod controller;
mod deepl;
mod hotkey;
mod i18n;
mod ipc;
#[cfg(target_os = "linux")]
mod linux_window;
mod logo;
mod paste;
mod tray;

use appearance::Appearance;
use config::{CloseAction, TransferMode};
use controller::{AppController, AppSnapshot, PendingKind};
use egui::{self, Align, Button, Frame, Layout, RichText, ScrollArea, TextEdit, util::undoer};
use std::{sync::Arc, time::Duration};

struct DeepLApp {
    controller: Arc<AppController>,
    source_draft: String,
    last_source_rev: u64,
    ask_close: bool,
    close_error: Option<String>,
    closing_to_background: bool,
}

impl DeepLApp {
    fn new(controller: Arc<AppController>) -> Self {
        let snap = controller.snapshot();
        Self {
            controller,
            source_draft: (*snap.source).clone(),
            last_source_rev: snap.source_rev,
            ask_close: false,
            close_error: None,
            closing_to_background: false,
        }
    }

    fn sign_in(&mut self, ui: &mut egui::Ui, snap: &AppSnapshot) {
        ui.heading(&snap.ui.connect_heading);
        ui.label(&snap.ui.connect_subtitle);
        ui.add_space(10.0);
        if snap.pending == Some(PendingKind::Connecting) {
            ui.label(&snap.ui.connecting);
            if quiet_button(ui, &snap.ui.cancel).clicked() {
                self.controller.cancel_pending();
            }
        } else {
            if snap.has_session_file {
                let mut remember = snap.remember;
                if ui.checkbox(&mut remember, &snap.ui.remember_me).changed() {
                    self.controller.set_remember(remember);
                }
            }
            let button =
                Button::new(RichText::new(&snap.ui.sign_in).color(ui.visuals().panel_fill))
                    .fill(ui.visuals().hyperlink_color);
            if ui.add(button).clicked() {
                self.controller.login();
            } else if snap.has_saved_session {
                ui.horizontal_wrapped(|ui| {
                    if quiet_button(ui, &snap.ui.restore_session).clicked()
                        && let Some(file) = self.controller.saved_session()
                    {
                        self.controller.restore_session(file);
                    }
                    if quiet_button(ui, &snap.ui.forget_session).clicked() {
                        self.controller.disconnect();
                    }
                });
            }
        }
        if let Some(err) = &snap.error {
            ui.colored_label(ui.visuals().error_fg_color, err);
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui, snap: &AppSnapshot) {
        ui.menu_button(&snap.ui.settings, |ui| {
            ui.menu_button(&snap.ui.appearance, |ui| {
                for theme in Appearance::ALL {
                    if ui
                        .selectable_label(snap.appearance == theme, snap.ui.theme_name(theme))
                        .clicked()
                    {
                        self.controller.set_appearance(ui.ctx(), theme);
                        ui.close();
                    }
                }
            });

            ui.menu_button(&snap.ui.language, |ui| {
                ScrollArea::vertical()
                    .id_salt("ui_language_scroll")
                    .max_height(280.0)
                    .show(ui, |ui| {
                        let is_en = snap.config.ui_lang.eq_ignore_ascii_case("EN");
                        if ui.selectable_label(is_en, &snap.ui.english).clicked() {
                            self.controller
                                .set_ui_language("EN".into(), snap.ui.english.clone());
                            ui.close();
                        }
                        ui.separator();
                        for (index, lang) in deepl::TARGET_LANGUAGES.iter().enumerate() {
                            if matches!(lang.code, "EN-US" | "EN-GB") {
                                continue;
                            }
                            let selected = snap.config.ui_lang.eq_ignore_ascii_case(lang.code);
                            let label = snap.ui.target_language_name(index);
                            let resp = ui
                                .add_enabled(snap.connected, Button::selectable(selected, label))
                                .on_disabled_hover_text(&snap.ui.sign_in_required_for_lang);
                            if resp.clicked() {
                                self.controller
                                    .set_ui_language(lang.code.to_owned(), label.to_owned());
                                ui.close();
                            }
                        }
                    });
            });

            ui.menu_button(&snap.ui.ctrl_cc_menu, |ui| {
                for mode in TransferMode::ALL {
                    if ui
                        .selectable_label(
                            snap.config.transfer_mode == mode,
                            snap.ui.transfer_mode_name(mode),
                        )
                        .clicked()
                    {
                        self.controller.set_transfer_mode(mode);
                        ui.close();
                    }
                }
            });

            ui.menu_button("Close button", |ui| {
                for action in CloseAction::CHOICES {
                    if ui
                        .selectable_label(snap.config.close_action == action, action.label())
                        .clicked()
                    {
                        self.save_close_action(action);
                        if self.close_error.is_none() {
                            ui.close();
                        }
                    }
                }
                if let Some(error) = &self.close_error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            });

            ui.separator();
            if snap.connected && ui.button(&snap.ui.sign_out).clicked() {
                self.controller.disconnect();
                ui.close();
            }
            if ui.button(&snap.ui.quit).clicked() {
                self.controller.quit();
                ui.close();
            }
        });
    }

    fn source_pane(&mut self, ui: &mut egui::Ui, height: f32, snap: &AppSnapshot) {
        let mut changed = false;
        let title = ui
            .horizontal(|ui| {
                let label = ui.strong(
                    snap.result
                        .as_ref()
                        .and_then(|result| result.detected_source_lang.as_deref())
                        .map_or_else(
                            || snap.ui.auto_detect.clone(),
                            |lang| format!("{} · {lang}", snap.ui.detected),
                        ),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !self.source_draft.is_empty() {
                        if quiet_button(ui, &snap.ui.clear).clicked() {
                            self.source_draft = String::new();
                            changed = true;
                        }
                    } else if quiet_button(ui, &snap.ui.paste)
                        .on_hover_text(&snap.ui.paste_tooltip)
                        .clicked()
                    {
                        self.controller.pull_clipboard_into_source();
                    }
                });
                label.id
            })
            .inner;

        let return_key = if snap.can_transfer {
            egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter)
        } else {
            egui::KeyboardShortcut::new(egui::Modifiers::NONE, egui::Key::Enter)
        };
        let hint = if snap.can_transfer {
            &snap.ui.source_hint_transfer
        } else {
            &snap.ui.source_hint
        };
        let response = editor(ui, "source", height, |ui| {
            let id = egui::Id::unique("source_editor");
            if TextEdit::load_state(ui.ctx(), id).is_none() {
                let mut state = egui::text_edit::TextEditState::default();
                state.set_undoer(undoer::Undoer::with_settings(undoer::Settings {
                    max_undos: 16,
                    ..Default::default()
                }));
                TextEdit::store_state(ui.ctx(), id, state);
            }
            ui.add(
                TextEdit::multiline(&mut self.source_draft)
                    .id(id)
                    .hint_text(hint)
                    .frame(Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .min_size(egui::vec2(0.0, height))
                    .return_key(Some(return_key)),
            )
            .labelled_by(title)
        });

        if snap.focus_source {
            response.request_focus();
            self.controller.clear_source_focus();
        }

        if response.changed() || changed {
            self.last_source_rev = self
                .controller
                .set_source_from_ui(self.source_draft.clone(), Duration::from_millis(500));
        }
    }

    fn output_pane(&mut self, ui: &mut egui::Ui, height: f32, snap: &AppSnapshot) {
        let mut selected_target = snap.config.target;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("target")
                .selected_text(snap.ui.target_language_name(selected_target))
                .show_ui(ui, |ui| {
                    for index in 0..deepl::TARGET_LANGUAGES.len() {
                        ui.selectable_value(
                            &mut selected_target,
                            index,
                            snap.ui.target_language_name(index),
                        );
                    }
                })
                .response
                .on_hover_text(&snap.ui.target_tooltip);
            if selected_target != snap.config.target {
                self.controller.set_target(selected_target);
            }
        });

        editor(ui, "output", height, |ui| {
            if let Some(result) = &snap.result {
                let mut text = result.text.as_str();
                ui.add(
                    TextEdit::multiline(&mut text)
                        .frame(Frame::NONE)
                        .desired_width(f32::INFINITY)
                        .return_key(None),
                );
            } else {
                let hint = if snap.pending == Some(PendingKind::Translating) {
                    &snap.ui.translating
                } else {
                    &snap.ui.translation
                };
                ui.weak(hint);
            }
        });
    }

    fn action_bar(&mut self, ui: &mut egui::Ui, snap: &AppSnapshot) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if snap.can_transfer {
                let transfer_label = if snap.transfer_waiting {
                    &snap.ui.transferring
                } else {
                    &snap.ui.transfer
                };
                let transfer_button =
                    Button::new(RichText::new(transfer_label).color(ui.visuals().panel_fill))
                        .fill(ui.visuals().hyperlink_color);
                if ui
                    .add_enabled(
                        !snap.transfer_waiting && !self.source_draft.trim().is_empty(),
                        transfer_button,
                    )
                    .on_hover_text(&snap.ui.transfer_tooltip)
                    .clicked()
                {
                    self.controller.request_transfer(ui.ctx());
                }
            }

            let copy_label = if snap.copied {
                &snap.ui.copied
            } else {
                &snap.ui.copy
            };
            if ui
                .add_enabled(
                    snap.result.is_some(),
                    Button::new(copy_label).frame_when_inactive(false),
                )
                .clicked()
            {
                self.controller.copy_result();
            }

            if let Some(notice) = &snap.notice {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(notice).small().weak()).truncate());
                });
            }
        });
    }

    fn workspace(&mut self, ui: &mut egui::Ui, snap: &AppSnapshot) {
        let popup_open = egui::Popup::is_any_open(ui.ctx());
        let enter_transfer = snap.can_transfer
            && !popup_open
            && !self.source_draft.trim().is_empty()
            && ui.ctx().input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::NONE,
                    egui::Key::Enter,
                ))
            });
        let cmd_submit = !popup_open
            && ui.ctx().input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::Enter,
                ))
            });

        let room = ui.available_height();
        if ui.available_width() >= 650.0 {
            let height = (room - 72.0).max(110.0);
            ui.columns(2, |columns| {
                self.source_pane(&mut columns[0], height, snap);
                self.output_pane(&mut columns[1], height, snap);
            });
        } else {
            let height = ((room - 148.0) * 0.5).max(72.0);
            self.source_pane(ui, height, snap);
            ui.add_space(6.0);
            self.output_pane(ui, height, snap);
        }

        let mut retry = false;
        if let Some(err) = &snap.error {
            ui.colored_label(ui.visuals().error_fg_color, err);
            retry = quiet_button(ui, &snap.ui.retry).clicked();
        }
        if enter_transfer && !self.source_draft.trim().is_empty() {
            self.controller.request_transfer(ui.ctx());
        } else if (retry || cmd_submit) && snap.pending.is_none() && snap.result.is_none() {
            self.controller.schedule_immediate_translation();
        }
        self.controller.tick(ui.ctx());
    }
}

fn editor<R>(
    ui: &mut egui::Ui,
    id: &str,
    height: f32,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(12)
        .corner_radius(4)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical()
                .id_salt(id)
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, false])
                .show(ui, contents)
                .inner
        })
        .inner
}

fn quiet_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(Button::new(label).frame_when_inactive(false))
}

impl DeepLApp {
    fn save_close_action(&mut self, action: CloseAction) {
        self.close_error = self
            .controller
            .set_close_action(action)
            .err()
            .map(|err| format!("Could not save close preference. {err}"));
    }

    fn apply_close_action(&mut self, ctx: &egui::Context, action: CloseAction) {
        match action {
            CloseAction::Ask => self.ask_close = true,
            CloseAction::Background => {
                self.closing_to_background = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            CloseAction::Quit => self.controller.quit(),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let focused = ui.ctx().input(|i| i.focused);
        self.controller.set_window_focused(focused);
        self.controller.tick_clipboard_pull_on_focus(focused);

        let snap = self.controller.snapshot();
        if ui.input(|input| input.viewport().close_requested())
            && !self.closing_to_background
            && !self.controller.should_quit()
            && !self.controller.is_closing_for_transfer()
        {
            if snap.config.close_action == CloseAction::Ask {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            self.apply_close_action(ui.ctx(), snap.config.close_action);
        }
        if self.ask_close {
            egui::Modal::new(egui::Id::unique("close_action_dialog")).show(ui.ctx(), |ui| {
                ui.heading("What should the close button do?");
                ui.label("Your choice is saved in Settings → Close button.");
                if let Some(error) = &self.close_error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                for action in CloseAction::CHOICES {
                    if ui.button(action.label()).clicked() {
                        self.save_close_action(action);
                        if self.close_error.is_none() {
                            self.ask_close = false;
                            self.apply_close_action(ui.ctx(), action);
                        }
                    }
                }
                if ui.button(&snap.ui.cancel).clicked() {
                    self.close_error = None;
                    self.ask_close = false;
                }
            });
        }
        if snap.source_rev != self.last_source_rev {
            self.source_draft.clone_from(snap.source.as_ref());
            self.last_source_rev = snap.source_rev;
        }
        #[cfg(not(target_os = "linux"))]
        if self.controller.take_window_activation() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.settings(ui, &snap);
            });
        });

        if snap.connected && snap.ui_translating.is_none() {
            egui::Panel::bottom("action_bar")
                .frame(
                    Frame::new()
                        .fill(ui.visuals().panel_fill)
                        .inner_margin(egui::Margin::symmetric(20, 10)),
                )
                .show(ui, |ui| {
                    self.action_bar(ui, &snap);
                });
        }

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(egui::Margin::symmetric(20, 8)),
            )
            .show(ui, |ui| {
                let height = ui.available_height();
                if let Some(target_name) = &snap.ui_translating {
                    ui.label(format!("{} ({target_name})", snap.ui.translating_ui));
                    return;
                }

                ScrollArea::vertical().id_salt("page").show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if !snap.connected {
                        self.sign_in(ui, &snap);
                    } else {
                        ui.set_max_height(height);
                        self.workspace(ui, &snap);
                    }
                });
            });
    }
}

fn window_viewport() -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title("DeepL Basic")
        .with_inner_size([700.0, 440.0])
        .with_min_inner_size([340.0, 380.0])
        .with_app_id("deepl-basic")
        .with_icon(Arc::new(logo::window_icon()))
}

#[cfg(not(target_os = "linux"))]
impl eframe::App for DeepLApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        input.max_texture_side = Some(input.max_texture_side.unwrap_or(4096).min(4096));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.ui(ui);
    }
}

#[cfg(target_os = "linux")]
use linux_window::run_window;

#[cfg(not(target_os = "linux"))]
fn run_window(controller: Arc<AppController>) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: window_viewport(),
        dithering: false,
        ..Default::default()
    };
    eframe::run_native(
        "DeepL Basic",
        options,
        Box::new(move |cc| {
            use raw_window_handle::HasDisplayHandle as _;
            controller.on_window_opened(&cc.egui_ctx, cc.display_handle().ok());
            Ok(Box::new(DeepLApp::new(controller)))
        }),
    )
}

fn main() -> anyhow::Result<()> {
    let cmd = ipc::InstanceCommand::from_args();
    if ipc::notify_existing_instance(cmd) {
        return Ok(());
    }

    let start_background =
        std::env::args().any(|a| matches!(a.as_str(), "--background" | "--minimized"));
    let controller = AppController::new()?;
    if cmd == ipc::InstanceCommand::Translate {
        controller.trigger_explicit_capture();
    }

    let mut show_next = !start_background;
    loop {
        if controller.should_quit() {
            break;
        }
        if show_next {
            if let Err(err) = run_window(Arc::clone(&controller)) {
                eprintln!("Could not run the DeepL Basic window: {err}");
            }
            controller.on_window_closed();
            controller.run_pending_paste_if_any();
            if controller.should_quit() {
                break;
            }
        }
        show_next = true;
        if !controller.wait_for_wakeup() {
            break;
        }
    }

    controller.shutdown();
    Ok(())
}
