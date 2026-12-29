//! The overlay window.
use crate::markdown;
use crate::store::{Chat, Message, Role};
use crate::reply::{self, Answer};
use crate::watch::{Ask, LARGE_FOR, Notice, SENT_FOR};
use crate::{App, Mode, chat_window, claude, update, win};
use eframe::egui::{self, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Key, Layout, Modifiers, RichText, Sense, vec2};
use std::sync::Arc;

// The same colours as in assets/logo.py: amber asks, mint is done.
const ACCENT: Color32 = Color32::from_rgb(74, 222, 156);
const TEXT: Color32 = Color32::from_rgb(242, 244, 248);
const MUTED: Color32 = Color32::from_rgb(143, 155, 179);
const WARN: Color32 = Color32::from_rgb(255, 181, 71);
const NIGHT: Color32 = Color32::from_rgb(15, 20, 32);
const PANEL: Color32 = Color32::from_rgb(24, 31, 47);
const BUTTON: Color32 = Color32::from_rgb(52, 63, 88);
const MODELS: [(&str, &str); 3] = [("haiku", "Haiku (fastest)"), ("sonnet", "Sonnet (default)"), ("opus", "Opus (most thorough)")];

pub fn setup(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let defaults = fonts.families[&FontFamily::Proportional].clone();
    let mut add = |name: &str, file: &str, family: FontFamily| {
        let mut list = defaults.clone();
        if let Ok(bytes) = std::fs::read(format!("C:\\Windows\\Fonts\\{file}")) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            list.insert(0, name.into());
        }
        fonts.families.insert(family, list);
    };
    add("segoe", "segoeui.ttf", FontFamily::Proportional);
    add("segoe-bold", "segoeuib.ttf", markdown::bold_family());
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.visuals.override_text_color = Some(TEXT);
        s.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.5);
        s.visuals.extreme_bg_color = PANEL;
        s.visuals.window_fill = PANEL;
        s.visuals.widgets.inactive.weak_bg_fill = BUTTON;
        s.visuals.widgets.hovered.weak_bg_fill = BUTTON.gamma_multiply(1.4);
        s.spacing.item_spacing = vec2(8.0, 6.0);
    });
}

pub struct Overlay {
    app: Arc<App>,
    input: String,
    settings: bool,
    hotkey_edit: String,
    quick_edit: String,
    autostart: bool,
    click_through: bool,
    hidden_frames: u8,
    open_at_start: bool,
    preview: Option<egui::TextureHandle>,
    /// Unsent answers by session.
    drafts: std::collections::HashMap<String, String>,
}

impl Overlay {
    pub fn new(app: Arc<App>, open_at_start: bool) -> Self {
        let (hotkey_edit, quick_edit) = {
            let s = app.state.lock().unwrap();
            (s.cfg.hotkey.clone(), s.cfg.quick_hotkey.clone())
        };
        Self {
            app,
            input: String::new(),
            settings: false,
            hotkey_edit,
            quick_edit,
            autostart: win::autostart(),
            click_through: false,
            hidden_frames: 0,
            open_at_start,
            preview: None,
            drafts: Default::default(),
        }
    }

    fn send(&mut self) {
        let text = self.input.trim().to_string();
        let (shot, context) = {
            let mut s = self.app.state.lock().unwrap();
            if s.busy || (text.is_empty() && s.shot.is_none()) {
                return;
            }
            let mut context = format!("Time: {}", win::date_time());
            if let Some(game) = &s.game {
                // The title comes from another program, so it must not be able to close the block.
                context += &format!("; foreground: {}", game.replace(['<', '>'], " "));
            }
            (s.shot.take(), context)
        };
        self.input.clear();
        self.preview = None;
        let text = if text.is_empty() { "What do you see in the screenshot, and what would help me here?".into() } else { text };
        claude::send(&self.app, text, context, shot.map(|s| s.jpeg));
    }

    fn take_screenshot(&self) {
        let app = self.app.clone();
        std::thread::spawn(move || {
            let shot = win::screenshot(&app);
            let mut s = app.state.lock().unwrap();
            match shot {
                Ok(shot) => s.shot = Some(shot),
                Err(e) => s.notice = Some(e),
            }
            s.focus_input = true;
            drop(s);
            app.repaint();
        });
    }

    fn new_chat(&mut self) {
        claude::stop(&self.app);
        let mut s = self.app.state.lock().unwrap();
        s.chat = Chat::default();
        s.new_session = None;
        s.focus_input = true;
        drop(s);
        claude::warm(&self.app);
    }

    fn leave(&self, ctx: &egui::Context, mode: Mode) {
        self.remember_window(ctx);
        win::close(&self.app, mode);
    }

    fn remember_window(&self, ctx: &egui::Context) {
        let (outer, inner) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
        if let (Some(o), Some(i)) = (outer, inner) {
            let mut s = self.app.state.lock().unwrap();
            let (pos, size) = (Some([o.min.x, o.min.y]), [i.width(), i.height()]);
            if s.cfg.pos != pos || s.cfg.size != size {
                s.cfg.pos = pos;
                s.cfg.size = size;
                s.cfg.save();
            }
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let height = 26.0;
        let bar = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height));
        // Registered before the buttons, so they stay clickable on top of it.
        if ui.interact(bar, ui.scope_id().with("move"), Sense::click_and_drag()).drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        let (game, busy) = {
            let s = self.app.state.lock().unwrap();
            (s.game.clone(), s.busy)
        };
        ui.allocate_ui_with_layout(vec2(ui.available_width(), height), Layout::right_to_left(Align::Center), |ui| {
            if cross(ui).on_hover_text("Close").clicked() {
                self.leave(ui.ctx(), Mode::Hidden);
            }
            if ui.selectable_label(self.settings, "Options").clicked() {
                self.settings = !self.settings;
            }
            if ui.button("New chat").clicked() {
                self.new_chat();
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.style_mut().interaction.selectable_labels = false;
                face(ui, 20.0, if busy { WARN } else { ACCENT });
                ui.label(RichText::new("Quick question").family(markdown::bold_family()).size(15.0));
                if let Some(game) = game {
                    ui.add(egui::Label::new(RichText::new(game).color(MUTED).size(12.0)).truncate())
                        .on_hover_text("Claude gets this window title as context");
                }
            });
        });
    }

    fn options(&mut self, ui: &mut egui::Ui) {
        let mut s = self.app.state.lock().unwrap();
        let mut save = false;
        let mut restart = false;
        ui.horizontal(|ui| {
            ui.label("Model");
            let label = MODELS.iter().find(|m| m.0 == s.cfg.model).map_or(s.cfg.model.clone(), |m| m.1.into());
            egui::ComboBox::from_id_salt("model").selected_text(label).width(190.0).show_ui(ui, |ui| {
                for (id, name) in MODELS {
                    if ui.selectable_label(s.cfg.model == id, name).clicked() && s.cfg.model != id {
                        s.cfg.model = id.into();
                        restart = true;
                    }
                }
            });
        });
        let mut apply = false;
        ui.horizontal(|ui| {
            ui.label("Hotkeys: chat");
            ui.add(egui::TextEdit::singleline(&mut self.hotkey_edit).desired_width(85.0));
            ui.label("Quick question");
            ui.add(egui::TextEdit::singleline(&mut self.quick_edit).desired_width(85.0));
            apply = ui.button("OK").clicked();
        });
        if apply {
            s.cfg.hotkey = self.hotkey_edit.trim().to_string();
            s.cfg.quick_hotkey = self.quick_edit.trim().to_string();
            save = true;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = 65.0;
            ui.label("Opacity: chat");
            save |= ui.add(egui::Slider::new(&mut s.cfg.chat_opacity, 0.25..=1.0).show_value(false)).drag_stopped();
            ui.label("here");
            save |= ui.add(egui::Slider::new(&mut s.cfg.opacity, 0.3..=1.0).show_value(false)).drag_stopped();
            ui.label("Font size");
            save |= ui.add(egui::Slider::new(&mut s.cfg.font_size, 12.0..=24.0).step_by(1.0).show_value(false)).drag_stopped();
        });
        let busy = s.busy;
        if save || restart {
            s.cfg.save();
        }
        drop(s);
        if apply {
            win::reregister(&self.app);
        }
        if restart {
            // The running process keeps its model; the next question resumes the chat with the new one.
            if busy {
                claude::stop(&self.app);
            } else {
                claude::shutdown(&self.app);
            }
        }
        ui.horizontal(|ui| {
            if ui.checkbox(&mut self.autostart, "Start with Windows").changed() {
                win::set_autostart(self.autostart);
                self.autostart = win::autostart();
            }
            let mut sound = self.app.state.lock().unwrap().cfg.notify_sound;
            if ui.checkbox(&mut sound, "Sound").on_hover_text("Sound when Claude is done or asks something").changed() {
                let mut s = self.app.state.lock().unwrap();
                s.cfg.notify_sound = sound;
                s.cfg.save();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Quit").clicked() {
                    self.remember_window(ui.ctx());
                    self.app.updates.quit.store(true, std::sync::atomic::Ordering::Relaxed);
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        ui.horizontal(|ui| {
            let (label, hint) = if self.app.updates.installed {
                ("Update automatically", "Asks GitHub for new versions every few hours. They are installed when you quit or at the next start with Windows, never while you play")
            } else {
                ("Tell me about new versions", "Asks GitHub every few hours. The portable version is updated by hand")
            };
            let mut auto = self.app.state.lock().unwrap().cfg.auto_update;
            if ui.checkbox(&mut auto, label).on_hover_text(hint).changed() {
                let mut s = self.app.state.lock().unwrap();
                s.cfg.auto_update = auto;
                s.cfg.save();
                drop(s);
                if auto {
                    update::check(&self.app);
                }
            }
            let busy = self.app.updates.view().busy;
            if ui.add_enabled(!busy, egui::Button::new("Check for updates")).clicked() {
                update::check(&self.app);
            }
        });
        if let Some(m) = self.app.updates.view().message {
            ui.add(egui::Label::new(RichText::new(m).color(MUTED).size(13.0)).wrap());
        }
        ui.separator();
    }

    /// Only in the window that the user opened, never as a card over the game.
    fn new_version(&mut self, ui: &mut egui::Ui) {
        let v = self.app.updates.view();
        let Some(found) = v.found else { return };
        let auto = self.app.state.lock().unwrap().cfg.auto_update;
        let version = update::name(found.version);
        let text = if v.failed {
            format!("Version {version} could not be installed automatically.")
        } else if v.ready && auto {
            format!("Version {version} will be installed when you quit or at the next start with Windows.")
        } else {
            format!("Version {version} is available.")
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(text).color(ACCENT).size(13.0));
            if self.app.updates.installed && found.setup.is_some() {
                let button = egui::Button::new(RichText::new("Update now").size(13.0));
                if ui.add_enabled(!v.busy, button).on_hover_text("Ends the program, installs the update and starts it again hidden").clicked() {
                    self.remember_window(ui.ctx());
                    update::now(&self.app);
                }
            }
            ui.hyperlink_to(RichText::new("Download page").size(13.0).color(markdown::LINK), update::PAGE).on_hover_text(update::PAGE);
        });
        // With closed options, their line about the progress is not visible.
        if !self.settings && let Some(m) = v.message {
            ui.add(egui::Label::new(RichText::new(m).color(MUTED).size(13.0)).wrap());
        }
    }

    fn input_row(&mut self, ui: &mut egui::Ui) {
        let (busy, focus, size, has_shot) = {
            let mut s = self.app.state.lock().unwrap();
            if self.preview.is_none()
                && let Some(shot) = &s.shot
            {
                let p = &shot.preview;
                let image = egui::ColorImage::from_rgb([p.width() as usize, p.height() as usize], p.as_raw());
                self.preview = Some(ui.ctx().load_texture("preview", image, egui::TextureOptions::LINEAR));
            }
            (s.busy, std::mem::take(&mut s.focus_input), s.cfg.font_size, s.shot.is_some())
        };
        if has_shot && let Some(t) = &self.preview {
            let mut remove = false;
            ui.horizontal(|ui| {
                ui.add(egui::Image::new(t).max_height(64.0).corner_radius(4.0));
                remove = ui.button("Remove").clicked();
            });
            if remove {
                self.app.state.lock().unwrap().shot = None;
                self.preview = None;
            }
        }
        // Taken before the text field sees it; Shift+Enter still makes a new line.
        let enter = !self.settings_focused(ui) && ui.input_mut(|i| !i.modifiers.shift && i.consume_key(Modifiers::NONE, Key::Enter));
        let edit = egui::TextEdit::multiline(&mut self.input)
            .id_salt("question")
            .hint_text("Ask Claude ...")
            .font(egui::FontId::proportional(size))
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .margin(vec2(8.0, 6.0));
        let response = egui::ScrollArea::vertical().id_salt("question-scroll").max_height(110.0).show(ui, |ui| ui.add(edit)).inner;
        if focus {
            response.request_focus();
        }
        ui.horizontal(|ui| {
            if ui.button("Screenshot").on_hover_text("Attach a picture of the game to the question").clicked() {
                self.take_screenshot();
            }
            ui.label(RichText::new("Esc: back to the game").color(MUTED).size(12.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if busy {
                    if ui.button("Stop").clicked() {
                        claude::stop(&self.app);
                    }
                } else {
                    let button = egui::Button::new(RichText::new("Send").color(NIGHT)).fill(ACCENT);
                    if ui.add(button).clicked() || enter {
                        self.send();
                        response.request_focus();
                    }
                }
            });
        });
    }

    fn settings_focused(&self, ui: &egui::Ui) -> bool {
        // With open options, Enter belongs to the hotkey field unless the question has the focus.
        self.settings && self.input.trim().is_empty() && ui.ctx().memory(|m| m.focused().is_some())
    }

    fn active(&mut self, ui: &mut egui::Ui) {
        self.header(ui);
        if self.settings {
            self.options(ui);
        }
        self.new_version(ui);
        let (messages, busy, answering, status, size, notes) = {
            let s = self.app.state.lock().unwrap();
            let notes: Vec<String> = s.hotkey_error.iter().chain(&s.notice).cloned().collect();
            (s.chat.messages.clone(), s.busy, s.answering, s.status.clone(), s.cfg.font_size, notes)
        };
        for n in notes {
            if ui.add(egui::Label::new(RichText::new(n).color(WARN).size(13.0)).sense(Sense::click())).clicked() {
                self.app.state.lock().unwrap().notice = None;
            }
        }
        egui::Panel::bottom("input")
            .frame(egui::Frame::new().inner_margin(egui::Margin { top: 6, ..Default::default() }))
            .show_separator_line(false)
            .show(ui, |ui| self.input_row(ui));
        egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            if messages.is_empty() {
                let (chat, quick) = {
                    let s = self.app.state.lock().unwrap();
                    (s.cfg.hotkey.clone(), s.cfg.quick_hotkey.clone())
                };
                ui.add_space(12.0);
                ui.label(RichText::new(format!(
                    "Your Claude chat over the game\n{chat}  show, then switch between chat and game\nShift+{chat}  hide, or click the × next to it\n\nQuick question in this window\n{quick}  open and close\nShift+{quick}  with a screenshot\nEsc  back to the game, the answer stays visible"
                )).color(MUTED).size(size));
            }
            for (i, m) in messages.iter().enumerate() {
                ui.push_id(i, |ui| message(ui, m, size, true));
            }
            if busy && !(answering && status == "is writing") {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                    ui.label(RichText::new(status).color(MUTED).size(13.0));
                });
            }
        });
        grip(ui);
    }

    /// Only the last answer. It cannot be scrolled, so it starts at its beginning.
    fn reading(&mut self, ui: &mut egui::Ui) {
        let (last, busy, answering, status, size, hotkey) = {
            let s = self.app.state.lock().unwrap();
            let last = s.chat.messages.last().filter(|m| m.role != Role::User).cloned();
            (last, s.busy, s.answering, s.status.clone(), s.cfg.font_size, s.cfg.quick_hotkey.clone())
        };
        let max = ui.available_height() - 24.0;
        egui::ScrollArea::vertical().max_height(max).show(ui, |ui| {
            if let Some(m) = last {
                message(ui, &m, size, false);
            }
        });
        let hint = if busy && !(answering && status == "is writing") { format!("Claude {status} ...") } else { format!("{hotkey}: reply") };
        ui.label(RichText::new(hint).color(MUTED).size(12.0));
    }

    /// Card about a chat of the Claude app that is done or waits for an answer.
    fn card(&mut self, ui: &mut egui::Ui, n: &Notice, hotkey: &str) {
        let fade = n.sent.as_ref().map_or(1.0, |(at, _)| {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
            ((SENT_FOR.as_secs_f32() - 0.8 - at.elapsed().as_secs_f32()) / 1.0).clamp(0.0, 1.0)
        });
        ui.set_opacity(fade);
        let draft = self.drafts.get(&n.session).is_some_and(|d| !d.is_empty());
        let focused = ui.input(|i| i.focused);
        let large = focused || draft || n.error.is_some() || n.since.elapsed() < LARGE_FOR;
        let (color, state) = match (&n.sent, &n.ask) {
            (Some(_), _) => (ACCENT, "Sent"),
            (_, Ask::Done) => (ACCENT, "Claude is done"),
            _ => (WARN, "Claude has a question"),
        };
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(15, 20, 32, 232))
            .corner_radius(10.0)
            .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.7)))
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    face(ui, 20.0, color);
                    ui.label(RichText::new(state).family(markdown::bold_family()).size(14.0).color(color));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(hotkey).color(MUTED).size(12.0));
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(&n.title).color(MUTED).size(13.0)).truncate());
                        });
                    });
                });
                if let Some((_, answer)) = &n.sent {
                    self.drafts.remove(&n.session);
                    ui.add(egui::Label::new(RichText::new(format!("You: {answer}")).size(14.0)).wrap());
                } else if large {
                    if !n.text.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&n.text).size(14.0)).wrap());
                    }
                    if n.can_answer() {
                        self.answer_line(ui, n);
                    }
                }
            });
    }

    /// Suggested answers and one line to type, like the chat of a game.
    fn answer_line(&mut self, ui: &mut egui::Ui, n: &Notice) {
        let (sending, focus) = {
            let mut s = self.app.state.lock().unwrap();
            (s.sending, std::mem::take(&mut s.focus_input))
        };
        let options: &[String] = match &n.ask {
            Ask::Question(o) | Ask::Message(o) => o,
            _ => &[],
        };
        let mut answer = None;
        ui.add_enabled_ui(!sending, |ui| {
            if !options.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for (i, o) in options.iter().enumerate() {
                        if ui.button(RichText::new(format!("{}  {o}", i + 1)).size(13.0)).clicked() {
                            answer = Some(Answer::Choice(i, o.clone()));
                        }
                    }
                });
            }
            let draft = self.drafts.entry(n.session.clone()).or_default();
            let hint = if options.is_empty() { "Reply here, Enter sends" } else { "Reply here or type a number, Enter sends" };
            let line = ui.add(
                egui::TextEdit::singleline(draft)
                    .id_salt(("answer", &n.session))
                    .hint_text(hint)
                    .font(egui::FontId::proportional(14.0))
                    .margin(vec2(8.0, 5.0))
                    .desired_width(f32::INFINITY),
            );
            if focus {
                line.request_focus();
            }
            if line.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                answer = typed(draft, options);
            }
        });
        if sending {
            ui.label(RichText::new("sending ...").color(MUTED).size(12.0));
        } else if let Some(e) = &n.error {
            ui.add(egui::Label::new(RichText::new(e).color(WARN).size(12.0)).wrap());
        }
        if let Some(a) = answer {
            reply::send(&self.app, n.clone(), a);
        }
    }
}

/// A number picks the offered answer, anything else is sent as it is.
fn typed(draft: &str, options: &[String]) -> Option<Answer> {
    let text = draft.trim();
    if let Ok(number) = text.parse::<usize>()
        && let Some(o) = number.checked_sub(1).and_then(|i| options.get(i))
    {
        return Some(Answer::Choice(number - 1, o.clone()));
    }
    (!text.is_empty()).then(|| Answer::Text(text.to_string()))
}

impl eframe::App for Overlay {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.open_at_start {
            self.open_at_start = false;
            place_top_right(&ctx, &self.app);
            let app = self.app.clone();
            std::thread::spawn(move || win::open(&app, false));
        }
        let (mode, opacity, has_messages) = {
            let s = self.app.state.lock().unwrap();
            (s.mode, s.cfg.opacity, s.busy || !s.chat.messages.is_empty())
        };
        // Window flags stay untouched while hidden: setting them would show the window again.
        if mode == Mode::Hidden {
            // One empty frame has to reach the screen first. This also covers the start,
            // where eframe always shows the window.
            match self.hidden_frames {
                0 | 1 => ctx.request_repaint(),
                2 => win::hide_painted(&self.app),
                _ => {}
            }
            self.hidden_frames = (self.hidden_frames + 1).min(3);
            return;
        }
        self.hidden_frames = 0;
        let click_through = mode == Mode::Reading;
        if click_through != self.click_through {
            self.click_through = click_through;
            ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(click_through));
        }
        if mode == Mode::Active && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.leave(&ctx, if has_messages { Mode::Reading } else { Mode::Hidden });
            return;
        }
        let (notices, hotkey) = {
            let s = self.app.state.lock().unwrap();
            (s.notices.clone(), s.cfg.hotkey.clone())
        };
        if mode == Mode::Notice {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                let app = self.app.clone();
                std::thread::spawn(move || chat_window::back_to_game(&app));
            }
            for n in &notices {
                self.card(ui, n, &hotkey);
            }
            let height = ui.min_rect().height().max(40.0) * ctx.pixels_per_point();
            win::set_height(&self.app, height.ceil() as i32);
            return;
        }
        let alpha = if mode == Mode::Reading { opacity * 0.8 } else { opacity };
        let frame = egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(15, 20, 32, (alpha * 255.0) as u8))
            .corner_radius(CornerRadius::same(12))
            .stroke(egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.45)))
            .inner_margin(12.0);
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            match mode {
                Mode::Reading => self.reading(ui),
                _ => {
                    ui.set_height(ui.available_height());
                    self.active(ui);
                }
            }
        });
    }
}

/// Default place on the first start: top right, below the usual window buttons.
fn place_top_right(ctx: &egui::Context, app: &App) {
    let s = app.state.lock().unwrap();
    if s.cfg.pos.is_none()
        && let Some(monitor) = ctx.input(|i| i.viewport().monitor_size)
    {
        let x = monitor.x - s.cfg.size[0] - 24.0;
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, 60.0)));
    }
}

/// The logo: a speech bubble with two carets as eyes, in the colour of the state.
fn face(ui: &mut egui::Ui, width: f32, color: Color32) {
    let f = width / 44.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, 42.0 * f), Sense::hover());
    let p = |x: f32, y: f32| rect.min + vec2(x, y) * f;
    let paint = ui.painter();
    paint.rect_filled(egui::Rect::from_min_max(p(0.0, 0.0), p(44.0, 32.0)), 11.0 * f, color);
    paint.add(egui::Shape::convex_polygon(vec![p(9.0, 28.0), p(23.0, 30.0), p(9.0, 42.0)], color, egui::Stroke::NONE));
    for x in [13.5, 30.5] {
        let eye = vec![p(x - 5.5, 20.5), p(x, 12.5), p(x + 5.5, 20.5)];
        paint.add(egui::Shape::line(eye, egui::Stroke::new(5.0 * f, NIGHT)));
    }
}

fn message(ui: &mut egui::Ui, m: &Message, size: f32, interactive: bool) {
    match m.role {
        Role::User => {
            egui::Frame::new().fill(Color32::from_rgba_unmultiplied(255, 255, 255, 18)).corner_radius(8.0).inner_margin(8.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if m.screenshot {
                    ui.label(RichText::new("with screenshot").color(MUTED).size(11.0));
                }
                ui.add(egui::Label::new(RichText::new(&m.text).size(size)).wrap());
            });
        }
        Role::Claude => {
            ui.add(egui::Label::new(markdown::layout(&m.text, size, TEXT, ui.available_width())).wrap());
            if interactive {
                ui.horizontal_wrapped(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Copy").color(MUTED).size(11.0)).frame(false)).clicked() {
                        ui.ctx().copy_text(m.text.clone());
                    }
                    for (label, url) in markdown::links(&m.text).into_iter().take(4) {
                        let short: String = label.chars().take(28).collect();
                        ui.hyperlink_to(RichText::new(short).size(11.0).color(markdown::LINK), &url).on_hover_text(&url);
                    }
                });
            }
        }
        Role::Note => {
            ui.add(egui::Label::new(RichText::new(&m.text).color(WARN).size(size * 0.9)).wrap());
        }
    }
    ui.add_space(4.0);
}

/// Close button, drawn by hand because the fonts have no matching sign.
fn cross(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let color = if response.hovered() { TEXT } else { MUTED };
    let c = rect.center();
    for d in [vec2(5.0, 5.0), vec2(5.0, -5.0)] {
        ui.painter().line_segment([c - d, c + d], egui::Stroke::new(1.6, color));
    }
    response
}

/// Corner at the bottom right for resizing the frameless window.
fn grip(ui: &mut egui::Ui) {
    let corner = ui.ctx().content_rect().max;
    let rect = egui::Rect::from_min_max(corner - vec2(16.0, 16.0), corner);
    let response = ui.interact(rect, ui.scope_id().with("grip"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeNwSe);
    for o in [5.0, 9.0] {
        let p = corner - vec2(4.0, 4.0);
        ui.painter().line_segment([p - vec2(o, 0.0), p - vec2(0.0, o)], egui::Stroke::new(1.0, MUTED));
    }
    if response.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::BeginResize(egui::ResizeDirection::SouthEast));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, pos2};

    /// Draws one frame without a window.
    fn frame(o: &mut Overlay, ctx: &egui::Context, events: Vec<Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(460.0, 560.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            if o.settings {
                o.header(ui);
                o.options(ui);
            } else {
                o.active(ui);
            }
        });
        output.textures_delta.clear();
    }

    fn click(o: &mut Overlay, ctx: &egui::Context, pos: Pos2) {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(o, ctx, vec![Event::PointerMoved(pos)]);
        frame(o, ctx, vec![button(true)]);
        frame(o, ctx, vec![button(false)]);
        frame(o, ctx, vec![]);
    }

    #[test]
    fn numbers_pick_an_answer() {
        let o = ["Yes".to_string(), "No".to_string()];
        assert_eq!(typed(" 2 ", &o), Some(Answer::Choice(1, "No".into())));
        assert_eq!(typed("3", &o), Some(Answer::Text("3".into())));
        assert_eq!(typed("0", &o), Some(Answer::Text("0".into())));
        assert_eq!(typed("2 of them", &o), Some(Answer::Text("2 of them".into())));
        assert_eq!(typed("  ", &o), None);
    }

    #[test]
    fn new_version_only_with_a_button_if_installed() {
        let texts = |installed: bool, view: update::View| {
            let mut app = App::new(Default::default(), Chat::default());
            app.updates.installed = installed;
            app.updates.show(view);
            let ctx = egui::Context::default();
            setup(&ctx);
            let mut o = Overlay::new(Arc::new(app), false);
            let mut output = ctx.run_ui(Default::default(), |ui| o.active(ui));
            output.textures_delta.clear();
            let text = |s: &egui::epaint::ClippedShape| match &s.shape {
                egui::Shape::Text(t) => t.galley.text().to_string(),
                _ => String::new(),
            };
            output.shapes.iter().map(text).collect::<Vec<_>>().join("|")
        };
        assert!(!texts(true, Default::default()).contains("Download page"));
        let setup = Some(("https://github.com/x".to_string(), "0".repeat(64)));
        let view = update::View { found: Some(update::Found { version: [9, 1, 0], setup }), ..Default::default() };
        let t = texts(true, view.clone());
        assert!(t.contains("Version 9.1.0 is available") && t.contains("Update now"), "{t}");
        let t = texts(false, view);
        assert!(t.contains("Version 9.1.0 is available") && t.contains("Download page") && !t.contains("Update now"), "{t}");
    }

    #[test]
    fn options_open_and_close() {
        let app = Arc::new(App::new(Default::default(), Chat::default()));
        app.state.lock().unwrap().mode = Mode::Active;
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut o = Overlay::new(app, false);
        frame(&mut o, &ctx, vec![]);
        let options = pos2(372.0, 16.0);
        click(&mut o, &ctx, options);
        assert!(o.settings);
        click(&mut o, &ctx, options);
        assert!(!o.settings);
    }
}
