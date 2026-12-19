//! Text to HID keyboard strokes. HID sends key positions; the iPhone reads them through
//! its hardware-keyboard layout, so typing text needs that layout's table.

/// One key press: a HID Keyboard/Keypad usage, with or without Shift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stroke {
    pub usage: u8,
    pub shift: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// US QWERTY.
    Us,
    /// Apple's French AZERTY, the default hardware layout of a French iPhone.
    Fr,
}

impl Layout {
    pub fn from_name(name: &str) -> Option<Layout> {
        match name {
            "us" => Some(Layout::Us),
            "fr" => Some(Layout::Fr),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Layout::Us => "us",
            Layout::Fr => "fr",
        }
    }

    /// The layout iOS gives a hardware keyboard for a device locale (lockdown's
    /// `Locale`, e.g. `fr_FR`): French AZERTY for France, US otherwise.
    pub fn for_locale(locale: &str) -> Layout {
        if locale == "fr_FR" {
            Layout::Fr
        } else {
            Layout::Us
        }
    }

    /// The strokes that type `text`, or the first character this layout can't type.
    pub fn strokes(self, text: &str) -> Result<Vec<Stroke>, char> {
        text.chars()
            .map(|c| {
                let found = match self {
                    Layout::Us => us(c),
                    Layout::Fr => fr(c),
                };
                found.map(|(usage, shift)| Stroke { usage, shift }).ok_or(c)
            })
            .collect()
    }
}

/// Keys every layout here puts in the same place.
fn common(c: char) -> Option<(u8, bool)> {
    Some(match c {
        '\n' => (0x28, false),
        '\t' => (0x2b, false),
        ' ' => (0x2c, false),
        _ => return None,
    })
}

/// The usage of a letter key by its US QWERTY name.
fn letter(c: char) -> u8 {
    0x04 + (c as u8 - b'a')
}

fn us(c: char) -> Option<(u8, bool)> {
    if let Some(found) = common(c) {
        return Some(found);
    }
    Some(match c {
        'a'..='z' => (letter(c), false),
        'A'..='Z' => (letter(c.to_ascii_lowercase()), true),
        '1'..='9' => (0x1e + (c as u8 - b'1'), false),
        '0' => (0x27, false),
        '!' => (0x1e, true),
        '@' => (0x1f, true),
        '#' => (0x20, true),
        '$' => (0x21, true),
        '%' => (0x22, true),
        '^' => (0x23, true),
        '&' => (0x24, true),
        '*' => (0x25, true),
        '(' => (0x26, true),
        ')' => (0x27, true),
        '-' => (0x2d, false),
        '_' => (0x2d, true),
        '=' => (0x2e, false),
        '+' => (0x2e, true),
        '[' => (0x2f, false),
        '{' => (0x2f, true),
        ']' => (0x30, false),
        '}' => (0x30, true),
        '\\' => (0x31, false),
        '|' => (0x31, true),
        ';' => (0x33, false),
        ':' => (0x33, true),
        '\'' => (0x34, false),
        '"' => (0x34, true),
        '`' => (0x35, false),
        '~' => (0x35, true),
        ',' => (0x36, false),
        '<' => (0x36, true),
        '.' => (0x37, false),
        '>' => (0x37, true),
        '/' => (0x38, false),
        '?' => (0x38, true),
        _ => return None,
    })
}

/// Apple's French AZERTY (ISO). Dead keys (^ ¨ `) and Option characters are left out.
fn fr(c: char) -> Option<(u8, bool)> {
    if let Some(found) = common(c) {
        return Some(found);
    }
    // Letters that sit on another US key.
    let moved = |c: char| match c {
        'a' => letter('q'),
        'q' => letter('a'),
        'z' => letter('w'),
        'w' => letter('z'),
        'm' => 0x33,
        other => letter(other),
    };
    // The digit row: unshifted symbols, digits with Shift.
    const ROW: [char; 10] = ['&', 'é', '"', '\'', '(', '§', 'è', '!', 'ç', 'à'];
    if let Some(i) = ROW.iter().position(|&r| r == c) {
        return Some((0x1e + i as u8, false));
    }
    Some(match c {
        'a'..='z' => (moved(c), false),
        'A'..='Z' => (moved(c.to_ascii_lowercase()), true),
        '1'..='9' => (0x1e + (c as u8 - b'1'), true),
        '0' => (0x27, true),
        ')' => (0x2d, false),
        '°' => (0x2d, true),
        '-' => (0x2e, false),
        '_' => (0x2e, true),
        '$' => (0x30, false),
        '*' => (0x30, true),
        'ù' => (0x34, false),
        '%' => (0x34, true),
        ',' => (0x10, false),
        '?' => (0x10, true),
        ';' => (0x36, false),
        '.' => (0x36, true),
        ':' => (0x37, false),
        '/' => (0x37, true),
        '=' => (0x38, false),
        '+' => (0x38, true),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(usage: u8) -> Stroke {
        Stroke {
            usage,
            shift: false,
        }
    }
    fn s(usage: u8) -> Stroke {
        Stroke { usage, shift: true }
    }

    #[test]
    fn names() {
        assert_eq!(Layout::from_name("us"), Some(Layout::Us));
        assert_eq!(Layout::from_name("fr"), Some(Layout::Fr));
        assert_eq!(Layout::from_name("azerty"), None);
    }

    #[test]
    fn layout_from_locale() {
        assert_eq!(Layout::for_locale("fr_FR"), Layout::Fr);
        assert_eq!(Layout::for_locale("en_US"), Layout::Us);
        assert_eq!(Layout::for_locale("fr_CA"), Layout::Us);
        assert_eq!(Layout::for_locale("de_DE"), Layout::Us);
        assert_eq!(Layout::for_locale(""), Layout::Us);
    }

    #[test]
    fn us_letters_digits_and_symbols() {
        assert_eq!(
            Layout::Us.strokes("Hi 0!\n"),
            Ok(vec![s(0x0b), k(0x0c), k(0x2c), k(0x27), s(0x1e), k(0x28)])
        );
        assert_eq!(
            Layout::Us.strokes("am,."),
            Ok(vec![k(0x04), k(0x10), k(0x36), k(0x37)])
        );
    }

    #[test]
    fn fr_moves_the_letters_us_qwerty_has_elsewhere() {
        // Observed in TASK-ba08: US positions for "aqzwm" typed "qawz,".
        assert_eq!(
            Layout::Fr.strokes("aqzwm"),
            Ok(vec![k(0x14), k(0x04), k(0x1a), k(0x1d), k(0x33)])
        );
        assert_eq!(Layout::Fr.strokes("A"), Ok(vec![s(0x14)]));
    }

    #[test]
    fn fr_digits_need_shift_and_the_row_types_symbols() {
        // Observed in TASK-ba08: the US "1" position typed "&".
        assert_eq!(Layout::Fr.strokes("1&"), Ok(vec![s(0x1e), k(0x1e)]));
        assert_eq!(
            Layout::Fr.strokes("éèçà0"),
            Ok(vec![k(0x1f), k(0x24), k(0x26), k(0x27), s(0x27)])
        );
    }

    #[test]
    fn fr_punctuation() {
        // Observed in TASK-ba08: the US "m" position typed ",".
        assert_eq!(
            Layout::Fr.strokes(",;:?./"),
            Ok(vec![k(0x10), k(0x36), k(0x37), s(0x10), s(0x36), s(0x37)])
        );
    }

    #[test]
    fn characters_a_layout_cannot_type() {
        assert_eq!(Layout::Us.strokes("café"), Err('é'));
        assert_eq!(Layout::Fr.strokes("a{b"), Err('{'));
        assert_eq!(Layout::Fr.strokes("😀"), Err('😀'));
    }

    #[test]
    fn empty_text_is_no_strokes() {
        assert_eq!(Layout::Fr.strokes(""), Ok(vec![]));
    }
}
