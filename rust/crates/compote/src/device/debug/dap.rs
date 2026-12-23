//! What compote says itself in the Debug Adapter Protocol: why there is nothing to debug.
//! The rest is lldb-dap's.

use std::io::{BufRead, BufReader, Read, Write};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

/// No request an editor sends before it attaches is near this long.
const LIMIT: usize = 16 << 20;

/// Answers the editor until its request to debug, which fails with `why`.
pub fn refuse(input: impl Read, mut output: impl Write, why: &str) -> Result<()> {
    let mut input = BufReader::new(input);
    let mut sequence = 0;
    while let Some(request) = read(&mut input)? {
        if request["type"] != "request" {
            continue;
        }
        let command = request["command"].as_str().unwrap_or_default();
        let debugs = matches!(command, "attach" | "launch");
        sequence += 1;
        let mut answer = json!({
            "seq": sequence,
            "type": "response",
            "request_seq": request["seq"],
            "command": command,
            "success": !debugs,
            "body": {},
        });
        if debugs {
            answer["message"] = why.into();
            answer["body"] = json!({ "error": {
                "id": 1,
                "format": "{why}",
                "variables": { "why": why },
                "showUser": true,
            }});
        }
        write(&mut output, &answer)?;
        if debugs || command == "disconnect" {
            break;
        }
    }
    Ok(())
}

pub fn read(input: &mut impl BufRead) -> Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = Some(value.trim().parse::<usize>()?);
        }
    }
    let length = length.context("a message without a length")?;
    if length > LIMIT {
        bail!("a message of {length} bytes");
    }
    let mut message = vec![0; length];
    input.read_exact(&mut message)?;
    Ok(Some(serde_json::from_slice(&message)?))
}

pub fn write(output: &mut impl Write, message: &Value) -> Result<()> {
    let message = message.to_string();
    write!(output, "Content-Length: {}\r\n\r\n{message}", message.len())?;
    output.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_is_told_why() {
        let mut input = Vec::new();
        for (seq, command) in [(1, "initialize"), (2, "attach"), (3, "never read")] {
            let request = json!({ "seq": seq, "type": "request", "command": command });
            write(&mut input, &request).unwrap();
        }
        let mut output = Vec::new();
        refuse(&input[..], &mut output, "the device is locked").unwrap();
        let mut output = &output[..];
        let first = read(&mut output).unwrap().unwrap();
        assert_eq!(
            (&first["request_seq"], &first["success"]),
            (&json!(1), &json!(true))
        );
        let second = read(&mut output).unwrap().unwrap();
        assert_eq!(
            (&second["request_seq"], &second["success"]),
            (&json!(2), &json!(false))
        );
        assert_eq!(second["message"], "the device is locked");
        assert_eq!(second["body"]["error"]["showUser"], true);
        assert!(read(&mut output).unwrap().is_none());
    }
}
