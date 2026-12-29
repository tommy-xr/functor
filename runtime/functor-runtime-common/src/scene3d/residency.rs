//! How long a GPU resource nothing draws any more stays uploaded.

/// The most frames one is kept past its last use.
const KEPT: u64 = 3600;

/// The frames a resource was first and last used in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Used {
    first: u64,
    last: u64,
}

impl Used {
    pub fn at(frame: u64) -> Used {
        Used { first: frame, last: frame }
    }

    pub fn mark(&mut self, frame: u64) {
        self.last = frame;
    }

    /// Whether to keep it in `frame`. It outlives its last use by as long as it
    /// was in use, so what a player looks away from is there when they look
    /// back, and a mesh or list rebuilt every frame goes at once.
    pub fn keep(&self, frame: u64) -> bool {
        frame.wrapping_sub(self.last) <= self.last.wrapping_sub(self.first).clamp(1, KEPT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_as_long_as_it_was_used() {
        let mut used = Used::at(10);
        assert!(used.keep(11) && !used.keep(12));
        used.mark(110);
        assert!(used.keep(210) && !used.keep(211));
        used.mark(1_000_000);
        assert!(used.keep(1_000_000 + KEPT) && !used.keep(1_000_001 + KEPT));
    }
}
