//! The stdin protocol of `mirror-stream` (SPEC-2677): one JSON object per line.

/// A point in pixels of the current video frame, origin top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Home,
    Lock,
    VolumeUp,
    VolumeDown,
    Siri,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Return,
    Backspace,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Tap(Point),
    Drag { from: Point, to: Point, ms: u64 },
    Touch { phase: Phase, at: Point },
    Button { button: Button, hold_ms: u64 },
    Text(String),
    Key(Key),
    Keyframe,
}

const COMMANDS: [&str; 7] = ["tap", "drag", "touch", "button", "text", "key", "keyframe"];
/// Fields that qualify a command, and the command each goes with.
const MODIFIERS: [(&str, &str); 3] = [("ms", "drag"), ("at", "touch"), ("hold_ms", "button")];

/// Parses one stdin line. The error is the `reason` of a `mirror-input-error` event.
pub fn parse(line: &str) -> Result<Input, String> {
    let value: serde_json::Value =
        serde_json::from_str(line.trim()).map_err(|e| format!("not JSON: {e}"))?;
    let serde_json::Value::Object(fields) = value else {
        return Err("not a JSON object".into());
    };
    for name in fields.keys() {
        if !COMMANDS.contains(&name.as_str()) && !MODIFIERS.iter().any(|(m, _)| m == name) {
            return Err(format!("unknown field {name:?}"));
        }
    }
    let mut commands = COMMANDS.iter().filter(|c| fields.contains_key(**c));
    let command = *commands.next().ok_or("no command in the line")?;
    if commands.next().is_some() {
        return Err("several commands in one line".into());
    }
    for (modifier, owner) in MODIFIERS {
        if fields.contains_key(modifier) && owner != command {
            return Err(format!("{modifier:?} only goes with {owner:?}"));
        }
    }
    let value = &fields[command];
    let millis = |name: &str, default: u64| match fields.get(name) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .ok_or_else(|| format!("{name:?} must be a whole number of milliseconds")),
    };
    Ok(match command {
        "tap" => Input::Tap(point(value, "\"tap\" must be [x, y]")?),
        "drag" => {
            let shape = "\"drag\" must be [[x1, y1], [x2, y2]]";
            let ends = value.as_array().filter(|a| a.len() == 2).ok_or(shape)?;
            Input::Drag {
                from: point(&ends[0], shape)?,
                to: point(&ends[1], shape)?,
                ms: millis("ms", 300)?,
            }
        }
        "touch" => {
            let phase = match value.as_str() {
                Some("down") => Phase::Down,
                Some("move") => Phase::Move,
                Some("up") => Phase::Up,
                _ => return Err(format!("unknown touch phase {value} (down, move, up)")),
            };
            let at = fields.get("at").ok_or("\"touch\" needs \"at\": [x, y]")?;
            Input::Touch {
                phase,
                at: point(at, "\"at\" must be [x, y]")?,
            }
        }
        "button" => {
            let (button, hold) = match value.as_str() {
                Some("home") => (Button::Home, 80),
                Some("lock") => (Button::Lock, 200),
                Some("volume-up") => (Button::VolumeUp, 80),
                Some("volume-down") => (Button::VolumeDown, 80),
                Some("siri") => (Button::Siri, 1200),
                _ => {
                    return Err(format!(
                        "unknown button {value} (home, lock, volume-up, volume-down, siri)"
                    ));
                }
            };
            Input::Button {
                button,
                hold_ms: millis("hold_ms", hold)?,
            }
        }
        "text" => Input::Text(value.as_str().ok_or("\"text\" must be a string")?.into()),
        "key" => Input::Key(match value.as_str() {
            Some("return") => Key::Return,
            Some("backspace") => Key::Backspace,
            Some("tab") => Key::Tab,
            Some("escape") => Key::Escape,
            Some("left") => Key::Left,
            Some("right") => Key::Right,
            Some("up") => Key::Up,
            Some("down") => Key::Down,
            _ => {
                return Err(format!(
                    "unknown key {value} (return, backspace, tab, escape, left, right, up, down)"
                ));
            }
        }),
        "keyframe" => {
            if value != &serde_json::Value::Bool(true) {
                return Err("\"keyframe\" must be true".into());
            }
            Input::Keyframe
        }
        _ => unreachable!(),
    })
}

/// `[x, y]`, both numbers. `shape` is the error for anything else.
fn point(value: &serde_json::Value, shape: &str) -> Result<Point, String> {
    let pair = value.as_array().filter(|a| a.len() == 2).ok_or(shape)?;
    let (Some(x), Some(y)) = (pair[0].as_f64(), pair[1].as_f64()) else {
        return Err(shape.into());
    };
    if x < 0.0 || y < 0.0 {
        return Err(format!("{shape} with x, y >= 0"));
    }
    Ok(Point { x, y })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn parses_a_tap() {
        assert_eq!(
            parse(r#"{"tap":[100,250.5]}"#),
            Ok(Input::Tap(p(100.0, 250.5)))
        );
    }

    #[test]
    fn parses_a_drag_with_and_without_duration() {
        assert_eq!(
            parse(r#"{"drag":[[10,20],[30,40]],"ms":500}"#),
            Ok(Input::Drag {
                from: p(10.0, 20.0),
                to: p(30.0, 40.0),
                ms: 500
            })
        );
        assert_eq!(
            parse(r#"{"drag":[[10,20],[30,40]]}"#),
            Ok(Input::Drag {
                from: p(10.0, 20.0),
                to: p(30.0, 40.0),
                ms: 300
            })
        );
    }

    #[test]
    fn parses_raw_touches() {
        assert_eq!(
            parse(r#"{"touch":"down","at":[1,2]}"#),
            Ok(Input::Touch {
                phase: Phase::Down,
                at: p(1.0, 2.0)
            })
        );
        assert_eq!(
            parse(r#"{"touch":"move","at":[3,4]}"#),
            Ok(Input::Touch {
                phase: Phase::Move,
                at: p(3.0, 4.0)
            })
        );
        assert_eq!(
            parse(r#"{"touch":"up","at":[5,6]}"#),
            Ok(Input::Touch {
                phase: Phase::Up,
                at: p(5.0, 6.0)
            })
        );
    }

    #[test]
    fn parses_buttons_with_their_default_hold() {
        assert_eq!(
            parse(r#"{"button":"home"}"#),
            Ok(Input::Button {
                button: Button::Home,
                hold_ms: 80
            })
        );
        assert_eq!(
            parse(r#"{"button":"lock"}"#),
            Ok(Input::Button {
                button: Button::Lock,
                hold_ms: 200
            })
        );
        assert_eq!(
            parse(r#"{"button":"volume-up"}"#),
            Ok(Input::Button {
                button: Button::VolumeUp,
                hold_ms: 80
            })
        );
        assert_eq!(
            parse(r#"{"button":"volume-down"}"#),
            Ok(Input::Button {
                button: Button::VolumeDown,
                hold_ms: 80
            })
        );
        assert_eq!(
            parse(r#"{"button":"siri"}"#),
            Ok(Input::Button {
                button: Button::Siri,
                hold_ms: 1200
            })
        );
        assert_eq!(
            parse(r#"{"button":"lock","hold_ms":3000}"#),
            Ok(Input::Button {
                button: Button::Lock,
                hold_ms: 3000
            })
        );
    }

    #[test]
    fn parses_text() {
        assert_eq!(
            parse(r#"{"text":"héllo !"}"#),
            Ok(Input::Text("héllo !".into()))
        );
    }

    #[test]
    fn parses_every_key() {
        for (name, key) in [
            ("return", Key::Return),
            ("backspace", Key::Backspace),
            ("tab", Key::Tab),
            ("escape", Key::Escape),
            ("left", Key::Left),
            ("right", Key::Right),
            ("up", Key::Up),
            ("down", Key::Down),
        ] {
            assert_eq!(
                parse(&format!(r#"{{"key":"{name}"}}"#)),
                Ok(Input::Key(key)),
                "{name}"
            );
        }
    }

    #[test]
    fn parses_a_keyframe_request() {
        assert_eq!(parse(r#"{"keyframe":true}"#), Ok(Input::Keyframe));
    }

    #[test]
    fn tolerates_surrounding_whitespace() {
        assert_eq!(parse("  {\"keyframe\":true}  \r"), Ok(Input::Keyframe));
    }

    fn reason(line: &str) -> String {
        parse(line).expect_err(line)
    }

    #[test]
    fn rejects_what_is_not_a_json_object() {
        assert!(
            reason("tap 1 2").contains("not JSON"),
            "{}",
            reason("tap 1 2")
        );
        assert!(reason("[1,2]").contains("not a JSON object"));
        assert!(reason("").contains("not JSON"));
    }

    #[test]
    fn rejects_unknown_fields() {
        assert_eq!(reason(r#"{"swipe":[1,2]}"#), "unknown field \"swipe\"");
        assert_eq!(
            reason(r#"{"tap":[1,2],"force":1}"#),
            "unknown field \"force\""
        );
        assert_eq!(
            reason(r#"{"key":"return","speed":3}"#),
            "unknown field \"speed\""
        );
    }

    #[test]
    fn rejects_lines_without_or_with_several_commands() {
        assert_eq!(reason("{}"), "no command in the line");
        assert_eq!(reason(r#"{"ms":3}"#), "no command in the line");
        assert_eq!(
            reason(r#"{"tap":[1,2],"key":"return"}"#),
            "several commands in one line"
        );
    }

    #[test]
    fn rejects_malformed_points() {
        assert_eq!(reason(r#"{"tap":[1]}"#), "\"tap\" must be [x, y]");
        assert_eq!(reason(r#"{"tap":["1",2]}"#), "\"tap\" must be [x, y]");
        assert_eq!(
            reason(r#"{"tap":[-1,2]}"#),
            "\"tap\" must be [x, y] with x, y >= 0"
        );
        assert_eq!(
            reason(r#"{"drag":[[1,2]]}"#),
            "\"drag\" must be [[x1, y1], [x2, y2]]"
        );
        assert_eq!(
            reason(r#"{"touch":"down"}"#),
            "\"touch\" needs \"at\": [x, y]"
        );
    }

    #[test]
    fn rejects_unknown_names_and_bad_values() {
        assert_eq!(
            reason(r#"{"button":"power"}"#),
            "unknown button \"power\" (home, lock, volume-up, volume-down, siri)"
        );
        assert_eq!(
            reason(r#"{"key":"f1"}"#),
            "unknown key \"f1\" (return, backspace, tab, escape, left, right, up, down)"
        );
        assert_eq!(
            reason(r#"{"touch":"hover","at":[1,2]}"#),
            "unknown touch phase \"hover\" (down, move, up)"
        );
        assert_eq!(reason(r#"{"keyframe":false}"#), "\"keyframe\" must be true");
        assert_eq!(reason(r#"{"text":3}"#), "\"text\" must be a string");
        assert_eq!(
            reason(r#"{"drag":[[1,2],[3,4]],"ms":-5}"#),
            "\"ms\" must be a whole number of milliseconds"
        );
        assert_eq!(
            reason(r#"{"button":"home","hold_ms":"x"}"#),
            "\"hold_ms\" must be a whole number of milliseconds"
        );
    }

    #[test]
    fn rejects_modifiers_on_the_wrong_command() {
        assert_eq!(
            reason(r#"{"tap":[1,2],"ms":3}"#),
            "\"ms\" only goes with \"drag\""
        );
        assert_eq!(
            reason(r#"{"tap":[1,2],"at":[3,4]}"#),
            "\"at\" only goes with \"touch\""
        );
        assert_eq!(
            reason(r#"{"key":"tab","hold_ms":3}"#),
            "\"hold_ms\" only goes with \"button\""
        );
    }
}
