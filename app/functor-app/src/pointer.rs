//! The game view's pointer lock in the window. WKWebView refuses the Pointer
//! Lock API, so the window locks instead: on the page's `{"pointer": "lock"}`
//! it holds the cursor still (tao's cursor grab) and hands the page the
//! mouse's deltas, once per batch of events, as `window.functorPointer`. It
//! lets go on the page's unlock, on a page load, when the window loses focus
//! (telling the page, so the game view releases) and on quitting.

/// The script telling a page to release its game, as when its window loses the lock.
pub(crate) const RELEASE: &str = "window.functorPointer?.({lost:true});";

/// The lock and the motion not yet handed to the page.
#[derive(Default)]
pub(crate) struct PointerLock {
    locked: bool,
    dx: f64,
    dy: f64,
}

impl PointerLock {
    /// Locks or unlocks; the cursor grab to apply when that changes it.
    pub(crate) fn set(&mut self, lock: bool) -> Option<bool> {
        if self.locked == lock {
            return None;
        }
        *self = Self {
            locked: lock,
            ..Self::default()
        };
        Some(lock)
    }

    pub(crate) fn locked(&self) -> bool {
        self.locked
    }

    /// The mouse moved by `delta` points.
    pub(crate) fn motion(&mut self, (dx, dy): (f64, f64)) {
        if self.locked {
            self.dx += dx;
            self.dy += dy;
        }
    }

    /// The script handing the page what moved since the last one, if anything.
    pub(crate) fn flush(&mut self) -> Option<String> {
        if !self.locked || (self.dx == 0.0 && self.dy == 0.0) {
            return None;
        }
        let script = format!("window.functorPointer?.({{dx:{},dy:{}}});", self.dx, self.dy);
        (self.dx, self.dy) = (0.0, 0.0);
        Some(script)
    }

    /// Lets go on the window's own account: the script telling the page, if
    /// it was locked (the caller drops the grab).
    pub(crate) fn lose(&mut self) -> Option<&'static str> {
        self.set(false).map(|_| RELEASE)
    }
}

/// A page's `{"pointer": "lock" | "unlock"}`: whether it asks for the lock.
pub(crate) fn request(body: &str) -> Option<bool> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Lock {
        Lock,
        Unlock,
    }
    #[derive(serde::Deserialize)]
    struct Msg {
        pointer: Lock,
    }
    let msg: Msg = serde_json::from_str(body).ok()?;
    Some(matches!(msg.pointer, Lock::Lock))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deltas_reach_the_page_only_while_locked_once_per_batch() {
        let mut p = PointerLock::default();
        p.motion((5.0, 5.0));
        assert_eq!(p.flush(), None);
        assert_eq!(p.set(true), Some(true));
        assert_eq!(p.set(true), None);
        p.motion((1.5, -2.0));
        p.motion((0.5, 0.0));
        assert_eq!(p.flush().as_deref(), Some("window.functorPointer?.({dx:2,dy:-2});"));
        assert_eq!(p.flush(), None);
        p.motion((3.0, 0.0));
        // Unlocking drops what was not handed over.
        assert_eq!(p.set(false), Some(false));
        assert_eq!(p.flush(), None);
    }

    #[test]
    fn a_page_asks_for_the_lock_or_lets_it_go() {
        assert_eq!(request(r#"{"pointer":"lock"}"#), Some(true));
        assert_eq!(request(r#"{"pointer":"unlock"}"#), Some(false));
        for bad in [r#"{"pointer":true}"#, r#"{"titlebar":"drag"}"#, ""] {
            assert_eq!(request(bad), None, "{bad}");
        }
    }

    #[test]
    fn losing_focus_tells_the_page_only_when_locked() {
        let mut p = PointerLock::default();
        assert_eq!(p.lose(), None);
        p.set(true);
        assert_eq!(p.lose(), Some("window.functorPointer?.({lost:true});"));
        assert_eq!(p.lose(), None);
    }
}
