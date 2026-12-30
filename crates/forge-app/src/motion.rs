//! What moves: the caret blinks, and what pops up fades in, unless settings or the system ask for less.

use std::cell::Cell;
use std::time::{Duration, Instant};

use forge_core::settings::ReduceMotion;
use gpui::{Animation, AnimationExt, AnyElement, ElementId, IntoElement, Styled, Window};

use crate::workspace::Workspace;

/// How long the caret is on, then off, as in Windows.
const BLINK: Duration = Duration::from_millis(530);
/// Without a key press for this long the caret stays on: an idle window has nothing to draw.
const BLINK_FOR: Duration = Duration::from_secs(10);
const APPEAR: Duration = Duration::from_millis(120);

pub(crate) struct Motion {
    /// The last key press or click, which turns the caret on.
    touched: Instant,
    /// Whether the caret was on when the window was last drawn.
    caret_drawn: Cell<bool>,
    window_active: bool,
    system_reduces: bool,
}

impl Motion {
    pub fn new() -> Self {
        Self { touched: Instant::now(), caret_drawn: Cell::new(true), window_active: true, system_reduces: system_reduces_motion() }
    }
}

fn blink(since: Duration) -> bool {
    since >= BLINK_FOR || (since.as_millis() / BLINK.as_millis()) % 2 == 0
}

impl Workspace {
    /// Show the caret now, and start its blinking over.
    pub(crate) fn wake_caret(&mut self) {
        self.motion.touched = Instant::now();
    }

    /// Whether to draw the caret of the text that has the keyboard.
    pub(crate) fn caret_on(&self) -> bool {
        let on = !self.controls.on_button && (!self.settings.cursor_blinks || !self.motion.window_active || blink(self.motion.touched.elapsed()));
        self.motion.caret_drawn.set(on);
        on
    }

    /// Whether the caret has to be drawn again because it went on or off.
    pub(crate) fn caret_tick(&self) -> bool {
        let before = self.motion.caret_drawn.get();
        self.caret_on() != before
    }

    pub(crate) fn note_window(&mut self, window: &Window) {
        let active = window.is_window_active();
        if active && !self.motion.window_active {
            self.wake_caret();
        }
        self.motion.window_active = active;
    }

    /// Let something that pops up fade in. `id` names it, and has to change when something else pops up in its place.
    pub(crate) fn appear<E: IntoElement + Styled + 'static>(&self, id: impl Into<ElementId>, element: E) -> AnyElement {
        let reduce = match self.settings.reduce_motion {
            ReduceMotion::On => true,
            ReduceMotion::Off => false,
            ReduceMotion::Auto => self.motion.system_reduces,
        };
        if reduce {
            return element.into_any_element();
        }
        // Fast at first, then slower.
        let animation = Animation::new(APPEAR).with_easing(|x| 1.0 - (1.0 - x) * (1.0 - x));
        element.with_animation(id, animation, |e, x| e.opacity(0.2 + 0.8 * x)).into_any_element()
    }
}

/// Windows' "Animation effects" setting, under Accessibility > Visual effects.
#[cfg(windows)]
fn system_reduces_motion() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(action: u32, param: u32, value: *mut core::ffi::c_void, flags: u32) -> i32;
    }
    const GET_CLIENT_AREA_ANIMATION: u32 = 0x1042;
    let mut animates: i32 = 1;
    let known = unsafe { SystemParametersInfoW(GET_CLIENT_AREA_ANIMATION, 0, &mut animates as *mut i32 as *mut core::ffi::c_void, 0) };
    known != 0 && animates == 0
}

#[cfg(not(windows))]
fn system_reduces_motion() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caret_blinks_after_a_key_and_then_stays_on() {
        let at = |ms: u64| blink(Duration::from_millis(ms));
        assert!(at(0) && at(529));
        assert!(!at(530) && !at(1059));
        assert!(at(1060));
        assert!((10_000..13_000).step_by(100).all(at));
    }
}
