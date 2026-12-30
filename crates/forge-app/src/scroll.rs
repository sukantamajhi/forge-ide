//! Shared scroll containers. GPUI sizes a scroll area's range from the bounds of its *direct* children
//! only, so the container has to let those children be as tall as their content. Build scrollable
//! pages with these instead of repeating `overflow_y_scroll()` by hand.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{canvas, div, fill, point, prelude::*, px, rems, rgb, rgba, size, Bounds, CursorStyle, DispatchPhase, Div, ElementId, HitboxBehavior, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollHandle, Stateful};

/// Make a scrolling element move only along the axis the wheel turns. Without this a list that scrolls vertically also
/// treats a sideways swipe as a vertical one and drifts down the page while the text moves sideways.
pub fn restrict_to_axis<T: gpui::Styled>(mut element: T) -> T {
    element.style().restrict_scroll_to_axis = Some(true);
    element
}

/// A vertically scrolling page holding one centred content column. The caller gives it its size. The
/// column keeps its natural height, so the page scrolls when the column is taller than the page.
pub fn scroll_page(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .overflow_y_scroll()
        .flex()
        .justify_center()
        // A flex row stretches its child to the page's height by default. Then the content never
        // measures taller than the page and there is nothing to scroll.
        .items_start()
}

/// A scrolling page drawn over the editor area (Settings): it covers everything between the sidebar and the Claude chat
/// down to the status bar and swallows mouse input.
pub fn overlay_page(id: impl Into<ElementId>, left: f32, right: f32, bg: u32, text: u32) -> Stateful<Div> {
    scroll_page(id).absolute().top(px(crate::menu_bar::MENU_BAR_HEIGHT)).left(px(left)).right(px(right)).bottom(rems(1.5)).bg(rgb(bg)).text_color(rgb(text)).occlude()
}

/// Width of the strip a scroll bar takes.
const BAR: f32 = 8.0;
const MIN_THUMB: f32 = 24.0;
/// Space between a list's right edge and its scroll bar where the sidebar's resize grip is.
pub const GRIP: f32 = 5.0;
/// Right padding for sidebar rows, so what is at their end stays clear of the scroll bar.
pub const ROW_END: f32 = GRIP + BAR + 3.0;

/// Names a scroll bar, so that a drag goes on moving the one it began on.
pub type BarId = (&'static str, usize);
/// The scroll bar being dragged, and how far below the thumb's top it was grabbed.
pub type ScrollDrag = Rc<Cell<Option<(BarId, f32)>>>;

/// `(top, height)` of the thumb in a track `track` high, when `offset` of `max` is scrolled away. `None` when everything fits.
fn thumb(track: f32, max: f32, offset: f32) -> Option<(f32, f32)> {
    if max < 1.0 || track <= MIN_THUMB {
        return None;
    }
    let height = (track * track / (track + max)).max(MIN_THUMB);
    Some(((offset / max).clamp(0.0, 1.0) * (track - height), height))
}

/// How far to scroll for the thumb's top to be at `top`.
fn offset_for(track: f32, max: f32, height: f32, top: f32) -> f32 {
    (top / (track - height).max(1.0)).clamp(0.0, 1.0) * max
}

/// A scroll bar for whatever `handle` tracks, along the right edge of the parent (which must be `relative`), `inset` from it.
/// It draws nothing when everything fits. Add it after the scrolling element: it reads what that one just measured.
pub fn scrollbar(id: BarId, handle: ScrollHandle, inset: f32, color: u32, drag: ScrollDrag) -> impl IntoElement {
    canvas(
        {
            let handle = handle.clone();
            move |bounds: Bounds<gpui::Pixels>, window, _| {
                let at = thumb(f32::from(bounds.size.height), f32::from(handle.max_offset().height), -f32::from(handle.offset().y))?;
                Some((at, window.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll)))
            }
        },
        move |bounds, state, window, _| {
            let Some(((top, height), hitbox)) = state else { return };
            let track = f32::from(bounds.size.height);
            let origin = f32::from(bounds.origin.y);
            let max = f32::from(handle.max_offset().height);
            let dragged = drag.get().is_some_and(|(bar, _)| bar == id);
            let lit = dragged || hitbox.is_hovered(window);
            let area = Bounds::new(point(bounds.origin.x + px(1.0), bounds.origin.y + px(top)), size(px(BAR - 2.0), px(height)));
            window.paint_quad(fill(area, rgba((color << 8) | if lit { 0xcc } else { 0x70 })).corner_radii(px(3.0)));
            window.set_cursor_style(CursorStyle::Arrow, &hitbox);

            let scroll_to = move |y: gpui::Pixels, grab: f32| {
                let offset = offset_for(track, max, height, f32::from(y) - origin - grab);
                handle.set_offset(point(handle.offset().x, px(-offset)));
            };
            window.on_mouse_event({
                let (drag, scroll_to, hitbox) = (drag.clone(), scroll_to.clone(), hitbox.clone());
                move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left || !hitbox.is_hovered(window) {
                        return;
                    }
                    // Pressing beside the thumb brings its middle to the pointer.
                    let within = f32::from(ev.position.y) - origin - top;
                    let grab = if (0.0..=height).contains(&within) { within } else { height / 2.0 };
                    drag.set(Some((id, grab)));
                    scroll_to(ev.position.y, grab);
                    cx.stop_propagation();
                    window.refresh();
                }
            });
            window.on_mouse_event({
                let drag = drag.clone();
                move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    match drag.get().filter(|(bar, _)| *bar == id) {
                        Some((_, grab)) if ev.pressed_button == Some(MouseButton::Left) => {
                            scroll_to(ev.position.y, grab);
                            cx.stop_propagation();
                            window.refresh();
                        }
                        // The button was let go outside the window.
                        Some(_) => {
                            drag.set(None);
                            window.refresh();
                        }
                        None if hitbox.is_hovered(window) != lit => window.refresh(),
                        None => {}
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
                if phase == DispatchPhase::Capture && drag.get().is_some_and(|(bar, _)| bar == id) {
                    drag.set(None);
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .bottom_0()
    .right(px(inset))
    .w(px(BAR))
}

impl crate::workspace::Workspace {
    /// The scroll bar of a `uniform_list`; see [`scrollbar`].
    pub(crate) fn list_scrollbar(&self, id: BarId, list: &gpui::UniformListScrollHandle, inset: f32) -> impl IntoElement {
        self.scrollbar(id, &list.0.borrow().base_handle, inset)
    }

    pub(crate) fn scrollbar(&self, id: BarId, handle: &ScrollHandle, inset: f32) -> impl IntoElement {
        scrollbar(id, handle.clone(), inset, self.theme.dim, self.scroll_drag.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thumb_shows_only_when_there_is_more_to_see_and_covers_the_track_end_to_end() {
        assert_eq!(thumb(200.0, 0.0, 0.0), None);
        assert_eq!(thumb(200.0, 200.0, 0.0), Some((0.0, 100.0)));
        assert_eq!(thumb(200.0, 200.0, 200.0), Some((100.0, 100.0)));
        let (top, height) = thumb(200.0, 1e6, 1e6).unwrap();
        assert_eq!((top + height, height), (200.0, MIN_THUMB), "a huge list keeps a thumb that can be grabbed");
    }

    #[test]
    fn dragging_the_thumb_is_the_inverse_of_drawing_it() {
        for offset in [0.0, 37.0, 900.0] {
            let (top, height) = thumb(300.0, 900.0, offset).unwrap();
            assert!((offset_for(300.0, 900.0, height, top) - offset).abs() < 0.01);
        }
        assert_eq!(offset_for(300.0, 900.0, 75.0, -50.0), 0.0);
        assert_eq!(offset_for(300.0, 900.0, 75.0, 5000.0), 900.0);
    }
}
