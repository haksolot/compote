//! `companion`, a prototype: the camera, microphone and speaker of an iPhone, through the
//! companion app. The Swift compote doesn't have it.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args, ValueEnum};
use compote_device::companion::{
    self,
    session::{self, Arrival, End, Report, Request, Sound, Stream},
    wav,
};
use compote_device::{Link, no_events};

use super::{run, select};

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Camera {
    Back,
    Front,
}

#[derive(Args)]
pub struct CompanionArgs {
    #[arg(short, long)]
    udid: Option<String>,
    /// Receive the camera's frames.
    #[arg(long, value_name = "side", num_args = 0..=1, default_missing_value = "back")]
    camera: Option<Camera>,
    /// Receive the microphone's sound.
    #[arg(long)]
    microphone: bool,
    /// Play this WAV file (16-bit PCM) on the device.
    #[arg(long, value_name = "file.wav")]
    speaker: Option<PathBuf>,
    /// Write the frames to this file, as H.264.
    #[arg(long, value_name = "file.h264", requires = "camera")]
    video: Option<PathBuf>,
    /// Write the microphone's sound to this file, as WAV.
    #[arg(long, value_name = "file.wav", requires = "microphone")]
    audio: Option<PathBuf>,
    /// Write when each frame and piece of sound left and arrived to this file, as CSV.
    #[arg(long, value_name = "file.csv")]
    timings: Option<PathBuf>,
    /// Stop after this many seconds, instead of at Ctrl-C.
    #[arg(long)]
    seconds: Option<u64>,
    /// Bundle ID of the companion app.
    #[arg(long, default_value = "sh.compote.companion")]
    app: String,
    /// Port of the device's loopback the app listens on.
    #[arg(long, default_value_t = companion::PORT)]
    port: u16,
}

pub fn companion(args: CompanionArgs) -> Result<()> {
    if args.camera.is_none() && !args.microphone && args.speaker.is_none() {
        bail!("Nothing to do. Pass --camera, --microphone or --speaker <file.wav>.");
    }
    let speaker = args.speaker.as_deref().map(read_sound).transpose()?;
    let mut output = Output::create(&args)?;
    let config = compote_device::default_config_dir()?;
    run(move || async move {
        let mut link = Link::usb(&config, args.udid.as_deref()).await?;
        let apps = link.apps().await?;
        let app = select(&args.app, &apps)?;
        link.ensure_ddi(None, no_events).await?;
        // The app listens only when it is given a token, and only this launch knows this one.
        let token = companion::new_token();
        let arguments = companion::launch_arguments(&token, args.port);
        link.launch(&app.bundle_id, &arguments, true, no_events)
            .await?;
        let stream = companion::connect(&link, args.port).await?;

        let request = Request {
            camera: args.camera.map(|c| match c {
                Camera::Back => session::Camera::Back,
                Camera::Front => session::Camera::Front,
            }),
            microphone: args.microphone,
            speaker,
        };
        let stop = async {
            let limit = async {
                match args.seconds {
                    Some(seconds) => tokio::time::sleep(Duration::from_secs(seconds)).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = limit => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        };
        let result =
            session::run(stream, &token, request, stop, |report| output.take(report)).await;
        // The end of the connection goes out on another thread: leave it the time to, since it
        // is what stops the capture. The app stops by itself after 5 s otherwise.
        tokio::time::sleep(Duration::from_millis(200)).await;
        // Even after an error, what was received is kept.
        let lines = output.finish()?;
        let summary = result?;
        for line in lines {
            println!("{line}");
        }
        if let Some(clock) = summary.clock {
            println!(
                "Clocks compared to within {:.2} ms.",
                clock.round_trip as f64 / 2e6
            );
        }
        if summary.unsent > 0 {
            println!(
                "{} pieces of sound were not taken by the app.",
                summary.unsent
            );
        }
        if summary.end == End::Closed {
            bail!("The companion app closed the connection.");
        }
        Ok(())
    })
}

fn read_sound(path: &Path) -> Result<Sound> {
    let name = path.display();
    let bytes = std::fs::read(path).with_context(|| format!("Could not read {name}"))?;
    let (format, samples) = wav::parse(&bytes).with_context(|| format!("Could not play {name}"))?;
    Ok(Sound {
        format,
        samples: samples.to_vec(),
    })
}

/// How late each frame or piece of sound of a stream was, in nanoseconds, and their bytes.
#[derive(Default)]
struct Delays {
    late: Vec<i64>,
    bytes: usize,
}

impl Delays {
    /// "median 41.0 ms, 95% under 55.0 ms, at most 80.0 ms", or None when nothing came.
    fn describe(&mut self) -> Option<String> {
        self.late.sort_unstable();
        let last = self.late.len().checked_sub(1)?;
        let at = |percent: usize| self.late[last * percent / 100] as f64 / 1e6;
        Some(format!(
            "median {:.1} ms, 95% under {:.1} ms, at most {:.1} ms",
            at(50),
            at(95),
            at(100)
        ))
    }
}

/// Where what arrives goes: counted, and to the files named on the command line.
struct Output {
    began: Instant,
    video: Option<BufWriter<File>>,
    /// The file is started once the app gave the format.
    audio: Option<BufWriter<File>>,
    wav: Option<wav::Writer<BufWriter<File>>>,
    timings: Option<BufWriter<File>>,
    /// Asked for, in the order they are summed up.
    streams: Vec<(Stream, Delays)>,
}

impl Output {
    fn create(args: &CompanionArgs) -> Result<Self> {
        // Before the device is asked anything: a wrong path should not start a camera.
        let create = |path: &Option<PathBuf>| -> Result<Option<BufWriter<File>>> {
            let Some(path) = path else { return Ok(None) };
            let file = File::create(path)
                .with_context(|| format!("Could not write {}", path.display()))?;
            Ok(Some(BufWriter::new(file)))
        };
        let mut timings = create(&args.timings)?;
        if let Some(timings) = &mut timings {
            writeln!(timings, "stream,from_ms,to_ms,late_ms,bytes,keyframe")?;
        }
        let asked = [
            (Stream::Camera, args.camera.is_some()),
            (Stream::Microphone, args.microphone),
            (Stream::Speaker, args.speaker.is_some()),
        ];
        Ok(Self {
            began: Instant::now(),
            video: create(&args.video)?,
            audio: create(&args.audio)?,
            wav: None,
            timings,
            streams: asked
                .into_iter()
                .filter(|(_, asked)| *asked)
                .map(|(stream, _)| (stream, Delays::default()))
                .collect(),
        })
    }

    fn take(&mut self, report: Report) -> Result<()> {
        match report {
            Report::Arrived(arrival) => return self.arrived(&arrival),
            Report::Connected(hello) => self.say(&format!("connected: {hello}")),
            Report::Clock(clock) => self.say(&format!(
                "clocks compared to within {:.2} ms",
                clock.round_trip as f64 / 2e6
            )),
            Report::App(event) => {
                if event["event"] == "started" && event["stream"] == "microphone" {
                    self.start_wav(event)?;
                }
                self.say(&format!("app: {event}"));
            }
            Report::Stalled(stream) => self.say(&format!("{} STOPPED", name(stream))),
            Report::Resumed(stream, gap) => self.say(&format!(
                "{} is back after {:.1} s",
                name(stream),
                gap.as_secs_f64()
            )),
        }
        Ok(())
    }

    fn say(&self, what: &str) {
        eprintln!("{:8.2} s  {what}", self.began.elapsed().as_secs_f64());
    }

    fn start_wav(&mut self, event: &serde_json::Value) -> Result<()> {
        let number = |key: &str| event[key].as_u64().and_then(|n| u32::try_from(n).ok());
        let format = wav::Format {
            rate: number("rate").context("the app gave no sample rate")?,
            channels: number("channels").context("the app gave no channels")? as u16,
        };
        // The microphone restarts after an interruption: the same file goes on.
        if let Some(file) = self.audio.take() {
            self.wav = Some(wav::Writer::new(file, format)?);
        }
        Ok(())
    }

    fn arrived(&mut self, arrival: &Arrival) -> Result<()> {
        let late = arrival.to - arrival.from;
        if let Some((_, delays)) = self.streams.iter_mut().find(|s| s.0 == arrival.stream) {
            delays.late.push(late);
            delays.bytes += arrival.data.len();
        }
        if let Some(timings) = &mut self.timings {
            writeln!(
                timings,
                "{},{:.3},{:.3},{:.3},{},{}",
                name(arrival.stream),
                arrival.from as f64 / 1e6,
                arrival.to as f64 / 1e6,
                late as f64 / 1e6,
                arrival.data.len(),
                u8::from(arrival.keyframe)
            )?;
        }
        match arrival.stream {
            Stream::Camera => {
                if let Some(video) = &mut self.video {
                    video.write_all(arrival.data)?;
                }
            }
            Stream::Microphone => {
                if let Some(wav) = &mut self.wav {
                    wav.write(arrival.data)?;
                }
            }
            Stream::Speaker | Stream::App => {}
        }
        Ok(())
    }

    /// Completes the files, and returns what to say of each stream.
    fn finish(mut self) -> Result<Vec<String>> {
        if let Some(wav) = self.wav {
            wav.finish()?;
        }
        for file in [self.video, self.timings].iter_mut().flatten() {
            file.flush()?;
        }
        let lines = self.streams.iter_mut().map(|(stream, delays)| {
            let name = name(*stream);
            let what = match stream {
                Stream::Camera => "from capture to this computer",
                Stream::Microphone => "from capture to this computer",
                _ => "from this computer to the speaker",
            };
            match delays.describe() {
                Some(late) => format!(
                    "{name}: {} received, {} bytes; {what}: {late}",
                    delays.late.len(),
                    delays.bytes
                ),
                None => format!("{name}: nothing came"),
            }
        });
        Ok(lines.collect())
    }
}

fn name(stream: Stream) -> &'static str {
    match stream {
        Stream::Camera => "camera",
        Stream::Microphone => "microphone",
        Stream::Speaker => "speaker",
        Stream::App => "the whole app",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: CompanionArgs,
    }

    fn parse(args: &[&str]) -> Result<CompanionArgs, clap::Error> {
        let args = std::iter::once(&"companion").chain(args);
        Cli::try_parse_from(args).map(|cli| cli.args)
    }

    #[test]
    fn a_file_needs_its_stream() {
        assert!(parse(&["--video", "a.h264"]).is_err());
        assert!(parse(&["--audio", "a.wav", "--camera"]).is_err());
        assert!(matches!(
            parse(&["--camera", "--video", "a.h264"]).unwrap().camera,
            Some(Camera::Back)
        ));
    }

    #[test]
    fn asking_for_nothing_is_an_error() {
        let error = companion(parse(&[]).unwrap()).unwrap_err();
        assert!(error.to_string().contains("--camera"), "{error}");
    }

    #[test]
    fn writes_what_arrives_to_the_files_named_and_sums_it_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).display().to_string();
        let (video, audio, timings) = (path("v.h264"), path("a.wav"), path("t.csv"));
        let args = [
            "--camera",
            "front",
            "--microphone",
            "--video",
            &video,
            "--audio",
            &audio,
            "--timings",
            &timings,
        ];
        let mut output = Output::create(&parse(&args).unwrap()).unwrap();
        let started = serde_json::json!({
            "event": "started", "stream": "microphone", "rate": 48000, "channels": 1
        });
        output.take(Report::App(&started)).unwrap();
        for (stream, late, data) in [
            (Stream::Camera, 40, &b"one"[..]),
            (Stream::Microphone, 15, &[1, 2]),
            (Stream::Camera, 60, b"two"),
        ] {
            let arrival = Arrival {
                stream,
                keyframe: false,
                from: 1_000_000,
                to: 1_000_000 + late * 1_000_000,
                data,
            };
            output.take(Report::Arrived(arrival)).unwrap();
        }
        // An interruption: the app starts the microphone again.
        output.take(Report::App(&started)).unwrap();
        let lines = output.finish().unwrap();
        assert!(
            lines[0].starts_with("camera: 2 received, 6 bytes") && lines[0].contains("most 60.0"),
            "{lines:?}"
        );
        assert!(lines[1].contains("median 15.0 ms"), "{lines:?}");
        assert_eq!(std::fs::read(video).unwrap(), b"onetwo");
        let bytes = std::fs::read(audio).unwrap();
        assert_eq!(wav::parse(&bytes).unwrap().1, [1, 2]);
        let timings = std::fs::read_to_string(timings).unwrap();
        assert_eq!(
            timings.lines().nth(1).unwrap(),
            "camera,1.000,41.000,40.000,3,0"
        );
    }
}
