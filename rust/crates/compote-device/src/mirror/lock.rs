//! Whether keyboard input may be sent: only once the iPhone has been seen unlocking.
//!
//! iOS 27.3 offers no lock-state query (CoreDevice's getlockstate is advertised but not
//! implemented), so the state is followed from SpringBoard's darwin notifications,
//! observed through notification_proxy. Seen in TASK-d536: locking posts `lockcomplete`
//! and `lockstate` together; Face ID alone posts neither; leaving the lock screen posts
//! `lockstate` alone. Notifications carry no state, so the gate starts locked.

pub const LOCKCOMPLETE: &str = "com.apple.springboard.lockcomplete";
pub const LOCKSTATE: &str = "com.apple.springboard.lockstate";

/// How far apart `lockstate` and `lockcomplete` may be and still be one lock.
const SAME_EVENT_SECS: f64 = 1.0;

#[derive(Debug)]
pub struct LockGate {
    locked: bool,
    /// When a `lockstate` arrived that may turn out to be an unlock.
    pending: Option<f64>,
    last_lockcomplete: Option<f64>,
}

impl Default for LockGate {
    fn default() -> Self {
        LockGate {
            locked: true,
            pending: None,
            last_lockcomplete: None,
        }
    }
}

impl LockGate {
    /// Records a notification received at `at` seconds (any monotonic clock).
    pub fn on_notification(&mut self, name: &str, at: f64) {
        match name {
            LOCKCOMPLETE => {
                self.locked = true;
                self.pending = None;
                self.last_lockcomplete = Some(at);
            }
            LOCKSTATE => {
                let part_of_a_lock = self
                    .last_lockcomplete
                    .is_some_and(|t| (at - t).abs() <= SAME_EVENT_SECS);
                if !part_of_a_lock {
                    self.pending = Some(at);
                }
            }
            _ => {}
        }
    }

    /// `Ok` if keyboard input may be sent at `now`, else the input-error reason.
    pub fn keyboard(&mut self, now: f64) -> Result<(), &'static str> {
        if let Some(at) = self.pending
            && now - at > SAME_EVENT_SECS
        {
            self.locked = false;
            self.pending = None;
        }
        if self.locked {
            Err("device locked")
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAKE: [&str; 3] = [
        "com.apple.mobile.keybagd.lock_status",
        "com.apple.springboard.DeviceLockStatusChanged",
        "com.apple.springboard.hasBlankedScreen",
    ];

    #[test]
    fn locked_until_an_unlock_is_seen() {
        let mut gate = LockGate::default();
        assert_eq!(gate.keyboard(100.0), Err("device locked"));
    }

    /// The sequence observed at 13:11 on the iPhone, in seconds from the lock.
    fn observed() -> LockGate {
        let mut gate = LockGate::default();
        gate.on_notification("com.apple.mobile.keybagd.lock_status", 0.0);
        gate.on_notification("com.apple.springboard.DeviceLockStatusChanged", 0.1);
        gate.on_notification(LOCKCOMPLETE, 0.4);
        gate.on_notification(LOCKSTATE, 0.5);
        gate.on_notification("com.apple.springboard.hasBlankedScreen", 0.6);
        for (i, name) in WAKE.iter().enumerate() {
            gate.on_notification(name, 10.0 + i as f64);
        }
        gate
    }

    #[test]
    fn locking_and_face_id_on_the_lock_screen_stay_locked() {
        let mut gate = observed();
        assert_eq!(gate.keyboard(15.0), Err("device locked"));
    }

    #[test]
    fn leaving_the_lock_screen_unlocks_after_a_second() {
        let mut gate = observed();
        gate.on_notification(LOCKSTATE, 16.0);
        assert_eq!(gate.keyboard(16.5), Err("device locked"));
        assert_eq!(gate.keyboard(17.1), Ok(()));
        assert_eq!(gate.keyboard(60.0), Ok(()));
    }

    #[test]
    fn a_lock_in_the_other_order_is_still_a_lock() {
        let mut gate = LockGate::default();
        gate.on_notification(LOCKSTATE, 0.0);
        gate.on_notification(LOCKCOMPLETE, 0.3);
        assert_eq!(gate.keyboard(5.0), Err("device locked"));
    }

    #[test]
    fn locking_again_closes_the_gate() {
        let mut gate = observed();
        gate.on_notification(LOCKSTATE, 16.0);
        assert_eq!(gate.keyboard(20.0), Ok(()));
        gate.on_notification(LOCKCOMPLETE, 30.0);
        assert_eq!(gate.keyboard(30.1), Err("device locked"));
        gate.on_notification(LOCKSTATE, 30.2);
        assert_eq!(gate.keyboard(35.0), Err("device locked"));
    }
}
