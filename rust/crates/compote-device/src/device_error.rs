//! CoreDevice errors arrive as a whole NSError dictionary, printed with its archived
//! bytes; what a person needs is the reason iOS gives, in plain words.

/// The innermost reason iOS gives in a CoreDevice error message, if it has one.
pub fn readable_reason(message: &str) -> Option<String> {
    // Nested errors come after the ones wrapping them, so the last reason is the innermost.
    let reason = strings_for(message, "NSLocalizedFailureReason")
        .pop()
        .or_else(|| strings_for(message, "NSLocalizedDescription").pop())?;
    // iOS gives three causes at once; this one is by far the most frequent, and easy to fix.
    Some(match reason.contains("explicitly trusted by the user") {
        true => format!("{reason} {TRUST_HELP}"),
        false => reason,
    })
}

const TRUST_HELP: &str = "If iOS doesn't trust the developer yet, as after the first app or once \
all were removed: on the device, open Settings > General > VPN & Device Management, choose your \
Apple ID and tap Trust, then try again.";

/// Every value of `"key": String("…")` in a printed plist, unescaped.
fn strings_for(message: &str, key: &str) -> Vec<String> {
    let marker = format!("\"{key}\": String(\"");
    let mut values = Vec::new();
    let mut rest = message;
    while let Some(start) = rest.find(&marker) {
        rest = &rest[start + marker.len()..];
        let mut value = String::new();
        let mut chars = rest.char_indices();
        let mut end = None;
        while let Some((index, c)) = chars.next() {
            match c {
                '\\' => {
                    if let Some((_, escaped)) = chars.next() {
                        value.push(escaped);
                    }
                }
                '"' => {
                    end = Some(index);
                    break;
                }
                c => value.push(c),
            }
        }
        let Some(end) = end else { break };
        values.push(value);
        rest = &rest[end..];
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shape of the real error for launching while the iPhone is locked (bytes trimmed).
    const LOCKED: &str = r#"device returned an error: Dictionary({"userInfoWithNSSecureCoding": Data([98, 112]), "code": Integer(10002), "userInfo": Dictionary({"BundleIdentifier": String("XTL-3F3S2CJARV.dev.haksolot.Hello.dev"), "NSUnderlyingError": Dictionary({"code": Integer(1), "userInfo": Dictionary({"BSErrorCodeDescription": String("RequestDenied"), "NSLocalizedFailureReason": String("The request was denied by service delegate (SBMainWorkspace) for reason: Locked (\"Unable to launch XTL-3F3S2CJARV.dev.haksolot.Hello.dev because the device was not, or could not be, unlocked\")."), "NSLocalizedDescription": String("The request to open \"XTL-3F3S2CJARV.dev.haksolot.Hello.dev\" failed."), "NSUnderlyingError": Dictionary({"code": Integer(7), "userInfo": Dictionary({"BSErrorCodeDescription": String("Locked"), "NSLocalizedFailureReason": String("Unable to launch XTL-3F3S2CJARV.dev.haksolot.Hello.dev because the device was not, or could not be, unlocked.")}), "domain": String("FBSOpenApplicationErrorDomain")})}), "domain": String("FBSOpenApplicationServiceErrorDomain")}), "NSLocalizedDescription": String("The application failed to launch.")}), "domain": String("com.apple.dt.CoreDeviceError")})"#;

    #[test]
    fn takes_the_innermost_failure_reason() {
        assert_eq!(
            readable_reason(LOCKED).as_deref(),
            Some(
                "Unable to launch XTL-3F3S2CJARV.dev.haksolot.Hello.dev because the device was not, or could not be, unlocked."
            )
        );
    }

    #[test]
    fn says_where_to_trust_the_developer() {
        let message = r#"Dictionary({"NSLocalizedFailureReason": String("Unable to launch com.example.App because it has an invalid code signature, inadequate entitlements or its profile has not been explicitly trusted by the user.")})"#;
        let reason = readable_reason(message).unwrap();
        assert!(reason.starts_with("Unable to launch com.example.App because"));
        assert!(reason.contains("VPN & Device Management"));
    }

    #[test]
    fn unescapes_quotes() {
        let message = r#"Dictionary({"NSLocalizedDescription": String("The request to open \"X\" failed.")})"#;
        assert_eq!(
            readable_reason(message).as_deref(),
            Some(r#"The request to open "X" failed."#)
        );
    }

    #[test]
    fn falls_back_to_the_description() {
        let message = r#"Dictionary({"NSLocalizedDescription": String("The application failed to launch.")})"#;
        assert_eq!(
            readable_reason(message).as_deref(),
            Some("The application failed to launch.")
        );
    }

    #[test]
    fn none_without_a_reason() {
        assert_eq!(readable_reason("device returned an error: timeout"), None);
    }
}
