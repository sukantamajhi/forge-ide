//! Reaching the buttons with the keyboard. F6 goes from one part of the window to the next; in a part, Tab and the arrows
//! move between its buttons, Enter and Space press one, and Escape goes back to typing.
//!
//! Text keeps its own idea of where the keyboard is (`Workspace::focus`) while GPUI's focus rests on the window. A button
//! takes GPUI's focus only from the keyboard, never from a click, so the ring drawn around it shows only to who needs it.

use gpui::{div, prelude::*, rems, rgb, App, Context, Div, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, SharedString, Stateful, Window};

use crate::workspace::{Focus, PanelView, SidebarView, Workspace};

/// A part of the window whose buttons can be reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Title,
    Sidebar,
    Tabs,
    /// The text of the editor, which has no buttons, or a page that takes its place.
    Editor,
    Find,
    Panel,
    Claude,
    Status,
    Settings,
    /// Resolving conflicts, or an interactive rebase.
    Page,
}

/// The parts F6 goes through, in order.
const ROUND: [Part; 7] = [Part::Title, Part::Sidebar, Part::Tabs, Part::Editor, Part::Panel, Part::Claude, Part::Status];
const PARTS: usize = Part::Page as usize + 1;

/// What is on top: only its buttons can be reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layer {
    Window,
    Settings,
    Page,
    /// A dialog or a picker.
    Covered,
}

/// Where the keyboard was when a button was pressed with it.
type Place = (Focus, SidebarView, bool, Option<usize>);

pub(crate) struct Controls {
    /// An unseen element at the start of each part, to begin from.
    markers: [FocusHandle; PARTS],
    /// The part F6 went to last.
    part: Part,
    /// F6 was pressed: go to the next part (or the previous one) as soon as its buttons are there.
    go: Option<bool>,
    /// Enter or Space went down on a button, which is pressed when the key comes up.
    pressing: Option<Place>,
    /// The button that gave the keyboard to a box for text, to go on from.
    back: Option<FocusHandle>,
    drawn: Layer,
    /// A button has the keyboard, so no text does.
    pub on_button: bool,
}

impl Controls {
    pub fn new(cx: &App) -> Self {
        Self { markers: std::array::from_fn(|_| cx.focus_handle()), part: Part::Editor, go: None, pressing: None, back: None, drawn: Layer::Window, on_button: false }
    }
}

/// The part after `from` (or before it) among those that are there.
fn next_part(from: Part, forward: bool, there: impl Fn(Part) -> bool) -> Part {
    let at = ROUND.iter().position(|p| *p == from).unwrap_or(3);
    let step = if forward { 1 } else { ROUND.len() - 1 };
    (1..=ROUND.len()).map(|n| ROUND[(at + n * step) % ROUND.len()]).find(|p| there(*p)).unwrap_or(from)
}

/// Whether the keyboard can stop at a button, and what it looks like when it does.
#[derive(Clone)]
pub(crate) struct Stop {
    on: bool,
    ring: u32,
    /// The colour of the main buttons, on which the ring takes the colour of their text.
    button: (u32, u32),
    window: FocusHandle,
}

pub(crate) trait Control {
    /// Make this a button for the mouse and the keyboard: it dims while pressed, and Tab can reach it.
    fn control(self, stop: &Stop) -> Self;

    /// As `control`, for a button that shows only while the pointer is over the row it is in, or the keyboard is on it.
    fn control_in_row(self, stop: &Stop, row: impl Into<SharedString>) -> Self;
}

impl Control for Stateful<Div> {
    fn control(self, stop: &Stop) -> Self {
        let window = stop.window.clone();
        let mut this = self;
        let main = this.style().background == Some(rgb(stop.button.0).into());
        let ring = if main { stop.button.1 } else { stop.ring };
        let border = this.style().border_widths.clone();
        if border.top.is_none() && border.right.is_none() && border.bottom.is_none() && border.left.is_none() {
            // Room for the ring, so that nothing moves when it is drawn.
            this = this.border_1().border_color(gpui::transparent_black());
        }
        this.active(|s| s.opacity(0.65)).when(stop.on, |d| {
            d.tab_index(0)
                .focus(move |s| s.border_1().border_color(rgb(ring)))
                // A click leaves the keyboard with the text. This runs before GPUI would move it here.
                .on_mouse_down(MouseButton::Left, move |_, w, _| {
                    w.focus(&window);
                    w.prevent_default();
                })
        })
    }

    fn control_in_row(self, stop: &Stop, row: impl Into<SharedString>) -> Self {
        let ring = stop.ring;
        // Not `invisible`, which the keyboard would pass over.
        self.opacity(0.0).group_hover(row, |s| s.opacity(1.0)).control(stop).when(stop.on, |d| d.focus(move |s| s.opacity(1.0).border_1().border_color(rgb(ring))))
    }
}

impl Stop {
    /// For a button drawn on the colour of the main buttons.
    pub fn on_main(mut self) -> Self {
        self.ring = self.button.1;
        self
    }

    pub fn is_on(&self) -> bool {
        self.on
    }
}

impl Workspace {
    fn layer(&self) -> Layer {
        if self.overlay.is_some() {
            Layer::Covered
        } else if self.conflict_page.is_some() || self.rebase_open() {
            Layer::Page
        } else if self.settings_open {
            Layer::Settings
        } else {
            Layer::Window
        }
    }

    /// For the buttons of the window itself.
    pub(crate) fn stop(&self) -> Stop {
        self.stop_in(Layer::Window)
    }

    pub(crate) fn stop_in(&self, layer: Layer) -> Stop {
        self.stop_when(self.layer() == layer)
    }

    pub(crate) fn stop_when(&self, on: bool) -> Stop {
        Stop { on, ring: self.theme.info, button: (self.theme.button, self.theme.button_text), window: self.focus_handle.clone() }
    }

    /// A button of a page that covers the tabs.
    pub(crate) fn page_button(&self, id: impl Into<SharedString>, label: &str, main: bool) -> Stateful<Div> {
        let t = &self.theme;
        div()
            .id(id.into())
            .flex_none()
            .h(rems(1.75))
            .px_3()
            .flex()
            .items_center()
            .rounded_sm()
            .cursor_pointer()
            .text_sm()
            .bg(rgb(if main { t.button } else { t.tab_active }))
            .text_color(rgb(if main { t.button_text } else { t.text }))
            .hover(|s| s.opacity(0.85))
            .control(&self.stop_in(Layer::Page))
            .child(label.to_owned())
    }

    /// The pages that lie over the tabs give way to a file that is opened. What was chosen for a rebase is kept, and the
    /// status bar leads back to it.
    pub(crate) fn uncover_tabs(&mut self) {
        self.conflict_page = None;
        if let Some(page) = self.rebase_page.as_mut() {
            page.hidden = true;
        }
        if self.settings_open {
            self.close_settings();
        }
    }

    /// Goes before the buttons of `part`.
    pub(crate) fn part_marker(&self, part: Part) -> Div {
        div().absolute().track_focus(&self.controls.markers[part as usize])
    }

    /// F6 and Shift+F6.
    pub(crate) fn go_to_part(&mut self, forward: bool) {
        self.controls.go = Some(forward);
    }

    fn part_there(&self, part: Part) -> bool {
        match part {
            Part::Sidebar => self.sidebar_visible,
            Part::Tabs => self.active_ix().is_some(),
            Part::Panel => self.panel_visible,
            Part::Claude => self.claude_visible,
            Part::Title | Part::Editor | Part::Status => true,
            Part::Find | Part::Settings | Part::Page => false,
        }
    }

    /// The part the text that has the keyboard is in.
    fn text_part(&self) -> Part {
        if self.layer() == Layer::Page {
            return Part::Page;
        }
        match self.focus {
            Focus::Editor => Part::Editor,
            Focus::Find => Part::Find,
            Focus::Explorer | Focus::Search | Focus::Scm | Focus::Extensions | Focus::Views => Part::Sidebar,
            Focus::Terminal => Part::Panel,
            Focus::Claude => Part::Claude,
        }
    }

    fn place(&self) -> Place {
        (self.focus, self.sidebar_view, self.sidebar_visible, self.rebase_page.as_ref().filter(|p| !p.hidden).and_then(|p| p.focus).or(self.conflict_page.as_ref().and_then(|p| p.editing)))
    }

    /// Settle where the keyboard is, before drawing: a part asked for with F6, or back to the text when what the button
    /// did (or something that opened) took the keyboard elsewhere.
    pub(crate) fn settle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let layer = self.layer();
        let place = self.place();
        let moved = self.controls.pressing.is_some_and(|before| before != place);
        let uncovered = layer != self.controls.drawn;
        if moved || uncovered {
            self.controls.pressing = None;
            self.controls.drawn = layer;
            self.controls.back = window.focused(cx).filter(|_| moved && !uncovered && place.3.is_some());
            window.focus(&self.focus_handle);
        }
        if self.controls.go.is_some() {
            if uncovered {
                // The buttons that were covered can be reached once they have been drawn again.
                cx.on_next_frame(window, |this, window, cx| this.move_to_part(window, cx));
            } else {
                self.move_to_part(window, cx);
            }
        }
        self.controls.on_button = !self.focus_handle.is_focused(window);
    }

    fn move_to_part(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(forward) = self.controls.go.take().filter(|_| self.layer() == Layer::Window) {
            let from = if self.focus_handle.is_focused(window) { self.text_part() } else { self.controls.part };
            // Find belongs to the editor.
            let from = if from == Part::Find { Part::Editor } else { from };
            let part = next_part(from, forward, |p| self.part_there(p));
            self.enter_part(part, window, cx);
        }
    }

    fn enter_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        self.controls.part = part;
        // Where there is text or a list, that comes first; Tab goes on to the buttons.
        let text = match part {
            Part::Editor => Some(Focus::Editor),
            Part::Sidebar => Some(match self.sidebar_view {
                SidebarView::Explorer => Focus::Explorer,
                SidebarView::Search => Focus::Search,
                SidebarView::Git => Focus::Scm,
                SidebarView::Extensions => Focus::Extensions,
                SidebarView::Views => Focus::Views,
            }),
            Part::Panel if self.panel_view == PanelView::Terminal && !self.terminals.is_empty() => Some(Focus::Terminal),
            Part::Claude => Some(Focus::Claude),
            _ => None,
        };
        if let Some(focus) = text {
            self.focus = focus;
            if focus == Focus::Views {
                self.focus_views();
            }
            if focus == Focus::Explorer && self.explorer_selected.is_none() {
                self.explorer_selected = Some(0);
            }
            window.focus(&self.focus_handle);
        } else {
            window.focus(&self.controls.markers[part as usize]);
            window.focus_next();
        }
        cx.notify();
    }

    /// Whether the tab in front is a page: an extension, a picture, or a diff side by side.
    pub(crate) fn shows_page(&self) -> bool {
        self.active_doc().is_some_and(|d| d.is_page()) || (self.settings.diff_side_by_side && self.active_diff_target().is_some())
    }

    /// Whether Tab leaves the text for the buttons beside it. In an editor and a terminal it is a key like any other.
    fn tab_leaves_text(&self, back: bool) -> bool {
        match self.layer() {
            Layer::Covered => false,
            Layer::Settings | Layer::Page => true,
            Layer::Window => match self.focus {
                // A page has buttons and no text.
                Focus::Editor => self.shows_page(),
                Focus::Terminal => false,
                Focus::Explorer | Focus::Scm | Focus::Extensions | Focus::Views => true,
                // Tab goes to the box for the replacement first.
                Focus::Search => !self.search.replace_open || self.search.replace_focused != back,
                Focus::Find => !self.find.replace_visible || self.find.focus_replace != back,
                Focus::Claude => !back && self.claude.mention.is_none(),
            },
        }
    }

    fn step_focus(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            if let Some(field) = self.settings_field {
                self.leave_setting_field(true);
                window.focus(&self.settings_handles[field as usize]);
            } else if self.focus_handle.is_focused(window) {
                window.focus(&self.controls.markers[Part::Settings as usize]);
            }
        } else if self.focus_handle.is_focused(window) {
            if let Some(page) = self.rebase_page.as_mut() {
                page.focus = None;
            }
            let part = self.text_part();
            self.controls.part = part;
            window.focus(&self.controls.back.take().unwrap_or_else(|| self.controls.markers[part as usize].clone()));
        }
        if back {
            window.focus_prev();
        } else {
            window.focus_next();
        }
        if self.settings_open {
            // A text box takes the keys the way every other one does.
            if let Some(field) = crate::settings_view::SettingsField::ALL.into_iter().find(|f| self.settings_handles[*f as usize].is_focused(window)) {
                self.enter_setting_field(field);
                window.focus(&self.focus_handle);
            }
        }
        cx.notify();
    }

    /// Every key press comes here first.
    pub(crate) fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.controls.pressing = None;
        self.wake_caret();
        let k = &event.keystroke;
        let m = k.modifiers;
        let plain = !m.control && !m.alt && !m.platform;
        // An open menu takes the arrows, Enter and Escape.
        if self.context_menu.is_none() {
            if self.focus_handle.is_focused(window) {
                if k.key == "tab" && plain && self.tab_leaves_text(m.shift) {
                    return self.step_focus(m.shift, window, cx);
                }
            } else {
                match k.key.as_str() {
                    "tab" if plain => return self.step_focus(m.shift, window, cx),
                    "right" | "down" if plain && !m.shift => return self.step_focus(false, window, cx),
                    "left" | "up" if plain && !m.shift => return self.step_focus(true, window, cx),
                    "enter" | "space" if plain && !m.shift => {
                        if !event.is_held {
                            self.controls.pressing = Some(self.place());
                        }
                        return;
                    }
                    "escape" if plain => {
                        // The tabs belong to the editor, whatever F6 went through on the way to them.
                        if self.controls.part == Part::Tabs {
                            self.focus = Focus::Editor;
                        }
                        window.focus(&self.focus_handle);
                        cx.notify();
                        return;
                    }
                    // Letters mean nothing to a button, and must not land in the text.
                    _ if plain && is_text(k) => return,
                    "f6" => {}
                    _ => window.focus(&self.focus_handle),
                }
            }
        }
        self.on_key_down(event, cx);
        // At once, for the next key to go to the right place.
        if self.controls.go.is_some() && self.layer() == self.controls.drawn {
            self.move_to_part(window, cx);
        }
    }

    /// GPUI presses the focused button when Enter or Space comes up. That must not happen when the key went down
    /// somewhere else: on a command in the palette, say, that then moved the keyboard to a button.
    pub(crate) fn key_up(&mut self, event: &KeyUpEvent, window: &mut Window) {
        if matches!(event.keystroke.key.as_str(), "enter" | "space") && self.controls.pressing.is_none() {
            window.prevent_default();
        }
    }
}

/// Whether the key types a character (or edits one) rather than being a key of its own, such as F5.
fn is_text(k: &Keystroke) -> bool {
    k.key.chars().count() == 1 || k.key_char.is_some() || matches!(k.key.as_str(), "backspace" | "delete")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f6_goes_round_the_parts_that_are_there() {
        let all = |_: Part| true;
        assert_eq!(next_part(Part::Editor, true, all), Part::Panel);
        assert_eq!(next_part(Part::Editor, false, all), Part::Tabs);
        assert_eq!(next_part(Part::Status, true, all), Part::Title);
        assert_eq!(next_part(Part::Title, false, all), Part::Status);
        let bare = |p: Part| matches!(p, Part::Title | Part::Editor | Part::Status);
        assert_eq!(next_part(Part::Editor, true, bare), Part::Status);
        assert_eq!(next_part(Part::Editor, false, bare), Part::Title);
        // The part it was in has been closed meanwhile.
        assert_eq!(next_part(Part::Panel, true, bare), Part::Status);
        assert_eq!(next_part(Part::Editor, true, |_| false), Part::Editor);
    }

    #[test]
    fn letters_are_text_and_function_keys_are_not() {
        let key = |s: &str| Keystroke::parse(s).unwrap();
        assert!(is_text(&key("a")) && is_text(&key("backspace")));
        assert!(!is_text(&key("f5")) && !is_text(&key("pagedown")));
    }
}
