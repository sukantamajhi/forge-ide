//! Pop-up notifications in the bottom right corner. The status bar says what is going on; what went wrong, and what
//! an extension wants the user to read, comes here, where it is not missed.

use std::time::{Duration, Instant};

use gpui::{div, prelude::*, px, rems, rgb, AnyElement, ClipboardItem, Context, MouseButton, MouseDownEvent, SharedString};

use crate::controls::Control;
use crate::workspace::Workspace;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeKind {
    Error,
    Warning,
    Info,
}

pub(crate) struct Notice {
    id: usize,
    kind: NoticeKind,
    text: SharedString,
    /// The language server it offers to install.
    offer: Option<SharedString>,
    shown: Instant,
}

/// The notifications on screen, oldest first.
#[derive(Default)]
pub(crate) struct Notices {
    items: Vec<Notice>,
    next: usize,
    /// The one under the pointer: it is being read, so it does not close by itself.
    hovered: Option<usize>,
}

/// More than this at once is a wall nobody reads: the oldest makes room.
const MOST: usize = 3;
/// How long a notification stays. Errors and questions stay until they are closed.
const STAY: Duration = Duration::from_secs(10);
const SHOWN_LINES: usize = 6;
const SHOWN_CHARS: usize = 400;

impl Notices {
    pub fn push(&mut self, kind: NoticeKind, text: impl Into<SharedString>) {
        self.add(kind, text.into(), None);
    }

    /// Ask whether to install the language server `key`.
    pub fn offer(&mut self, text: impl Into<SharedString>, key: impl Into<SharedString>) {
        self.add(NoticeKind::Info, text.into(), Some(key.into()));
    }

    pub fn has_offer(&self) -> bool {
        self.items.iter().any(|n| n.offer.is_some())
    }

    fn add(&mut self, kind: NoticeKind, text: SharedString, offer: Option<SharedString>) {
        // Said again, it moves to the front instead of piling up.
        self.items.retain(|n| n.text != text);
        self.next += 1;
        self.items.push(Notice { id: self.next, kind, text, offer, shown: Instant::now() });
        let extra = self.items.len().saturating_sub(MOST);
        self.items.drain(..extra);
    }

    fn close(&mut self, id: usize) {
        self.items.retain(|n| n.id != id);
    }

    /// Close the newest one. False if there is none.
    pub fn close_newest(&mut self) -> bool {
        self.items.pop().is_some()
    }

    /// Close those that have been up long enough. True if any was.
    pub fn expire(&mut self, now: Instant) -> bool {
        let (before, hovered) = (self.items.len(), self.hovered);
        self.items.retain(|n| n.kind == NoticeKind::Error || n.offer.is_some() || hovered == Some(n.id) || now.duration_since(n.shown) < STAY);
        self.items.len() != before
    }

    fn hover(&mut self, id: usize, over: bool) {
        if over {
            self.hovered = Some(id);
        } else if self.hovered == Some(id) {
            self.hovered = None;
            // Leaving starts its time again.
            if let Some(notice) = self.items.iter_mut().find(|n| n.id == id) {
                notice.shown = Instant::now();
            }
        }
    }
}

/// The start of a long message, such as everything git printed. Copy gives all of it.
fn shortened(text: &str) -> String {
    let text = text.trim();
    let mut short = text.lines().take(SHOWN_LINES).collect::<Vec<_>>().join("\n");
    if let Some((cut, _)) = short.char_indices().nth(SHOWN_CHARS) {
        short.truncate(cut);
    }
    if short.len() < text.lines().collect::<Vec<_>>().join("\n").len() {
        short.push('…');
    }
    short
}

impl Workspace {
    /// Something the user asked for went wrong.
    pub(crate) fn fail(&mut self, text: impl Into<SharedString>) {
        // It ends whatever the status bar said was under way ("Installing...").
        self.set_status("");
        self.notices.push(NoticeKind::Error, text);
    }

    /// Something cannot be done until the user does something else first.
    pub(crate) fn warn(&mut self, text: impl Into<SharedString>) {
        self.notices.push(NoticeKind::Warning, text);
    }

    pub(crate) fn render_notices(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.notices.items.is_empty() {
            return None;
        }
        let t = &self.theme;
        let button = |id: (&'static str, usize), icon: char, tip: &str| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(rems(1.5))
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t.tab_active)))
                .tooltip(self.tooltip(tip, None))
                .control(&self.stop())
                .child(crate::icons::glyph(icon, 1.0, t.dim))
        };
        let cards = self.notices.items.iter().map(|notice| {
            let (id, text) = (notice.id, notice.text.clone());
            let (icon, color) = match notice.kind {
                NoticeKind::Error => (crate::codicons::ERROR, t.error),
                NoticeKind::Warning => (crate::codicons::WARNING, t.warning),
                NoticeKind::Info => (crate::codicons::INFO, t.info),
            };
            let body = div().flex_1().min_w_0().py(rems(0.125)).flex().flex_col().gap_2().child(div().text_sm().line_height(rems(1.25)).child(shortened(&notice.text)));
            let offer = notice.offer.clone();
            let install = offer.clone().map(|key| {
                div()
                    .id(("notice-install", id))
                    .mb_1()
                    .px_3()
                    .py_1()
                    .flex_none()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_sm()
                    .bg(rgb(t.button))
                    .text_color(rgb(t.button_text))
                    .hover(|s| s.opacity(0.9))
                    .control(&self.stop())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.notices.close(id);
                        this.answer_offer(&key, true);
                        cx.notify();
                    }))
                    .child("Install")
            });
            let card = div()
                .id(("notice", id))
                .flex()
                .flex_row()
                .items_start()
                .gap_2()
                .w_full()
                .pl_3()
                .pr_1()
                .py_1()
                .bg(rgb(t.popup))
                .border_1()
                .border_color(rgb(t.border))
                .rounded_md()
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
                .on_mouse_down(MouseButton::Right, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
                .on_hover(cx.listener(move |this, over: &bool, _, _| this.notices.hover(id, *over)))
                // The icon and the first line sit on the buttons' middle.
                .child(div().h(rems(1.5)).flex().flex_none().items_center().child(crate::icons::glyph(icon, 1.0, color)))
                .child(body.children(install.map(|button| div().flex().flex_row().child(button))))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_none()
                        .child(button(("notice-copy", id), crate::codicons::COPY, "Copy").on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                            this.set_status("Copied the message");
                            cx.notify();
                        })))
                        .child(button(("notice-close", id), crate::codicons::CLOSE, if offer.is_some() { "Do not offer this again" } else { "Close" }).on_click(cx.listener(move |this, _, _, cx| {
                            this.notices.close(id);
                            if let Some(key) = &offer {
                                this.answer_offer(key, false);
                            }
                            cx.notify();
                        }))),
                );
            self.appear(("notice-appear", id), card)
        });
        // Beside the Claude chat, not over the box one types in.
        let room = self.viewport.0 - self.claude_width() - 32.0;
        Some(
            div()
                .absolute()
                .bottom(rems(2.25))
                .right(px(self.claude_width() + 16.0))
                .w(rems(26.0))
                .max_w(px(room.max(200.0)))
                .flex()
                .flex_col()
                .gap_2()
                .font_family(self.ui_font.clone())
                .text_color(rgb(t.text))
                .children(cards)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(notices: &Notices) -> Vec<&str> {
        notices.items.iter().map(|n| n.text.as_ref()).collect()
    }

    #[test]
    fn repeats_do_not_pile_up_and_the_oldest_makes_room() {
        let mut notices = Notices::default();
        for text in ["a", "b", "a"] {
            notices.push(NoticeKind::Error, text);
        }
        assert_eq!(texts(&notices), ["b", "a"]);
        for text in ["c", "d"] {
            notices.push(NoticeKind::Error, text);
        }
        assert_eq!(texts(&notices), ["a", "c", "d"]);
        assert!(notices.close_newest());
        assert_eq!(texts(&notices), ["a", "c"]);
        assert!(!Notices::default().close_newest());
    }

    #[test]
    fn a_question_stays_until_it_is_answered() {
        let mut notices = Notices::default();
        assert!(!notices.has_offer());
        notices.offer("Install it?", "python");
        assert!(!notices.expire(Instant::now() + STAY * 2));
        assert!(notices.has_offer() && notices.close_newest() && !notices.has_offer());
    }

    #[test]
    fn errors_stay_and_the_rest_closes_unless_it_is_being_read() {
        let mut notices = Notices::default();
        notices.push(NoticeKind::Error, "error");
        notices.push(NoticeKind::Warning, "warning");
        notices.push(NoticeKind::Info, "info");
        assert!(!notices.expire(Instant::now()));
        let reading = notices.items[1].id;
        notices.hover(reading, true);
        let later = Instant::now() + STAY;
        assert!(notices.expire(later));
        assert_eq!(texts(&notices), ["error", "warning"]);
        notices.hover(reading, false);
        assert!(!notices.expire(Instant::now()), "its time starts again when the pointer leaves");
        assert!(notices.expire(Instant::now() + STAY));
        assert_eq!(texts(&notices), ["error"]);
    }

    #[test]
    fn long_messages_are_shortened() {
        assert_eq!(shortened("  one line\n"), "one line");
        assert_eq!(shortened("a\r\nb"), "a\nb");
        let many = (1..=20).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        assert_eq!(shortened(&many), "1\n2\n3\n4\n5\n6…");
        assert_eq!(shortened(&"é".repeat(1000)).chars().count(), SHOWN_CHARS + 1);
    }
}
