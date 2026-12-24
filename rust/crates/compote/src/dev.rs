//! `compote dev` (`compote dev run`): builds the app, signs it for the device, installs it
//! and launches it with its console attached, as the Swift DevRunCommand does
//! (swift/Sources/XToolSupport/DevCommand.swift).
//!
//! With `--watch`, it then stays: each time a file of the project is saved it builds again,
//! and installs and relaunches the new build. The previous run's console stays attached while
//! the new build runs, and through a failed build; saves made during a build start one more
//! build once it ends, instead of installing an app already out of date.

use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::{Context, Error, Result, anyhow};
use clap::Args;
use compote_device::{
    Link,
    consent::{Consent, NotAllowed},
    no_events,
    watch_app::Interrupted,
};

use crate::appid::{self, Destination, Refused, cli::AppIdArgs};
use crate::build::{self, BuildOptions};
use crate::device::{self, AppRunner, ConnectionArgs, RunEnd, Target, watch::TrustArgs};
use crate::devsign::{self, Signer};
use crate::watch;

#[derive(Args, Clone)]
pub struct RunArgs {
    #[command(flatten)]
    connection: ConnectionArgs,
    #[command(flatten)]
    xcode: crate::XcodeArgs,
    #[command(flatten)]
    app_ids: AppIdArgs,
    #[command(flatten)]
    trust: TrustArgs,
    /// Build with configuration
    #[arg(short, long, value_enum, default_value = "debug")]
    configuration: crate::Configuration,
    /// Verbose output
    #[arg(short, long)]
    verbose: bool,
    /// Environment from compote.yml to build (defaults to its defaultEnvironment)
    #[arg(long = "env")]
    environment: Option<String>,
    /// Launch the app without following its output, logs and crash report
    #[arg(long, overrides_with = "enable_console")]
    disable_console: bool,
    /// Follow the app's output, logs and crash report after launching it (the default)
    #[arg(long, overrides_with = "disable_console", hide = true)]
    enable_console: bool,
    /// Install the app without launching it
    #[arg(long)]
    no_launch: bool,
    /// Also show messages that system frameworks such as UIKit log inside the app
    #[arg(long)]
    frameworks: bool,
    /// Rebuild, reinstall and relaunch the app each time a file of the project is saved
    #[arg(short, long)]
    watch: bool,
    /// Not there yet: run the app in the iOS Simulator, which 0.1.0 did on macOS
    #[arg(short, long, hide = true)]
    simulator: bool,
}

/// Returns false when the app crashed (without `--watch`). Fails at the end when the watch app
/// could not be installed, though the iOS app was launched.
pub fn run(args: RunArgs) -> Result<bool> {
    if args.simulator {
        return Err(anyhow!(
            "compote doesn't run apps in the iOS Simulator yet: leave out --simulator to run on \
             a device. On a Mac, `compote dev generate-xcode-project` opens the app in Xcode."
        ));
    }
    let config = compote_device::default_config_dir()?;
    let options = BuildOptions {
        release: matches!(args.configuration, crate::Configuration::Release),
        verbose: args.verbose,
        environment: args.environment.clone(),
        triple: None,
        scheme: args.xcode.scheme.clone(),
        scripts: args.xcode.scripts,
    };
    let root = build::Project::discover(Path::new("."), options.environment.as_deref())?.root;
    let root = std::path::absolute(&root)?;
    let mut session = Session::new(config, args);
    session.crash_directory = root.join("compote").join("crashes");
    if session.args.watch {
        return device::run(move || async move {
            let done = session.watch(root, options).await?;
            session.end(done)
        });
    }

    let app = build::build(Path::new("."), &options)?.app;
    device::run(move || async move {
        let bundle_id = session.deploy(app).await?;
        // Once the watch was used, Ctrl-C no longer ends the program by itself.
        let launched = tokio::select! {
            launched = session.launch(&bundle_id) => launched?,
            () = compote_device::watch_app::interrupted() => return Err(anyhow!("interrupted")),
        };
        let done = match launched {
            Some(console) => console.await? != RunEnd::Crashed,
            None => true,
        };
        session.end(done)
    })
}

/// Signs the built `app` for the device `connection` designates and installs it, for
/// `compote debug`. Gives the bundle ID it is installed under.
pub async fn install(
    connection: &ConnectionArgs,
    app: PathBuf,
    app_ids: AppIdArgs,
    config: &Path,
) -> Result<(Link, Consent, String)> {
    if devsign::is_watch_container(&app) {
        return Err(anyhow!(
            "This app is for the Apple Watch alone, and compote only debugs apps of the iPhone."
        ));
    }
    let args = RunArgs {
        connection: connection.clone(),
        xcode: crate::XcodeArgs::default(),
        app_ids,
        trust: TrustArgs::default(),
        configuration: crate::Configuration::Debug,
        verbose: false,
        environment: None,
        disable_console: true,
        enable_console: false,
        no_launch: false,
        frameworks: false,
        watch: false,
        simulator: false,
    };
    let mut session = Session::new(config.to_owned(), args);
    session.to_watch = false;
    let bundle_id = session.deploy(app).await?;
    let consent = session.consent()?;
    session.link().await?;
    let link = session.link.take().expect("connected above");
    Ok((link, consent, bundle_id))
}

/// The app followed after a launch, until it ends or is dropped.
type Console = Pin<Box<dyn Future<Output = Result<RunEnd>>>>;

struct Session {
    config: PathBuf,
    args: RunArgs,
    crash_directory: PathBuf,
    /// Chosen at the first install.
    target: Option<Target>,
    /// Chosen with it.
    consent: Option<Consent>,
    /// Dropped after a device error, to connect again next time.
    link: Option<Link>,
    /// The certificate and profiles, got from Apple at the first install.
    signer: Option<Arc<Signer>>,
    /// The app only carries a watch app: there is nothing to launch on the device.
    container: bool,
    /// Whether to put the watch app of a free account on the watch: not to debug the iOS app.
    to_watch: bool,
    /// Set while the watch is used: it must be left properly, even on Ctrl-C.
    at_watch: Arc<AtomicBool>,
    /// Why the last install left the watch app out, said again at the end: the app's console
    /// comes after it.
    watch_error: Option<Error>,
    /// The watch app that this command put on the watch last.
    watch_build: Option<u64>,
}

/// What the end of the watch's install changes: its failure is kept for the end, and the iOS
/// app is launched all the same. Fails when compote wasn't allowed to go on, or was asked to end.
fn after_watch<T>(installed: Result<T>) -> Result<Option<Error>> {
    match installed {
        Ok(_) => Ok(None),
        Err(error) if error.is::<NotAllowed>() || error.is::<Interrupted>() => Err(error),
        Err(error) => Ok(Some(error)),
    }
}

/// What a watch loop waits on.
enum Event {
    Changed(Option<Vec<PathBuf>>),
    ConsoleEnded(Result<RunEnd>),
    Built(Result<build::BuildResult>),
    Deployed(Result<Option<Console>>),
    Interrupted,
}

impl Session {
    fn new(config: PathBuf, args: RunArgs) -> Self {
        Session {
            config,
            args,
            crash_directory: PathBuf::new(),
            target: None,
            consent: None,
            link: None,
            signer: None,
            container: false,
            to_watch: true,
            at_watch: Arc::default(),
            watch_error: None,
            watch_build: None,
        }
    }

    async fn link(&mut self) -> Result<&mut Link> {
        let target = self.target()?.clone();
        if self.link.is_none() {
            self.link = Some(device::connect(&target, &self.config).await?);
        }
        Ok(self.link.as_mut().expect("connected above"))
    }

    fn target(&self) -> Result<&Target> {
        self.target
            .as_ref()
            .ok_or_else(|| anyhow!("no device chosen yet"))
    }

    fn consent(&self) -> Result<Consent> {
        self.consent
            .clone()
            .ok_or_else(|| anyhow!("no device chosen yet"))
    }

    /// Signs the built `app` for the device (chosen the first time) and installs it.
    /// Returns the bundle ID it is installed under. A watch app that could not be installed is
    /// said, and left in `watch_error`.
    async fn deploy(&mut self, app: PathBuf) -> Result<String> {
        self.watch_error = None;
        if self.target.is_none() {
            let target = device::target(&self.args.connection, &self.config).await?;
            println!("Installing to device: {}", target.describe());
            self.consent = Some(target.consent(&self.config));
            self.target = Some(target);
        }
        // Launching will mount the disk image: ask before the app is signed and installed.
        let consent = self.consent()?;
        self.container = devsign::is_watch_container(&app);
        if !self.args.no_launch && !self.container && !consent.given() {
            self.link().await?.ask_to_mount(&consent).await?;
        }
        let target = self.target()?.clone();

        let signer = match &self.signer {
            Some(signer) if signer.covers(&app)? => signer.clone(),
            _ => {
                let app = app.clone();
                let app_ids = self.args.app_ids.clone();
                let watch = appid::has_watch(&appid::bundles(&app)?);
                let link = self.link().await?;
                let destination = Destination {
                    udid: target.udid,
                    name: target.name,
                    installed: Some(link.apps().await?),
                    watches: device::watches(link, watch).await?,
                };
                let signer = off_runtime(move || {
                    devsign::prepare(&app, Some(destination), &app_ids).map(Arc::new)
                })
                .await?;
                self.signer = Some(signer.clone());
                signer
            }
        };
        let (signed, signing) = (app.clone(), signer.clone());
        off_runtime(move || signing.sign(&signed)).await?;
        let bundle_id = devsign::bundle_id(&app)?;

        let link = self.link().await?;
        link.install(&app, install_progress)
            .await
            .map_err(|error| signer.explain_install(error))?;
        {
            let (signer, app) = (signer.clone(), app.clone());
            off_runtime(move || signer.installed(&app)).await;
        }
        eprintln!("\rInstalled.          ");
        signer.say_watch();
        if self.to_watch
            && let Some((watch_app, watch)) = signer.for_watch(&app)
        {
            let (udid, trust) = (self.target()?.udid.clone(), self.args.trust.clone());
            let config = self.config.clone();
            let former = self.watch_build.take();
            let link = self.link().await?.clone();
            self.at_watch.store(true, Ordering::Relaxed);
            let installed =
                device::watch::install(&link, &config, &udid, &watch_app, watch, &trust, former)
                    .await;
            self.at_watch.store(false, Ordering::Relaxed);
            self.watch_build = installed.as_ref().ok().copied();
            self.watch_error = after_watch(installed)?.map(|error| signer.hide(error));
            match &self.watch_error {
                Some(error) => {
                    eprintln!("\nError: {}", compote_device::describe_error(error));
                }
                None => {
                    let (signer, app) = (signer.clone(), app.clone());
                    off_runtime(move || signer.installed_on_watch(&app)).await;
                }
            }
        }
        Ok(bundle_id)
    }

    /// Launches the installed app: detached with `--disable-console`, not at all with
    /// `--no-launch`, and otherwise returns its console, to follow.
    async fn launch(&mut self, bundle_id: &str) -> Result<Option<Console>> {
        if self.args.no_launch {
            return Ok(None);
        }
        if self.container {
            println!("This app is for the Apple Watch alone: open it there.");
            return Ok(None);
        }
        let console = !self.args.disable_console;
        let runner = AppRunner {
            bundle_id: bundle_id.to_owned(),
            crash_directory: self.crash_directory.clone(),
            arguments: Vec::new(),
            show_framework_logs: self.args.frameworks,
            watching: self.args.watch,
            consent: self.consent()?,
        };
        let consent = runner.consent.clone();
        let link = self.link().await?;
        if !console {
            link.ensure_ddi(None, &consent, no_events).await?;
            link.launch(bundle_id, &[], true, no_events).await?;
            println!("Launched.");
            return Ok(None);
        }
        let apps = link.apps().await?;
        let mut link = link.clone();
        Ok(Some(Box::pin(async move {
            runner.follow(&mut link, &apps).await
        })))
    }

    /// Ends the command: with the watch's error, when the last install left one.
    fn end(&mut self, done: bool) -> Result<bool> {
        match self.watch_error.take() {
            Some(error) => Err(error),
            None => Ok(done),
        }
    }

    async fn deploy_and_launch(&mut self, app: PathBuf) -> Result<Option<Console>> {
        let bundle_id = self.deploy(app).await?;
        self.launch(&bundle_id).await
    }

    /// Builds, installs and launches, then again after each batch of saves, until Ctrl-C.
    async fn watch(&mut self, root: PathBuf, options: BuildOptions) -> Result<bool> {
        let mut changes = watch::start(&root)?;
        let mut console: Option<Console> = None;
        let mut build_now = true;
        loop {
            if !build_now {
                let event = tokio::select! {
                    batch = changes.next_batch() => Event::Changed(batch),
                    end = console_end(&mut console) => Event::ConsoleEnded(end),
                    _ = tokio::signal::ctrl_c() => Event::Interrupted,
                };
                match event {
                    Event::Changed(Some(batch)) => {
                        eprintln!("\n{}", watch::describe(&root, &batch));
                    }
                    Event::Changed(None) => return Err(anyhow!("watching the files stopped")),
                    Event::ConsoleEnded(end) => {
                        if self.console_ended(end) {
                            return Ok(true);
                        }
                        continue;
                    }
                    _ => return Ok(true),
                }
            }
            build_now = false;

            // The running app's console stays attached during the build.
            let build_options = options.clone();
            let build = off_runtime(move || build::build(Path::new("."), &build_options));
            tokio::pin!(build);
            let built = loop {
                let event = tokio::select! {
                    built = &mut build => Event::Built(built),
                    end = console_end(&mut console) => Event::ConsoleEnded(end),
                    _ = tokio::signal::ctrl_c() => Event::Interrupted,
                };
                match event {
                    Event::Built(built) => break built,
                    Event::ConsoleEnded(end) => {
                        if self.console_ended(end) {
                            return Ok(true);
                        }
                    }
                    _ => return Ok(true),
                }
            };

            let pending = changes.pending();
            if !pending.is_empty() {
                eprintln!(
                    "\n{} during the build: building again.",
                    watch::describe(&root, &pending)
                );
                build_now = true;
                continue;
            }
            let app = match built {
                Ok(built) => built.app,
                Err(error) => {
                    eprintln!("Error: {error:#}");
                    eprintln!("Build failed. Waiting for changes... (Ctrl-C to stop)");
                    continue;
                }
            };

            // Installing replaces the running app: stop following it.
            console = None;
            let event = {
                let at_watch = self.at_watch.clone();
                let mut deploy = std::pin::pin!(self.deploy_and_launch(app));
                tokio::select! {
                    // First: what is done on the watch hears Ctrl-C too, and fails.
                    biased;
                    _ = tokio::signal::ctrl_c() => {
                        // It ends once the iPhone let go of the watch.
                        if at_watch.load(Ordering::Relaxed) {
                            let _ = deploy.await;
                        }
                        Event::Interrupted
                    }
                    deployed = &mut deploy => Event::Deployed(deployed),
                }
            };
            match event {
                // Its launch says how to stop watching.
                Event::Deployed(Ok(Some(launched))) => console = Some(launched),
                Event::Deployed(Ok(None)) => {
                    eprintln!("Watching for changes... (Ctrl-C to stop)");
                }
                Event::Deployed(Err(error))
                    if error.is::<NotAllowed>() || error.is::<Refused>() =>
                {
                    return Err(error);
                }
                Event::Deployed(Err(error)) => {
                    eprintln!("\nError: {}", compote_device::describe_error(&error));
                    eprintln!("Waiting for changes... (Ctrl-C to stop)");
                    // Connect again for the next install: the device may have gone away.
                    self.link = None;
                }
                _ => return Ok(true),
            }
        }
    }

    /// Reports how following the app ended. Returns true when watching must stop (Ctrl-C).
    fn console_ended(&mut self, end: Result<RunEnd>) -> bool {
        match end {
            Ok(RunEnd::Detached) => true,
            Ok(RunEnd::Exited | RunEnd::Crashed) => {
                eprintln!("Waiting for changes... (Ctrl-C to stop)");
                false
            }
            Err(error) => {
                eprintln!(
                    "Stopped following the app: {}",
                    compote_device::describe_error(&error)
                );
                self.link = None;
                eprintln!("Waiting for changes... (Ctrl-C to stop)");
                false
            }
        }
    }
}

/// Waits for the followed app to end, forever when none is followed.
async fn console_end(console: &mut Option<Console>) -> Result<RunEnd> {
    match console {
        Some(running) => {
            let end = running.await;
            *console = None;
            end
        }
        None => std::future::pending().await,
    }
}

/// Runs `work` on a thread of its own: building runs the Swift toolchain, and signing has a
/// runtime of its own, which can't start on the device runtime's threads.
async fn off_runtime<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(work());
    });
    receiver
        .await
        .context("a worker thread panicked")
        .unwrap_or_else(|error| panic!("{error}"))
}

fn install_progress(percent: u64) {
    eprint!("\rInstalling... {percent}%");
    let _ = std::io::stderr().flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: RunArgs,
    }

    #[test]
    fn console_is_on_unless_disabled() {
        let parse = |args: &[&str]| Cli::try_parse_from(args).unwrap().args;
        let console = |args: &[&str]| !parse(args).disable_console;
        assert!(console(&["t"]));
        assert!(!console(&["t", "--disable-console"]));
        assert!(console(&["t", "--disable-console", "--enable-console"]));
        assert!(!console(&["t", "--enable-console", "--disable-console"]));
        let watch = parse(&["t", "-w", "--usb", "--env", "dev"]);
        assert!(watch.watch);
        assert_eq!(watch.environment.as_deref(), Some("dev"));
    }

    #[tokio::test]
    async fn off_runtime_runs_a_runtime_of_its_own() {
        // Signing starts a runtime; on the device runtime's threads that panics.
        let answer = off_runtime(|| {
            tokio::runtime::Runtime::new()
                .unwrap()
                .block_on(async { 42 })
        })
        .await;
        assert_eq!(answer, 42);
    }

    #[test]
    fn a_watch_that_fails_does_not_keep_the_app_from_its_launch() {
        assert!(after_watch(Ok(())).unwrap().is_none());
        let kept = after_watch::<()>(Err(anyhow!("locked").context("not installed on the watch")));
        assert_eq!(
            format!("{:#}", kept.unwrap().unwrap()),
            "not installed on the watch: locked"
        );
        // Nobody to ask, and Ctrl-C: at once.
        for error in [
            NotAllowed::new("no terminal".into()).into(),
            Interrupted.into(),
        ] {
            let error: Error = error;
            assert!(after_watch::<()>(Err(error.context("the watch app"))).is_err());
        }
    }

    #[test]
    fn the_watch_s_error_ends_the_command() {
        let args = Cli::try_parse_from(["t"]).unwrap().args;
        let mut session = Session::new(PathBuf::new(), args);
        assert!(!session.end(false).unwrap());
        session.watch_error = Some(anyhow!("locked"));
        // Whether the iOS app ended well or not.
        assert_eq!(session.end(true).unwrap_err().to_string(), "locked");
        assert!(session.end(true).unwrap());
    }
}
