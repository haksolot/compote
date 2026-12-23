//! RTP packets in their order, and what to do when one is missing.

/// More packets than this waiting for a missing one: it is lost.
const MOST: usize = 128;
/// The ends of pictures that may go by while a packet is missing. The packets come through
/// one TCP connection, in the order the device sent them: only it could swap two, and not
/// across pictures. Waiting for MOST packets froze the picture for as long as a still or
/// calm screen takes to send them, half a second and more (TASK-4ad9).
const PICTURES: usize = 2;

pub struct Packet {
    pub seq: u16,
    pub timestamp: u32,
    /// It ends a picture.
    pub marker: bool,
    pub payload: Vec<u8>,
}

#[derive(Default)]
pub struct Order {
    next: Option<u16>,
    /// Packets that came before one that precedes them.
    early: Vec<Packet>,
}

/// What a packet lets through: the packets now in order, the first one after a gap if
/// packets were given up.
#[derive(Default)]
pub struct Through {
    pub packets: Vec<Packet>,
    pub lost: bool,
}

impl Order {
    pub fn push(&mut self, packet: Packet) -> Through {
        let next = *self.next.get_or_insert(packet.seq);
        let ahead = packet.seq.wrapping_sub(next);
        let known = self.early.iter().any(|p| p.seq == packet.seq);
        // Behind (more than half the numbers ahead): a repeat, or one given up.
        if ahead >= 0x8000 || known {
            return Through::default();
        }
        self.early.push(packet);
        let mut through = Through::default();
        self.take(&mut through);
        let ends = self.early.iter().filter(|p| p.marker).count();
        if ends >= PICTURES || self.early.len() > MOST {
            let next = self.next.unwrap_or_default();
            self.next = self
                .early
                .iter()
                .map(|p| p.seq)
                .min_by_key(|s| s.wrapping_sub(next));
            through.lost = true;
            self.take(&mut through);
        }
        through
    }

    fn take(&mut self, through: &mut Through) {
        while let Some(next) = self.next
            && let Some(at) = self.early.iter().position(|p| p.seq == next)
        {
            through.packets.push(self.early.swap_remove(at));
            self.next = Some(next.wrapping_add(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pushes (sequence number, marker) and returns what came out after each, a gap as "!".
    fn run(packets: &[(u16, bool)]) -> Vec<String> {
        let mut order = Order::default();
        packets
            .iter()
            .map(|&(seq, marker)| {
                let through = order.push(Packet {
                    seq,
                    timestamp: 0,
                    marker,
                    payload: Vec::new(),
                });
                let numbers: Vec<String> =
                    through.packets.iter().map(|p| p.seq.to_string()).collect();
                format!(
                    "{}{}",
                    if through.lost { "!" } else { "" },
                    numbers.join(" ")
                )
            })
            .collect()
    }

    const E: bool = true;
    const M: bool = false;

    #[test]
    fn packets_in_order_go_through_at_once() {
        assert_eq!(
            run(&[(65534, M), (65535, E), (0, M), (1, E)]),
            ["65534", "65535", "0", "1"]
        );
    }

    #[test]
    fn swapped_packets_are_put_back_even_across_the_wrap() {
        assert_eq!(
            run(&[(65534, M), (0, E), (65535, M), (1, M)]),
            ["65534", "", "65535 0", "1"]
        );
    }

    #[test]
    fn a_missing_packet_is_given_up_after_two_pictures() {
        assert_eq!(
            run(&[(5, E), (7, E), (8, M), (9, E), (10, E), (6, M)]),
            ["5", "", "", "!7 8 9", "10", ""]
        );
    }

    #[test]
    fn a_repeat_is_dropped() {
        assert_eq!(
            run(&[(5, M), (5, M), (7, M), (7, M), (6, M)]),
            ["5", "", "", "", "6 7"]
        );
    }

    #[test]
    fn a_picture_that_never_ends_doesnt_wait_forever() {
        let packets: Vec<(u16, bool)> = [0].into_iter().chain(2..=130).map(|n| (n, M)).collect();
        let out = run(&packets);
        assert!(out[1..129].iter().all(String::is_empty));
        assert!(out[129].starts_with("!2 3 "), "{}", out[129]);
    }
}
