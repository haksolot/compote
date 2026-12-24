use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, BufRead, Read, Write};

use crate::{Error, Image, Mac, PROTOCOL, Result, Segment, require};

const NAME: &str = "compote-adi";
const MAX_FIELDS: usize = 16;
const MAX_FIELD: usize = 64 << 20;

/// The first line the program writes.
pub fn greeting(version: &str) -> String {
    format!("{NAME} {PROTOCOL} {version}\n")
}

/// The protocol and the version of a greeting; `None` when the program is another one.
pub fn read_greeting(input: &mut impl BufRead) -> io::Result<Option<(u32, String)>> {
    let mut line = vec![];
    input.take(256).read_until(b'\n', &mut line)?;
    let parsed = || {
        let line = std::str::from_utf8(&line).ok()?.strip_suffix('\n')?;
        let (protocol, version) = line
            .strip_prefix(NAME)?
            .strip_prefix(' ')?
            .split_once(' ')?;
        Some((protocol.parse().ok()?, version.trim_end().to_owned()))
    };
    Ok(parsed())
}

/// A message: its name, then its fields.
pub struct Fields<'a>(Vec<Cow<'a, [u8]>>);

impl Fields<'_> {
    /// `None` at the end of the input, between two messages.
    pub fn read(input: &mut impl Read) -> io::Result<Option<Fields<'static>>> {
        let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what);
        let mut count = [0; 4];
        if input.read(&mut count[..1])? == 0 {
            return Ok(None);
        }
        input.read_exact(&mut count[1..])?;
        let count = u32::from_le_bytes(count) as usize;
        if count == 0 || count > MAX_FIELDS {
            return Err(invalid("a message with an invalid number of fields"));
        }
        let mut fields = vec![];
        for _ in 0..count {
            let mut length = [0; 4];
            input.read_exact(&mut length)?;
            let length = u32::from_le_bytes(length) as usize;
            if length > MAX_FIELD {
                return Err(invalid("a message with a field over 64 MiB"));
            }
            let mut field = vec![];
            if input.take(length as u64).read_to_end(&mut field)? != length {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            fields.push(Cow::Owned(field));
        }
        Ok(Some(Fields(fields)))
    }

    pub fn write(&self, output: &mut impl Write) -> io::Result<()> {
        if self.0.iter().any(|field| field.len() > MAX_FIELD) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a field over 64 MiB",
            ));
        }
        output.write_all(&(self.0.len() as u32).to_le_bytes())?;
        for field in &self.0 {
            output.write_all(&(field.len() as u32).to_le_bytes())?;
            output.write_all(field)?;
        }
        output.flush()
    }

    /// The fields after the name, when there are `N`.
    fn content<const N: usize>(self) -> Result<[Vec<u8>; N]> {
        let name = String::from_utf8_lossy(&self.0[0]).into_owned();
        let fields: Vec<Vec<u8>> = self.0.into_iter().skip(1).map(Cow::into_owned).collect();
        fields
            .try_into()
            .map_err(|_| Error::new(format!("Message `{name}` without its {N} fields")))
    }
}

fn message<'a>(name: &'static str, fields: impl IntoIterator<Item = Cow<'a, [u8]>>) -> Fields<'a> {
    let mut all = vec![Cow::Borrowed(name.as_bytes())];
    all.extend(fields);
    Fields(all)
}

/// What compote asks.
pub enum Request<'a> {
    Mac(Cow<'a, Mac>),
    Image(Cow<'a, Image>),
    Open {
        identifier: [u8; 16],
        state: Cow<'a, [u8]>,
    },
    Otp,
    Start {
        challenge: Cow<'a, [u8]>,
    },
    End {
        session: u32,
        ptm: Cow<'a, [u8]>,
        tk: Cow<'a, [u8]>,
    },
}

impl<'a> Request<'a> {
    pub fn fields(&'a self) -> Fields<'a> {
        let text = |table: String| Cow::Owned(table.into_bytes());
        match self {
            Request::Mac(mac) => message(
                "mac",
                [
                    text(rows(&mac.sysctls, |name, value| format!("{name} {value}"))),
                    text(rows(&mac.entries, |name, value| {
                        format!("{name} {value:x}")
                    })),
                    text(rows(&mac.imports, |name, value| {
                        format!("{value:x} {name}")
                    })),
                    text(rows(&mac.exports, |name, value| {
                        format!("{value:x} {name}")
                    })),
                    text(rows(&mac.functions, |from, to| format!("{from:x} {to:x}"))),
                    text(rows(&mac.slots, |from, to| format!("{from:x} {to:x}"))),
                    Cow::Borrowed(&mac.icxs[..]),
                ],
            ),
            Request::Image(image) => {
                let mut segments = String::new();
                for s in &image.segments {
                    let _ = writeln!(
                        segments,
                        "{:x} {:x} {:x} {:x}",
                        s.address, s.size, s.offset, s.length
                    );
                }
                message(
                    "image",
                    [
                        Cow::Borrowed(image.name.as_bytes()),
                        text(segments),
                        Cow::Borrowed(&image.data[..]),
                    ],
                )
            }
            Request::Open { identifier, state } => message(
                "open",
                [Cow::Borrowed(&identifier[..]), Cow::Borrowed(&state[..])],
            ),
            Request::Otp => message("otp", []),
            Request::Start { challenge } => message("start", [Cow::Borrowed(&challenge[..])]),
            Request::End { session, ptm, tk } => message(
                "end",
                [
                    Cow::Owned(session.to_le_bytes().to_vec()),
                    Cow::Borrowed(&ptm[..]),
                    Cow::Borrowed(&tk[..]),
                ],
            ),
        }
    }
}

impl Request<'static> {
    pub fn parse(fields: Fields<'static>) -> Result<Self> {
        Ok(match &fields.0[0][..] {
            b"mac" => {
                let [sysctls, entries, imports, exports, functions, slots, icxs] =
                    fields.content()?;
                Request::Mac(Cow::Owned(Mac {
                    sysctls: table(sysctls, |name, value| Some((name.into(), value.into())))?,
                    entries: table(entries, |name, value| Some((name.into(), hex(value)?)))?,
                    imports: table(imports, |value, name| Some((name.into(), hex(value)?)))?,
                    exports: table(exports, |value, name| Some((name.into(), hex(value)?)))?,
                    functions: table(functions, |from, to| Some((hex(from)?, hex(to)?)))?,
                    slots: table(slots, |from, to| Some((hex(from)?, hex(to)?)))?,
                    icxs,
                }))
            }
            b"image" => {
                let [name, segments, data] = fields.content()?;
                let segments = text(segments)?
                    .lines()
                    .map(|line| {
                        let numbers: Option<Vec<u64>> = line.split(' ').map(hex).collect();
                        let [address, size, offset, length] = numbers?.try_into().ok()?;
                        Some(Segment {
                            address,
                            size,
                            offset: offset.try_into().ok()?,
                            length: length.try_into().ok()?,
                        })
                    })
                    .collect::<Option<_>>()
                    .ok_or_else(invalid_table)?;
                Request::Image(Cow::Owned(Image {
                    name: text(name)?,
                    segments,
                    data,
                }))
            }
            b"open" => {
                let [identifier, state] = fields.content()?;
                Request::Open {
                    identifier: identifier
                        .try_into()
                        .map_err(|_| Error::new("An identifier has 16 bytes"))?,
                    state: state.into(),
                }
            }
            b"otp" => {
                let [] = fields.content()?;
                Request::Otp
            }
            b"start" => {
                let [challenge] = fields.content()?;
                Request::Start {
                    challenge: challenge.into(),
                }
            }
            b"end" => {
                let [session, ptm, tk] = fields.content()?;
                Request::End {
                    session: number(session)?,
                    ptm: ptm.into(),
                    tk: tk.into(),
                }
            }
            _ => return Err(Error::new("Unknown request")),
        })
    }
}

/// What the program answers.
pub enum Reply {
    Done,
    Otp {
        machine_id: Vec<u8>,
        password: Vec<u8>,
        state: Vec<u8>,
    },
    Started {
        session: u32,
        answer: Vec<u8>,
    },
    Ended {
        state: Vec<u8>,
    },
    Error(Error),
}

impl Reply {
    pub fn fields(&self) -> Fields<'_> {
        let borrowed = |data| Cow::Borrowed::<'_, [u8]>(data);
        match self {
            Reply::Done => message("ok", []),
            Reply::Otp {
                machine_id,
                password,
                state,
            } => message(
                "ok",
                [borrowed(machine_id), borrowed(password), borrowed(state)],
            ),
            Reply::Started { session, answer } => message(
                "ok",
                [Cow::Owned(session.to_le_bytes().to_vec()), borrowed(answer)],
            ),
            Reply::Ended { state } => message("ok", [borrowed(state)]),
            Reply::Error(error) => {
                let status = error.adi_status().map(|s| s.to_le_bytes().to_vec());
                message(
                    "error",
                    [
                        Cow::Owned(status.unwrap_or_default()),
                        Cow::Owned(error.to_string().into_bytes()),
                    ],
                )
            }
        }
    }

    /// The reply to `request`; an `error` is an `Err`.
    pub fn parse(request: &Request, fields: Fields<'static>) -> Result<Reply> {
        match &fields.0[0][..] {
            b"ok" => Ok(match request {
                Request::Mac(_) | Request::Image(_) | Request::Open { .. } => {
                    let [] = fields.content()?;
                    Reply::Done
                }
                Request::Otp => {
                    let [machine_id, password, state] = fields.content()?;
                    Reply::Otp {
                        machine_id,
                        password,
                        state,
                    }
                }
                Request::Start { .. } => {
                    let [session, answer] = fields.content()?;
                    Reply::Started {
                        session: number(session)?,
                        answer,
                    }
                }
                Request::End { .. } => {
                    let [state] = fields.content()?;
                    Reply::Ended { state }
                }
            }),
            b"error" => {
                let [status, message] = fields.content()?;
                let message = text(message)?;
                Err(if status.is_empty() {
                    Error::new(message)
                } else {
                    Error::adi(message, number(status)? as i32)
                })
            }
            _ => Err(Error::new("Unknown reply")),
        }
    }
}

fn rows<K, V>(map: &BTreeMap<K, V>, row: impl Fn(&K, &V) -> String) -> String {
    map.iter().map(|(k, v)| row(k, v) + "\n").collect()
}

fn invalid_table() -> Error {
    Error::new("Invalid table in a message")
}

fn table<K: Ord, V>(
    data: Vec<u8>,
    row: impl Fn(&str, &str) -> Option<(K, V)>,
) -> Result<BTreeMap<K, V>> {
    text(data)?
        .lines()
        .map(|line| {
            let (first, rest) = line.split_once(' ')?;
            row(first, rest)
        })
        .collect::<Option<_>>()
        .ok_or_else(invalid_table)
}

fn hex(text: &str) -> Option<u64> {
    u64::from_str_radix(text, 16).ok()
}

fn text(data: Vec<u8>) -> Result<String> {
    String::from_utf8(data).map_err(|_| Error::new("Invalid text in a message"))
}

fn number(data: Vec<u8>) -> Result<u32> {
    require(data.len() == 4, "Invalid number in a message")?;
    Ok(u32::from_le_bytes(data.try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(request: &Request) -> Request<'static> {
        let mut bytes = vec![];
        request.fields().write(&mut bytes).unwrap();
        let mut input = &bytes[..];
        let fields = Fields::read(&mut input).unwrap().unwrap();
        assert!(Fields::read(&mut input).unwrap().is_none());
        Request::parse(fields).unwrap()
    }

    fn answered(request: &Request, reply: &Reply) -> Result<Reply> {
        let mut bytes = vec![];
        reply.fields().write(&mut bytes).unwrap();
        Reply::parse(request, Fields::read(&mut &bytes[..]).unwrap().unwrap())
    }

    #[test]
    fn a_mac_and_its_images_arrive_whole() {
        let mac = Mac {
            sysctls: [("hw.model".into(), "Mac with spaces".into())].into(),
            entries: [("requestOTP".into(), u64::MAX)].into(),
            imports: [("_open$NOCANCEL".into(), 0x7ff8_8000_0000)].into(),
            exports: [("_X46O5IeS".into(), 1)].into(),
            functions: [(1, 2), (3, 4)].into(),
            slots: [(5, 6)].into(),
            icxs: vec![0, 10, 255],
        };
        let Request::Mac(arrived) = sent(&Request::Mac(Cow::Borrowed(&mac))) else {
            panic!("another request");
        };
        assert!(*arrived == mac);
        let image = Image {
            name: "adid".into(),
            segments: vec![Segment {
                address: 0x2000_0000_0000,
                size: 16384,
                offset: 0,
                length: 9,
            }],
            data: b"some code".to_vec(),
        };
        let Request::Image(arrived) = sent(&Request::Image(Cow::Borrowed(&image))) else {
            panic!("another request");
        };
        assert!(*arrived == image);
    }

    #[test]
    fn the_bytes_are_those_of_the_readme() {
        let mut bytes = vec![];
        let request = Request::End {
            session: 0x0102_0304,
            ptm: b"p"[..].into(),
            tk: b""[..].into(),
        };
        request.fields().write(&mut bytes).unwrap();
        assert_eq!(
            bytes,
            b"\x04\0\0\0\x03\0\0\0end\x04\0\0\0\x04\x03\x02\x01\x01\0\0\0p\0\0\0\0"
        );
        assert_eq!(greeting("v0.2.0"), "compote-adi 1 v0.2.0\n");
    }

    #[test]
    fn replies_and_errors_arrive_whole() {
        let reply = Reply::Otp {
            machine_id: vec![1],
            password: vec![2, 3],
            state: vec![],
        };
        let Ok(Reply::Otp {
            machine_id,
            password,
            state,
        }) = answered(&Request::Otp, &reply)
        else {
            panic!("another reply");
        };
        assert_eq!((machine_id, password, state), (vec![1], vec![2, 3], vec![]));
        for error in [
            Error::new("not Apple's"),
            Error::adi("Apple's", Error::NOT_PROVISIONED),
        ] {
            let arrived = answered(&Request::Otp, &Reply::Error(error.clone()));
            assert_eq!(arrived.err(), Some(error));
        }
        // A reply to another request.
        assert!(answered(&Request::Otp, &Reply::Done).is_err());
    }

    #[test]
    fn what_is_not_a_message_is_refused() {
        for bytes in [
            &b"\0\0\0\0"[..],
            b"\x11\0\0\0",
            b"\x01\0\0\0\xff\xff\xff\xff",
            b"\x01\0\0\0\x03\0\0\0ot",
            b"\x01\0",
        ] {
            assert!(Fields::read(&mut &bytes[..]).is_err(), "{bytes:?}");
        }
        let fields = Fields::read(&mut &b"\x01\0\0\0\x04\0\0\0open"[..]);
        assert!(Request::parse(fields.unwrap().unwrap()).is_err());
    }

    #[test]
    fn greetings_name_the_protocol() {
        let read = |text: &str| read_greeting(&mut text.as_bytes()).unwrap();
        assert_eq!(read(&greeting("v0.2.0")), Some((1, "v0.2.0".into())));
        assert_eq!(read("compote-adi 7 v9\r\n"), Some((7, "v9".into())));
        for other in [
            "",
            "compote-adi 1 v0.2.0",
            "compote-device 1 x\n",
            "hello\n",
        ] {
            assert_eq!(read(other), None, "{other}");
        }
    }
}
