//! `compote debug`: the app under lldb, on the device. The lldb is the Swift toolchain's: the
//! app is written in Swift, and only that one reads its variables.
//!
//! With `--dap`, compote is the debug adapter an editor starts: it does the same, then hands
//! the editor to lldb-dap.

mod dap;
#[cfg(test)]
mod fake;
mod swift;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};

use anyhow::{Context, Result, bail};
use clap::Args;
use compote_device::debug::{Debugged, Process, Proxy};

use super::{ConnectionArgs, connect, project_app, select, target};
use crate::build::{self, BuildOptions};
use crate::toolchain::Swift;

#[derive(Args)]
pub struct DebugArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    /// Bundle ID or executable name of an installed app to debug, instead of building the project in the current directory
    app: Option<String>,
    /// Debug the app that is running, without restarting it. Without an app, the one in compote.yml.
    #[arg(long, conflicts_with = "args")]
    attach: bool,
    /// The app's executable or .app as built on this computer, for its source lines and variables [default: the one in compote/, if it is this app]
    #[arg(long, value_name = "path")]
    executable: Option<PathBuf>,
    #[command(flatten)]
    app_ids: crate::appid::cli::AppIdArgs,
    #[command(flatten)]
    xcode: crate::XcodeArgs,
    /// Build with configuration
    #[arg(short, long, value_enum, default_value = "debug")]
    configuration: crate::Configuration,
    /// Verbose output
    #[arg(short, long)]
    verbose: bool,
    /// Environment from compote.yml to use (defaults to its defaultEnvironment)
    #[arg(long = "env")]
    environment: Option<String>,
    /// lldb command to run before it reaches the app, such as a setting; can be repeated
    #[arg(short = 'O', long = "one-line-before-file", value_name = "command")]
    before: Vec<String>,
    /// lldb command to run once the app is stopped; can be repeated
    #[arg(short = 'o', long = "one-line", value_name = "command")]
    commands: Vec<String>,
    /// File of lldb commands to run once the app is stopped, before those of -o
    #[arg(short, long, value_name = "file")]
    source: Option<PathBuf>,
    /// Quit lldb after these commands
    #[arg(short, long)]
    batch: bool,
    /// lldb command to run if the app crashes, with --batch; can be repeated
    #[arg(
        short = 'k',
        long = "one-line-on-crash",
        value_name = "command",
        requires = "batch"
    )]
    on_crash: Vec<String>,
    /// Be the debug adapter of an editor, over the standard input and output
    #[arg(long, conflicts_with_all = ["commands", "source", "batch"])]
    dap: bool,
    /// Arguments to pass to the app, after --
    #[arg(last = true, value_name = "arg")]
    args: Vec<String>,
}

pub fn debug(args: DebugArgs) -> Result<ExitCode> {
    if !args.dap {
        return session(args, None);
    }
    // Before anything is printed: the editor would take it for the protocol.
    let (input, output) =
        compote_device::debug::take_stdio().context("taking the editor's streams")?;
    let streams = (input.try_clone()?, output.try_clone()?);
    session(args, Some(streams)).or_else(|error| {
        eprintln!("Error: {error:#}");
        // An adapter that just ends tells the person nothing.
        dap::refuse(input, output, &format!("{error:#}"))?;
        Ok(ExitCode::FAILURE)
    })
}

/// The streams of the editor.
type Editor = (std::fs::File, std::fs::File);

fn session(args: DebugArgs, editor: Option<Editor>) -> Result<ExitCode> {
    let swift = crate::toolchain::resolve();
    let debugger = debugger(&swift, if args.dap { "lldb-dap" } else { "lldb" })?;
    let config = compote_device::default_config_dir()?;
    if let Some(path) = &args.executable {
        executable(path)?;
    }

    let builds = args.app.is_none() && !args.attach;
    if !builds && args.app_ids.app_id.is_some() {
        bail!("--app-id is for an app compote signs, not one that is installed already");
    }
    let built = if builds {
        let options = BuildOptions {
            release: matches!(args.configuration, crate::Configuration::Release),
            verbose: args.verbose,
            environment: args.environment.clone(),
            triple: None,
            scheme: args.xcode.scheme.clone(),
            scripts: args.xcode.scripts,
            signed: true,
        };
        Some(build::build(Path::new("."), &options)?.app)
    } else {
        None
    };
    let wanted = if builds {
        None
    } else {
        let environment = args.environment.as_deref();
        let here = Path::new(".");
        Some(project_app(args.app.clone(), environment, "debug", here)?)
    };

    super::run(move || async move {
        let (mut link, consent, bundle_id) = match &built {
            Some(app) => {
                crate::dev::install(&args.connection, app.clone(), args.app_ids, &config).await?
            }
            None => {
                let device = target(&args.connection, &config).await?;
                let mut link = connect(&device, &config).await?;
                let apps = link.apps().await?;
                let wanted = wanted.as_deref().unwrap_or_default();
                let bundle_id = select(wanted, &apps)?.bundle_id.clone();
                (link, device.consent(&config), bundle_id)
            }
        };
        let local = match (&args.executable, &built) {
            (Some(path), _) | (None, Some(path)) => Some(executable(path)?),
            (None, None) => local_build(Path::new("compote"), &bundle_id),
        };
        if local.is_none() {
            eprintln!(
                "No build of {bundle_id} here: lldb will show no source lines. Give it with --executable."
            );
        }

        let process = match args.attach {
            true => Process::Running,
            false => Process::Launch(&args.args),
        };
        let app = link.debug(&bundle_id, process, &consent).await?;
        eprintln!("Attached to {bundle_id} (pid {}).", app.pid);
        let kept = compote_device::ddi::cache_directory().map(|d| d.join("debug"));
        let mut before = speed(kept.as_deref());
        if let Ok(sdk) = &build::sdk::DarwinSdk::installed() {
            before.extend(swift::settings(sdk, local.as_deref()));
        }
        before.extend(args.before);
        let extra = Extra {
            libraries: kept,
            before,
            source: args.source,
            commands: args.commands,
            batch: args.batch,
            on_crash: args.on_crash,
        };
        if editor.is_none() && !extra.batch {
            eprintln!(
                "{} Set breakpoints, then type continue. Ctrl-C stops the app again, kill closes it, and quit leaves it running.",
                match args.attach {
                    true => "The app is stopped.",
                    false => "The app is stopped before its first instruction.",
                }
            );
        }
        run_debugger(debugger, local.as_deref(), app, extra, editor).await
    })
}

/// lldb settings that spare it reads and work, with what can be done again kept in `directory`.
fn speed(directory: Option<&Path>) -> Vec<String> {
    // The size of iOS's pages. lldb reads the names of symbols one line of its cache at a time,
    // of 512 bytes by default.
    let mut settings = vec!["settings set target.process.memory-cache-line-size 16384".to_owned()];
    if let Some(directory) = directory {
        // The symbols of each library, sorted, in a file of its own. lldb removes old ones.
        settings.push("settings set symbols.enable-lldb-index-cache true".to_owned());
        let index = directory.join("index");
        settings.push(swift::set("symbols.lldb-index-cache-path", &index));
    }
    settings
}

/// The command that starts `name`, lldb or lldb-dap, of the toolchain compote builds with.
fn debugger(swift: &Swift, name: &str) -> Result<std::process::Command> {
    let found = swift.tool_path(name).ok().filter(|path| path.is_file());
    let Some(path) = found else {
        bail!(
            "The Swift toolchain compote uses has no {name}: compote setup installs one that does."
        );
    };
    let mut command = swift.tool(name);
    if !swift.exe.is_absolute() {
        command = std::process::Command::new(path);
    }
    Ok(command)
}

/// What to run in lldb once it is connected.
#[derive(Default)]
struct Extra {
    /// Where iOS's libraries are kept, as far as lldb read them.
    libraries: Option<PathBuf>,
    /// Before it is.
    before: Vec<String>,
    source: Option<PathBuf>,
    commands: Vec<String>,
    batch: bool,
    on_crash: Vec<String>,
}

/// Runs `debugger` on `app` until it ends. The app is then running, or closed if the debugger
/// closed it.
async fn run_debugger(
    debugger: std::process::Command,
    executable: Option<&Path>,
    app: Debugged,
    extra: Extra,
    editor: Option<Editor>,
) -> Result<ExitCode> {
    let mut proxy = Proxy::new().await?;
    if let Some(directory) = extra.libraries {
        proxy = proxy.keep_libraries_in(directory);
    }
    let mut connect = extra.before.clone();
    connect.extend(connection(executable, proxy.port()));
    let mut command = tokio::process::Command::from(debugger);
    command.kill_on_drop(true);
    let adapter = editor.is_some();
    // Held until lldb-dap ends: it reads the file when the editor attaches.
    let mut script = None;
    if let Some((input, output)) = editor {
        let mut file = tempfile::Builder::new()
            .prefix("compote-debug-")
            .suffix(".lldb")
            .tempfile()
            .context("writing the commands of lldb-dap")?;
        writeln!(file, "{}", connect.join("\n"))?;
        let path = file.into_temp_path();
        command
            .arg("--pre-init-command")
            .arg(attach_command(&path))
            .stdin(Stdio::from(input))
            .stdout(Stdio::from(output));
        script = Some(path);
    } else {
        for line in &connect {
            command.arg("-o").arg(line);
        }
        if let Some(source) = &extra.source {
            let path = std::path::absolute(source)?;
            let path = quote(&path.to_string_lossy());
            command.arg("-o").arg(format!("command source -- {path}"));
        }
        for line in &extra.commands {
            command.arg("-o").arg(line);
        }
        if extra.batch {
            command.arg("--batch");
            for line in &extra.on_crash {
                command.arg("-k").arg(line);
            }
        }
    }

    let mut child = command.spawn().context("starting lldb")?;
    let pid = child.id().context("lldb ended at once")?;
    let (ended, end) = tokio::sync::oneshot::channel::<()>();
    let end = async {
        let _ = end.await;
    };
    let mut stdout = std::io::stdout();
    let late: Option<&mut (dyn Write + Send)> = if adapter { None } else { Some(&mut stdout) };
    let serve = proxy.serve(app, pid, end, late);
    let wait = async {
        let status = child.wait().await;
        let _ = ended.send(());
        status
    };
    let (status, served) = tokio::select! {
        both = async { tokio::join!(wait, serve) } => both,
        // The terminal gives Ctrl-C to lldb too, which stops the app. compote stays.
        never = ignore_ctrl_c() => match never {},
    };
    drop(script);
    if let Err(error) = served {
        eprintln!("The connection to the app ended: {error:#}");
    }
    let code = status.context("waiting for lldb")?.code().unwrap_or(1);
    Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)))
}

async fn ignore_ctrl_c() -> std::convert::Infallible {
    loop {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// The command `launch.json` gives as `attachCommands`: the port is only known by compote.
const ATTACH: &str = "compote-attach";

/// Defines [`ATTACH`] as running the commands of the file `script`. A regex command, matching
/// no argument: an alias loses the quotes of the path.
fn attach_command(script: &Path) -> String {
    let mut path = script.to_string_lossy().into_owned();
    if cfg!(windows) {
        path = path.replace('\\', "/");
    }
    let run = format!("s|^$|command source -s 1 -e 1 -- {}|", quote(&path));
    format!("command regex {ATTACH} {}", quote(&run))
}

/// The lldb commands that open `executable` and reach the app through `port`.
fn connection(executable: Option<&Path>, port: u16) -> Vec<String> {
    let mut commands = vec!["platform select remote-ios".to_owned()];
    if let Some(executable) = executable {
        // Not the .app: only a Mac's lldb opens one.
        let path = quote(&executable.to_string_lossy());
        commands.push(format!("target create {path}"));
    }
    // Named, or lldb on Windows takes its plugin for Windows processes, which has no remote.
    commands.push(format!(
        "process connect --plugin gdb-remote connect://127.0.0.1:{port}"
    ));
    commands
}

/// `text` as one word of an lldb command.
fn quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for c in text.chars() {
        if matches!(c, '"' | '\\' | '`') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

/// The executable at `path`, or of the .app at `path`.
fn executable(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    if path.is_file() {
        return Ok(path);
    }
    let info = path.join("Info.plist");
    let info = plist::Value::from_file(&info)
        .with_context(|| format!("{} is not an executable or an iOS .app", path.display()))?;
    let name = info
        .as_dictionary()
        .and_then(|i| i.get("CFBundleExecutable"))
        .and_then(|e| e.as_string())
        .with_context(|| format!("{} names no executable", path.display()))?;
    build::guard::plain_name("CFBundleExecutable", name)?;
    let executable = path.join(name);
    if !executable.is_file() {
        bail!("{} has no executable {name}", path.display());
    }
    Ok(executable)
}

/// The executable of the app `bundle_id` that compote built in `directory`, if it did. lldb
/// compares its UUID with the app's, and leaves out the build of other sources.
fn local_build(directory: &Path, bundle_id: &str) -> Option<PathBuf> {
    let apps = std::fs::read_dir(directory).ok()?.flatten();
    apps.map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "app"))
        .filter(|app| {
            crate::devsign::bundle_id(app)
                .is_ok_and(|id| id == bundle_id || bundle_id.ends_with(&format!(".{id}")))
        })
        .find_map(|app| executable(&app).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: DebugArgs,
    }

    #[test]
    fn builds_the_project_or_takes_an_app() {
        let parse = |args: &[&str]| Cli::try_parse_from([&["t"], args].concat()).map(|c| c.args);
        let args = parse(&["Hello", "--usb", "-o", "bt", "-o", "c", "--", "--flag"]).unwrap();
        assert_eq!(args.app.as_deref(), Some("Hello"));
        assert_eq!(args.commands, ["bt", "c"]);
        assert_eq!(args.args, ["--flag"]);
        assert!(parse(&["--attach"]).unwrap().app.is_none());
        // A running app has its arguments already, and an editor runs its own commands.
        assert!(parse(&["--attach", "--", "x"]).is_err());
        assert!(parse(&["--dap", "-o", "bt"]).is_err());
        assert_eq!(parse(&["-b", "-k", "bt"]).unwrap().on_crash, ["bt"]);
        assert!(parse(&["-k", "bt"]).is_err());
    }

    #[test]
    fn quotes_paths_for_lldb() {
        assert_eq!(quote(r"C:\My Apps\a`b"), r#""C:\\My Apps\\a\`b""#);
        assert_eq!(
            connection(Some(Path::new("/a b/Hello")), 7),
            [
                "platform select remote-ios",
                "target create \"/a b/Hello\"",
                "process connect --plugin gdb-remote connect://127.0.0.1:7"
            ]
        );
        assert_eq!(connection(None, 7).len(), 2);
    }

    #[test]
    fn keeps_what_makes_lldb_fast() {
        assert_eq!(speed(None).len(), 1);
        let settings = speed(Some(Path::new("/a b/debug")));
        let index = "settings set symbols.lldb-index-cache-path \"/a b/debug";
        assert!(settings[2].starts_with(index), "{settings:?}");
    }

    #[test]
    fn finds_the_local_build_of_the_installed_app() {
        let directory = tempfile::tempdir().unwrap();
        for (name, id) in [("Hello", "com.you.Hello"), ("Other", "XTL-1.com.you.Other")] {
            let app = directory.path().join(format!("{name}.app"));
            std::fs::create_dir(&app).unwrap();
            let mut info = plist::Dictionary::new();
            info.insert("CFBundleIdentifier".into(), id.into());
            info.insert("CFBundleExecutable".into(), name.into());
            plist::Value::from(info)
                .to_file_xml(app.join("Info.plist"))
                .unwrap();
            std::fs::write(app.join(name), b"").unwrap();
        }
        let find = |id| {
            let path = local_build(directory.path(), id)?;
            Some(path.file_name()?.to_str()?.to_owned())
        };
        assert_eq!(find("XTL-1.com.you.Hello").as_deref(), Some("Hello"));
        assert_eq!(find("XTL-1.com.you.Other").as_deref(), Some("Other"));
        assert_eq!(find("com.me.Hello"), None);
        assert!(executable(&directory.path().join("None.app")).is_err());
    }

    /// Line 7 is the one the tests stop at.
    const SOURCE: &str = "\
int add(int a, int b);
int begin(void) { return 1; }
int main(void) {
    return add(1, 2);
}
int add(int a, int b) {
    int sum = a + b;
    sum += 1;
    return sum;
}
";

    /// A small app and the toolchain's lldb, or why the test can't run here.
    struct Fixture {
        directory: tempfile::TempDir,
        executable: PathBuf,
        begin: u64,
        /// In main, after its call.
        caller: u64,
    }

    fn fixture(debugger_name: &str) -> Result<(Fixture, std::process::Command)> {
        let swift = crate::toolchain::resolve();
        let lldb = debugger(&swift, debugger_name)?;
        let mut version = debugger(&swift, "lldb")?;
        let version = version.args(["-b", "-o", "platform select remote-ios"]);
        if !version.stdin(Stdio::null()).output()?.status.success() {
            bail!("lldb doesn't start");
        }
        // A space, and on Windows backslashes, as in a person's directories.
        let directory = tempfile::Builder::new().prefix("lldb test ").tempdir()?;
        let path = |name: &str| directory.path().join(name);
        std::fs::write(path("app.c"), SOURCE)?;
        let run = |tool: &str, args: &[&str]| -> Result<String> {
            let output = debugger(&swift, tool)?
                .args(args)
                .current_dir(directory.path())
                .output()?;
            if !output.status.success() {
                bail!("{tool}: {}", String::from_utf8_lossy(&output.stderr));
            }
            Ok(String::from_utf8(output.stdout)?)
        };
        let source = path("app.c");
        let source = source.to_string_lossy();
        run(
            "clang",
            &[
                "-target",
                "arm64-apple-ios17.0",
                "-g",
                "-O0",
                "-c",
                &source,
                "-o",
                "app.o",
            ],
        )?;
        // Not the toolchain's, which links no iOS app.
        let linker = build::sdk::DarwinSdk::installed()?.toolset_bin();
        let linked = std::process::Command::new(linker.join("ld64.lld"))
            .args(["-arch", "arm64", "-platform_version", "ios", "17.0", "17.0"])
            .args([
                "-undefined",
                "dynamic_lookup",
                "-e",
                "_main",
                "-o",
                "App",
                "app.o",
            ])
            .current_dir(directory.path())
            .status()?;
        if !linked.success() {
            bail!("ld64.lld doesn't link the app");
        }
        let symbols = run("llvm-nm", &["App"])?;
        let address = |name: &str| {
            let line = symbols.lines().find(|l| l.ends_with(name));
            let address = line
                .and_then(|l| l.split(' ').next())
                .context("no symbol")?;
            anyhow::Ok(u64::from_str_radix(address, 16)?)
        };
        let (begin, add) = (address(" _begin")?, address(" _add")?);
        Ok((
            Fixture {
                executable: path("App"),
                begin,
                // Before its three last instructions: ldp, add and ret.
                caller: add - 12,
                directory,
            },
            lldb,
        ))
    }

    /// The fake app under a proxy's `Debugged`, and what lldb did to it, once it leaves.
    fn fake(fixture: &Fixture) -> (Debugged, tokio::task::JoinHandle<fake::Seen>) {
        fake_with(fixture, None)
    }

    fn fake_with(
        fixture: &Fixture,
        libraries: Option<fake::Libraries>,
    ) -> (Debugged, tokio::task::JoinHandle<fake::Seen>) {
        let file = std::fs::read(&fixture.executable).unwrap();
        let path = "/private/var/containers/Bundle/Application/X/App.app/App";
        let mut app = fake::App::new(path, &file, fixture.begin, fixture.caller);
        app.libraries = libraries;
        let (server, theirs) = tokio::io::duplex(1 << 16);
        let (output, printed) = tokio::io::duplex(1 << 16);
        let seen = tokio::spawn(app.serve(theirs, printed, "printed by the app\r\n"));
        (
            Debugged::new(500, Box::new(server), Some(Box::new(output))),
            seen,
        )
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn lldb_breaks_reads_steps_and_leaves() {
        let (fixture, mut lldb) = match fixture("lldb") {
            Ok(fixture) => fixture,
            Err(why) => return eprintln!("skipped: {why:#}"),
        };
        let log = fixture.directory.path().join("lldb.txt");
        let file = std::fs::File::create(&log).unwrap();
        lldb.arg("--no-lldbinit")
            .stdin(Stdio::null())
            .stderr(file.try_clone().unwrap())
            .stdout(file);
        let (app, seen) = fake(&fixture);
        let commands = [
            "breakpoint set -f app.c -l 7",
            "continue",
            "frame variable a",
            "bt",
            "next",
            "frame info",
        ];
        let extra = Extra {
            libraries: None,
            before: vec!["settings set stop-line-count-before 0".into()],
            source: None,
            commands: commands.map(str::to_owned).to_vec(),
            batch: true,
            on_crash: Vec::new(),
        };
        let run = run_debugger(lldb, Some(&fixture.executable), app, extra, None);
        let run = tokio::time::timeout(std::time::Duration::from_secs(60), run).await;
        let text = std::fs::read_to_string(&log).unwrap();
        run.unwrap_or_else(|_| panic!("lldb hangs: {text}"))
            .unwrap();
        let seen = seen.await.unwrap();
        let variable = i32::from_ne_bytes([fake::FILL; 4]);
        for expected in [
            format!("(int) a = {variable}"),
            "printed by the app".to_owned(),
            "stop reason = breakpoint 1.1".to_owned(),
            "frame #0: ".to_owned(),
            "add(a=".to_owned(),
            "main at app.c:4".to_owned(),
            "at app.c:8".to_owned(),
        ] {
            assert!(text.contains(&expected), "no {expected:?} in {text}");
        }
        assert!(!seen.breakpoints.is_empty());
        assert!(seen.detached && !seen.killed);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn lldb_reads_the_libraries_of_ios_from_the_device_once() {
        let kept = tempfile::tempdir().unwrap();
        for session in 0..2 {
            let (fixture, mut lldb) = match fixture("lldb") {
                Ok(fixture) => fixture,
                Err(why) => return eprintln!("skipped: {why:#}"),
            };
            let log = fixture.directory.path().join("lldb.txt");
            let file = std::fs::File::create(&log).unwrap();
            lldb.arg("--no-lldbinit")
                .stdin(Stdio::null())
                .stderr(file.try_clone().unwrap())
                .stdout(file);
            let libraries = fake::Libraries::new(3, 200);
            let (app, seen) = fake_with(&fixture, Some(libraries));
            // Without lldb's own index, which would spare it these reads too.
            let extra = Extra {
                libraries: Some(kept.path().to_owned()),
                before: speed(None),
                commands: vec!["image lookup -n fake_2_7".into()],
                batch: true,
                ..Extra::default()
            };
            let run = run_debugger(lldb, Some(&fixture.executable), app, extra, None);
            let run = tokio::time::timeout(std::time::Duration::from_secs(60), run).await;
            let text = std::fs::read_to_string(&log).unwrap();
            run.unwrap_or_else(|_| panic!("lldb hangs: {text}"))
                .unwrap();
            assert!(text.contains("Fake2`fake_2_7"), "{text}");
            let reads = seen.await.unwrap().library_reads;
            assert_eq!(reads > 0, session == 0, "session {session}: {reads} reads");
        }
    }

    /// What an editor sends and receives.
    struct Client {
        input: std::io::PipeWriter,
        output: std::io::BufReader<std::io::PipeReader>,
        sequence: u64,
        log: String,
    }

    impl Client {
        fn send(&mut self, command: &str, arguments: serde_json::Value) {
            self.sequence += 1;
            let request = serde_json::json!({
                "seq": self.sequence, "type": "request", "command": command,
                "arguments": arguments,
            });
            dap::write(&mut self.input, &request).unwrap();
        }

        /// The next message whose `event` or `command` is `name`.
        fn wait(&mut self, name: &str) -> serde_json::Value {
            loop {
                let Some(message) = dap::read(&mut self.output).unwrap() else {
                    panic!("no {name}: {}", self.log);
                };
                self.log.push_str(&format!("{message}\n"));
                if message["event"] == name || message["command"] == name {
                    return message;
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_editor_debugs_through_lldb_dap() {
        let (fixture, lldb) = match fixture("lldb-dap") {
            Ok(fixture) => fixture,
            Err(why) => return eprintln!("skipped: {why:#}"),
        };
        let (app, seen) = fake(&fixture);
        #[cfg(unix)]
        use std::os::fd::OwnedFd as Owned;
        #[cfg(windows)]
        use std::os::windows::io::OwnedHandle as Owned;
        let (input, to) = std::io::pipe().unwrap();
        let (from, output) = std::io::pipe().unwrap();
        let editor = (Owned::from(input).into(), Owned::from(output).into());
        let source = fixture.directory.path().join("app.c");
        let client = std::thread::spawn(move || {
            let mut client = Client {
                input: to,
                output: std::io::BufReader::new(from),
                sequence: 0,
                log: String::new(),
            };
            client.send(
                "initialize",
                serde_json::json!({ "adapterID": "lldb-dap", "pathFormat": "path" }),
            );
            client.wait("initialize");
            // As in the launch.json of docs/commands.md.
            let attach = serde_json::json!({ "attachCommands": [ATTACH], "timeout": 120 });
            client.send("attach", attach);
            client.wait("initialized");
            client.send(
                "setBreakpoints",
                serde_json::json!({ "source": { "path": source }, "breakpoints": [{ "line": 7 }] }),
            );
            let set = client.wait("setBreakpoints");
            assert_eq!(set["body"]["breakpoints"][0]["verified"], true, "{set}");
            client.send("configurationDone", serde_json::json!({}));
            let stopped = client.wait("stopped");
            assert_eq!(stopped["body"]["reason"], "breakpoint", "{stopped}");
            let thread = &stopped["body"]["threadId"];
            client.send("stackTrace", serde_json::json!({ "threadId": thread }));
            let trace = client.wait("stackTrace");
            assert_eq!(trace["body"]["stackFrames"][0]["line"], 7, "{trace}");
            client.send("disconnect", serde_json::json!({}));
            client.wait("disconnect");
            client.log
        });
        let run = run_debugger(
            lldb,
            Some(&fixture.executable),
            app,
            Extra::default(),
            Some(editor),
        );
        let run = tokio::time::timeout(std::time::Duration::from_secs(60), run).await;
        run.expect("lldb-dap hangs").unwrap();
        let log = client.join().unwrap();
        assert!(log.contains("printed by the app"), "{log}");
        let seen = seen.await.unwrap();
        assert!(seen.detached && !seen.killed);
    }
}
