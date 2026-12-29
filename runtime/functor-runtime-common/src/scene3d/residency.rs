//! How long a GPU resource nothing draws any more stays uploaded.

/// The most frames one is kept past its last use.
const KEPT: u64 = 3600;

/// How many frames a resource was used in, and the last of them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Used {
    frames: u64,
    last: u64,
}

impl Used {
    pub fn at(frame: u64) -> Used {
        Used { frames: 1, last: frame }
    }

    pub fn mark(&mut self, frame: u64) {
        if frame != self.last {
            self.frames += 1;
            self.last = frame;
        }
    }

    /// Keep it through `frame`, without counting a use.
    pub fn hold(&mut self, frame: u64) {
        self.last = frame;
    }

    /// Whether to keep it in `frame`. It outlives its last use by as many frames
    /// as it was used in, so what a player looks away from is there when they
    /// look back, a mesh or list rebuilt every frame goes at once, and content
    /// replaced at a steady pace holds about two generations.
    pub fn keep(&self, frame: u64) -> bool {
        frame.wrapping_sub(self.last) <= self.frames.min(KEPT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frame it is dropped in, once last used in `used`.
    fn dropped(used: &Used) -> u64 {
        (used.last..).find(|&frame| !used.keep(frame)).unwrap()
    }

    #[test]
    fn kept_as_long_as_it_was_used() {
        let mut used = Used::at(10);
        assert_eq!(dropped(&used), 12);
        for frame in 11..110 {
            assert!(used.keep(frame));
            // Each eye and pass marks it.
            used.mark(frame);
            used.mark(frame);
        }
        assert_eq!(dropped(&used), 109 + 101);
        // The frames away don't count.
        used.mark(200);
        assert_eq!(dropped(&used), 200 + 102);
        for frame in 201..10_000 {
            used.mark(frame);
        }
        assert_eq!(dropped(&used), 9_999 + KEPT + 1);
    }

    #[test]
    fn a_frame_count_that_starts_over_drops_it() {
        let mut used = Used::at(500);
        used.mark(501);
        assert!(!used.keep(1));
    }
}
