//! Draws the studio with egui: the main screen (chat column left, game view right), focus
//! mode, change cards, the working card, problems and the history list.
//!
//! The UI only reads [`Studio`] and edits its plain fields (input text, tab, theme, camera).
//! Anything that needs the host (operations, the agent) comes back as an [`Action`] list and
//! is applied by the caller after the frame, so this file never holds the host.

use crate::diff::Row;
use crate::studio::{Card, CardState, Check, Item, Screen, Studio, Tab};
use crate::theme::{
    self, R_CARD, R_CONTROL, S1, S2, S3, S4, T_BODY, T_HEAD, T_LEAD, T_SMALL, T_TITLE, Tokens,
};
use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, TextureId, Ui, pos2, vec2,
};

/// Something the person asked for that needs the host.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Send(String),
    Keep(u32),
    Undo(u32),
    Fix(String),
    Stop,
    Check,
}

/// What one frame of UI produced.
pub struct Frame0 {
    pub actions: Vec<Action>,
    /// Where the game picture goes, in points (empty when no game view is shown).
    pub game_rect: Rect,
    /// The pointer is over the game view and no text field has the keyboard.
    pub game_keys: bool,
}

impl Default for Frame0 {
    fn default() -> Self {
        Self {
            actions: Vec::new(),
            game_rect: Rect::NOTHING,
            game_keys: false,
        }
    }
}

/// Draws the whole window. `game` is the texture holding the last game frame.
pub fn draw(ui: &mut Ui, s: &mut Studio, game: Option<TextureId>, agent: &str) -> Frame0 {
    let t = *theme::tokens(s.dark);
    let mut out = Frame0::default();
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) && s.screen == Screen::Focus {
        s.screen = Screen::Main;
    }
    match s.screen {
        Screen::Main => main_screen(ui, s, game, agent, &t, &mut out),
        Screen::Focus => focus_screen(ui, s, game, &t, &mut out),
    }
    out.game_keys = out.game_keys && !ui.ctx().egui_wants_keyboard_input();
    out
}

fn main_screen(
    ui: &mut Ui,
    s: &mut Studio,
    game: Option<TextureId>,
    agent: &str,
    t: &Tokens,
    out: &mut Frame0,
) {
    let w = ui.available_width();
    let chat_w = (w * 0.3).clamp(340.0, 440.0);
    egui::Panel::left("chat")
        .exact_size(chat_w)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE.fill(t.panel).inner_margin(Margin::same(S3 as i8)))
        .show(ui, |ui| chat_column(ui, s, agent, t, out));
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(t.bg).inner_margin(Margin::same(S3 as i8)))
        .show(ui, |ui| {
            // Header: title and window-level controls.
            ui.horizontal(|ui| {
                ui.label(rich("Marionette", theme::bold(T_TITLE), t.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let theme_icon = if s.dark { Icon::Sun } else { Icon::Moon };
                    let tip = if s.dark { "Light theme" } else { "Dark theme" };
                    if icon_button(ui, theme_icon, tip, t).clicked() {
                        s.dark = !s.dark;
                    }
                    if icon_button(ui, Icon::Expand, "Focus mode: game view only", t).clicked() {
                        s.screen = Screen::Focus;
                    }
                    let (icon, tip) = if s.editor.playing { (Icon::Pause, "Pause") } else { (Icon::Play, "Play") };
                    if icon_button(ui, icon, tip, t).clicked() {
                        s.editor.toggle_play();
                    }
                });
            });
            ui.add_space(S2);
            tabs(ui, &mut s.tab, t);
            ui.add_space(S2);
            match s.tab {
                Tab::Scene => game_view(ui, s, game, t, out, true),
                Tab::Assets => empty_state(
                    ui,
                    t,
                    "No asset browser yet",
                    "Ask in the chat for a model, a sound or a texture. The AI looks in your project, your own library and the free asset pool, and only then makes a new one.",
                ),
                Tab::Tests => tests_tab(ui, s, t, out),
                Tab::Settings => settings_tab(ui, s, agent, t),
            }
        });
}

fn focus_screen(ui: &mut Ui, s: &mut Studio, game: Option<TextureId>, t: &Tokens, out: &mut Frame0) {
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(t.bg).inner_margin(Margin::same(S3 as i8)))
        .show(ui, |ui| {
            let full = ui.available_rect_before_wrap();
            // Top bar: play controls, title, way back to the chat.
            let bar = Rect::from_min_size(full.min, vec2(full.width(), 40.0));
            let mut bar_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(bar)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            if pill(
                &mut bar_ui,
                "Play",
                Kind::Toggle(s.editor.playing),
                Some(Icon::Play),
                t,
            )
            .clicked()
            {
                s.editor.playing = true;
            }
            if pill(
                &mut bar_ui,
                "Pause",
                Kind::Toggle(!s.editor.playing),
                Some(Icon::Pause),
                t,
            )
            .clicked()
            {
                s.editor.playing = false;
            }
            bar_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pill(ui, "Show chat", Kind::Secondary, None, t).clicked() {
                    s.screen = Screen::Main;
                }
            });
            let title = ui
                .painter()
                .layout_no_wrap("Marionette".into(), theme::bold(T_HEAD), t.text);
            ui.painter()
                .galley(bar.center() - title.size() / 2.0, title, t.text);

            // Bottom: what is happening, suggestions, the one input.
            let input_w = (full.width() - 2.0 * S3).min(720.0);
            let input_h = 48.0;
            let input_rect = Rect::from_center_size(
                pos2(full.center().x, full.max.y - input_h / 2.0),
                vec2(input_w, input_h),
            );
            let chips_y = input_rect.min.y - S2 - 36.0;
            let status_y = chips_y - S1 - 36.0;
            let view = Rect::from_min_max(pos2(full.min.x, bar.max.y + S2), pos2(full.max.x, status_y - S2));
            let mut view_ui = ui.new_child(egui::UiBuilder::new().max_rect(view));
            game_view(&mut view_ui, s, game, t, out, false);

            let status =
                Rect::from_center_size(pos2(full.center().x, status_y + 18.0), vec2(input_w, PILL_H));
            let mut st = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(status)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            focus_status(&mut st, s, t, out);

            let chips_rect =
                Rect::from_center_size(pos2(full.center().x, chips_y + 18.0), vec2(input_w, 36.0));
            if !s.busy() {
                let widths: f32 = s.chips.iter().map(|c| pill_width(ui, c, None) + S1).sum::<f32>() - S1;
                let start = pos2(chips_rect.center().x - widths.max(0.0) / 2.0, chips_rect.min.y);
                let mut cu = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_max(start, chips_rect.max))
                        .layout(Layout::left_to_right(Align::Center)),
                );
                for c in &s.chips {
                    if pill(&mut cu, c, Kind::Chip, None, t).clicked() {
                        out.actions.push(Action::Send(c.clone())); // the chip text becomes the request
                    }
                }
            }
            let mut iu = ui.new_child(egui::UiBuilder::new().max_rect(input_rect));
            input_box(&mut iu, s, "Tell Marionette what to change…", t, out);
        });
}

/// One line above the focus-mode input: the request running, or the newest open change.
fn focus_status(ui: &mut Ui, s: &Studio, t: &Tokens, out: &mut Frame0) {
    if let Some(w) = &s.working {
        ui.add(egui::Spinner::new().size(16.0).color(t.muted));
        let step = w.steps.last().map_or("Reading the scene", String::as_str);
        ui.label(rich(step, theme::body(T_BODY), t.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if pill(ui, "Stop", Kind::Danger, None, t).clicked() {
                out.actions.push(Action::Stop);
            }
        });
        return;
    }
    let Some(card) = s.cards().next().filter(|c| c.state == CardState::Open) else {
        return;
    };
    let summary = card
        .rows
        .first()
        .map(row_text)
        .unwrap_or_else(|| "Changed the scene".into());
    let extra = (card.rows.len() + card.more).saturating_sub(1);
    let summary = if extra > 0 && !card.rows.is_empty() {
        format!("{summary}, and {extra} more")
    } else {
        summary
    };
    check_icon(ui, &card.check, t);
    ui.label(rich(&summary, theme::body(T_BODY), t.text));
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if pill(ui, "Undo", Kind::Secondary, None, t).clicked() {
            out.actions.push(Action::Undo(card.id));
        }
        if pill(ui, "Keep", Kind::Primary, None, t).clicked() {
            out.actions.push(Action::Keep(card.id));
        }
    });
}

fn chat_column(ui: &mut Ui, s: &mut Studio, agent: &str, t: &Tokens, out: &mut Frame0) {
    // Header: who answers, and whether it is busy.
    ui.horizontal(|ui| {
        ui.label(rich(agent, theme::bold(T_HEAD), t.text));
        badge(ui, "Agent", t);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (txt, col) = if s.busy() {
                ("Working", t.accent)
            } else {
                ("Ready", t.muted)
            };
            ui.label(rich(txt, theme::body(T_SMALL), col));
        });
    });
    ui.add_space(S2);
    history(ui, s, t, out);

    let input_h = 48.0;
    let list_h = (ui.available_height() - input_h - S2).max(0.0);
    egui::ScrollArea::vertical()
        .max_height(list_h)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if s.items.is_empty() && !s.busy() {
                ui.label(rich(
                    "Tell me what to change in this scene. I make the change with the engine's operations, run the tests and show you what moved. Nothing stays unless you keep it.",
                    theme::body(T_BODY),
                    t.muted,
                ));
                ui.add_space(S3);
            }
            let open_last = last_open_card(s);
            for item in &s.items {
                match item {
                    Item::User(text) => {
                        ui.add_space(S1);
                        ui.label(rich(text, theme::bold(T_LEAD), t.text));
                        ui.add_space(S1);
                    }
                    Item::Reply(text) => {
                        ui.label(rich(text, theme::body(T_LEAD), t.text));
                        ui.add_space(S2);
                    }
                    Item::Card(c) => {
                        change_card(ui, c, open_last == Some(c.id), t, out);
                        ui.add_space(S3);
                    }
                    Item::Problem { title, detail, fixable } => {
                        problem_card(ui, title, detail, *fixable, t, out);
                        ui.add_space(S3);
                    }
                }
            }
            if let Some(w) = &s.working {
                working_card(ui, w, t, out);
            } else {
                for c in &s.chips {
                    if pill(ui, c, Kind::Chip, None, t).clicked() {
                        out.actions.push(Action::Send(c.clone())); // the chip text becomes the request
                    }
                }
            }
        });
    ui.add_space(S2);
    input_box(ui, s, "Ask for a change…", t, out);
}

fn last_open_card(s: &Studio) -> Option<u32> {
    s.cards().next().map(|c| c.id)
}

/// The change list under the header: stays in view however far the chat scrolls.
fn history(ui: &mut Ui, s: &mut Studio, t: &Tokens, out: &mut Frame0) {
    let n = s.cards().count();
    if n == 0 {
        return;
    }
    let live = s.cards().filter(|c| c.state != CardState::Undone).count();
    let label = format!(
        "History · {n} change{} · {live} in place",
        if n == 1 { "" } else { "s" }
    );
    let r = row_button(ui, &label, s.history_open, t);
    if r.clicked() {
        s.history_open = !s.history_open;
    }
    if s.history_open {
        Frame::NONE
            .fill(t.surface)
            .stroke(Stroke::new(1.0, t.border))
            .corner_radius(CornerRadius::same(R_CONTROL))
            .inner_margin(Margin::symmetric(S2 as i8, S1 as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .id_salt("history")
                    .max_height(200.0)
                    .show(ui, |ui| {
                        let later: Vec<u32> = s
                            .cards()
                            .filter(|c| c.state != CardState::Undone)
                            .map(|c| c.id)
                            .collect();
                        for c in s.cards() {
                            ui.horizontal(|ui| {
                                let done = c.state == CardState::Undone;
                                let col = if done { t.faint } else { t.text };
                                let text = clip(&c.request, 34);
                                ui.label(rich(&text, theme::body(T_SMALL), col));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if done {
                                        ui.label(rich("Undone", theme::body(T_SMALL), t.faint));
                                    } else {
                                        let after = later.iter().filter(|&&id| id > c.id).count();
                                        let tip = match after {
                                            0 => "Undo this change".to_string(),
                                            k => format!("Undo this change and the {k} after it"),
                                        };
                                        if link(ui, "Undo", t).on_hover_text(tip).clicked() {
                                            out.actions.push(Action::Undo(c.id));
                                        }
                                    }
                                });
                            });
                        }
                    });
            });
    }
    ui.add_space(S2);
}

fn row_text(r: &Row) -> String {
    match (r.before.is_empty(), r.after.is_empty()) {
        // A display copy; the row stays in the card.
        (true, _) if r.after == "new" || r.after == "added" => r.label.clone(),
        (_, _) if r.after == "gone" => r.label.clone(),
        _ => format!("{}  {} → {}", r.label, dash(&r.before), dash(&r.after)),
    }
}

fn dash(s: &str) -> &str {
    if s.is_empty() { "–" } else { s }
}

fn change_card(ui: &mut Ui, c: &Card, newest: bool, t: &Tokens, out: &mut Frame0) {
    let undone = c.state == CardState::Undone;
    let fade = if undone { 0.5 } else { 1.0 };
    Frame::NONE
        .fill(t.surface)
        .stroke(Stroke::new(1.0, t.border))
        .corner_radius(CornerRadius::same(R_CARD))
        .inner_margin(Margin::same(S2 as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for r in &c.rows {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = S1;
                    ui.label(rich(&r.label, theme::body(T_BODY), t.text.gamma_multiply(fade)));
                    if !(r.after == "new" || r.after == "gone" || (r.before.is_empty() && r.after == "added"))
                    {
                        ui.label(rich(
                            dash(&r.before),
                            theme::body(T_BODY),
                            t.muted.gamma_multiply(fade),
                        ));
                        ui.label(rich("→", theme::body(T_BODY), t.muted.gamma_multiply(fade)));
                        ui.label(rich(
                            dash(&r.after),
                            theme::bold(T_BODY),
                            t.text.gamma_multiply(fade),
                        ));
                    }
                });
            }
            if c.more > 0 {
                ui.label(rich(
                    &format!("and {} more", c.more),
                    theme::body(T_SMALL),
                    t.muted,
                ));
            }
            ui.add_space(S1);
            let y = ui.cursor().min.y;
            let r = ui.max_rect();
            ui.painter().line_segment(
                [pos2(r.min.x - S2, y), pos2(r.max.x + S2, y)],
                Stroke::new(1.0, t.border),
            );
            ui.add_space(S1 + 4.0);
            ui.horizontal(|ui| {
                check_icon(ui, &c.check, t);
                ui.label(rich(
                    &c.check.words(),
                    theme::body(T_BODY),
                    t.text.gamma_multiply(fade),
                ));
            });
            if let Some(d) = c.check.detail() {
                ui.label(rich(&clip(d, 240), theme::body(T_SMALL), t.muted));
            }
        });
    ui.add_space(S2);
    match c.state {
        CardState::Open => {
            let w = (ui.available_width() - S2) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = S2;
                if c.check.ok() {
                    if pill_sized(ui, "Keep", Kind::Primary, w, t).clicked() {
                        out.actions.push(Action::Keep(c.id));
                    }
                } else if pill_sized(ui, "Fix it", Kind::Primary, w, t).clicked() {
                    let detail = c.check.detail().unwrap_or("the tests fail");
                    out.actions.push(Action::Fix(detail.to_string()));
                }
                if pill_sized(ui, "Undo", Kind::Secondary, w, t).clicked() {
                    out.actions.push(Action::Undo(c.id));
                }
            });
        }
        CardState::Kept => {
            ui.horizontal(|ui| {
                ui.label(rich("Kept", theme::body(T_SMALL), t.muted));
                if newest && link(ui, "Undo", t).clicked() {
                    out.actions.push(Action::Undo(c.id));
                }
            });
        }
        CardState::Undone => {
            ui.label(rich(
                "Undone. The scene is back as it was.",
                theme::body(T_SMALL),
                t.muted,
            ));
        }
    }
}

fn problem_card(ui: &mut Ui, title: &str, detail: &str, fixable: bool, t: &Tokens, out: &mut Frame0) {
    Frame::NONE
        .fill(t.danger_bg)
        .stroke(Stroke::new(1.0, t.danger.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(R_CARD))
        .inner_margin(Margin::same(S2 as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                check_icon(ui, &Check::Broken(String::new()), t);
                ui.label(rich(title, theme::bold(T_BODY), t.text));
            });
            ui.label(rich(&clip(detail, 400), theme::body(T_SMALL), t.muted));
            if fixable {
                ui.add_space(S1);
                if pill(ui, "Fix it", Kind::Primary, None, t).clicked() {
                    out.actions.push(Action::Fix(detail.to_string()));
                }
            }
        });
}

fn working_card(ui: &mut Ui, w: &crate::studio::Working, t: &Tokens, out: &mut Frame0) {
    Frame::NONE
        .fill(t.surface)
        .stroke(Stroke::new(1.0, t.border))
        .corner_radius(CornerRadius::same(R_CARD))
        .inner_margin(Margin::same(S2 as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(rich("Working on it", theme::bold(T_BODY), t.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let secs = w.started.elapsed().as_secs();
                    ui.label(rich(
                        &format!("{}:{:02}", secs / 60, secs % 60),
                        theme::body(T_SMALL),
                        t.muted,
                    ));
                });
            });
            ui.add_space(S1);
            let n = w.steps.len();
            for (i, step) in w.steps.iter().enumerate().skip(n.saturating_sub(8)) {
                ui.horizontal(|ui| {
                    if i + 1 == n {
                        ui.add(egui::Spinner::new().size(14.0).color(t.accent));
                    } else {
                        check_icon(ui, &Check::Passed(1), t);
                    }
                    ui.label(rich(step, theme::body(T_BODY), t.text));
                });
            }
            if n == 0 {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(t.accent));
                    ui.label(rich("Reading the scene", theme::body(T_BODY), t.text));
                });
            }
            ui.add_space(S1);
            ui.horizontal(|ui| {
                if pill(ui, "Stop", Kind::Danger, None, t).clicked() {
                    out.actions.push(Action::Stop);
                }
                ui.label(rich(
                    "Changes so far stay undoable.",
                    theme::body(T_SMALL),
                    t.muted,
                ));
            });
        });
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(250));
}

fn input_box(ui: &mut Ui, s: &mut Studio, hint: &str, t: &Tokens, out: &mut Frame0) {
    let id = ui.scope_id().with("ask");
    let focused = ui.ctx().memory(|m| m.has_focus(id));
    let border = if focused { t.accent } else { t.border };
    let busy = s.busy();
    Frame::NONE
        .fill(t.surface)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(24))
        .inner_margin(Margin::symmetric(S2 as i8, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let hint = if busy {
                "Working… press Stop to end it"
            } else {
                hint
            };
            let edit = egui::TextEdit::singleline(&mut s.input)
                .id(id)
                .frame(Frame::NONE)
                .font(theme::body(T_BODY))
                .hint_text(rich(hint, theme::body(T_BODY), t.faint))
                .desired_width(f32::INFINITY)
                .interactive(!busy);
            let r = ui.add(edit);
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !s.input.trim().is_empty() {
                out.actions.push(Action::Send(std::mem::take(&mut s.input)));
                r.request_focus();
            }
        });
}

fn game_view(
    ui: &mut Ui,
    s: &mut Studio,
    game: Option<TextureId>,
    t: &Tokens,
    out: &mut Frame0,
    overlays: bool,
) {
    let size = ui.available_size().max(vec2(64.0, 64.0));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    out.game_rect = rect;
    let p = ui.painter_at(rect);
    match game {
        Some(tex) => {
            egui::Image::new((tex, rect.size()))
                .corner_radius(CornerRadius::same(R_CARD))
                .paint_at(ui, rect);
        }
        None => {
            p.rect_filled(rect, CornerRadius::same(R_CARD), t.surface);
        }
    }
    p.rect_stroke(
        rect,
        CornerRadius::same(R_CARD),
        Stroke::new(1.0, t.border),
        StrokeKind::Inside,
    );

    // Camera: right drag looks, middle drag pans, wheel moves in (same as the editor window).
    let cam_free = !(s.editor.playing && s.editor.game_view);
    if cam_free {
        let d = resp.drag_delta();
        if resp.dragged_by(egui::PointerButton::Secondary) {
            s.editor.camera.look(d.x, d.y);
        } else if resp.dragged_by(egui::PointerButton::Middle) {
            let depth = s.editor.camera.speed.max(1.0);
            s.editor.camera.pan(d.x, d.y, rect.height(), depth);
        }
        if resp.hovered() {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            if wheel != 0.0 {
                s.editor.camera.scroll(wheel / 40.0);
            }
        }
    }
    out.game_keys = resp.hovered() && s.editor.playing;

    if overlays {
        // Top right: play state and frame rate, as on the mockup.
        let mut x = rect.max.x - S2;
        let y = rect.min.y + S2;
        if s.fps > 0.0 {
            let fps = format!("{:.0} fps", s.fps);
            let fw = pill_width(ui, &fps, None);
            x -= fw;
            overlay_pill(
                ui,
                Rect::from_min_size(pos2(x, y), vec2(fw, 32.0)),
                &fps,
                None,
                false,
                t,
            );
            x -= S1;
        }
        let (label, icon) = if s.editor.playing {
            ("Pause", Icon::Pause)
        } else {
            ("Play", Icon::Play)
        };
        let pw = pill_width(ui, label, Some(icon));
        x -= pw;
        if overlay_pill(
            ui,
            Rect::from_min_size(pos2(x, y), vec2(pw, 32.0)),
            label,
            Some(icon),
            true,
            t,
        )
        .clicked()
        {
            s.editor.toggle_play();
        }
    }
}

fn tests_tab(ui: &mut Ui, s: &Studio, t: &Tokens, out: &mut Frame0) {
    match &s.last_check {
        Some(c) => {
            ui.horizontal(|ui| {
                check_icon(ui, c, t);
                ui.label(rich(&c.words(), theme::bold(T_LEAD), t.text));
            });
            if let Some(d) = c.detail() {
                ui.label(rich(d, theme::body(T_BODY), t.muted));
            }
        }
        None => {
            ui.label(rich("No test run yet", theme::bold(T_LEAD), t.text));
            ui.label(rich(
                "Every AI change runs the project's tests (or plays the scene for two seconds when it has none) and shows the result on its card.",
                theme::body(T_BODY),
                t.muted,
            ));
        }
    }
    ui.add_space(S2);
    if pill(ui, "Run tests now", Kind::Secondary, None, t).clicked() {
        out.actions.push(Action::Check);
    }
}

fn settings_tab(ui: &mut Ui, s: &mut Studio, agent: &str, t: &Tokens) {
    ui.label(rich("Theme", theme::bold(T_LEAD), t.text));
    ui.add_space(S1);
    ui.horizontal(|ui| {
        if pill(ui, "Light", Kind::Toggle(!s.dark), None, t).clicked() {
            s.dark = false;
        }
        if pill(ui, "Dark", Kind::Toggle(s.dark), None, t).clicked() {
            s.dark = true;
        }
    });
    ui.add_space(S3);
    ui.label(rich("While the AI works", theme::bold(T_LEAD), t.text));
    ui.add_space(S1);
    ui.horizontal(|ui| {
        if pill(ui, "Show changes live", Kind::Toggle(s.live), None, t).clicked() {
            s.live = true;
        }
        if pill(ui, "Show when done", Kind::Toggle(!s.live), None, t).clicked() {
            s.live = false;
        }
    });
    ui.add_space(S1);
    ui.label(rich(
        "Live reloads the game each time the AI saves a step. Either way, Keep and Undo cover the whole request.",
        theme::body(T_BODY),
        t.muted,
    ));
    ui.add_space(S3);
    ui.label(rich("AI", theme::bold(T_LEAD), t.text));
    ui.add_space(S1);
    ui.label(rich(
        &format!(
            "Requests go to {agent} on this computer, so your own plan is used and no API key is needed. It changes the scene only through the engine's operations. To use another coding agent, set {} before starting the studio.",
            crate::agent::AGENT_ENV
        ),
        theme::body(T_BODY),
        t.muted,
    ));
}

fn empty_state(ui: &mut Ui, t: &Tokens, title: &str, body: &str) {
    ui.add_space(S4);
    ui.vertical_centered(|ui| {
        ui.set_max_width(440.0);
        ui.label(rich(title, theme::bold(T_LEAD), t.text));
        ui.add_space(S1);
        ui.label(rich(body, theme::body(T_BODY), t.muted));
    });
}

// ---- Widgets -------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Primary,
    Secondary,
    Danger,
    Chip,
    /// Segmented choice: `true` is the selected one.
    Toggle(bool),
}

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Play,
    Pause,
    Expand,
    Sun,
    Moon,
}

fn rich(text: &str, font: egui::FontId, color: Color32) -> egui::RichText {
    egui::RichText::new(text).font(font).color(color)
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let cut: String = s.chars().take(n.saturating_sub(1)).collect();
    format!("{cut}…")
}

const PILL_H: f32 = 40.0;
const CHIP_H: f32 = 36.0;

fn pill_width(ui: &Ui, text: &str, icon: Option<Icon>) -> f32 {
    let g = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::body(T_BODY), Color32::WHITE);
    g.size().x + 2.0 * S2 + if icon.is_some() { 14.0 + S1 } else { 0.0 }
}

fn pill(ui: &mut Ui, text: &str, kind: Kind, icon: Option<Icon>, t: &Tokens) -> Response {
    let w = pill_width(ui, text, icon);
    pill_at(ui, text, kind, icon, w, t)
}

fn pill_sized(ui: &mut Ui, text: &str, kind: Kind, w: f32, t: &Tokens) -> Response {
    pill_at(ui, text, kind, None, w, t)
}

/// A rounded button drawn by hand so every state is the designed one: rest, hover, pressed,
/// keyboard focus (a ring outside the shape) and disabled.
fn pill_at(ui: &mut Ui, text: &str, kind: Kind, icon: Option<Icon>, w: f32, t: &Tokens) -> Response {
    let h = if kind == Kind::Chip { CHIP_H } else { PILL_H };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let (fill, stroke, fg) = match kind {
        Kind::Primary | Kind::Chip => {
            let f = if pressed {
                t.accent_press
            } else if hovered {
                t.accent_hover
            } else {
                t.accent
            };
            (f, Stroke::NONE, t.on_accent)
        }
        Kind::Secondary => {
            let f = if pressed {
                t.surface_hi
            } else if hovered {
                t.surface
            } else {
                Color32::TRANSPARENT
            };
            (
                f,
                Stroke::new(1.0, if hovered { t.muted } else { t.border }),
                t.text,
            )
        }
        Kind::Danger => {
            let f = if pressed {
                t.danger_bg
            } else if hovered {
                t.danger_bg.gamma_multiply(0.7)
            } else {
                Color32::TRANSPARENT
            };
            (f, Stroke::new(1.0, t.danger), t.danger)
        }
        Kind::Toggle(on) => {
            let f = if on || pressed {
                t.surface_hi
            } else if hovered {
                t.surface
            } else {
                Color32::TRANSPARENT
            };
            (f, Stroke::new(1.0, if on { t.accent } else { t.border }), t.text)
        }
    };
    let enabled = ui.is_enabled();
    let alpha = if enabled { 1.0 } else { 0.45 };
    let p = ui.painter();
    let radius = CornerRadius::same((h / 2.0) as u8);
    p.rect(
        rect,
        radius,
        fill.gamma_multiply(alpha),
        stroke,
        StrokeKind::Inside,
    );
    if resp.has_focus() {
        p.rect_stroke(
            rect.expand(3.0),
            CornerRadius::same((h / 2.0 + 3.0) as u8),
            Stroke::new(2.0, t.focus),
            StrokeKind::Outside,
        );
    }
    let g = p.layout_no_wrap(text.to_string(), theme::body(T_BODY), fg.gamma_multiply(alpha));
    let content_w = g.size().x + if icon.is_some() { 14.0 + S1 } else { 0.0 };
    let mut x = rect.center().x - content_w / 2.0;
    if kind == Kind::Chip {
        x = rect.min.x + S2;
    }
    if let Some(i) = icon {
        paint_icon(
            p,
            i,
            Rect::from_center_size(pos2(x + 7.0, rect.center().y), vec2(14.0, 14.0)),
            fg.gamma_multiply(alpha),
        );
        x += 14.0 + S1;
    }
    p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn overlay_pill(
    ui: &mut Ui,
    rect: Rect,
    text: &str,
    icon: Option<Icon>,
    clickable: bool,
    t: &Tokens,
) -> Response {
    let sense = if clickable { Sense::click() } else { Sense::hover() };
    let resp = ui.interact(rect, ui.scope_id().with(("overlay", text)), sense);
    let p = ui.painter();
    let fill = if clickable && resp.hovered() {
        t.overlay.gamma_multiply(1.1)
    } else {
        t.overlay
    };
    p.rect_filled(rect, CornerRadius::same(8), fill);
    if resp.has_focus() {
        p.rect_stroke(
            rect.expand(3.0),
            CornerRadius::same(11),
            Stroke::new(2.0, t.focus),
            StrokeKind::Outside,
        );
    }
    let g = p.layout_no_wrap(text.to_string(), theme::body(T_BODY), t.on_overlay);
    let content_w = g.size().x + if icon.is_some() { 14.0 + S1 } else { 0.0 };
    let mut x = rect.center().x - content_w / 2.0;
    if let Some(i) = icon {
        paint_icon(
            p,
            i,
            Rect::from_center_size(pos2(x + 7.0, rect.center().y), vec2(14.0, 14.0)),
            t.on_overlay,
        );
        x += 14.0 + S1;
    }
    p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, t.on_overlay);
    if clickable {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn icon_button(ui: &mut Ui, icon: Icon, tip: &str, t: &Tokens) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
    let p = ui.painter();
    let fill = if resp.is_pointer_button_down_on() {
        t.surface_hi
    } else if resp.hovered() {
        t.surface
    } else {
        t.panel
    };
    let stroke = if resp.hovered() { t.muted } else { t.border };
    p.rect(
        rect,
        CornerRadius::same(R_CONTROL),
        fill,
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    if resp.has_focus() {
        p.rect_stroke(
            rect.expand(3.0),
            CornerRadius::same(R_CONTROL + 3),
            Stroke::new(2.0, t.focus),
            StrokeKind::Outside,
        );
    }
    paint_icon(
        p,
        icon,
        Rect::from_center_size(rect.center(), vec2(16.0, 16.0)),
        t.text,
    );
    resp.on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn paint_icon(p: &egui::Painter, icon: Icon, r: Rect, c: Color32) {
    match icon {
        Icon::Play => {
            let pts = vec![
                pos2(r.min.x + 2.0, r.min.y),
                pos2(r.max.x, r.center().y),
                pos2(r.min.x + 2.0, r.max.y),
            ];
            p.add(egui::Shape::convex_polygon(pts, c, Stroke::NONE));
        }
        Icon::Pause => {
            let w = r.width() * 0.3;
            p.rect_filled(
                Rect::from_min_size(r.min + vec2(1.0, 0.0), vec2(w, r.height())),
                CornerRadius::same(1),
                c,
            );
            p.rect_filled(
                Rect::from_min_size(pos2(r.max.x - 1.0 - w, r.min.y), vec2(w, r.height())),
                CornerRadius::same(1),
                c,
            );
        }
        Icon::Expand => {
            let s = Stroke::new(1.6, c);
            let k = 5.0;
            for (corner, dx, dy) in [
                (r.left_top(), 1.0, 1.0),
                (r.right_top(), -1.0, 1.0),
                (r.left_bottom(), 1.0, -1.0),
                (r.right_bottom(), -1.0, -1.0),
            ] {
                p.line_segment([corner, corner + vec2(k * dx, 0.0)], s);
                p.line_segment([corner, corner + vec2(0.0, k * dy)], s);
            }
        }
        Icon::Sun => {
            p.circle_filled(r.center(), r.width() * 0.22, c);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment(
                    [
                        r.center() + d * r.width() * 0.34,
                        r.center() + d * r.width() * 0.5,
                    ],
                    Stroke::new(1.5, c),
                );
            }
        }
        Icon::Moon => {
            // Crescent as an outline: the big circle's arc outside the bite, then the bite's
            // arc inside the big circle, walked back.
            let c0 = r.center();
            let big = r.width() * 0.45;
            let c1 = c0 + vec2(big * 0.45, -big * 0.35);
            let small = big * 0.8;
            let mut pts = Vec::with_capacity(96);
            for i in 0..48 {
                let a = i as f32 * std::f32::consts::TAU / 48.0;
                let q = c0 + vec2(a.cos(), a.sin()) * big;
                if q.distance(c1) >= small {
                    pts.push(q);
                }
            }
            let mut inner: Vec<Pos2> = (0..48)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::TAU / 48.0;
                    c1 + vec2(a.cos(), a.sin()) * small
                })
                .filter(|q| q.distance(c0) < big)
                .collect();
            inner.reverse();
            // Start the outer walk right after the bite so the outline closes cleanly.
            if let Some(k) = (1..pts.len()).find(|&k| pts[k - 1].distance(pts[k]) > big * 0.3) {
                pts.rotate_left(k);
            }
            pts.extend(inner);
            p.add(egui::Shape::closed_line(pts, Stroke::new(1.6, c)));
        }
    }
}

/// A round mark: check on green, cross on red.
fn check_icon(ui: &mut Ui, c: &Check, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
    let p = ui.painter();
    let ok = c.ok();
    p.circle_filled(rect.center(), 10.0, if ok { t.success } else { t.danger });
    let s = Stroke::new(2.0, Color32::from_rgb(0xf7, 0xf9, 0xfa));
    let m = rect.center();
    if ok {
        p.line_segment([m + vec2(-4.5, 0.0), m + vec2(-1.5, 3.0)], s);
        p.line_segment([m + vec2(-1.5, 3.0), m + vec2(4.5, -3.5)], s);
    } else {
        p.line_segment([m + vec2(-3.5, -3.5), m + vec2(3.5, 3.5)], s);
        p.line_segment([m + vec2(3.5, -3.5), m + vec2(-3.5, 3.5)], s);
    }
}

fn badge(ui: &mut Ui, text: &str, t: &Tokens) {
    let g = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::body(T_SMALL), t.on_accent);
    let (rect, _) = ui.allocate_exact_size(g.size() + vec2(2.0 * 10.0, 8.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same((rect.height() / 2.0) as u8), t.muted);
    ui.painter()
        .galley(rect.center() - g.size() / 2.0, g, t.on_accent);
}

fn link(ui: &mut Ui, text: &str, t: &Tokens) -> Response {
    let g = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::bold(T_SMALL), t.accent);
    let (rect, resp) = ui.allocate_exact_size(g.size() + vec2(8.0, 4.0), Sense::click());
    let col = if resp.hovered() { t.accent_hover } else { t.accent };
    if resp.hovered() {
        ui.painter().line_segment(
            [
                pos2(rect.min.x + 4.0, rect.max.y - 1.0),
                pos2(rect.max.x - 4.0, rect.max.y - 1.0),
            ],
            Stroke::new(1.0, col),
        );
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(2.0, t.focus),
            StrokeKind::Outside,
        );
    }
    ui.painter().galley(rect.min + vec2(4.0, 2.0), g, col);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn row_button(ui: &mut Ui, text: &str, open: bool, t: &Tokens) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), t.surface_hi);
    }
    if resp.has_focus() {
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(2.0, t.focus),
            StrokeKind::Inside,
        );
    }
    let g = p.layout_no_wrap(text.to_string(), theme::body(T_SMALL), t.muted);
    p.galley(
        pos2(rect.min.x + S1, rect.center().y - g.size().y / 2.0),
        g,
        t.muted,
    );
    // Chevron: right when closed, down when open.
    let c = pos2(rect.max.x - S2, rect.center().y);
    let s = Stroke::new(1.5, t.muted);
    if open {
        p.line_segment([c + vec2(-4.0, -2.0), c + vec2(0.0, 2.0)], s);
        p.line_segment([c + vec2(0.0, 2.0), c + vec2(4.0, -2.0)], s);
    } else {
        p.line_segment([c + vec2(-2.0, -4.0), c + vec2(2.0, 0.0)], s);
        p.line_segment([c + vec2(2.0, 0.0), c + vec2(-2.0, 4.0)], s);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn tabs(ui: &mut Ui, tab: &mut Tab, t: &Tokens) {
    let all = [
        (Tab::Scene, "Scene"),
        (Tab::Assets, "Assets"),
        (Tab::Tests, "Tests"),
        (Tab::Settings, "Settings"),
    ];
    let w = ui.available_width();
    let (strip, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
    let p = ui.painter();
    p.rect(
        strip,
        CornerRadius::same(R_CONTROL),
        t.surface,
        Stroke::new(1.0, t.border),
        StrokeKind::Inside,
    );
    let each = w / all.len() as f32;
    for (i, (k, name)) in all.iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(strip.min.x + i as f32 * each, strip.min.y),
            vec2(each, strip.height()),
        );
        let resp = ui.interact(r, ui.scope_id().with(("tab", i)), Sense::click());
        let on = *tab == *k;
        if resp.clicked() {
            *tab = *k;
        }
        if resp.hovered() && !on {
            p.rect_filled(r.shrink(4.0), CornerRadius::same(R_CONTROL - 4), t.surface_hi);
        }
        if resp.has_focus() {
            p.rect_stroke(
                r.shrink(2.0),
                CornerRadius::same(R_CONTROL - 2),
                Stroke::new(2.0, t.focus),
                StrokeKind::Inside,
            );
        }
        if i > 0 {
            p.line_segment(
                [pos2(r.min.x, r.min.y + 10.0), pos2(r.min.x, r.max.y - 10.0)],
                Stroke::new(1.0, t.border),
            );
        }
        let font = if on {
            theme::bold(T_BODY)
        } else {
            theme::body(T_BODY)
        };
        let col = if on { t.text } else { t.muted };
        p.text(r.center(), Align2::CENTER_CENTER, *name, font, col);
        if on {
            p.rect_filled(
                Rect::from_min_max(pos2(r.min.x + S2, r.max.y - 3.0), pos2(r.max.x - S2, r.max.y)),
                CornerRadius::same(1),
                t.accent,
            );
        }
        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
}
