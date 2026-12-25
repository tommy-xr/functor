//! What a player's pointer does to a web page (`Frame.withWebPage`), as the
//! browser's events. Pure: the shell sends them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerEvent {
    Enter,
    Hover,
    Exit,
    Down,
    Move,
    Up,
    /// The finger went without a tap: it slid off the page.
    Cancel,
}

/// The pointer on one page: a finger while pressed, else a mouse over it.
#[derive(Debug)]
pub struct PagePointer {
    finger: Option<[f32; 2]>,
    mouse: Option<[f32; 2]>,
    pressed: bool,
}

impl Default for PagePointer {
    /// Pressed, so a trigger held as the page opens presses nothing on it.
    fn default() -> Self {
        Self { finger: None, mouse: None, pressed: true }
    }
}

impl PagePointer {
    /// The events since the last step. A press counts only where it starts on
    /// the page: one held as it slides on does nothing.
    pub fn step(&mut self, at: Option<[f32; 2]>, pressed: bool) -> Vec<(PointerEvent, [f32; 2])> {
        use PointerEvent::*;
        let starts = pressed && !self.pressed;
        self.pressed = pressed;
        let mouse = at.filter(|_| !pressed);
        let was = std::mem::replace(&mut self.mouse, mouse);
        let mut events = Vec::new();
        if let (Some(old), None) = (was, mouse) {
            events.push((Exit, old));
        }
        self.finger = match (self.finger, at) {
            (Some(old), _) if !pressed => {
                events.push((Up, old));
                None
            }
            (Some(old), None) => {
                events.push((Cancel, old));
                None
            }
            (Some(old), Some(at)) => {
                if old != at {
                    events.push((Move, at));
                }
                Some(at)
            }
            (None, Some(at)) if starts => {
                events.push((Down, at));
                Some(at)
            }
            (None, _) => None,
        };
        match (was, mouse) {
            (None, Some(at)) => events.push((Enter, at)),
            (Some(old), Some(at)) if old != at => events.push((Hover, at)),
            _ => {}
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::{PagePointer, PointerEvent::*};

    const A: [f32; 2] = [0.1, 0.1];
    const B: [f32; 2] = [0.2, 0.1];

    #[test]
    fn a_pull_taps_and_a_held_one_drags() {
        let mut p = PagePointer::default();
        assert_eq!(p.step(Some(A), false), [(Enter, A)]);
        assert_eq!(p.step(Some(B), false), [(Hover, B)]);
        assert_eq!(p.step(Some(B), true), [(Exit, B), (Down, B)]);
        assert_eq!(p.step(Some(B), true), []);
        assert_eq!(p.step(Some(A), true), [(Move, A)]);
        assert_eq!(p.step(Some(A), false), [(Up, A), (Enter, A)]);
        assert_eq!(p.step(None, false), [(Exit, A)]);
    }

    #[test]
    fn sliding_off_cancels_and_sliding_on_presses_nothing() {
        let mut p = PagePointer::default();
        assert_eq!(p.step(Some(A), true), [], "held as the page opened");
        p.step(Some(A), false);
        p.step(Some(A), true);
        assert_eq!(p.step(None, true), [(Cancel, A)]);
        assert_eq!(p.step(Some(B), true), []);
        assert_eq!(p.step(Some(B), false), [(Enter, B)]);
    }
}
