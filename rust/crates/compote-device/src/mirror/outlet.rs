//! Video to a consumer that may fall behind: rather than block the session (and the
//! input it reads), chunks that don't fit are dropped and the stream resumes at the next
//! keyframe, which is asked for. A slow viewer then skips ahead instead of lagging.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// Queue the chunk for stdout.
    Send,
    /// Drop it; `request_keyframe` the first time, so the stream can resume.
    Drop { request_keyframe: bool },
}

#[derive(Debug, Default)]
pub struct Outlet {
    dropping: bool,
}

impl Outlet {
    /// Decides what to do with the next chunk of Annex B output. `starts_keyframe`: the
    /// chunk carries parameter sets, i.e. a keyframe begins in it; `room`: the queue to
    /// stdout can take it.
    pub fn offer(&mut self, starts_keyframe: bool, room: bool) -> Offer {
        if !room {
            let first = !self.dropping;
            self.dropping = true;
            return Offer::Drop {
                request_keyframe: first,
            };
        }
        if self.dropping && !starts_keyframe {
            return Offer::Drop {
                request_keyframe: false,
            };
        }
        self.dropping = false;
        Offer::Send
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_while_there_is_room() {
        let mut outlet = Outlet::default();
        assert_eq!(outlet.offer(true, true), Offer::Send);
        assert_eq!(outlet.offer(false, true), Offer::Send);
    }

    #[test]
    fn a_full_queue_drops_and_asks_for_a_keyframe_once() {
        let mut outlet = Outlet::default();
        assert_eq!(
            outlet.offer(false, false),
            Offer::Drop {
                request_keyframe: true
            }
        );
        assert_eq!(
            outlet.offer(false, false),
            Offer::Drop {
                request_keyframe: false
            }
        );
    }

    #[test]
    fn keeps_dropping_until_a_keyframe_even_with_room() {
        let mut outlet = Outlet::default();
        outlet.offer(false, false);
        assert_eq!(
            outlet.offer(false, true),
            Offer::Drop {
                request_keyframe: false
            }
        );
        assert_eq!(outlet.offer(true, true), Offer::Send);
        assert_eq!(outlet.offer(false, true), Offer::Send);
    }

    #[test]
    fn a_keyframe_without_room_is_dropped_too() {
        let mut outlet = Outlet::default();
        outlet.offer(false, false);
        assert_eq!(
            outlet.offer(true, false),
            Offer::Drop {
                request_keyframe: false
            }
        );
        assert_eq!(outlet.offer(true, true), Offer::Send);
    }

    #[test]
    fn falling_behind_again_asks_again() {
        let mut outlet = Outlet::default();
        outlet.offer(false, false);
        outlet.offer(true, true);
        assert_eq!(
            outlet.offer(false, false),
            Offer::Drop {
                request_keyframe: true
            }
        );
    }
}
