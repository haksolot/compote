//! What a beacon says: fields of a type, a length of 2 bytes and a value.
//!
//! Read and written: synchronization (4), election (5 and 24), channel sequence (18), version
//! (21). Only written, for others to read: service (6), data path (12), host name (16). Any
//! other is skipped. What is read was found as described in an iPhone's beacons, except the two
//! older encodings of the channel sequence, marked below. What is only written follows owly,
//! whose beacons an iPhone answers: its own service field is longer, and its data path has more.

use super::{
    MacAddr, Malformed, Reader,
    election::Claim,
    frame::Kind,
    schedule::{Place, SLOTS, Slots},
};

/// How often the periodic beacon goes, in TU.
pub const PERIOD: u16 = 110;
/// AWDL 3.4, as owly says it is.
const VERSION: u8 = 0x34;
/// Class 1, macOS: the only computer there is.
const CLASS: u8 = 1;

/// What a peer's beacon tells us.
#[derive(Default)]
pub struct Beacon {
    pub place: Option<Place>,
    pub claim: Option<Claim>,
    /// The channel of each slot, 0 for none.
    pub channels: Option<[u8; SLOTS as usize]>,
    /// It says its version and its class of device.
    pub versioned: bool,
}

impl Beacon {
    pub fn read(fields: &[u8]) -> Result<Beacon, Malformed> {
        let mut beacon = Beacon::default();
        let mut older_claim = None;
        let mut r = Reader(fields);
        // Some nodes end with one or two zeros.
        while r.0.len() >= 3 || r.0.iter().any(|&b| b != 0) {
            let (kind, length) = (r.u8()?, r.u16()?);
            let mut value = Reader(r.bytes(length.into())?);
            match kind {
                4 => beacon.place = Some(synchronization(&mut value)?),
                5 => older_claim = Some(election(&mut value)?),
                18 => beacon.channels = Some(channels(&mut value)?),
                21 => beacon.versioned = value.u8()? != 0 && value.u8()? != 0,
                24 => beacon.claim = Some(election_2(&mut value)?),
                _ => {}
            }
        }
        beacon.claim = beacon.claim.or(older_claim);
        Ok(beacon)
    }
}

fn synchronization(r: &mut Reader) -> Result<Place, Malformed> {
    r.u8()?; // the next channel
    let left = r.u16()?;
    r.bytes(2)?; // the master's channel, and a guard time that is always 0
    let window = r.u16()?;
    r.bytes(20)?;
    let windows_in_slot = r.u8()?;
    r.u8()?;
    let windows = r.u16()?;
    if (window, windows_in_slot) != (16, 4) {
        return Err(Malformed("windows of an unknown length"));
    }
    Place::announced(windows, left).ok_or(Malformed("a slot longer than a slot"))
}

fn election(r: &mut Reader) -> Result<Claim, Malformed> {
    r.bytes(3)?;
    let hops = r.u8()?.into();
    r.u8()?;
    let master = r.mac()?;
    Ok(Claim {
        master,
        // Not said.
        sync: master,
        hops,
        metric: r.u32()?,
        counter: 0,
    })
}

fn election_2(r: &mut Reader) -> Result<Claim, Malformed> {
    let (master, sync) = (r.mac()?, r.mac()?);
    let (counter, hops, metric) = (r.u32()?, r.u32()?, r.u32()?);
    // The node's own metric, two reserved words and its own counter.
    r.bytes(16)?;
    Ok(Claim {
        master,
        sync,
        hops,
        metric,
        counter,
    })
}

fn channels(r: &mut Reader) -> Result<[u8; SLOTS as usize], Malformed> {
    let count = r.u8()?;
    let encoding = r.u8()?;
    // No duplicates, four windows for a slot, and the channel to fill with: none.
    if count != 15 || r.array()? != [0, 3, 0xff, 0xff] {
        return Err(Malformed("a channel sequence of an unknown form"));
    }
    let mut channels = [0; SLOTS as usize];
    for channel in &mut channels {
        *channel = match encoding {
            0 => r.u8()?,
            // Unverified: flags, then the channel. In type 4 an iPhone says 46 this way for
            // what it says is 44 in type 18: the centre of a wider channel.
            1 => r.array::<2>()?[1],
            // The channel, then its operating class.
            3 => r.array::<2>()?[0],
            _ => return Err(Malformed("channels of an unknown encoding")),
        };
    }
    Ok(channels)
}

/// What we say of ourselves.
pub struct Own<'a> {
    pub address: MacAddr,
    pub name: &'a str,
    pub channel: u8,
    pub slots: Slots,
    pub metric: u32,
    pub claim: Claim,
    pub place: Place,
}

impl Own<'_> {
    /// The fields of a beacon, in the order owly gives.
    pub fn write(&self, kind: Kind) -> Vec<u8> {
        let mut out = Vec::with_capacity(320);
        let mut field = |kind: u8, value: &[&[u8]]| {
            let value = value.concat();
            out.push(kind);
            out.extend((value.len() as u16).to_le_bytes());
            out.extend(value);
        };
        let claim = &self.claim;
        let metric = claim.metric.to_le_bytes();
        let own_metric = self.metric.to_le_bytes();
        let sequence = self.sequence();
        let (windows, left) = self.place.announce();
        let [windows, left] = [windows.to_le_bytes(), left.to_le_bytes()];
        let period = PERIOD.to_le_bytes();

        field(
            4,
            &[
                &[self.channel],
                &left,
                &[self.channel, 0, 16, 0],
                &period,
                // Flags, the lengths of an extended and a common window, what is left of this
                // one (0, as an iPhone says), and how much each kind of traffic extends it.
                &[0x00, 0x18, 16, 0, 16, 0, 0, 0, 3, 3, 3, 3],
                &claim.master.0,
                &[4, 0],
                &windows,
                // The alignment with an access point: none.
                &[0, 0],
                &sequence,
                &[0, 0],
            ],
        );
        field(
            5,
            &[
                &[0, 0, 0, claim.hops as u8, 0],
                &claim.master.0,
                &metric,
                &own_metric,
                &[0, 0],
            ],
        );
        field(18, &[&sequence, &[0, 0, 0]]);
        field(
            24,
            &[
                &claim.master.0,
                &claim.sync.0,
                &claim.counter.to_le_bytes(),
                &claim.hops.to_le_bytes(),
                &metric,
                &own_metric,
                &[0; 8],
                // Our own counter.
                &[0; 4],
            ],
        );
        field(6, &[&[0; 9]]);
        if kind == Kind::Master {
            let name = self.name.as_bytes();
            // The two last bytes stand for ".local".
            field(16, &[&[3, name.len() as u8], name, &[0xc0, 0x0c]]);
        }
        let social = match self.channel {
            6 => 1,
            44 => 2,
            _ => 4,
        };
        // Flags, of which 0x0304 announce what follows: a country (none in particular), the
        // social channels, and our address. The others are reserved; they are those that owly
        // sends in its captures, to iPhones that then answer it.
        field(
            12,
            &[
                &[0x24, 0x8f],
                b"X0\0",
                &[social, 0],
                &self.address.0,
                &[0, 0],
            ],
        );
        field(21, &[&[VERSION, CLASS]]);
        out
    }

    fn sequence(&self) -> Vec<u8> {
        // Operating class 81 on 2.4 GHz, and 128 on 5 GHz.
        let class = if self.channel <= 14 { 81 } else { 128 };
        let mut out = vec![15, 3, 0, 3, 0xff, 0xff];
        for slot in 0..SLOTS {
            let on = super::schedule::serves(self.slots, slot);
            out.extend(if on { [self.channel, class] } else { [0, 0] });
        }
        out
    }
}
