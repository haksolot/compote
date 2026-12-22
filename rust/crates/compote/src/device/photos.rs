//! `photos list` and `photos pull`. The Swift compote has neither.

use std::io::{ErrorKind, IsTerminal, Write};
use std::path::PathBuf;
use std::time::SystemTime;

use anyhow::{Result, bail};
use chrono::{DateTime, Local, NaiveDate, NaiveTime};
use clap::{Args, Subcommand};
use compote_device::photos::{MediaFile, Pulled, Selection};

use super::{ConnectionArgs, connect, run, target};

#[derive(Subcommand)]
pub enum PhotosCommand {
    /// List the photos and videos on a device
    ///
    /// Prints the date, size and name of each photo and video, newest first.
    List(ListArgs),
    /// Copy the photos and videos of a device to a directory
    ///
    /// Copies the files as they are, newest first, in one folder per folder of the device,
    /// with their modification date. A file already there with the same size is skipped, so
    /// an interrupted copy continues when run again. Nothing is changed on the device.
    Pull(PullArgs),
}

#[derive(Args)]
struct SelectionArgs {
    /// Only the photos and videos modified on or after this day, e.g. 2026-12-01.
    #[arg(long, value_name = "date", value_parser = day)]
    since: Option<SystemTime>,
    /// Only the most recent ones, this many files.
    #[arg(long, value_name = "count")]
    limit: Option<usize>,
}

impl SelectionArgs {
    fn selection(&self) -> Selection {
        Selection {
            since: self.since,
            limit: self.limit,
        }
    }
}

#[derive(Args)]
pub struct ListArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    #[command(flatten)]
    selection: SelectionArgs,
}

#[derive(Args)]
pub struct PullArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    #[command(flatten)]
    selection: SelectionArgs,
    /// Directory to copy to, created if needed.
    directory: PathBuf,
}

pub fn photos(command: PhotosCommand) -> Result<()> {
    match command {
        PhotosCommand::List(args) => list(args),
        PhotosCommand::Pull(args) => pull(args),
    }
}

fn list(args: ListArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    run(move || async move {
        let device = target(&args.connection, &config).await?;
        let mut photos = connect(&device, &config).await?.photos().await?;
        let files = photos.list(args.selection.selection(), reading).await?;
        if files.is_empty() {
            eprintln!("No photos or videos to list on {}.", device.name);
        }
        let mut out = std::io::stdout().lock();
        for file in &files {
            match writeln!(out, "{}", line(file)) {
                // `| head` has read enough.
                Err(error) if error.kind() == ErrorKind::BrokenPipe => break,
                written => written?,
            }
        }
        Ok(())
    })
}

fn pull(args: PullArgs) -> Result<()> {
    let config = compote_device::default_config_dir()?;
    let directory = std::path::absolute(&args.directory)?;
    run(move || async move {
        let copy = async {
            let device = target(&args.connection, &config).await?;
            let mut photos = connect(&device, &config).await?.photos().await?;
            let files = photos
                .list_with_edits(args.selection.selection(), reading)
                .await?;
            let total = files.len();
            let pulled = photos
                .pull(&files, &directory, |rank, file| {
                    eprintln!("[{rank}/{total}] {} ({})", file.path(), size(file.size));
                })
                .await?;
            println!("{}", summary(&pulled, &directory.display().to_string()));
            refusals(&pulled)
        };
        tokio::select! {
            copied = copy => copied,
            // Dropping the copy removes its partial file.
            _ = tokio::signal::ctrl_c() => {
                bail!("Interrupted. Run the same command again to copy the rest.")
            }
        }
    })
}

/// Midnight, here, at the start of the day `text`.
fn day(text: &str) -> Result<SystemTime, String> {
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map_err(|_| "expected a date such as 2026-12-01".to_owned())?;
    // Where clocks change at midnight, the day starts at one.
    let hours = [0, 1]
        .into_iter()
        .filter_map(|h| NaiveTime::from_hms_opt(h, 0, 0));
    hours
        .filter_map(|time| date.and_time(time).and_local_timezone(Local).earliest())
        .map(SystemTime::from)
        .next()
        .ok_or_else(|| format!("{text} doesn't exist in this time zone"))
}

/// Shows how far reading the library is: thousands of files take a while.
fn reading(done: usize, total: usize) {
    if !std::io::stderr().is_terminal() {
        return;
    }
    if done == total {
        // Leaves the line to what comes next.
        eprint!("\r\x1b[K");
    } else if done % 100 == 0 {
        eprint!("\rReading the photo library: {done}/{total}");
    }
}

fn line(file: &MediaFile) -> String {
    format!(
        "{}  {:>8}  {}",
        DateTime::<Local>::from(file.modified).format("%Y-%m-%d %H:%M"),
        size(file.size),
        // A name can't move the cursor or add lines.
        file.path().replace(char::is_control, "?")
    )
}

/// `bytes` in decimal units, as iOS shows sizes.
pub(super) fn size(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    for unit in ["kB", "MB"] {
        value /= 1000.0;
        // What would round to 1000.0 goes to the next unit.
        if value < 999.95 {
            return format!("{value:.1} {unit}");
        }
    }
    format!("{:.1} GB", value / 1000.0)
}

fn summary(pulled: &Pulled, directory: &str) -> String {
    let files = |count| match count {
        1 => "1 file".to_owned(),
        count => format!("{count} files"),
    };
    let mut summary = format!(
        "Copied {} ({}) to {directory}.",
        files(pulled.copied),
        size(pulled.bytes)
    );
    if pulled.skipped > 0 {
        summary += &format!(" Already there: {}.", files(pulled.skipped));
    }
    summary
}

/// An error naming the files the device refused to give, if any.
fn refusals(pulled: &Pulled) -> Result<()> {
    if pulled.failed.is_empty() {
        return Ok(());
    }
    let list: Vec<String> = pulled
        .failed
        .iter()
        .map(|(path, why)| format!("  {path}: {why}"))
        .collect();
    bail!("Not copied: {}\n{}", list.len(), list.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: PhotosCommand,
    }

    fn parse(args: &[&str]) -> Result<PhotosCommand, clap::Error> {
        Cli::try_parse_from([&["t"], args].concat()).map(|cli| cli.command)
    }

    #[test]
    fn both_take_the_selection_and_the_device_options() {
        let options = ["--since", "2026-12-01", "--limit", "5", "-u", "A", "--usb"];
        let selection = match parse(&[&["list"], &options[..]].concat()).unwrap() {
            PhotosCommand::List(args) => args.selection.selection(),
            _ => unreachable!(),
        };
        let midnight = Local.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
        assert_eq!(selection.since, Some(midnight.into()));
        assert_eq!(selection.limit, Some(5));
        match parse(&[&["pull", "out"], &options[..]].concat()).unwrap() {
            PhotosCommand::Pull(args) => {
                assert_eq!(args.directory, PathBuf::from("out"));
                assert_eq!(args.selection.selection().since, selection.since);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_bad_date_or_no_directory_is_refused() {
        assert!(parse(&["pull"]).is_err());
        assert!(parse(&["list", "--limit", "-1"]).is_err());
        for date in ["yesterday", "2026-13-01", "01/12/2026"] {
            let error = parse(&["list", "--since", date]).err().unwrap().to_string();
            assert!(error.contains("2026-12-01"), "{error}");
        }
    }

    #[test]
    fn a_line_has_the_date_size_and_path() {
        let taken = Local.with_ymd_and_hms(2026, 12, 20, 14, 3, 59).unwrap();
        let mut file = MediaFile {
            folder: "100APPLE".into(),
            name: "IMG_0001.HEIC".into(),
            size: 3_210_000,
            modified: taken.into(),
        };
        assert_eq!(
            line(&file),
            "2026-12-20 14:03    3.2 MB  100APPLE/IMG_0001.HEIC"
        );
        file.name = "a\x1b[2J\n.JPG".into();
        assert!(line(&file).ends_with("100APPLE/a?[2J?.JPG"));
    }

    #[test]
    fn sizes_are_readable() {
        for (bytes, expected) in [
            (0, "0 B"),
            (999, "999 B"),
            (1000, "1.0 kB"),
            (999_999, "1.0 MB"),
            (4_250_000_000, "4.2 GB"),
            (1_200_000_000_000, "1200.0 GB"),
        ] {
            assert_eq!(size(bytes), expected);
        }
    }

    #[test]
    fn the_end_says_what_was_copied_skipped_and_refused() {
        let mut pulled = Pulled {
            copied: 1,
            bytes: 2_000_000,
            skipped: 0,
            failed: Vec::new(),
        };
        assert_eq!(summary(&pulled, "out"), "Copied 1 file (2.0 MB) to out.");
        assert!(refusals(&pulled).is_ok());
        pulled.skipped = 12;
        assert_eq!(
            summary(&pulled, "out"),
            "Copied 1 file (2.0 MB) to out. Already there: 12 files."
        );
        pulled.failed = vec![("100APPLE/A.JPG".into(), "Permission denied".into())];
        assert_eq!(
            refusals(&pulled).unwrap_err().to_string(),
            "Not copied: 1\n  100APPLE/A.JPG: Permission denied"
        );
    }
}
