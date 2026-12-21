//! The device's system log, as `compote logs` and `launch --console` show it: split into
//! lines, parsed, filtered to one app and formatted (port of the Swift LogsCommand.swift).

use crate::doctor::Style;

/// Splits the raw relay stream into lines. Messages are separated by newlines and NUL bytes.
#[derive(Default)]
pub struct LineSplitter {
    pending: Vec<u8>,
}

impl LineSplitter {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        for &byte in bytes {
            if byte == b'\n' || byte == 0 {
                if !self.pending.is_empty() {
                    lines.push(decode(&self.pending));
                    self.pending.clear();
                }
            } else {
                self.pending.push(byte);
            }
        }
        lines
    }
}

/// Undoes the vis(3)-style escaping of the relay: `\M-x` is `x | 0x80`, `\M^x` is `(x ^ 0x40) | 0x80`.
pub fn decode(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() && bytes[i + 1] == b'M' {
            match bytes[i + 2] {
                b'-' => {
                    out.push(bytes[i + 3] | 0x80);
                    i += 4;
                    continue;
                }
                b'^' => {
                    out.push((bytes[i + 3] ^ 0x40) | 0x80);
                    i += 4;
                    continue;
                }
                _ => {}
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub time: String,
    pub process: String,
    pub subsystem: Option<String>,
    pub pid: u64,
    pub level: String,
    pub message: String,
}

/// Parses `Dec 18 20:25:05 iPhone Hello(UIKitCore)[1234] <Notice>: message`, the same lines
/// as the Swift pattern
/// `^(time) \S+ (process: [^[(]+?)(?:\((subsystem: [^)]*)\))?\[(pid: \d+)\] <(level: \w+)>: ?(message: .*)$`.
pub fn parse(line: &str) -> Option<Entry> {
    // "Mmm dd hh:mm:ss": the day may be padded with a space.
    let time = line.get(..15)?;
    let t = time.as_bytes();
    let digit = |b: u8| b.is_ascii_digit();
    let shape = t[0].is_ascii_uppercase()
        && t[1].is_ascii_lowercase()
        && t[2].is_ascii_lowercase()
        && t[3] == b' '
        && (t[4] == b' ' || digit(t[4]))
        && digit(t[5])
        && t[6] == b' '
        && digit(t[7])
        && digit(t[8])
        && t[9] == b':'
        && digit(t[10])
        && digit(t[11])
        && t[12] == b':'
        && digit(t[13])
        && digit(t[14]);
    if !shape {
        return None;
    }
    // " host ", then the process up to its first '(' or '['.
    let rest = line[15..].strip_prefix(' ')?;
    let host_end = rest.find(char::is_whitespace)?;
    if host_end == 0 {
        return None;
    }
    let rest = rest[host_end..].strip_prefix(' ')?;
    let process_end = rest.find(['(', '['])?;
    if process_end == 0 {
        return None;
    }
    let process = &rest[..process_end];
    let mut rest = &rest[process_end..];
    let mut subsystem = None;
    if let Some(inner) = rest.strip_prefix('(') {
        let close = inner.find(')')?;
        subsystem = Some(inner[..close].to_owned());
        rest = &inner[close + 1..];
    }
    let rest = rest.strip_prefix('[')?;
    let pid_end = rest.find(']')?;
    let pid_text = &rest[..pid_end];
    if pid_text.is_empty() || !pid_text.bytes().all(digit) {
        return None;
    }
    let pid = pid_text.parse().ok()?;
    let rest = rest[pid_end + 1..].strip_prefix(" <")?;
    let level_end = rest.find('>')?;
    let level = &rest[..level_end];
    if level.is_empty() || !level.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let rest = rest[level_end + 1..].strip_prefix(':')?;
    let message = rest.strip_prefix(' ').unwrap_or(rest);
    if message.contains(['\n', '\r']) {
        return None;
    }
    Some(Entry {
        time: time.to_owned(),
        process: process.to_owned(),
        subsystem,
        pid,
        level: level.to_owned(),
        message: message.to_owned(),
    })
}

pub struct Filter {
    pub process_name: Option<String>,
    pub matching: Option<String>,
    /// Whether to keep messages that system frameworks log inside the process.
    pub include_frameworks: bool,
    /// Whether the last entry was kept, so that its continuation lines are kept too.
    keeping_continuation: bool,
}

impl Filter {
    pub fn new(
        process_name: Option<String>,
        matching: Option<String>,
        include_frameworks: bool,
    ) -> Self {
        Self {
            process_name,
            matching: matching.map(|m| m.to_lowercase()),
            include_frameworks,
            keeping_continuation: false,
        }
    }

    pub fn accept(&mut self, line: &str) -> Option<Entry> {
        let Some(entry) = parse(line) else {
            // A line without a header continues the previous message.
            if !self.keeping_continuation {
                return None;
            }
            return Some(Entry {
                time: String::new(),
                process: String::new(),
                subsystem: None,
                pid: 0,
                level: String::new(),
                message: line.to_owned(),
            });
        };
        let mut keep = self
            .process_name
            .as_ref()
            .is_none_or(|name| entry.process == *name);
        if keep
            && !self.include_frameworks
            && let Some(image) = &entry.subsystem
            && *image != entry.process
        {
            // Logged by a library loaded in the process (UIKitCore, CoreFoundation, …), not the app's code.
            keep = false;
        }
        if keep && let Some(matching) = &self.matching {
            keep = entry.message.to_lowercase().contains(matching.as_str());
        }
        self.keeping_continuation = keep;
        keep.then_some(entry)
    }
}

pub fn format(entry: &Entry, style: Style) -> String {
    if entry.pid == 0 && entry.process.is_empty() {
        return format!("    {}", entry.message);
    }
    let time = entry.time.split(' ').next_back().unwrap_or(&entry.time);
    let source = match &entry.subsystem {
        Some(subsystem) => format!("{}({subsystem})", entry.process),
        None => entry.process.clone(),
    };
    let level = match entry.level.as_str() {
        "Error" => style.red("error"),
        "Fault" => style.red("fault"),
        "Warning" => style.yellow("warning"),
        "Debug" => style.dim("debug"),
        "Info" => style.dim("info"),
        other => other.to_lowercase(),
    };
    format!(
        "{} {} {level} {}",
        style.dim(time),
        style.dim(&format!("{source}[{}]", entry.pid)),
        entry.message
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_newlines_and_nul_bytes() {
        let mut splitter = LineSplitter::default();
        assert_eq!(splitter.feed(b"first\nsec"), ["first"]);
        assert_eq!(splitter.feed(b"ond\0third\n"), ["second", "third"]);
        assert!(splitter.feed(b"\n\n").is_empty());
    }

    #[test]
    fn decodes_meta_escapes() {
        // "é" is 0xC3 0xA9, which vis(3) writes as \M-C\M-) (0x43 | 0x80, 0x29 | 0x80)
        assert_eq!(decode(br"Compot\M-C\M-) sur Linux"), "Compoté sur Linux");
        // \M^ encodes meta-control characters: 0x80 = ('@' ^ 0x40) | 0x80
        assert_eq!(decode(br"\M^@"), String::from_utf8_lossy(&[0x80]));
        assert_eq!(decode(br"plain \n text"), r"plain \n text");
    }

    #[test]
    fn parses_header() {
        let entry = parse("Dec 18 20:25:05 iPhone Hello(UIKitCore)[1234] <Notice>: Tapped 3 times")
            .unwrap();
        assert_eq!(
            entry,
            Entry {
                time: "Dec 18 20:25:05".into(),
                process: "Hello".into(),
                subsystem: Some("UIKitCore".into()),
                pid: 1234,
                level: "Notice".into(),
                message: "Tapped 3 times".into(),
            }
        );
    }

    #[test]
    fn parses_header_without_subsystem_and_padded_day() {
        let entry = parse("Dec  8 09:01:02 iPhone backboardd[57] <Error>: oops").unwrap();
        assert_eq!(entry.process, "backboardd");
        assert_eq!(entry.subsystem, None);
        assert_eq!(entry.level, "Error");
    }

    #[test]
    fn parses_processes_with_spaces_and_empty_messages() {
        let entry = parse("Dec 18 20:25:05 iPhone Some Daemon[9] <Notice>:").unwrap();
        assert_eq!(entry.process, "Some Daemon");
        assert_eq!(entry.message, "");
        assert_eq!(
            parse("Dec 18 20:25:05 iPhone Hello[1] <Notice>:  two spaces")
                .unwrap()
                .message,
            " two spaces"
        );
    }

    #[test]
    fn rejects_lines_without_header() {
        assert_eq!(parse("  continuation of a message"), None);
        assert_eq!(
            parse("Dec 18 20:25:05 iPhone Hello[x] <Notice>: no pid"),
            None
        );
        assert_eq!(
            parse("Dec 18 20:25:05 iPhone Hello(UI)x[1] <Notice>: m"),
            None
        );
        assert_eq!(
            parse("Dec 18 20:25:05 iPhone [1] <Notice>: no process"),
            None
        );
    }

    #[test]
    fn filters_by_process_and_keeps_continuations() {
        let mut filter = Filter::new(Some("Hello".into()), None, true);
        assert_eq!(
            filter.accept("Dec 18 20:25:05 iPhone SpringBoard[10] <Notice>: other"),
            None
        );
        assert_eq!(filter.accept("second line of SpringBoard's message"), None);
        assert_eq!(
            filter
                .accept("Dec 18 20:25:06 iPhone Hello[1234] <Notice>: mine")
                .unwrap()
                .message,
            "mine"
        );
        assert_eq!(
            filter.accept("second line of mine").unwrap().message,
            "second line of mine"
        );
    }

    #[test]
    fn hides_framework_messages_unless_asked() {
        let mut app_only = Filter::new(Some("Hello".into()), None, false);
        assert_eq!(
            app_only.accept("Dec 18 20:25:05 iPhone Hello(UIKitCore)[1] <Notice>: event"),
            None
        );
        assert_eq!(app_only.accept("continuation of the UIKit message"), None);
        assert_eq!(
            app_only
                .accept("Dec 18 20:25:05 iPhone Hello[1] <Notice>: mine")
                .unwrap()
                .message,
            "mine"
        );
        assert!(
            app_only
                .accept("Dec 18 20:25:05 iPhone Hello(Hello)[1] <Notice>: also mine")
                .is_some()
        );

        let mut everything = Filter::new(Some("Hello".into()), None, true);
        assert!(
            everything
                .accept("Dec 18 20:25:05 iPhone Hello(UIKitCore)[1] <Notice>: event")
                .is_some()
        );
    }

    #[test]
    fn filters_by_text() {
        let mut filter = Filter::new(None, Some("TAPPED".into()), true);
        assert!(
            filter
                .accept("Dec 18 20:25:05 iPhone Hello[1] <Notice>: tapped once")
                .is_some()
        );
        assert_eq!(
            filter.accept("Dec 18 20:25:05 iPhone Hello[1] <Notice>: launched"),
            None
        );
    }

    #[test]
    fn formats_entry() {
        let entry = Entry {
            time: "Dec 18 20:25:05".into(),
            process: "Hello".into(),
            subsystem: None,
            pid: 42,
            level: "Error".into(),
            message: "boom".into(),
        };
        assert_eq!(
            format(&entry, Style { enabled: false }),
            "20:25:05 Hello[42] error boom"
        );
        let continuation = Entry {
            time: String::new(),
            process: String::new(),
            subsystem: None,
            pid: 0,
            level: String::new(),
            message: "more".into(),
        };
        assert_eq!(format(&continuation, Style { enabled: false }), "    more");
    }
}
