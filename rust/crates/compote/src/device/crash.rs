//! A crash report in iOS's `.ips` format: a one-line JSON header, then a JSON body
//! (port of the Swift CrashReport.swift).

use anyhow::{Result, bail};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub image: String,
    pub symbol: Option<String>,
    pub symbol_offset: Option<i64>,
    pub image_offset: i64,
}

#[derive(Debug, Clone)]
pub struct CrashReport {
    pub process: String,
    pub exception_type: Option<String>,
    pub signal: Option<String>,
    pub termination: Option<String>,
    pub crashed_thread: Option<usize>,
    pub frames: Vec<Frame>,
}

const NOT_IPS: &str = "Not a crash report in .ips format.";

impl CrashReport {
    pub fn parse(contents: &str) -> Result<Self> {
        let Some(newline) = contents.find('\n') else {
            bail!(NOT_IPS);
        };
        let object = |text: &str| -> Result<Map<String, Value>> {
            match serde_json::from_str(text) {
                Ok(Value::Object(map)) => Ok(map),
                _ => bail!(NOT_IPS),
            }
        };
        let header = object(&contents[..newline])?;
        let body = object(&contents[newline..])?;
        let string = |map: &Map<String, Value>, key: &str| {
            map.get(key).and_then(Value::as_str).map(str::to_owned)
        };

        let process = string(&header, "name")
            .or_else(|| string(&header, "app_name"))
            .or_else(|| string(&body, "procName"))
            .unwrap_or_else(|| "?".to_owned());
        let exception = body.get("exception").and_then(Value::as_object);
        let termination = body.get("termination").and_then(Value::as_object);

        let images: Vec<String> = body
            .get("usedImages")
            .and_then(Value::as_array)
            .map(|images| {
                images
                    .iter()
                    .map(|i| {
                        i.get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("???")
                            .to_owned()
                    })
                    .collect()
            })
            .unwrap_or_default();
        let frames = |raw: &[Value]| -> Vec<Frame> {
            raw.iter()
                .map(|frame| {
                    let index = frame
                        .get("imageIndex")
                        .and_then(Value::as_i64)
                        .unwrap_or(-1);
                    Frame {
                        image: usize::try_from(index)
                            .ok()
                            .and_then(|i| images.get(i))
                            .cloned()
                            .unwrap_or_else(|| "???".to_owned()),
                        symbol: frame
                            .get("symbol")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        symbol_offset: frame.get("symbolLocation").and_then(Value::as_i64),
                        image_offset: frame
                            .get("imageOffset")
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                    }
                })
                .collect()
        };

        let threads: &[Value] = body
            .get("threads")
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice);
        let faulting = body
            .get("faultingThread")
            .and_then(Value::as_u64)
            .map(|t| t as usize)
            .or_else(|| {
                threads
                    .iter()
                    .position(|t| t.get("triggered").and_then(Value::as_bool) == Some(true))
            });
        // An uncaught Objective-C exception records where it was thrown separately.
        let thrown = body
            .get("lastExceptionBacktrace")
            .and_then(Value::as_array)
            .filter(|b| !b.is_empty());
        let frames = match (thrown, faulting.and_then(|t| threads.get(t))) {
            (Some(backtrace), _) => frames(backtrace),
            (None, Some(thread)) => frames(
                thread
                    .get("frames")
                    .and_then(Value::as_array)
                    .map_or(&[], Vec::as_slice),
            ),
            (None, None) => Vec::new(),
        };

        Ok(Self {
            process,
            exception_type: exception.and_then(|e| string(e, "type")),
            signal: exception.and_then(|e| string(e, "signal")),
            termination: termination.and_then(|t| string(t, "indicator")),
            crashed_thread: faulting,
            frames,
        })
    }

    /// A short summary: what happened and the crashed thread's backtrace.
    pub fn summary(&self, app_image: Option<&str>) -> String {
        const MAX_FRAMES: usize = 25;
        let mut lines = Vec::new();
        let what = [
            self.exception_type.clone(),
            self.signal.as_ref().map(|s| format!("({s})")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
        lines.push(if what.is_empty() {
            format!("{} crashed", self.process)
        } else {
            format!("{} crashed: {what}", self.process)
        });
        if let Some(termination) = &self.termination
            && Some(termination) != self.signal.as_ref()
        {
            lines.push(format!("Termination: {termination}"));
        }
        if !self.frames.is_empty() {
            lines.push(format!(
                "Thread {}:",
                self.crashed_thread
                    .map_or("?".to_owned(), |t| t.to_string())
            ));
            let width = self
                .frames
                .iter()
                .map(|f| f.image.chars().count())
                .max()
                .unwrap_or(0)
                .min(28);
            let app = app_image.unwrap_or(&self.process);
            for (index, frame) in self.frames.iter().take(MAX_FRAMES).enumerate() {
                let marker = if frame.image == app { ">" } else { " " };
                // Padded to the width, or cut to it, as Swift's padding(toLength:).
                let image: String = frame
                    .image
                    .chars()
                    .chain(std::iter::repeat(' '))
                    .take(width)
                    .collect();
                let location = match &frame.symbol {
                    Some(symbol) => format!("{symbol} + {}", frame.symbol_offset.unwrap_or(0)),
                    None => format!("{:#x}", frame.image_offset),
                };
                lines.push(format!("{marker}{index:>3} {image} {location}"));
            }
            if self.frames.len() > MAX_FRAMES {
                lines.push(format!(
                    "     … {} more frames",
                    self.frames.len() - MAX_FRAMES
                ));
            }
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SWIFT_CRASH: &str = r#"{"app_name":"Hello","timestamp":"2026-12-18 20:43:06.00 +0100","bundleID":"XTL-ABC.dev.you.Hello","name":"Hello","bug_type":"309"}
{
  "procName" : "Hello",
  "exception" : {"codes":"0x0000000000000001, 0x0000000102a8c1f0","type":"EXC_BREAKPOINT","signal":"SIGTRAP"},
  "termination" : {"namespace":"SIGNAL","indicator":"Trace/BPT trap: 5","code":5},
  "faultingThread" : 0,
  "threads" : [
    {"triggered":true,"frames":[
      {"imageOffset":49648,"symbol":"closure #1 in ContentView.body.getter","symbolLocation":40,"imageIndex":0},
      {"imageOffset":123456,"imageIndex":1}
    ]},
    {"frames":[{"imageOffset":1,"imageIndex":1}]}
  ],
  "usedImages" : [{"name":"Hello"},{"name":"SwiftUI"}]
}"#;

    #[test]
    fn parses_swift_crash() {
        let report = CrashReport::parse(SWIFT_CRASH).unwrap();
        assert_eq!(report.process, "Hello");
        assert_eq!(report.exception_type.as_deref(), Some("EXC_BREAKPOINT"));
        assert_eq!(report.signal.as_deref(), Some("SIGTRAP"));
        assert_eq!(report.termination.as_deref(), Some("Trace/BPT trap: 5"));
        assert_eq!(report.crashed_thread, Some(0));
        assert_eq!(
            report.frames,
            [
                Frame {
                    image: "Hello".into(),
                    symbol: Some("closure #1 in ContentView.body.getter".into()),
                    symbol_offset: Some(40),
                    image_offset: 49648
                },
                Frame {
                    image: "SwiftUI".into(),
                    symbol: None,
                    symbol_offset: None,
                    image_offset: 123456
                },
            ]
        );
    }

    #[test]
    fn summarizes_crash() {
        let summary = CrashReport::parse(SWIFT_CRASH).unwrap().summary(None);
        assert_eq!(
            summary,
            "Hello crashed: EXC_BREAKPOINT (SIGTRAP)\n\
             Termination: Trace/BPT trap: 5\n\
             Thread 0:\n\
             >  0 Hello   closure #1 in ContentView.body.getter + 40\n   \
             1 SwiftUI 0x1e240"
        );
    }

    #[test]
    fn prefers_exception_backtrace() {
        let report = CrashReport::parse(
            r#"{"name":"Hello"}
{"exception":{"type":"EXC_CRASH","signal":"SIGABRT"},"faultingThread":0,
 "threads":[{"frames":[{"imageOffset":1,"imageIndex":0,"symbol":"__pthread_kill"}]}],
 "lastExceptionBacktrace":[{"imageOffset":2,"imageIndex":1,"symbol":"objc_exception_throw"}],
 "usedImages":[{"name":"libsystem_kernel.dylib"},{"name":"libobjc.A.dylib"}]}"#,
        )
        .unwrap();
        let symbols: Vec<_> = report.frames.iter().map(|f| f.symbol.as_deref()).collect();
        assert_eq!(symbols, [Some("objc_exception_throw")]);
    }

    #[test]
    fn finds_the_triggered_thread_and_cuts_long_images() {
        let report = CrashReport::parse(
            r#"{"name":"Hello"}
{"threads":[{"frames":[]},{"triggered":true,"frames":[{"imageOffset":16,"imageIndex":0}]}],
 "usedImages":[{"name":"AVeryLongFrameworkNameThatGoesOnAndOn"}]}"#,
        )
        .unwrap();
        assert_eq!(report.crashed_thread, Some(1));
        assert_eq!(
            report.summary(Some("Hello")),
            "Hello crashed\nThread 1:\n   0 AVeryLongFrameworkNameThatGo 0x10"
        );
    }

    #[test]
    fn rejects_other_files() {
        assert!(CrashReport::parse("not json").is_err());
        assert!(CrashReport::parse("[1]\n{}").is_err());
    }
}
