//! What the probe prints, with everything that names a device, a person or a key masked.

use std::cell::RefCell;

use plist::{Dictionary, Value};

/// Prints masked lines, and keeps them for the tests.
#[derive(Default)]
pub struct Out {
    quiet: bool,
    lines: RefCell<Vec<String>>,
    /// Texts to mask wherever they appear, whatever their shape.
    secrets: RefCell<Vec<String>>,
}

impl Out {
    #[cfg(test)]
    pub fn quiet() -> Self {
        Out {
            quiet: true,
            ..Out::default()
        }
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        self.lines.borrow().join("\n")
    }

    pub fn hide(&self, secret: &str) {
        if !secret.is_empty() {
            self.secrets.borrow_mut().push(secret.to_string());
        }
    }

    pub fn say(&self, line: &str) {
        let mut line = line.to_string();
        for secret in self.secrets.borrow().iter() {
            line = line.replace(secret.as_str(), "<masked>");
        }
        let line = mask(&line);
        if !self.quiet {
            println!("{line}");
        }
        self.lines.borrow_mut().push(line);
    }
}

/// `text` without UDIDs, UUIDs, hardware addresses, long hexadecimal runs and team IDs.
pub fn mask(text: &str) -> String {
    let mut masked = String::with_capacity(text.len());
    let mut word = String::new();
    for c in text.chars().chain(['\0']) {
        if c.is_ascii_alphanumeric() || c == '-' || c == ':' {
            word.push(c);
            continue;
        }
        masked.push_str(&mask_word(&word));
        word.clear();
        if c != '\0' {
            masked.push(c);
        }
    }
    masked
}

fn mask_word(word: &str) -> String {
    let core = word.trim_matches([':', '-']);
    let hex = |part: &str| part.chars().all(|c| c.is_ascii_hexdigit());
    let lengths = |separator: char| -> Option<Vec<usize>> {
        core.split(separator)
            .map(|part| hex(part).then_some(part.len()))
            .collect()
    };
    let digit = core.chars().any(|c| c.is_ascii_digit());
    let secret = lengths('-').is_some_and(|l| l == [8, 16] || l == [8, 4, 4, 4, 12])
        || lengths(':').is_some_and(|l| l == [2; 6])
        || (core.len() >= 24 && hex(core))
        // A team ID or a serial number: capitals and digits only.
        || ((10..=14).contains(&core.len())
            && digit
            && core.chars().any(|c| c.is_ascii_uppercase())
            && core.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
    if secret {
        word.replace(core, "<masked>")
    } else {
        word.to_string()
    }
}

/// An answer on one line: bytes as their count, the value of a telling key masked.
pub fn show(answer: &Dictionary) -> String {
    let fields: Vec<String> = answer
        .iter()
        .map(|(key, value)| {
            if telling(key) {
                format!("{key}: <masked>")
            } else {
                format!("{key}: {}", show_value(value))
            }
        })
        .collect();
    format!("{{{}}}", fields.join(", "))
}

fn show_value(value: &Value) -> String {
    match value {
        Value::Dictionary(fields) => show(fields),
        Value::Array(values) => {
            let values: Vec<String> = values.iter().map(show_value).collect();
            format!("[{}]", values.join(", "))
        }
        Value::String(text) => format!("{text:?}"),
        Value::Boolean(yes) => yes.to_string(),
        Value::Integer(number) => number.to_string(),
        Value::Real(number) => number.to_string(),
        Value::Data(bytes) => format!("<{} bytes>", bytes.len()),
        _ => "<other>".to_string(),
    }
}

/// Keys whose value is masked whatever it looks like.
fn telling(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "name",
        "udid",
        "uniquedeviceid",
        "serial",
        "hostid",
        "buid",
        "sessionid",
        "certificate",
        "privatekey",
        "publickey",
        "escrow",
        "address",
    ]
    .iter()
    .any(|part| key.contains(part))
}
