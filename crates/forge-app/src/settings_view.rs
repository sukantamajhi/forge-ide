//! The Settings page: a panel over the editor with a control for each common setting, and a box to find one. Every
//! change is written straight into `settings.json` (keeping its comments) and applied live.

use forge_core::claude::PermissionMode;
use forge_core::commands::Command;
use forge_core::input::{LineInput, Outcome};
use forge_core::settings::{config_dir, set_value, AutoSave, CursorStyle, ReduceMotion, Settings};
use forge_core::theme::THEME_NAMES;
use gpui::{canvas, div, point, prelude::*, px, rems, rgb, AnyElement, Context, ElementId, FontWeight, Keystroke, MouseButton, MouseDownEvent, Stateful};

use crate::controls::{Control, Layer, Part};
use crate::workspace::{Focus, InputField, Workspace};

/// The text boxes of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SettingsField {
    Search,
    CodeFont,
    UiFont,
    Model,
}

impl SettingsField {
    pub const ALL: [SettingsField; 4] = [SettingsField::Search, SettingsField::CodeFont, SettingsField::UiFont, SettingsField::Model];

    /// The setting it changes, and what that is now.
    fn setting(self, s: &Settings) -> Option<(&'static str, &str)> {
        match self {
            SettingsField::Search => None,
            SettingsField::CodeFont => Some(("editor.fontFamily", &s.font_family)),
            SettingsField::UiFont => Some(("workbench.fontFamily", &s.ui_font_family)),
            SettingsField::Model => Some((s.active_ai_model_key(), s.active_ai_model())),
        }
    }
}

/// One setting: its heading, its name, what it does, its key in settings.json, and its control.
struct Row {
    section: &'static str,
    title: String,
    description: String,
    key: &'static str,
    control: Placed,
}

/// A control, and whether it goes beside the text or, being wide, under it.
enum Placed {
    Beside(AnyElement),
    Under(AnyElement),
}

/// Whether every word of `query` is in the setting's name, heading, description or key.
fn found(query: &str, section: &str, title: &str, description: &str, key: &str) -> bool {
    let text = format!("{section} {title} {description} {key}").to_lowercase();
    query.to_lowercase().split_whitespace().all(|word| text.contains(word))
}

impl Workspace {
    /// Open the Settings page, ready to type what to look for.
    pub fn open_settings_page(&mut self) {
        self.settings_open = true;
        self.settings_inputs[SettingsField::Search as usize] = LineInput::default();
        self.settings_scroll.set_offset(point(px(0.0), px(0.0)));
        self.settings_field = Some(SettingsField::Search);
        self.show_settings_text();
    }

    /// Put the current settings in the text boxes, except the one being typed in.
    fn show_settings_text(&mut self) {
        for field in SettingsField::ALL {
            if self.settings_field != Some(field) {
                if let Some((_, value)) = field.setting(&self.settings) {
                    self.settings_inputs[field as usize] = LineInput::new(value);
                }
            }
        }
    }

    pub(crate) fn enter_setting_field(&mut self, field: SettingsField) {
        if self.settings_field != Some(field) {
            self.leave_setting_field(true);
            self.settings_field = Some(field);
        }
    }

    /// Stop typing in a text box, and keep what was typed or put the old text back.
    pub(crate) fn leave_setting_field(&mut self, keep: bool) {
        let Some(field) = self.settings_field.take() else { return };
        let text = self.settings_inputs[field as usize].text().trim().to_owned();
        let Some((key, value)) = field.setting(&self.settings) else { return };
        // A font can be left empty, for the usual one. A model cannot.
        if keep && text != value && !(text.is_empty() && field == SettingsField::Model) {
            let json = serde_json::to_string(&text).unwrap_or_default();
            self.set_setting(key, &json);
        }
        self.show_settings_text();
    }

    pub(crate) fn close_settings(&mut self) {
        self.leave_setting_field(true);
        self.settings_open = false;
    }

    /// Write one setting into `settings.json` and apply it now.
    pub fn set_setting(&mut self, key: &str, json_value: &str) {
        let path = config_dir().join("settings.json");
        let current = std::fs::read_to_string(&path).unwrap_or_else(|_| Settings::template());
        let updated = set_value(&current, key, json_value);
        let written = std::fs::create_dir_all(config_dir()).and_then(|()| std::fs::write(&path, updated));
        if let Err(error) = written {
            self.fail(format!("Cannot save settings: {error}"));
            return;
        }
        self.reload_config_if_needed(&path);
        self.reload_clean_docs();
        self.show_settings_text();
    }

    fn step_setting(&mut self, key: &str, current: f64, delta: f64, min: f64, max: f64) {
        let next = (current + delta).clamp(min, max);
        self.set_setting(key, &format!("{next}"));
    }

    fn scroll_settings(&self, by: f32) {
        let scroll = &self.settings_scroll;
        let y = (f32::from(scroll.offset().y) - by).clamp(-f32::from(scroll.max_offset().height), 0.0);
        scroll.set_offset(point(px(0.0), px(y)));
    }

    /// Keys while the Settings page is open. True when the key was used (or must not reach the editor).
    pub fn settings_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        let ctrl = k.modifiers.control || k.modifiers.platform;
        let search = &mut self.settings_inputs[SettingsField::Search as usize];
        let page = f32::from(self.settings_scroll.bounds().size.height) * 0.9;
        match (k.key.as_str(), self.settings_field) {
            ("escape", Some(SettingsField::Search)) if !search.text().is_empty() => *search = LineInput::default(),
            ("escape", Some(SettingsField::Search) | None) => self.close_settings(),
            ("escape", Some(_)) => self.leave_setting_field(false),
            ("f", _) if ctrl && !k.modifiers.shift && !k.modifiers.alt => {
                self.enter_setting_field(SettingsField::Search);
                self.settings_inputs[SettingsField::Search as usize].select_all();
            }
            ("pagedown", _) => self.scroll_settings(page),
            ("pageup", _) => self.scroll_settings(-page),
            ("down", _) => self.scroll_settings(40.0),
            ("up", _) => self.scroll_settings(-40.0),
            (_, Some(field)) => {
                let outcome = crate::input_handling::line_input_key(&mut self.settings_inputs[field as usize], k, cx);
                match outcome {
                    Outcome::Submit if field != SettingsField::Search => self.leave_setting_field(true),
                    Outcome::Edited if field == SettingsField::Search => self.settings_scroll.set_offset(point(px(0.0), px(0.0))),
                    Outcome::Ignored => return false,
                    _ => {}
                }
            }
            // Shortcuts still work; plain typing must not land in the editor behind the page.
            (_, None) => return !ctrl && !k.modifiers.alt && !(k.key.len() > 1 && k.key.starts_with('f')),
        }
        true
    }

    /// The controls a setting can have. `id` tells the buttons of one setting apart.
    fn setting_button(&self, id: impl Into<ElementId>, label: &str, chosen: bool) -> Stateful<gpui::Div> {
        let t = &self.theme;
        div()
            .id(id)
            .h(rems(1.75))
            .min_w(rems(1.75))
            .px_2()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_sm()
            .cursor_pointer()
            .border_1()
            .border_color(rgb(if chosen { t.info } else { t.border }))
            .bg(rgb(if chosen { t.selection } else { t.bg }))
            .when(!chosen, |d| d.hover(|s| s.bg(rgb(t.tab_active))))
            .control(&self.stop_in(Layer::Settings))
            .child(label.to_owned())
    }

    /// One choice of several: each is a label, its value as JSON, and whether it is the current one.
    fn setting_choice(&self, key: &'static str, choices: &[(&str, String, bool)], cx: &mut Context<Self>) -> Placed {
        let buttons = choices.iter().enumerate().map(|(i, (label, json, chosen))| {
            let json = json.clone();
            self.setting_button((key, i), label, *chosen).on_click(cx.listener(move |this, _, _, cx| {
                this.leave_setting_field(true);
                this.set_setting(key, &json);
                cx.notify();
            }))
        });
        Placed::Under(div().w_full().flex().flex_row().flex_wrap().gap_2().children(buttons).into_any_element())
    }

    fn setting_number(&self, key: &'static str, value: f64, step: f64, (min, max): (f64, f64), cx: &mut Context<Self>) -> Placed {
        let button = |i: usize, label: &str, by: f64| {
            self.setting_button((key, i), label, false).on_click(cx.listener(move |this, _, _, cx| {
                this.step_setting(key, value, by, min, max);
                cx.notify();
            }))
        };
        let (less, more) = (button(0, "−", -step), button(1, "+", step));
        Placed::Beside(div().flex().flex_row().items_center().gap_2().child(less).child(div().min_w(rems(2.5)).flex().justify_center().child(format!("{value}"))).child(more).into_any_element())
    }

    fn setting_switch(&self, key: &'static str, on: bool, (on_json, off_json): (&'static str, &'static str), cx: &mut Context<Self>) -> Placed {
        let t = &self.theme;
        let switch = div()
            .id((key, 0usize))
            // Room for the ring the keyboard draws around it.
            .p(px(2.0))
            .rounded_full()
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .control(&self.stop_in(Layer::Settings))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_setting(key, if on { off_json } else { on_json });
                cx.notify();
            }))
            .child(
                div()
                    .w(rems(2.5))
                    .h(rems(1.375))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .px(rems(0.125))
                    .when(on, |d| d.justify_end())
                    .border_1()
                    .border_color(rgb(if on { t.button } else { t.dim }))
                    .bg(rgb(if on { t.button } else { t.bg }))
                    .child(div().w(rems(1.0)).h(rems(1.0)).rounded_full().bg(rgb(if on { t.button_text } else { t.dim }))),
            );
        Placed::Beside(switch.into_any_element())
    }

    fn setting_text(&self, field: SettingsField, placeholder: &str, cx: &mut Context<Self>) -> Placed {
        let input = div()
            .w(rems(14.0))
            .track_focus(&self.settings_handles[field as usize])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.render_input(&self.settings_inputs[field as usize], InputField::Settings(field), placeholder, self.settings_field == Some(field), cx));
        Placed::Beside(input.into_any_element())
    }

    /// Every setting on the page, in order.
    fn setting_rows(&self, cx: &mut Context<Self>) -> Vec<Row> {
        const BOOL: (&str, &str) = ("true", "false");
        const ON_OFF: (&str, &str) = ("\"on\"", "\"off\"");
        let s = self.settings.clone();
        let json = |text: &str| serde_json::to_string(text).unwrap_or_default();
        let mut rows: Vec<Row> = Vec::new();
        let mut add = |section: &'static str, title: &str, key: &'static str, description: &str, control: Placed| {
            rows.push(Row { section, title: title.to_owned(), description: description.to_owned(), key, control });
        };

        let e = "Editor";
        add(e, "Font Size", "editor.fontSize", "Editor text size in pixels (8 to 40). Ctrl+= and Ctrl+- zoom temporarily.", self.setting_number("editor.fontSize", f64::from(s.font_size), 1.0, (8.0, 40.0), cx));
        add(e, "Font Family", "editor.fontFamily", "The font of code and terminals. Leave it empty for the usual one; a font that is not installed is not used.", self.setting_text(SettingsField::CodeFont, &self.code_font, cx));
        add(e, "Tab Size", "editor.tabSize", "Columns per tab stop (1 to 16).", self.setting_number("editor.tabSize", s.tab_size as f64, 1.0, (1.0, 16.0), cx));
        add(e, "Insert Spaces", "editor.insertSpaces", "Pressing Tab inserts spaces instead of a tab character.", self.setting_switch("editor.insertSpaces", s.insert_spaces, BOOL, cx));
        add(e, "Word Wrap", "editor.wordWrap", "Wrap long lines at the editor's width. Alt+Z toggles it for this session.", self.setting_switch("editor.wordWrap", s.word_wrap, ON_OFF, cx));
        add(e, "Minimap", "editor.minimap.enabled", "Show a small overview of the file beside the editor. Click or drag it to scroll.", self.setting_switch("editor.minimap.enabled", s.minimap, BOOL, cx));
        add(e, "Sticky Scroll", "editor.stickyScroll.enabled", "Keep the start of the function or class you are in at the top.", self.setting_switch("editor.stickyScroll.enabled", s.sticky_scroll, BOOL, cx));
        add(e, "Breadcrumbs", "breadcrumbs.enabled", "Show the file's path, and the symbol the caret is in, over the editor.", self.setting_switch("breadcrumbs.enabled", s.breadcrumbs, BOOL, cx));
        add(e, "Bracket Pair Colors", "editor.bracketPairColorization.enabled", "Colour brackets by how deeply they nest.", self.setting_switch("editor.bracketPairColorization.enabled", s.bracket_colors, BOOL, cx));
        let caret = |label: &'static str, id: &str, style: CursorStyle| (label, json(id), s.cursor_style == style);
        let carets = [caret("Line", "line", CursorStyle::Line), caret("Thin", "line-thin", CursorStyle::LineThin), caret("Block", "block", CursorStyle::Block), caret("Underline", "underline", CursorStyle::Underline)];
        add(e, "Cursor Style", "editor.cursorStyle", "The shape of the caret.", self.setting_choice("editor.cursorStyle", &carets, cx));
        add(e, "Cursor Blinking", "editor.cursorBlinking", "The caret blinks for a while after a key press.", self.setting_switch("editor.cursorBlinking", s.cursor_blinks, ("\"blink\"", "\"solid\""), cx));

        let e = "Typing";
        add(e, "Auto Closing Brackets", "editor.autoClosingBrackets", "Type a closing bracket or quote for you.", self.setting_switch("editor.autoClosingBrackets", s.auto_closing_brackets, ("\"always\"", "\"never\""), cx));
        add(e, "Auto Closing Tags", "html.autoClosingTags", "Type the closing tag for you in HTML and similar files.", self.setting_switch("html.autoClosingTags", s.auto_closing_tags, BOOL, cx));
        add(e, "Linked Editing", "editor.linkedEditing", "Renaming a tag renames its partner.", self.setting_switch("editor.linkedEditing", s.linked_editing, BOOL, cx));
        add(e, "Emmet", "emmet.triggerExpansionOnTab", "Tab expands an Emmet abbreviation, such as ul>li*3.", self.setting_switch("emmet.triggerExpansionOnTab", s.emmet, BOOL, cx));
        add(e, "Snippet Suggestions", "editor.snippetSuggestions", "List snippets among the completions.", self.setting_switch("editor.snippetSuggestions", s.snippet_suggestions, ("\"inline\"", "\"none\""), cx));
        add(e, "Word Based Suggestions", "editor.wordBasedSuggestions", "Without a language server, complete from the words already in the file.", self.setting_switch("editor.wordBasedSuggestions", s.word_suggestions, BOOL, cx));

        let e = "Files";
        let saves = [("Off", AutoSave::Off), ("After a Delay", AutoSave::AfterDelay), ("On Focus Change", AutoSave::OnFocusChange)].map(|(label, mode)| (label, json(mode.id()), s.auto_save == mode));
        add(e, "Auto Save", "files.autoSave", "Save changed files without asking: once left alone for a while, or when you go to another tab.", self.setting_choice("files.autoSave", &saves, cx));
        add(e, "Auto Save Delay", "files.autoSaveDelay", "How long a file is left alone before it is saved, in milliseconds.", self.setting_number("files.autoSaveDelay", s.auto_save_delay_ms as f64, 500.0, (500.0, 60_000.0), cx));
        add(e, "Format On Save", "editor.formatOnSave", "Run the language server's formatter when saving.", self.setting_switch("editor.formatOnSave", s.format_on_save, BOOL, cx));
        add(e, "Trim Trailing Whitespace", "files.trimTrailingWhitespace", "Remove spaces at the end of lines when saving.", self.setting_switch("files.trimTrailingWhitespace", s.trim_trailing_whitespace, BOOL, cx));
        add(e, "Insert Final Newline", "files.insertFinalNewline", "End the file with a new line when saving.", self.setting_switch("files.insertFinalNewline", s.insert_final_newline, BOOL, cx));
        add(e, "Trim Final Newlines", "files.trimFinalNewlines", "Remove extra empty lines at the end of the file when saving.", self.setting_switch("files.trimFinalNewlines", s.trim_final_newlines, BOOL, cx));

        let e = "Workbench";
        let themes: Vec<_> = THEME_NAMES.iter().map(|name| (*name, json(name), s.theme == *name)).collect();
        add(e, "Color Theme", "workbench.colorTheme", "Extension themes are chosen in the command palette (Color Theme).", self.setting_choice("workbench.colorTheme", &themes, cx));
        let icon_theme = self.setting_button("settings-icon-theme", &s.icon_theme, false).on_click(cx.listener(|this, _, _, cx| {
            this.run_command(Command::ChangeIconTheme, false, cx);
            cx.notify();
        }));
        add(e, "File Icon Theme", "workbench.iconTheme", "Install one from Extensions (try \"Material Icon Theme\"), then pick it here.", Placed::Beside(icon_theme.into_any_element()));
        add(e, "Interface Font", "workbench.fontFamily", "The font of menus, tabs, lists and dialogs. Leave it empty for the usual one.", self.setting_text(SettingsField::UiFont, &self.ui_font, cx));
        let motions = [("Like the System", "auto", ReduceMotion::Auto), ("Reduced", "on", ReduceMotion::On), ("Full", "off", ReduceMotion::Off)].map(|(label, id, mode)| (label, json(id), s.reduce_motion == mode));
        add(e, "Motion", "workbench.reduceMotion", "Whether menus, dialogs and notifications fade in or appear at once.", self.setting_choice("workbench.reduceMotion", &motions, cx));
        add(e, "Preview Tabs", "workbench.editor.enablePreview", "A single click in the Explorer opens a tab that the next click replaces.", self.setting_switch("workbench.editor.enablePreview", s.enable_preview, BOOL, cx));
        add(e, "Side by Side Diffs", "diffEditor.renderSideBySide", "Show changes in two columns instead of one.", self.setting_switch("diffEditor.renderSideBySide", s.diff_side_by_side, BOOL, cx));
        add(e, "Confirm Drag and Drop", "explorer.confirmDragAndDrop", "Ask before a file or folder dragged in the Explorer is moved.", self.setting_switch("explorer.confirmDragAndDrop", s.confirm_drag_and_drop, BOOL, cx));

        let e = "Language Servers";
        add(e, "Start Automatically", "lsp.autoStart", "Start the servers for your project's languages when a folder opens.", self.setting_switch("lsp.autoStart", s.lsp_autostart, BOOL, cx));
        add(e, "Inlay Hints", "editor.inlayHints.enabled", "Show types and parameter names inside lines.", self.setting_switch("editor.inlayHints.enabled", s.inlay_hints, ON_OFF, cx));
        add(e, "Code Lens", "editor.codeLens", "Show references and similar notes at the end of lines.", self.setting_switch("editor.codeLens", s.code_lens, BOOL, cx));
        add(e, "Semantic Highlighting", "editor.semanticHighlighting.enabled", "Colour code by what the language server says it is.", self.setting_switch("editor.semanticHighlighting.enabled", s.semantic_highlighting, BOOL, cx));
        add(e, "Format On Type", "editor.formatOnType", "Tidy the line after typing ; or } or a new line.", self.setting_switch("editor.formatOnType", s.format_on_type, BOOL, cx));

        let e = "Claude";
        let modes = PermissionMode::ALL.map(|mode| (mode.label(), json(mode.id()), s.claude_mode == mode));
        add(e, "Permission Mode", "claude.permissionMode", "What Claude may do without asking you first, from the next start. The chat has a button for right now.", self.setting_choice("claude.permissionMode", &modes, cx));
        add(e, "Show Thinking", "claude.showThinking", "Show a summary of Claude's thinking in the chat.", self.setting_switch("claude.showThinking", s.claude_show_thinking, BOOL, cx));

        let e = "AI Commit Messages";
        let provider = s.ai_provider.label();
        let providers: Vec<_> = forge_core::ai::Provider::ALL.into_iter().map(|p| (p.label(), json(p.id()), s.ai_provider == p)).collect();
        add(e, "Provider", "ai.provider", "Who writes commit messages. Gemini is called through its OpenAI-compatible endpoint, so both use the same request.", self.setting_choice("ai.provider", &providers, cx));
        add(e, "Model", s.active_ai_model_key(), &format!("The {provider} model that writes commit messages."), self.setting_text(SettingsField::Model, s.ai_provider.default_model(), cx));
        let keys = div()
            .flex()
            .flex_row()
            .gap_2()
            .child(self.setting_button("settings-key-set", "Enter key...", false).on_click(cx.listener(|this, _, _, cx| {
                this.close_settings();
                this.run_command(Command::AiSetKey, false, cx);
                cx.notify();
            })))
            .child(self.setting_button("settings-key-forget", "Forget key", false).on_click(cx.listener(|this, _, _, cx| {
                this.forget_ai_key();
                cx.notify();
            })));
        add(e, &format!("{provider} API Key"), "", &format!("Saved once, {}. Get one at {}.", forge_core::ai::KEY_STORE, s.ai_provider.key_page()), Placed::Beside(keys.into_any_element()));
        rows
    }

    /// A setting's name and what it does on the left, its control on the right.
    fn render_setting(&self, row: Row, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let handle = self.settings_rows.borrow_mut().entry(row.title.clone()).or_insert_with(|| cx.focus_handle()).clone();
        let typing = self.settings_field.filter(|f| *f != SettingsField::Search).and_then(|f| f.setting(&self.settings)).is_some_and(|(key, _)| key == row.key);
        let (scroll, shown, title) = (self.settings_scroll.clone(), self.settings_shown.clone(), row.title.clone());
        // When the keyboard gets to a row that is scrolled away, bring it into view, once: the wheel can move on from there.
        let into_view = canvas(
            move |bounds, window, cx| {
                if !(typing || handle.contains_focused(window, cx)) || *shown.borrow() == title {
                    return;
                }
                *shown.borrow_mut() = title;
                let page = scroll.bounds();
                let over = (page.top() - bounds.top()).max(px(0.0)) - (bounds.bottom() - page.bottom()).max(px(0.0));
                if over != px(0.0) {
                    let mut offset = scroll.offset();
                    offset.y = (offset.y + over).clamp(-scroll.max_offset().height, px(0.0));
                    scroll.set_offset(offset);
                    // This frame is already laid out: draw another.
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| (),
        );
        let text = div()
            .flex()
            .flex_col()
            .gap(rems(0.125))
            .min_w_0()
            .child(div().font_weight(FontWeight::MEDIUM).child(row.title.clone()))
            .child(div().text_xs().text_color(rgb(t.dim)).child(row.description));
        let content = match row.control {
            Placed::Beside(control) => div().w_full().flex().flex_row().items_center().justify_between().gap_4().child(text.flex_1()).child(div().flex_none().child(control)),
            Placed::Under(control) => div().w_full().flex().flex_col().gap(rems(0.5)).child(text.w_full()).child(control),
        };
        let row_focus = self.settings_rows.borrow()[&row.title].clone();
        div()
            .relative()
            .track_focus(&row_focus)
            .w(px(width))
            .py(rems(0.75))
            .border_b_1()
            .border_color(rgb(t.border))
            .child(into_view.absolute().size_full())
            .child(content)
            .into_any_element()
    }

    pub fn render_settings(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.settings_open {
            return None;
        }
        let t = self.theme.clone();
        let left = if self.sidebar_visible { self.sidebar_width() } else { 0.0 };
        let query = self.settings_inputs[SettingsField::Search as usize].text().trim().to_owned();
        let all = self.setting_rows(cx);
        let total = all.len();
        let rows: Vec<Row> = all.into_iter().filter(|r| found(&query, r.section, &r.title, &r.description, r.key)).collect();
        let summary = match (query.is_empty(), rows.len()) {
            (true, _) => "Changes are saved to settings.json and apply immediately.".to_owned(),
            (false, 0) => format!("No setting matches \"{query}\". More can be set in settings.json."),
            (false, 1) => format!("1 of {total} settings"),
            (false, n) => format!("{n} of {total} settings"),
        };

        let header = div()
            .w_full()
            .max_w(rems(46.0))
            .px(rems(2.0))
            .pt(rems(1.5))
            .pb(rems(0.75))
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(rems(1.5)).font_weight(FontWeight::BOLD).child("Settings"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .child(self.setting_button("settings-json", "Open settings.json", false).on_click(cx.listener(|this, _, _, cx| {
                                this.close_settings();
                                this.run_command(Command::OpenSettingsJson, false, cx);
                                cx.notify();
                            })))
                            .child(self.setting_button("settings-close", "×", false).tooltip(self.tooltip("Close (Escape)", None)).on_click(cx.listener(|this, _, _, cx| {
                                this.close_settings();
                                cx.notify();
                            }))),
                    ),
            )
            .child(div().track_focus(&self.settings_handles[SettingsField::Search as usize]).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(self.render_input(
                &self.settings_inputs[SettingsField::Search as usize],
                InputField::Settings(SettingsField::Search),
                "Search settings",
                self.settings_field == Some(SettingsField::Search),
                cx,
            )))
            .child(div().text_xs().text_color(rgb(t.dim)).child(summary));

        // An exact width: inside a scrolling page a share of it is worth nothing when text is measured, which then takes
        // one letter to a line. A rem is 16 pixels at the usual text size of 14.
        let rem = 16.0 * self.settings.font_size / 14.0;
        let width = ((self.viewport.0 - left - self.claude_width()).min(46.0 * rem) - 4.0 * rem).max(10.0 * rem);

        // The page's scroll range is measured from this box, and wrapped descriptions paint taller than they measure, so
        // without the room at the end the last rows stay out of reach.
        let mut content = div().flex().flex_col().flex_none().w(px(width)).pb(rems(8.0));
        let mut section = "";
        for row in rows {
            if row.section != section {
                let first = section.is_empty();
                section = row.section;
                content = content.child(div().pt(rems(if first { 0.5 } else { 1.5 })).pb(rems(0.25)).text_xs().font_weight(FontWeight::BOLD).text_color(rgb(t.info)).child(section.to_uppercase()));
            }
            content = content.child(self.render_setting(row, width, cx));
        }

        let page = div()
            .absolute()
            .top(px(crate::menu_bar::MENU_BAR_HEIGHT))
            .left(px(left))
            .right(px(self.claude_width()))
            .bottom(rems(1.5))
            .bg(rgb(t.bg))
            .text_color(rgb(t.text))
            .occlude()
            .flex()
            .flex_col()
            .font_family(self.ui_font.clone())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.leave_setting_field(true);
                this.focus = Focus::Editor;
                window.focus(&this.focus_handle);
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(self.part_marker(Part::Settings))
            .child(div().flex().flex_none().justify_center().child(header))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(rgb(t.border))
                    .child(crate::scroll::scroll_page("settings-page").size_full().track_scroll(&self.settings_scroll).child(content))
                    .child(self.scrollbar(("settings", 0), &self.settings_scroll, 2.0)),
            );
        Some(self.appear("settings-appear", page))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_found_by_every_word_wherever_it_is() {
        let hit = |q: &str| found(q, "Files", "Auto Save Delay", "How long a file is left alone before it is saved, in milliseconds.", "files.autoSaveDelay");
        assert!(hit("") && hit("  ") && hit("delay") && hit("save AUTO") && hit("files.autosave") && hit("milliseconds file"));
        assert!(!hit("auto save font"));
    }
}
