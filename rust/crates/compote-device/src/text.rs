//! Text a device gives, made fit to show: its name is whatever its owner typed, or a program
//! wrote there.

/// How many characters of a name are shown.
const LONGEST: usize = 40;

/// `text` on one short line, without what could act on a terminal or a window title or pass
/// for compote's own words: control characters (escape sequences begin with one), marks that
/// change the reading direction, invisible characters, double quotes.
pub fn printable(text: &str) -> String {
    let visible: String = text
        .chars()
        .map(|c| match c {
            '"' => '\'',
            c if c.is_whitespace() => ' ',
            c => c,
        })
        .filter(|c| !c.is_control() && !invisible(*c))
        .collect();
    let line = visible.split(' ').filter(|word| !word.is_empty());
    let line = line.collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return "unnamed device".into();
    }
    if line.chars().count() <= LONGEST {
        return line;
    }
    let start: String = line.chars().take(LONGEST - 1).collect();
    format!("{}…", start.trim_end())
}

/// Format characters (direction marks, joiners, tags) and letters drawn as nothing.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{2800}' | '\u{3164}' | '\u{FEFF}' | '\u{FFA0}'
        | '\u{FFF0}'..='\u{FFFB}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_name_is_kept() {
        for name in [
            "iPhone",
            "Zoé’s iPhone 15",
            "山田の iPhone",
            "هاتف ليلى",
            "Phone 📱",
        ] {
            assert_eq!(printable(name), name);
        }
    }

    #[test]
    fn nothing_acts_on_the_terminal_or_the_title() {
        assert_eq!(printable("a\x1b[2J\x1b]0;x\x07b"), "a[2J]0;xb");
        assert_eq!(printable("a\u{9b}2Jb\u{7f}\0"), "a2Jb");
        assert_eq!(printable("a\r\nb\tc\u{2028}d"), "a b c d");
        assert_eq!(printable("a\u{202e}b\u{2066}c\u{200f}d\u{61c}"), "abcd");
        assert_eq!(printable("a\u{200b}\u{feff}\u{e0041}b"), "ab");
        assert_eq!(printable(r#"x" (USB). Continue?"#), "x' (USB). Continue?");
    }

    #[test]
    fn a_name_of_nothing_is_said_so() {
        for name in ["", "  \n", "\u{202e}\u{200b}", "\u{3164}\u{2800}"] {
            assert_eq!(printable(name), "unnamed device", "{name:?}");
        }
    }

    #[test]
    fn a_long_name_is_cut() {
        assert_eq!(printable(&"é".repeat(40)), "é".repeat(40));
        assert_eq!(printable(&"é".repeat(5000)), format!("{}…", "é".repeat(39)));
    }
}
