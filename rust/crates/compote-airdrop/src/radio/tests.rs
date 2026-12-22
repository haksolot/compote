//! The parts that need no radio and no right, and the steps of taking the card and giving it
//! back on a computer that is made up, cut short after each of them.

use std::{
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    time::Duration,
};

use super::{
    Message,
    borrow::{Back, CELL, MONITOR, Ops, State, give_back, link, read_state, take},
    cards::{Candidate, Card, Hardware, TESTED, candidates, choose},
    helper::{heard_frame, may_send},
    manager::Managed,
    netlink::{Attrs, answers, attrs, message},
    nl80211::{Abilities, CHANNEL_MHZ, Interface, Kind, join_cell, new_interface},
    radiotap,
    record::{self, Held, Record},
};
use crate::awdl::{
    MacAddr,
    frame::{Kind as Beacon, Writer},
};

const OWN: MacAddr = MacAddr([2, 0, 0, 0, 0, 1]);
const OTHER: MacAddr = MacAddr([2, 0, 0, 0, 0, 2]);
const UUID: &str = "0b6e3b5c-0000-4000-8000-000000000001";

fn station(name: &str) -> Interface {
    Interface {
        index: 3,
        name: name.into(),
        kind: Kind::Station,
        wiphy: 0,
        address: OTHER,
        frequency: Some(5180),
    }
}

const ABLE: Abilities = Abilities {
    cell: true,
    monitor: true,
    channel: true,
};

fn candidate(driver: &str, id: &str) -> Candidate {
    Candidate {
        station: station("wlan0"),
        hardware: Hardware {
            driver: driver.into(),
            id: Some(id.into()),
        },
        abilities: ABLE,
        busy: None,
    }
}

// Messages, against bytes written by hand from the kernel's headers.

#[test]
fn a_netlink_message_is_what_the_kernel_reads() {
    let made = message(0x1c, 0, 7, &[5, 0, 0, 0]);
    let mut wanted = Vec::new();
    wanted.extend(20u32.to_ne_bytes());
    wanted.extend(0x1cu16.to_ne_bytes());
    wanted.extend(5u16.to_ne_bytes());
    wanted.extend(7u32.to_ne_bytes());
    wanted.extend([0, 0, 0, 0, 5, 0, 0, 0]);
    assert_eq!(made, wanted);
    let attrs = Attrs::default().text(4, "ab").u32(5, 1).flag(204).0;
    let mut wanted = Vec::new();
    for (length, kind, value) in [(7u16, 4u16, &b"ab\0\0"[..]), (8, 5, &1u32.to_ne_bytes())] {
        wanted.extend(length.to_ne_bytes());
        wanted.extend(kind.to_ne_bytes());
        wanted.extend(value);
    }
    wanted.extend([4u16.to_ne_bytes(), 204u16.to_ne_bytes()].concat());
    assert_eq!(attrs, wanted);
}

fn answer(kind: u16, sequence: u32, body: &[u8]) -> Vec<u8> {
    message(kind, 0, sequence, body)
}

#[test]
fn an_answer_ends_with_a_code_and_others_are_not_ours() {
    let mut found = Vec::new();
    let part = [answer(20, 1, b"old!"), answer(20, 2, b"ours")].concat();
    assert!(!answers(&part, 2, &mut found).unwrap());
    assert_eq!(found, [b"ours"]);
    let end = answer(2, 2, &0i32.to_ne_bytes());
    assert!(answers(&end, 2, &mut found).unwrap());
    let refused = answer(2, 2, &(-1i32).to_ne_bytes());
    let error = answers(&refused, 2, &mut found).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    // Lengths that lie.
    let mut short = answer(20, 2, b"ours");
    short[0] = 200;
    assert!(answers(&short, 2, &mut found).is_err());
    short[0] = 3;
    assert!(answers(&short, 2, &mut found).is_err());
    assert_eq!(attrs(&[3, 0, 1, 0]).count(), 0);
    assert_eq!(attrs(&[9, 0, 1, 0, 1, 2]).count(), 0);
}

#[test]
fn an_interface_is_read_and_one_without_a_network_interface_is_not() {
    let made = Attrs::default()
        .u32(1, 0)
        .u32(3, 3)
        .text(4, "wlan0")
        .u32(5, 2)
        .bytes(6, &OTHER.0)
        .u32(38, 5180);
    assert_eq!(Interface::read(&made.0), Some(station("wlan0")));
    let p2p = Attrs::default().u32(1, 0).u32(5, 10).bytes(6, &OTHER.0);
    assert_eq!(Interface::read(&p2p.0), None);
}

#[test]
fn a_card_may_send_on_channel_6_only_if_nothing_forbids_it() {
    let card = |forbidden: Option<u16>| {
        let mut channel = Attrs::default().u32(1, CHANNEL_MHZ);
        if let Some(kind) = forbidden {
            channel = channel.flag(kind);
        }
        let channels = Attrs::default().nested(0, channel);
        let band = Attrs::default().nested(1, channels);
        let bands = Attrs::default().nested(22, Attrs::default().nested(0, band));
        let types = Attrs::default().nested(32, Attrs::default().flag(1).flag(2).flag(6));
        // The kernel says it in pieces.
        Abilities::read(&[types.0, bands.0])
    };
    assert_eq!(card(None), ABLE);
    for forbidden in [2, 3, 5] {
        assert!(!card(Some(forbidden)).channel, "{forbidden}");
    }
    assert_eq!(Abilities::read(&[]), Abilities::default());
}

#[test]
fn interfaces_go_with_the_helper_and_the_cell_never_leaves_channel_6() {
    let made = new_interface(0, CELL, Kind::Cell, OWN).0;
    let kinds: Vec<_> = attrs(&made).map(|(kind, _)| kind).collect();
    assert!(kinds.contains(&204), "owned by the socket: {kinds:?}");
    let cell = join_cell(4).0;
    let cell: Vec<_> = attrs(&cell).collect();
    assert!(cell.contains(&(38, &2437u32.to_ne_bytes())));
    assert!(cell.contains(&(60, &[])), "fixed");
    assert!(cell.contains(&(6, &[0x00, 0x25, 0x00, 0xff, 0x94, 0x73])));
}

#[test]
fn a_link_is_changed_only_in_the_flags_named() {
    let made = link(3, 1, 1, Attrs::default());
    let words: Vec<u32> = made
        .chunks(4)
        .map(|w| u32::from_ne_bytes(w.try_into().unwrap()))
        .collect();
    assert_eq!(words, [0, 3, 1, 1]);
    let state = |up, running| Some(State { up, running });
    assert_eq!(
        read_state(&link(3, 0x1043, 0, Attrs::default())),
        state(true, true)
    );
    assert_eq!(
        read_state(&link(3, 0x1003, 0, Attrs::default())),
        state(true, false)
    );
    assert_eq!(read_state(&[0; 10]), None);
}

// Radiotap, and what passes between the caller and the air.

fn heard(present: &[u32], fields: &[u8], frame: &[u8]) -> Vec<u8> {
    let length = 4 + 4 * present.len() + fields.len();
    let mut out = vec![0, 0, length as u8, 0];
    out.extend(present.iter().flat_map(|w| w.to_le_bytes()));
    out.extend(fields);
    out.extend(frame);
    out
}

#[test]
fn a_frame_is_heard_without_its_header_and_its_fcs() {
    assert_eq!(
        radiotap::read(&heard(&[0], &[], b"frame")),
        Some(&b"frame"[..])
    );
    // The flags alone, then after a time that is aligned on 8 past two words of fields.
    assert_eq!(
        radiotap::read(&heard(&[2], &[0x10], b"frame1234")),
        Some(&b"frame"[..])
    );
    let mut fields = vec![0; 4 + 8];
    fields.push(0x10);
    let long = heard(&[1 << 31 | 3, 0], &fields, b"frame1234");
    assert_eq!(radiotap::read(&long), Some(&b"frame"[..]));
    assert_eq!(
        radiotap::read(&heard(&[2], &[0x40], b"frame")),
        None,
        "damaged"
    );
    assert_eq!(radiotap::read(&heard(&[2], &[0x10], b"abc")), None);
    for cut in 0..long.len() - 9 {
        assert_eq!(radiotap::read(&long[..cut]), None, "{cut}");
    }
    assert_eq!(radiotap::read(&heard(&[1 << 31], &[], b"")), None);
    assert_eq!(
        radiotap::read(&[&radiotap::SEND[..], b"frame"].concat()),
        Some(&b"frame"[..])
    );
}

#[test]
fn the_caller_sends_only_awdl_and_only_in_its_own_name() {
    let mut own = Writer::new(OWN);
    let beacon = own.beacon(Beacon::Periodic, 0, &[]);
    assert!(may_send(&beacon, OWN));
    assert!(!may_send(&beacon, OTHER), "another's name");
    let mut packet = vec![0x60, 0, 0, 0, 0, 0, 59, 64];
    packet.resize(40, 0);
    let data = own.data(OTHER, &[packet]);
    assert!(may_send(&data, OWN));
    // Deauthentication, a beacon of an access point, a frame to one, another network.
    for (at, value) in [(0, 0xc0), (0, 0x80), (1, 0x01), (16, 0x02)] {
        let mut frame = data.clone();
        frame[at] = value;
        assert!(!may_send(&frame, OWN), "byte {at}");
    }
    assert!(!may_send(b"", OWN));
    assert!(!may_send(&data[..30], OWN));
}

#[test]
fn the_caller_hears_only_the_awdl_of_others() {
    let beacon = Writer::new(OTHER).beacon(Beacon::Periodic, 0, &[]);
    let bytes = heard(&[0], &[], &beacon);
    assert_eq!(heard_frame(&bytes, OWN), Some(&beacon[..]));
    assert_eq!(
        heard_frame(&bytes, OTHER),
        None,
        "our own, given back by the kernel"
    );
    let mut foreign = beacon;
    foreign[16] = 2;
    assert_eq!(heard_frame(&heard(&[0], &[], &foreign), OWN), None);
}

#[test]
fn messages_come_out_as_they_went_in() {
    for message in [
        Message::Ready(OWN),
        Message::Frame(1 << 40, b"frame".into()),
        Message::Failed("why".into()),
        Message::Back(Back::Connected),
        Message::Back(Back::NotConnected),
        Message::Back(Back::WasNotConnected),
    ] {
        assert_eq!(Message::read(&message.write()), Some(message));
    }
    for bytes in [&b""[..], b"R123", b"F123", b"B", b"B2", b"X"] {
        assert_eq!(Message::read(bytes), None);
    }
}

// The cards.

#[test]
fn no_card_is_said_to_work_before_one_did() {
    assert!(
        TESTED.is_empty(),
        "a card needs a trial with an iPhone, and this test a change"
    );
    for driver in [
        "iwlwifi",
        "mt7925e",
        "rtw89_8852be",
        "mac80211_hwsim",
        "other",
    ] {
        let refused = choose(vec![candidate(driver, "8086:a0f0")], TESTED, false);
        let reason = refused.unwrap_err();
        assert!(
            reason.starts_with(&format!("wlan0 ({driver}, 8086:a0f0): ")),
            "{reason}"
        );
    }
}

#[test]
fn the_simulated_card_is_taken_only_when_asked_for_and_then_nothing_else() {
    let simulated = || candidate("mac80211_hwsim", "");
    let any = [Card {
        driver: "iwlwifi",
        id: None,
    }];
    assert!(choose(vec![simulated()], &any, false).is_err());
    assert!(choose(vec![simulated()], &[], true).is_ok());
    assert!(choose(vec![candidate("iwlwifi", "8086:a0f0")], &any, true).is_err());
}

#[test]
fn a_card_is_refused_with_its_reason() {
    let tested = [Card {
        driver: "iwlwifi",
        id: Some("8086:a0f0"),
    }];
    let choose = |card: Candidate| choose(vec![card], &tested, false).map(|c| c.station.name);
    let good = || candidate("iwlwifi", "8086:a0f0");
    assert_eq!(choose(good()), Ok("wlan0".into()));
    let with = |change: fn(&mut Candidate)| {
        let mut card = good();
        change(&mut card);
        choose(card).unwrap_err()
    };
    assert!(with(|c| c.hardware.id = Some("8086:51f0".into())).contains("issues/123"));
    assert!(with(|c| c.hardware.id = None).contains("never tried"));
    assert!(with(|c| c.abilities.cell = false).contains("ad-hoc"));
    assert!(with(|c| c.abilities.monitor = false).contains("monitor"));
    assert!(with(|c| c.abilities.channel = false).contains("channel 6"));
    assert!(with(|c| c.busy = Some("ap0".into())).contains("ap0"));
}

#[test]
fn the_second_card_is_taken_when_the_first_cannot_be() {
    let tested = [Card {
        driver: "good",
        id: None,
    }];
    let cards = vec![candidate("bad", ""), candidate("good", "")];
    assert_eq!(
        choose(cards, &tested, false).unwrap().hardware.driver,
        "good"
    );
    let cards = vec![candidate("bad", ""), candidate("worse", "")];
    assert_eq!(
        choose(cards, &tested, false).unwrap_err().lines().count(),
        2
    );
    assert!(
        choose(Vec::new(), &tested, false)
            .unwrap_err()
            .contains("no Wi-Fi card")
    );
}

#[test]
fn an_interface_that_is_on_a_channel_beside_the_station_makes_the_card_busy() {
    let mut other = station("ap0");
    (other.index, other.kind) = (9, Kind::Other);
    let find = |other: Interface| {
        let all = [station("wlan0"), other];
        candidates(&all, |_| Hardware::default(), |_| ABLE)
    };
    assert_eq!(find(other.clone())[0].busy.as_deref(), Some("ap0"));
    let away = |change: fn(&mut Interface)| {
        let mut other = other.clone();
        change(&mut other);
        find(other)[0].busy.clone()
    };
    assert_eq!(away(|o| o.frequency = None), None);
    assert_eq!(away(|o| o.wiphy = 1), None);
}

// The record.

fn a_record() -> Record {
    Record {
        boot: record::boot().unwrap(),
        station: "wlp0s20f3".into(),
        up: true,
        connected: true,
        managed: true,
        connection: Some(UUID.into()),
    }
}

#[test]
fn a_record_is_read_back_and_one_that_was_tampered_with_is_not() {
    let without = Record {
        connection: None,
        ..a_record()
    };
    for record in [a_record(), without] {
        assert_eq!(Record::read(&record.write()), Some(record));
    }
    let text = a_record().write();
    for (from, to) in [
        ("wlp0s20f3", "--help"),
        ("wlp0s20f3", "../../etc"),
        ("wlp0s20f3", "a name"),
        ("wlp0s20f3", "a-name-that-is-long"),
        (UUID, "--wait"),
        ("up true", "up 1"),
        ("compote-awdl 1", "compote-awdl 2"),
    ] {
        assert_eq!(Record::read(&text.replace(from, to)), None, "{to}");
    }
    assert_eq!(Record::read(&format!("{text}more\n")), None);
    for cut in 0..text.len() - "connection \n".len() - UUID.len() {
        assert_eq!(Record::read(&text[..cut]), None, "{cut}");
    }
}

#[test]
fn a_record_is_held_by_one_helper_and_forgotten_after_a_restart() {
    let place = tempfile::tempdir().unwrap();
    let held = Held::open(place.path()).unwrap();
    assert!(
        Held::open(place.path())
            .err()
            .unwrap()
            .contains("another compote")
    );
    assert_eq!(held.read().unwrap(), None);
    held.write(&a_record()).unwrap();
    assert_eq!(held.read().unwrap(), Some(a_record()));
    drop(held);
    let held = Held::open(place.path()).unwrap();
    assert_eq!(held.read().unwrap(), Some(a_record()));
    held.write(&Record {
        boot: UUID.into(),
        ..a_record()
    })
    .unwrap();
    assert_eq!(held.read().unwrap(), None);
    assert_eq!(
        std::fs::read_dir(place.path()).unwrap().count(),
        1,
        "the lock"
    );
}

#[test]
fn the_helper_serves_only_the_user_it_was_set_up_for() {
    let missing = Held::open(Path::new("/var/lib/no-such-directory"));
    assert!(missing.err().unwrap().contains("not set up"));
    if !rustix::process::getuid().is_root() {
        let roots = Held::open(Path::new("/var/lib"));
        assert!(roots.err().unwrap().contains("another user"));
    }
}

// Taking the card and giving it back.

/// A computer with a Wi-Fi station, and what each step does to it.
#[derive(Clone)]
struct Computer {
    interfaces: Vec<(Interface, State)>,
    /// `None` without NetworkManager.
    managed: Option<bool>,
    /// NetworkManager connects by itself.
    connects: bool,
    /// The steps left before the helper is killed.
    left: Option<usize>,
    steps: usize,
    /// A program that turns the station on again.
    nosy: bool,
    /// NetworkManager makes a station of each new cell.
    greedy: bool,
    /// It does so once more, when the cell is on its channel already.
    late: bool,
}

const KILLED: &str = "killed";

impl Computer {
    fn new(managed: Option<bool>) -> Computer {
        let state = State {
            up: true,
            running: true,
        };
        Computer {
            interfaces: vec![(station("wlan0"), state)],
            managed,
            connects: true,
            left: None,
            steps: 0,
            nosy: false,
            greedy: false,
            late: false,
        }
    }

    fn step(&mut self) -> io::Result<()> {
        self.steps += 1;
        if let Some(left) = &mut self.left {
            if *left == 0 {
                // Nothing after it runs, as after a kill -9.
                std::panic::resume_unwind(Box::new(KILLED));
            }
            *left -= 1;
        }
        Ok(())
    }

    /// What must be true at every moment.
    fn check(&self) {
        let on = |i: &(Interface, State)| i.0.frequency.is_some();
        let station_on = self
            .interfaces
            .iter()
            .any(|i| i.0.kind == Kind::Station && on(i));
        let cell_on = self.interfaces.iter().any(|i| i.0.name == CELL && on(i));
        assert!(!(station_on && cell_on), "two channels at once");
    }

    /// The station connects when it is up and somebody has it.
    fn settle(&mut self) {
        let has = self.managed != Some(false) && self.connects;
        let (station, state) = &mut self.interfaces[0];
        state.running = state.up && (has || state.running);
        station.frequency = state.running.then_some(5180);
        self.check();
    }

    fn steal(&mut self, index: u32) {
        let (interface, state) = self.find(index).unwrap();
        (interface.kind, interface.address) = (Kind::Station, OTHER);
        interface.frequency = None;
        state.up = true;
    }

    fn find(&mut self, index: u32) -> io::Result<&mut (Interface, State)> {
        let found = self.interfaces.iter_mut().find(|i| i.0.index == index);
        found.ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    /// The kernel removes the interfaces of a helper that died.
    fn kill(&mut self) {
        self.interfaces.truncate(1);
        self.left = None;
    }

    fn as_before(&self, before: &Computer) -> bool {
        self.interfaces == before.interfaces && self.managed == before.managed
    }
}

impl Ops for Computer {
    fn interfaces(&mut self) -> io::Result<Vec<Interface>> {
        self.step()?;
        Ok(self.interfaces.iter().map(|i| i.0.clone()).collect())
    }

    fn abilities(&mut self, _: u32) -> io::Result<Abilities> {
        Ok(ABLE)
    }

    fn state(&mut self, index: u32) -> io::Result<State> {
        self.step()?;
        Ok(self.find(index)?.1)
    }

    fn set_up(&mut self, index: u32, up: bool) -> io::Result<()> {
        self.step()?;
        self.find(index)?.1.up = up || (self.nosy && index == 3);
        self.settle();
        Ok(())
    }

    fn silence(&mut self, _: u32) -> io::Result<()> {
        self.step()
    }

    fn add(&mut self, wiphy: u32, name: &str, kind: Kind, address: MacAddr) -> io::Result<u32> {
        self.step()?;
        let index = 10 + self.interfaces.len() as u32;
        let interface = Interface {
            index,
            name: name.into(),
            kind,
            wiphy,
            address,
            frequency: None,
        };
        self.interfaces.push((interface, State::default()));
        if self.greedy && kind == Kind::Cell {
            self.steal(index);
        }
        Ok(index)
    }

    fn make_cell(&mut self, index: u32, address: MacAddr) -> io::Result<()> {
        self.step()?;
        let (cell, state) = self.find(index)?;
        assert!(!state.up, "only while it is down");
        (cell.kind, cell.address) = (Kind::Cell, address);
        Ok(())
    }

    fn delete(&mut self, index: u32) -> io::Result<()> {
        self.step()?;
        self.interfaces.retain(|i| i.0.index != index);
        Ok(())
    }

    fn join_cell(&mut self, index: u32) -> io::Result<()> {
        self.step()?;
        assert!(!self.interfaces[0].1.up, "the station is down first");
        let (cell, state) = self.find(index)?;
        if cell.kind != Kind::Cell || !state.up {
            return Err(io::ErrorKind::Unsupported.into());
        }
        cell.frequency = Some(CHANNEL_MHZ);
        self.check();
        Ok(())
    }

    fn managed(&mut self, _: &str) -> Option<Managed> {
        let connection = Some(UUID.into());
        (self.managed == Some(true)).then_some(Managed { connection })
    }

    fn manage(&mut self, name: &str, managed: bool) -> Result<(), String> {
        if self.managed.is_none() {
            return Err("no NetworkManager".into());
        }
        self.step().map_err(|e| e.to_string())?;
        if name == "wlan0" {
            self.managed = Some(managed);
            self.settle();
        }
        Ok(())
    }

    fn connect(&mut self, _: &str, connection: &str) -> Result<(), String> {
        self.step().map_err(|e| e.to_string())?;
        assert_eq!(connection, UUID);
        self.connects = true;
        self.settle();
        Ok(())
    }

    fn wait(&mut self, _: Duration) {
        let on = |i: &&(Interface, State)| i.0.kind == Kind::Cell && i.0.frequency.is_some();
        let started = self.interfaces.iter().find(on).map(|i| i.0.index);
        if let (true, Some(index)) = (self.late, started) {
            self.late = false;
            self.steal(index);
        }
    }
}

fn card(computer: &Computer) -> Candidate {
    Candidate {
        station: computer.interfaces[0].0.clone(),
        ..candidate("mac80211_hwsim", "")
    }
}

#[test]
fn the_card_is_taken_and_given_back() {
    for managed in [None, Some(true)] {
        let place = tempfile::tempdir().unwrap();
        let held = Held::open(place.path()).unwrap();
        let before = Computer::new(managed);
        let mut computer = before.clone();
        let taken = take(&mut computer, &held, &card(&before)).unwrap();
        assert_eq!(
            taken.address.0[0] & 3,
            2,
            "an address of its own, of nobody's"
        );
        let names: Vec<_> = computer.interfaces.iter().map(|i| &*i.0.name).collect();
        assert_eq!(names, ["wlan0", CELL, MONITOR]);
        assert!(computer.interfaces[1..].iter().all(|i| i.1.up));
        assert_eq!(give_back(&mut computer, &held), Ok(Some(Back::Connected)));
        assert!(computer.as_before(&before));
        assert_eq!(held.read().unwrap(), None);
        assert_eq!(
            give_back(&mut computer, &held),
            Ok(None),
            "nothing more to do"
        );
    }
}

/// Killed before each step of a whole session in turn, then after the next start.
#[test]
fn whenever_the_helper_is_killed_the_next_start_gives_the_card_back() {
    for managed in [None, Some(true)] {
        let before = Computer::new(managed);
        let session = |computer: &mut Computer, held: &Held| {
            let taken = take(computer, held, &card(&before));
            taken.and_then(|_| give_back(computer, held)).map(drop)
        };
        let mut whole = before.clone();
        let place = tempfile::tempdir().unwrap();
        session(&mut whole, &Held::open(place.path()).unwrap()).unwrap();
        for steps in 0..whole.steps {
            let place = tempfile::tempdir().unwrap();
            let mut computer = before.clone();
            computer.left = Some(steps);
            let killed = catch_unwind(AssertUnwindSafe(|| {
                session(&mut computer, &Held::open(place.path()).unwrap())
            }));
            assert!(killed.is_err(), "{steps}");
            computer.kill();
            let held = Held::open(place.path()).unwrap();
            give_back(&mut computer, &held).unwrap();
            assert!(computer.as_before(&before), "killed after {steps} steps");
            assert_eq!(held.read().unwrap(), None);
        }
    }
}

/// Each step of taking it refused once, by a helper that lives.
#[test]
fn a_step_that_fails_gives_the_card_back_at_once() {
    struct Once(Computer, usize);
    let before = Computer::new(Some(true));
    let mut whole = before.clone();
    let place = tempfile::tempdir().unwrap();
    let held = Held::open(place.path()).unwrap();
    take(&mut whole, &held, &card(&before)).unwrap();
    held.clear().unwrap();
    impl Once {
        fn step(&mut self) -> bool {
            self.1 = self.1.wrapping_sub(1);
            self.1 == usize::MAX
        }
    }
    macro_rules! once {
        ($self:ident, $call:expr) => {
            if $self.step() {
                Err(io::Error::other(KILLED))
            } else {
                $call
            }
        };
    }
    impl Ops for Once {
        fn interfaces(&mut self) -> io::Result<Vec<Interface>> {
            once!(self, self.0.interfaces())
        }
        fn abilities(&mut self, wiphy: u32) -> io::Result<Abilities> {
            self.0.abilities(wiphy)
        }
        fn state(&mut self, index: u32) -> io::Result<State> {
            once!(self, self.0.state(index))
        }
        fn set_up(&mut self, index: u32, up: bool) -> io::Result<()> {
            once!(self, self.0.set_up(index, up))
        }
        fn silence(&mut self, index: u32) -> io::Result<()> {
            once!(self, self.0.silence(index))
        }
        fn add(&mut self, w: u32, name: &str, kind: Kind, a: MacAddr) -> io::Result<u32> {
            once!(self, self.0.add(w, name, kind, a))
        }
        fn make_cell(&mut self, index: u32, address: MacAddr) -> io::Result<()> {
            once!(self, self.0.make_cell(index, address))
        }
        fn delete(&mut self, index: u32) -> io::Result<()> {
            once!(self, self.0.delete(index))
        }
        fn join_cell(&mut self, index: u32) -> io::Result<()> {
            once!(self, self.0.join_cell(index))
        }
        fn managed(&mut self, name: &str) -> Option<Managed> {
            self.0.managed(name)
        }
        fn manage(&mut self, name: &str, managed: bool) -> Result<(), String> {
            if self.step() {
                Err(KILLED.into())
            } else {
                self.0.manage(name, managed)
            }
        }
        fn connect(&mut self, name: &str, connection: &str) -> Result<(), String> {
            self.0.connect(name, connection)
        }
        fn wait(&mut self, _: Duration) {}
    }
    let mut failures = 0;
    for step in 0..whole.steps {
        let mut computer = Once(before.clone(), step);
        // What another program can disturb for a moment is tried again.
        if take(&mut computer, &held, &card(&before)).is_err() {
            failures += 1;
            assert!(computer.0.as_before(&before), "step {step}");
            assert_eq!(held.read().unwrap(), None);
        } else {
            let on = |i: &(Interface, State)| i.0.frequency == Some(CHANNEL_MHZ) && i.1.up;
            assert!(on(&computer.0.interfaces[1]), "step {step}");
            assert!(computer.0.interfaces[2].1.up, "step {step}");
        }
        held.clear().unwrap();
    }
    assert!(failures > 5, "{failures}");
}

/// Seen with NetworkManager 1.58 on simulated cards.
#[test]
fn a_cell_that_networkmanager_makes_a_station_is_made_a_cell_again() {
    let place = tempfile::tempdir().unwrap();
    let held = Held::open(place.path()).unwrap();
    let before = Computer {
        greedy: true,
        late: true,
        ..Computer::new(Some(true))
    };
    let mut computer = before.clone();
    let taken = take(&mut computer, &held, &card(&before)).unwrap();
    let cell = &computer.interfaces[1].0;
    assert!(!computer.late);
    assert_eq!((cell.kind, cell.address), (Kind::Cell, taken.address));
    assert_eq!(cell.frequency, Some(CHANNEL_MHZ));
    give_back(&mut computer, &held).unwrap();
    assert!(computer.as_before(&before));
}

#[test]
fn a_station_that_does_not_stay_down_is_not_beside_a_cell() {
    let place = tempfile::tempdir().unwrap();
    let held = Held::open(place.path()).unwrap();
    let before = Computer {
        nosy: true,
        ..Computer::new(None)
    };
    let mut computer = before.clone();
    let error = take(&mut computer, &held, &card(&before)).unwrap_err();
    assert!(error.contains("keeps turning wlan0 on"), "{error}");
    assert!(computer.as_before(&before));
}

#[test]
fn a_wifi_that_does_not_come_back_by_itself_is_asked_to() {
    let place = tempfile::tempdir().unwrap();
    let held = Held::open(place.path()).unwrap();
    let before = Computer {
        connects: false,
        ..Computer::new(Some(true))
    };
    let mut computer = before.clone();
    take(&mut computer, &held, &card(&before)).unwrap();
    assert_eq!(give_back(&mut computer, &held), Ok(Some(Back::Connected)));
    assert!(computer.as_before(&before));
    // Without NetworkManager there is nobody to ask.
    let mut computer = Computer {
        connects: false,
        ..Computer::new(None)
    };
    take(&mut computer, &held, &card(&before)).unwrap();
    assert_eq!(
        give_back(&mut computer, &held),
        Ok(Some(Back::NotConnected))
    );
}

#[test]
fn a_wifi_that_was_off_stays_off() {
    let place = tempfile::tempdir().unwrap();
    let held = Held::open(place.path()).unwrap();
    let mut before = Computer::new(Some(false));
    before.interfaces[0].1 = State::default();
    before.interfaces[0].0.frequency = None;
    let mut computer = before.clone();
    take(&mut computer, &held, &card(&before)).unwrap();
    assert_eq!(
        give_back(&mut computer, &held),
        Ok(Some(Back::WasNotConnected))
    );
    assert!(computer.as_before(&before));
}

/// A tampered record can only bring back the station of a Wi-Fi card.
#[test]
fn a_record_that_names_another_interface_changes_nothing() {
    let place = tempfile::tempdir().unwrap();
    let held = Held::open(place.path()).unwrap();
    held.write(&Record {
        station: "eth0".into(),
        ..a_record()
    })
    .unwrap();
    let before = Computer::new(Some(true));
    let mut computer = before.clone();
    assert_eq!(
        give_back(&mut computer, &held),
        Ok(Some(Back::NotConnected))
    );
    assert!(computer.as_before(&before));
    assert_eq!(held.read().unwrap(), None);
}
