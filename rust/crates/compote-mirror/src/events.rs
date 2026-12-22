//! mirror-stream's stderr: `@compote {json}` events among human messages (SPEC-2677).

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// mirror-started (`first`) or mirror-geometry: the picture's size and orientation.
    Geometry {
        width: u32,
        height: u32,
        orientation: String,
        first: bool,
    },
    Stopped {
        reason: String,
    },
    InputError {
        line: String,
        reason: String,
    },
    /// Where time goes, for the latency probe.
    Timing(serde_json::Value),
    /// A human message, or an event this viewer doesn't know.
    Message(String),
}

pub fn parse(line: &str) -> Event {
    event(line).unwrap_or_else(|| Event::Message(line.to_string()))
}

fn event(line: &str) -> Option<Event> {
    let json: serde_json::Value = serde_json::from_str(line.strip_prefix("@compote ")?).ok()?;
    let text = |key: &str| json.get(key)?.as_str().map(String::from);
    let number = |key: &str| u32::try_from(json.get(key)?.as_u64()?).ok();
    match json.get("event")?.as_str()? {
        name @ ("mirror-started" | "mirror-geometry") => Some(Event::Geometry {
            width: number("width")?,
            height: number("height")?,
            orientation: text("orientation")?,
            first: name == "mirror-started",
        }),
        "mirror-timing" => Some(Event::Timing(json.clone())),
        "mirror-stopped" => Some(Event::Stopped {
            reason: text("reason")?,
        }),
        "mirror-input-error" => Some(Event::InputError {
            line: text("line")?,
            reason: text("reason")?,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn started_and_geometry() {
        assert_eq!(
            parse(
                r#"@compote {"event":"mirror-started","height":2560,"orientation":"portrait","width":1184}"#
            ),
            Event::Geometry {
                width: 1184,
                height: 2560,
                orientation: "portrait".into(),
                first: true
            }
        );
        assert_eq!(
            parse(
                r#"@compote {"event":"mirror-geometry","height":1184,"orientation":"landscape-left","width":2560}"#
            ),
            Event::Geometry {
                width: 2560,
                height: 1184,
                orientation: "landscape-left".into(),
                first: false
            }
        );
    }

    #[test]
    fn stopped_and_input_errors() {
        assert_eq!(
            parse(r#"@compote {"event":"mirror-stopped","reason":"end of input"}"#),
            Event::Stopped {
                reason: "end of input".into()
            }
        );
        assert_eq!(
            parse(
                r#"@compote {"event":"mirror-input-error","line":"{\"text\":\"a\"}","reason":"device locked"}"#
            ),
            Event::InputError {
                line: r#"{"text":"a"}"#.into(),
                reason: "device locked".into()
            }
        );
    }

    #[test]
    fn human_lines_and_unknown_events_are_messages() {
        let human = "Keyboard layout: fr (from the device locale fr_FR)";
        assert_eq!(parse(human), Event::Message(human.into()));
        let unknown = r#"@compote {"event":"something-new"}"#;
        assert_eq!(parse(unknown), Event::Message(unknown.into()));
        let broken = r#"@compote {"event":"mirror-started","width":"wide"}"#;
        assert_eq!(parse(broken), Event::Message(broken.into()));
    }
}
