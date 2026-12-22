//! The schedule that a master sets: availability windows of 16 TU, four to a slot, 16 slots to
//! a cycle. A TU is 1024 us, so a slot is 2^16 us, and the count of windows, which has 16 bits,
//! starts again every 2^30 us. A place in the schedule is thus a number of 30 bits.

pub const TU: u64 = 1024;
pub const SLOTS: u32 = 16;
/// A slot, in microseconds.
pub const SLOT: u32 = 1 << 16;
const WINDOW: u32 = SLOT / WINDOWS;
/// In a slot.
const WINDOWS: u32 = 4;
const MASK: u32 = (1 << 30) - 1;

/// How far a master may be from us before we jump to where it is instead of drifting there.
const JUMP: u32 = 8 * TU as u32;
/// The part of a difference that one beacon corrects. An iPhone's beacons are heard up to 3 TU
/// around where its schedule is, so none is taken at its word.
const SMOOTHING: i32 = 4;

/// Where a node is in the schedule, for a time of its clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct Schedule {
    offset: u32,
}

/// A place in the schedule, in microseconds since the count of windows was 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place(u32);

impl Place {
    /// From a beacon: the count of windows, and the TU to the end of the slot, 0 to 64.
    ///
    /// The fraction of a TU is not said, so the place is taken in the middle of it. The count is
    /// that of the window the node is in, though its name is "next": so it is in each beacon of
    /// an iPhone's captures.
    pub fn announced(windows: u16, left: u16) -> Option<Place> {
        let into = 64u32.checked_sub(left.into())? * TU as u32 + TU as u32 / 2;
        let slot = u32::from(windows) / WINDOWS * SLOT;
        Some(Place((slot + into) & MASK))
    }

    /// The count of windows and the TU to the end of the slot, 1 to 64.
    pub fn announce(self) -> (u16, u16) {
        let left = 64 - self.into_slot() / TU as u32;
        ((self.0 / WINDOW) as u16, left as u16)
    }

    pub fn microseconds(self) -> u32 {
        self.0
    }

    /// Slots since the count of windows was 0.
    pub fn slot_count(self) -> u32 {
        self.0 / SLOT
    }

    /// The slot of the cycle, 0 to 15.
    pub fn slot(self) -> u32 {
        self.slot_count() % SLOTS
    }

    pub fn into_slot(self) -> u32 {
        self.0 % SLOT
    }
}

impl Schedule {
    pub fn at(self, now: u64) -> Place {
        Place((now as u32).wrapping_add(self.offset) & MASK)
    }

    /// Moves towards the place that the master was at `now`; to it when `first`.
    pub fn follow(&mut self, now: u64, master: Place, first: bool) {
        let ahead = master.0.wrapping_sub(self.at(now).0);
        // From 30 bits to a sign.
        let ahead = (ahead << 2) as i32 >> 2;
        let step = if first || ahead.unsigned_abs() > JUMP {
            ahead
        } else {
            ahead / SMOOTHING
        };
        self.offset = self.offset.wrapping_add_signed(step);
    }
}

/// The slots of a cycle, one bit for each.
pub type Slots = u16;

pub fn serves(slots: Slots, slot: u32) -> bool {
    slots >> (slot % SLOTS) & 1 != 0
}

/// How long, from this place, before a transmission of `length` microseconds can begin in one
/// of these slots and end in it, `guard` away from any slot that is not one of them. `None` when
/// there is no such time.
pub fn wait(slots: Slots, place: Place, length: u32, guard: u32) -> Option<u32> {
    let (slot, into) = (place.slot(), place.into_slot());
    let mut wait = None;
    if serves(slots, slot) {
        let start = if serves(slots, slot + SLOTS - 1) {
            0
        } else {
            guard
        };
        let end = if serves(slots, slot + 1) {
            SLOT
        } else {
            SLOT.saturating_sub(guard + length)
        };
        if into <= end {
            wait = Some(start.saturating_sub(into));
        }
    }
    wait.or_else(|| {
        let next = (1..=SLOTS).find(|n| serves(slots, slot + n))?;
        Some(next * SLOT - into + guard)
    })
}
