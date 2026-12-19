//! The keyboard as SPEC-2677 lines: shortcuts for the hardware buttons, special keys as
//! `key` lines, and what the key types as `text` lines.

use serde_json::Value;
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// The shortcuts, for the help text.
pub const SHORTCUTS: &str =
    "Ctrl+Shift+H home, Ctrl+L lock, Ctrl+Up / Ctrl+Down volume, Ctrl+R refresh the picture";

/// The line for a key press; `text` is what the key types, if anything.
pub fn line(key: &Key, text: Option<&str>, mods: ModifiersState) -> Option<Value> {
    use serde_json::json;
    let ctrl = mods.control_key();
    // Ctrl+Alt is AltGr on Windows: it types, it is not a shortcut.
    let shortcut = ctrl && !mods.alt_key();
    if shortcut {
        let button = match key {
            Key::Character(c) if c.eq_ignore_ascii_case("h") && mods.shift_key() => "home",
            Key::Character(c) if c.eq_ignore_ascii_case("l") => "lock",
            Key::Character(c) if c.eq_ignore_ascii_case("r") => {
                return Some(json!({"keyframe": true}));
            }
            Key::Named(NamedKey::ArrowUp) => "volume-up",
            Key::Named(NamedKey::ArrowDown) => "volume-down",
            _ => return None,
        };
        return Some(json!({"button": button}));
    }
    if mods.super_key() {
        return None;
    }
    let special = match key {
        Key::Named(NamedKey::Enter) => Some("return"),
        Key::Named(NamedKey::Backspace) => Some("backspace"),
        Key::Named(NamedKey::Tab) => Some("tab"),
        Key::Named(NamedKey::Escape) => Some("escape"),
        Key::Named(NamedKey::ArrowLeft) => Some("left"),
        Key::Named(NamedKey::ArrowRight) => Some("right"),
        Key::Named(NamedKey::ArrowUp) => Some("up"),
        Key::Named(NamedKey::ArrowDown) => Some("down"),
        _ => None,
    };
    if let Some(name) = special {
        return Some(json!({"key": name}));
    }
    let text = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control))?;
    Some(json!({"text": text}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NONE: ModifiersState = ModifiersState::empty();
    const CTRL: ModifiersState = ModifiersState::CONTROL;

    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }

    #[test]
    fn typed_characters_are_text() {
        assert_eq!(line(&ch("a"), Some("a"), NONE), Some(json!({"text": "a"})));
        assert_eq!(
            line(&ch("A"), Some("A"), ModifiersState::SHIFT),
            Some(json!({"text": "A"}))
        );
        assert_eq!(line(&ch("é"), Some("é"), NONE), Some(json!({"text": "é"})));
        assert_eq!(
            line(&Key::Named(NamedKey::Space), Some(" "), NONE),
            Some(json!({"text": " "}))
        );
    }

    #[test]
    fn altgr_and_option_characters_are_text() {
        // AltGr on Windows reports Ctrl+Alt; Option on a Mac reports Alt.
        assert_eq!(
            line(&ch("@"), Some("@"), CTRL | ModifiersState::ALT),
            Some(json!({"text": "@"}))
        );
        assert_eq!(
            line(&ch("€"), Some("€"), ModifiersState::ALT),
            Some(json!({"text": "€"}))
        );
    }

    #[test]
    fn special_keys() {
        let cases = [
            (NamedKey::Enter, "return"),
            (NamedKey::Backspace, "backspace"),
            (NamedKey::Tab, "tab"),
            (NamedKey::Escape, "escape"),
            (NamedKey::ArrowLeft, "left"),
            (NamedKey::ArrowRight, "right"),
            (NamedKey::ArrowUp, "up"),
            (NamedKey::ArrowDown, "down"),
        ];
        for (named, name) in cases {
            // Enter and Tab also report a control character as their text.
            assert_eq!(
                line(&Key::Named(named), Some("\r"), NONE),
                Some(json!({"key": name})),
                "{name}"
            );
        }
    }

    #[test]
    fn shortcuts_press_buttons() {
        let ctrl_shift = CTRL | ModifiersState::SHIFT;
        assert_eq!(
            line(&ch("H"), None, ctrl_shift),
            Some(json!({"button": "home"}))
        );
        assert_eq!(
            line(&ch("h"), None, ctrl_shift),
            Some(json!({"button": "home"}))
        );
        assert_eq!(line(&ch("l"), None, CTRL), Some(json!({"button": "lock"})));
        assert_eq!(
            line(&Key::Named(NamedKey::ArrowUp), None, CTRL),
            Some(json!({"button": "volume-up"}))
        );
        assert_eq!(
            line(&Key::Named(NamedKey::ArrowDown), None, CTRL),
            Some(json!({"button": "volume-down"}))
        );
        assert_eq!(line(&ch("r"), None, CTRL), Some(json!({"keyframe": true})));
    }

    #[test]
    fn other_shortcuts_and_lone_modifiers_send_nothing() {
        assert_eq!(line(&ch("c"), Some("\u{3}"), CTRL), None);
        assert_eq!(line(&ch("h"), None, CTRL), None);
        assert_eq!(line(&ch("a"), Some("a"), ModifiersState::SUPER), None);
        assert_eq!(
            line(&Key::Named(NamedKey::Shift), None, ModifiersState::SHIFT),
            None
        );
        assert_eq!(line(&Key::Named(NamedKey::F1), None, NONE), None);
        assert_eq!(line(&Key::Named(NamedKey::Enter), Some("\r"), CTRL), None);
    }
}
