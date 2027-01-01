//! Developer console: scrollback, command input with history and
//! autocomplete suggestions.

use crate::i18n::t;
use eframe::egui::{self, Key, Modifiers};

const MAX_LINES: usize = 2000;

pub struct ConsoleLine {
    /// local wall-clock time the line was written, "HH:MM:SS"
    pub time: String,
    pub text: String,
}

impl ConsoleLine {
    pub fn display(&self, timestamps: bool) -> String {
        if timestamps {
            format!("[{}] {}", self.time, self.text)
        } else {
            self.text.clone()
        }
    }
}

/// local time as "HH:MM:SS". `fallback` is the offset captured at startup,
/// used when the local offset can't be read (e.g. multi-threaded on unix).
fn timestamp_now(fallback: time::UtcOffset) -> String {
    let now = time::OffsetDateTime::now_local()
        .unwrap_or_else(|_| time::OffsetDateTime::now_utc().to_offset(fallback));
    format!("{:02}:{:02}:{:02}", now.hour(), now.minute(), now.second())
}

pub struct ConsoleState {
    pub lines: Vec<ConsoleLine>,
    /// lines ever written, which clearing and the scrollback limit leave alone
    written: u64,
    pub input: String,
    pub history: Vec<String>,
    pub history_index: usize,
    pub suggestions: Vec<String>,
    pub suggestion_index: Option<usize>,
    last_input: String,
    stick_to_bottom: bool,
    utc_offset: time::UtcOffset,
    /// The last patch failure written here, shown as a popup until dismissed.
    pub patch_error: Option<PatchError>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PatchError {
    pub text: String,
    /// false when no reinstall fixes it, so the troubleshooting guide is no help
    pub fixable: bool,
}

const PATCH_TAGS: [&str; 24] = [
    "Swapper", "Patcher", "Decals", "Cars", "Boost", "Ball", "Colours", "Items", "Recovery",
    "Speed", "Titles", "Recolour", "Map Swap", "Live Game Mods", "Live Cosmetics", "Game Mods",
    "Fonts", "Profile Pictures", "Chat Paste", "LAN chat commands", "Workshop Menu", "Presets",
    "Anthems", "Goal Explosion",
];

/// A patch failure from a console line, by its tag and wording.
/// shortcut: matches log text, so a reworded error line stops showing the popup; move
/// to a typed error message if that gets in the way.
pub fn patch_error(line: &str) -> Option<PatchError> {
    let (tag, rest) = line.strip_prefix('[')?.split_once("] ")?;
    if !PATCH_TAGS.contains(&tag) || !(rest.contains("Error") || rest.contains("failed")) {
        return None;
    }
    if rest.contains("no editable local colour parameters") || rest.contains("Recolouring shared paint assets is not supported") {
        return Some(PatchError { text: "Failed - Colors are not supported for this item".into(), fixable: false });
    }
    Some(PatchError { text: format!("Failed - {rest}"), fixable: true })
}

/// Command lines that continue what is typed.
pub type Complete<'a> = &'a dyn Fn(&str) -> Vec<String>;

/// longest prefix shared by every candidate
fn common_prefix(items: &[String]) -> String {
    let mut iter = items.iter();
    let Some(first) = iter.next() else {
        return String::new();
    };
    let mut prefix = first.clone();
    for item in iter {
        let shared = prefix
            .chars()
            .zip(item.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let cut = prefix
            .char_indices()
            .nth(shared)
            .map_or(prefix.len(), |(i, _)| i);
        prefix.truncate(cut);
    }
    prefix
}

impl Default for ConsoleState {
    fn default() -> Self {
        let utc_offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
        let time = timestamp_now(utc_offset);
        let lines: Vec<ConsoleLine> = [
            "[Console] Hebnix Developer Console Initialized.",
            "[Console] Type 'info' for diagnostic details.",
            "[Console] Type 'help' for a list of commands.",
        ]
        .into_iter()
        .map(|text| ConsoleLine {
            time: time.clone(),
            text: text.to_string(),
        })
        .collect();
        Self {
            written: lines.len() as u64,
            lines,
            input: String::new(),
            history: Vec::new(),
            history_index: 0,
            suggestions: Vec::new(),
            suggestion_index: None,
            last_input: String::new(),
            stick_to_bottom: true,
            utc_offset,
            patch_error: None,
        }
    }
}

impl ConsoleState {
    pub fn write(&mut self, message: impl Into<String>) {
        let time = timestamp_now(self.utc_offset);
        for line in message.into().lines() {
            // Mirror every console line into hebnix.log for post-mortems.
            tracing::info!(target: "console", "{line}");
            if let Some(error) = patch_error(line) {
                self.patch_error = Some(error);
            }
            self.written += 1;
            self.lines.push(ConsoleLine {
                time: time.clone(),
                text: line.to_string(),
            });
        }
        if self.lines.len() > MAX_LINES {
            let excess = self.lines.len() - MAX_LINES;
            self.lines.drain(0..excess);
        }
        self.stick_to_bottom = true;
    }

    /// Lines written so far, to ask for what comes after with `since`.
    pub fn mark(&self) -> u64 {
        self.written
    }

    /// The lines written after `mark` that are still in the scrollback.
    pub fn since(&self, mark: u64) -> &[ConsoleLine] {
        let new = self.written.saturating_sub(mark).min(self.lines.len() as u64) as usize;
        &self.lines[self.lines.len() - new..]
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    /// whole scrollback as plain text, one line per entry
    pub fn text(&self, timestamps: bool) -> String {
        self.lines
            .iter()
            .map(|line| line.display(timestamps))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn update_suggestions(&mut self, complete: Complete) {
        self.suggestions = complete(&self.input);
        self.suggestion_index = None;
    }

    pub fn edit_web_input(&mut self, value: String, complete: Option<Complete>) {
        self.input = value;
        self.last_input = self.input.clone();
        if let Some(complete) = complete {
            self.update_suggestions(complete);
        } else {
            self.suggestions.clear();
            self.suggestion_index = None;
        }
    }

    pub fn submit(&mut self) -> Option<String> {
        let raw = self.input.trim().to_owned();
        if raw.is_empty() {
            return None;
        }
        self.write(format!("> {raw}"));
        self.history.push(raw.clone());
        self.history_index = self.history.len();
        self.input.clear();
        self.last_input.clear();
        self.suggestions.clear();
        self.suggestion_index = None;
        Some(raw)
    }

    /// render the console. returns a command line when the user submits one.
    /// `timestamps` is the System setting that prefixes each line with its time.
    pub fn render(
        &mut self,
        ui: &mut egui::Ui,
        complete: Complete,
        timestamps: bool,
    ) -> Option<String> {
        let mut submitted: Option<String> = None;

        // Toolbar: copy-to-clipboard. The horizontal row keeps it one line tall;
        // a bare right_to_left layout would claim all remaining height.
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(t("console-copy"))
                    .on_hover_text(t("console-copy-tooltip"))
                    .clicked()
                {
                    ui.ctx().copy_text(self.text(timestamps));
                }
                if ui
                    .button(t("console-copy-logs"))
                    .on_hover_text(t("console-copy-logs-tooltip"))
                    .clicked()
                {
                    // the same as typing it, so the app does the work
                    submitted = Some("logs".into());
                }
            });
        });

        // Reserve space for the input row at the bottom: its text plus the 11px
        // margins below, the log frame's margins, the 4px gap and the spacing
        // between the three rows. A guess left the input hanging off the page.
        let log_frame = egui::Frame::group(ui.style());
        let input_height = ui.text_style_height(&egui::TextStyle::Monospace) + 22.0;
        let chrome = log_frame.total_margin().sum().y + 4.0 + 2.0 * ui.spacing().item_spacing.y;
        let log_height = (ui.available_height() - input_height - chrome).max(60.0);

        log_frame
            .fill(ui.visuals().extreme_bg_color)
            .show(ui, |ui| {
                ui.set_min_height(log_height);
                ui.set_max_height(log_height);
                egui::ScrollArea::vertical()
                    .id_salt("console_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(self.stick_to_bottom)
                    .show(ui, |ui| crate::panel::followed(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        for line in &self.lines {
                            if timestamps {
                                // dim timestamp, normal text, in one wrapping label
                                let mut job = egui::text::LayoutJob::default();
                                let font = egui::FontId::monospace(12.0);
                                job.append(
                                    &format!("[{}] ", line.time),
                                    0.0,
                                    egui::TextFormat::simple(
                                        font.clone(),
                                        ui.visuals().weak_text_color(),
                                    ),
                                );
                                job.append(
                                    &line.text,
                                    0.0,
                                    egui::TextFormat::simple(font, ui.visuals().text_color()),
                                );
                                ui.add(egui::Label::new(job).wrap());
                            } else {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&line.text).monospace().size(12.0),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                    }));
            });
        self.stick_to_bottom = false;

        ui.add_space(4.0);

        // Keyboard handling before the TextEdit consumes events.
        let input_id = egui::Id::new("console_input");
        let has_focus = ui.ctx().memory(|m| m.has_focus(input_id));

        let mut apply_suggestion: Option<String> = None;
        if has_focus {
            let up = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
            let down = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
            let tab = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab));

            if tab && !self.suggestions.is_empty() {
                let prefix = common_prefix(&self.suggestions);
                // An item can match in the middle of its name, so what they share may not continue the input.
                let extends = prefix.chars().count() > self.input.chars().count()
                    && prefix.to_lowercase().starts_with(&self.input.to_lowercase());
                apply_suggestion = if extends {
                    Some(prefix)
                } else {
                    self.suggestions
                        .get(self.suggestion_index.unwrap_or(0))
                        .cloned()
                };
            }

            if !self.suggestions.is_empty() {
                if up {
                    self.suggestion_index = Some(match self.suggestion_index {
                        Some(0) | None => self.suggestions.len() - 1,
                        Some(i) => i - 1,
                    });
                }
                if down {
                    self.suggestion_index = Some(match self.suggestion_index {
                        None => 0,
                        Some(i) if i + 1 >= self.suggestions.len() => 0,
                        Some(i) => i + 1,
                    });
                }
            } else if !self.history.is_empty() {
                if up && self.history_index > 0 {
                    self.history_index -= 1;
                    self.input = self.history[self.history_index].clone();
                    self.last_input = self.input.clone();
                }
                if down {
                    if self.history_index + 1 < self.history.len() {
                        self.history_index += 1;
                        self.input = self.history[self.history_index].clone();
                    } else {
                        self.history_index = self.history.len();
                        self.input.clear();
                    }
                    self.last_input = self.input.clone();
                }
            }
        }

        let response = ui.add(
            egui::TextEdit::singleline(&mut self.input)
                .id(input_id)
                .hint_text(t("render-enter-system-command"))
                .font(egui::TextStyle::Monospace)
                .lock_focus(!self.suggestions.is_empty()) // else tab should walk focus off the input
                // egui 0.35 ignores min_size.y on a TextEdit, so the margin sets the height
                .margin(egui::Margin::symmetric(10, 11))
                .desired_width(f32::INFINITY),
        );

        // Suggestions popup above the input.
        if has_focus && !self.suggestions.is_empty() {
            let popup_height = self.suggestions.len() as f32 * 20.0 + 8.0;
            let popup_pos = response.rect.left_top() - egui::vec2(0.0, popup_height + 4.0);
            egui::Area::new(egui::Id::new("console_suggestions"))
                .fixed_pos(popup_pos)
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(response.rect.width());
                        for (i, s) in self.suggestions.clone().iter().enumerate() {
                            let selected = self.suggestion_index == Some(i);
                            let label = ui.selectable_label(
                                selected,
                                egui::RichText::new(s).monospace().size(12.0),
                            );
                            if label.clicked() {
                                apply_suggestion = Some(s.clone());
                            }
                        }
                    });
                });
        }

        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Some(i) = self.suggestion_index {
                // Enter with an active suggestion applies it.
                apply_suggestion = self.suggestions.get(i).cloned();
            } else {
                submitted = self.submit();
            }
            response.request_focus();
        }

        if let Some(s) = apply_suggestion {
            self.input = s;
            self.last_input = self.input.clone();
            // Straight on to what can follow it.
            self.update_suggestions(complete);
            response.request_focus();
            // Move the cursor to the end of the applied suggestion.
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), input_id) {
                let ccursor = egui::text::CCursor::new(self.input.chars().count());
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(ccursor)));
                state.store(ui.ctx(), input_id);
            }
        }

        if self.input != self.last_input {
            self.last_input = self.input.clone();
            self.update_suggestions(complete);
        }

        submitted
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;

    #[test]
    fn only_lines_after_the_mark_come_back() {
        let mut console = ConsoleState::default();
        let mark = console.mark();
        assert!(console.since(mark).is_empty());
        console.write("one\ntwo");
        let texts: Vec<_> = console.since(mark).iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["one", "two"]);
        // a full scrollback drops old lines, a clear drops all of them
        for _ in 0..MAX_LINES {
            console.write("more");
        }
        assert_eq!(console.since(mark).len(), MAX_LINES);
        console.clear();
        assert!(console.since(mark).is_empty());
    }
}
