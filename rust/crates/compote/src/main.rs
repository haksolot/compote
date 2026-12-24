//! compote: builds, signs and runs native iOS apps from Linux, Windows and macOS.
//!
//! It replaces the Swift implementation of `swift/`, whose command lines it keeps
//! (v0_1_0.rs).

#[cfg(target_os = "linux")]
mod airdrop;
mod appid;
mod auth;
mod build;
mod dev;
mod device;
mod devsign;
#[cfg(test)]
mod docs;
mod doctor;
mod ds;
mod ipa;
mod metal;
mod new;
mod paths;
mod pipe;
mod refresh;
#[cfg(target_os = "linux")]
mod root;
mod sdk;
mod setup;
mod toolchain;
#[cfg(target_os = "linux")]
mod udev;
#[cfg(test)]
mod v0_1_0;
mod watch;
mod xcode;

use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use compote_device::watches::Watch;

/// What `compote --version` prints after the name: the tag or the commit that
/// scripts/build-release and scripts/install build, which they give at compile time.
const VERSION: &str = match option_env!("COMPOTE_BUILD_VERSION") {
    Some(version) => version,
    None => concat!(env!("CARGO_PKG_VERSION"), " (development build)"),
};

/// `compote dev build-server`, which the projects 0.1.0 made name in `.bsp/compote.json`.
const NO_BUILD_SERVER: &str = "This version of compote has no build server for editors yet. \
If an editor started it, delete .bsp/compote.json in the project. `compote dev build` shows \
the errors of the code.";

#[derive(Parser)]
#[command(name = "compote", version = VERSION)]
#[command(about = "Build, sign and run native iOS apps")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Set up compote for iOS development
    ///
    /// Installs compote's Swift toolchain on Linux and Windows, authenticates with Apple if
    /// needed, then adds the iOS SDK to SwiftPM.
    ///
    /// On Windows it also offers to download Microsoft's C runtime and Windows SDK pieces that
    /// Swift needs, which requires a Visual Studio licence (Community counts): it asks first,
    /// or takes --accept-msvc-license or COMPOTE_ACCEPT_MSVC_LICENSE=1.
    ///
    /// Equivalent to running `compote auth && compote sdk`
    Setup {
        /// Confirm that you hold a Visual Studio licence and accept the licence terms of Visual
        /// Studio Build Tools and of the Windows SDK, without being asked (Windows).
        #[arg(long)]
        accept_msvc_license: bool,
        /// Only install the helper that lends this computer's Wi-Fi card to AirDrop (Linux).
        ///
        /// It asks first, then sudo asks for your password. compote takes only cards that
        /// AirDrop was tried on: there is none yet, so it says why and installs nothing.
        #[arg(long, conflicts_with = "accept_msvc_license")]
        airdrop: bool,
    },
    /// Check that everything compote needs is ready
    ///
    /// Checks the Swift toolchain, usbmuxd, your Apple login, the iOS SDK and connected
    /// devices, and tells you how to fix what's missing.
    ///
    /// Checking a device whose computer isn't trusted yet asks the iPhone to trust this
    /// computer.
    Doctor {
        /// Don't check connected devices.
        #[arg(long, overrides_with = "devices")]
        no_devices: bool,
        /// Check connected devices (the default)
        #[arg(long, overrides_with = "no_devices", hide = true)]
        devices: bool,
        /// Seconds to wait for devices to appear.
        #[arg(long, default_value_t = 3.0)]
        device_timeout: f64,
    },
    /// List devices
    ///
    /// Lists the devices plugged in with a cable, and the devices paired for Wi-Fi (with
    /// compote wifi enable) that answer on the local network.
    Devices(device::DevicesArgs),
    /// Launch an installed app
    ///
    /// Launches the app and returns. With --console, follows its output, log messages and
    /// crash report until it exits, like `compote dev`.
    ///
    /// The first launch downloads Apple's developer disk image (17 MB) and mounts it on the
    /// device. The device must be unlocked.
    Launch(device::LaunchArgs),
    /// Debug the app on the device with lldb
    ///
    /// Builds the project in the current directory, signs and installs it, launches it stopped
    /// before its first instruction, and opens the lldb of the Swift toolchain on it. With an
    /// app, debugs that installed one instead; with --attach, the one that is running.
    ///
    /// Quitting lldb leaves the app running. The device must be unlocked, with Developer Mode
    /// on, and the app signed for development, as compote signs them.
    ///
    /// With --dap, an editor such as VS Code debugs the app through compote: see
    /// docs/commands.md for its launch.json.
    Debug(device::debug::DebugArgs),
    /// Stream an app's logs from a device
    ///
    /// Streams the device's system log, keeping only the lines of the chosen app. Without an
    /// argument, the app is taken from compote.yml in the current directory.
    ///
    /// Messages written with Logger, os_log or NSLog appear here. Swift's print() writes to
    /// the app's standard output, which iOS doesn't log. Messages that system frameworks log
    /// inside the app are hidden unless you pass --frameworks.
    ///
    /// Press Ctrl-C to stop.
    Logs(device::LogsArgs),
    /// Show an app's crash reports from a device
    ///
    /// Lists the app's crash reports, newest first, and shows the latest one: what happened
    /// and the crashed thread's backtrace. Without an argument, the app is taken from
    /// compote.yml in the current directory.
    ///
    /// Reports are copied to the current directory, or the folder given with --out.
    Crashes(device::CrashesArgs),
    /// Install an ipa file to your device
    ///
    /// Signs a copy of the .app or .ipa for the device with your Apple ID, then installs it.
    Install(device::manage::InstallArgs),
    /// Copy an installed app back from the device
    ///
    /// Copies the .app as it is installed, code signature included, to a directory, from any
    /// computer the device trusts. The app is restarted, made to copy itself, then closed:
    /// what it hadn't saved is lost. The device must be unlocked, with Developer Mode on.
    ///
    /// Only for apps signed for development, as compote signs them: apps from the App Store
    /// can't be fetched. A file that is already there is never replaced.
    Fetch(device::fetch::FetchArgs),
    /// Sign again and reinstall the apps whose signature is about to end
    ///
    /// Apps signed with a free Apple account stop opening after 7 days. This signs those that
    /// compote installed from this computer and that end within a day, as they were last
    /// installed, without building them, and installs them over themselves: they keep their
    /// data. An app you removed from the device is not put back.
    ///
    /// It asks nothing and registers no App ID, so it can run on a timer: docs/commands.md has
    /// examples. Exits with 0 when nothing is left to refresh, 1 when an app could not be
    /// refreshed, and 3 when you must log in again.
    Refresh(refresh::RefreshArgs),
    /// Uninstall an installed app
    Uninstall(device::manage::UninstallArgs),
    /// Show a device's name, model, iOS version, battery and storage
    ///
    /// Reads them over USB or Wi-Fi, with the device's Wi-Fi address and UDID. A value the
    /// device doesn't give is left out. Fails when the device can't be reached, rather than
    /// waiting for it.
    Info(device::info::InfoArgs),
    /// List or copy the photos and videos of a device
    ///
    /// Reads the photo library over USB or Wi-Fi, without changing anything on the device.
    /// Photos kept only in iCloud are not on the device, so they are left out.
    Photos {
        #[command(subcommand)]
        command: device::photos::PhotosCommand,
    },
    /// Record what a device sends and receives, for Wireshark
    ///
    /// A capture holds private data of the device's owner: look at what is in it before you
    /// give it to anyone.
    Capture {
        #[command(subcommand)]
        command: device::capture::CaptureCommand,
    },
    /// Restart a device
    ///
    /// Restarts the device, over USB or Wi-Fi. Fails when it can't be reached, rather than
    /// waiting for it.
    Reboot(device::power::RebootArgs),
    /// Switch off a device
    ///
    /// Switches off the device, over USB or Wi-Fi, after asking for confirmation: compote
    /// can't switch it on again. Without a terminal to ask on, --yes is required. Fails when
    /// the device can't be reached, rather than waiting for it.
    Shutdown(device::power::ShutdownArgs),
    /// Pair devices for Wi-Fi
    ///
    /// Pairing is done once per device, with its USB cable plugged in. Once paired, a device
    /// on the same network can be used without its cable.
    Wifi {
        #[command(subcommand)]
        command: device::manage::WifiCommand,
    },
    /// Manage what compote left on the Apple Watch paired with an iPhone
    Watch {
        #[command(subcommand)]
        command: device::watch::WatchCommand,
    },
    /// Create a new iOS app project
    ///
    /// Creates a Swift package ready to build with `compote dev`: app sources, compote.yml, a
    /// git repository, editor support and a README.
    ///
    /// The bundle ID is <organization ID>.<name>. compote asks for your organization ID once
    /// (for example com.yourname) and remembers it.
    New(NewArgs),
    /// Build and run the app in the current directory
    ///
    /// Builds the app, signs it for the device, installs it and launches it, then follows its
    /// output, logs and crash report (same as `compote dev run`). With --watch, builds,
    /// installs and relaunches it again each time a file of the project is saved.
    #[command(args_conflicts_with_subcommands = true)]
    Dev {
        #[command(subcommand)]
        command: Option<DevCommand>,
        #[command(flatten)]
        run: dev::RunArgs,
    },
    /// Manage the Darwin SDK built from Xcode.xip
    ///
    /// `compote sdk <path>` is short for `compote sdk install <path>`.
    #[command(
        args_conflicts_with_subcommands = true,
        subcommand_negates_reqs = true,
        arg_required_else_help = true
    )]
    Sdk {
        #[command(subcommand)]
        command: Option<SdkCommand>,
        #[command(flatten)]
        install: Option<SdkInstallArgs>,
    },
    /// See which App IDs your apps are signed under, for free Apple accounts at their limit
    #[command(name = "app-id")]
    AppId {
        #[command(subcommand)]
        command: appid::cli::AppIdCommand,
    },
    /// Manage Apple's Metal compiler, which apps with .metal shaders need
    MetalToolchain {
        #[command(subcommand)]
        command: metal::MetalCommand,
    },
    /// Log in with your Apple ID, show the login, or log out
    ///
    /// `compote auth` is short for `compote auth login`.
    #[command(args_conflicts_with_subcommands = true)]
    Auth {
        #[command(subcommand)]
        command: Option<AuthCommand>,
        #[command(flatten)]
        login: LoginArgs,
    },
    /// Interact with Apple Developer Services
    Ds {
        #[command(subcommand)]
        command: DsCommand,
    },
}

#[derive(Subcommand)]
enum DsCommand {
    /// Interact with development teams
    Teams {
        #[command(subcommand)]
        command: Option<DsTeams>,
    },
    /// Interact with certificates
    Certificates {
        #[command(subcommand)]
        command: Option<DsCertificates>,
    },
    /// Interact with bundle identifiers
    Identifiers {
        #[command(subcommand)]
        command: Option<DsIdentifiers>,
    },
    /// Interact with devices
    Devices {
        #[command(subcommand)]
        command: Option<DsDevices>,
    },
    /// Interact with profiles
    Profiles {
        #[command(subcommand)]
        command: Option<DsProfiles>,
    },
    /// Test out Anisette data
    Anisette,
}

// Each `ds` group lists by default, as in Swift, where `list` is its default subcommand.
#[derive(Subcommand)]
enum DsTeams {
    /// List teams
    List,
}

#[derive(Subcommand)]
enum DsCertificates {
    /// List certificates
    List,
}

#[derive(Subcommand)]
enum DsIdentifiers {
    /// List bundle identifiers
    List,
}

#[derive(Subcommand)]
enum DsDevices {
    /// List devices
    List,
}

#[derive(Subcommand)]
enum DsProfiles {
    /// List profiles
    List,
}

#[derive(Args)]
struct NewArgs {
    /// Project name. Letters, digits, '_' and '-'.
    name: Option<String>,
    /// Starting point.
    #[arg(short, long, value_enum, default_value = "app")]
    template: new::Template,
    /// Bundle ID of the app. Overrides --org-id.
    #[arg(long = "bundle-id")]
    bundle_id: Option<String>,
    /// Organization ID in reverse-DNS form, e.g. com.yourname. Remembered for next time.
    #[arg(long = "org-id")]
    org_id: Option<String>,
    /// Do not initialize a git repository.
    #[arg(long, overrides_with = "git")]
    no_git: bool,
    /// Initialize a git repository (the default)
    #[arg(long, overrides_with = "no_git", hide = true)]
    git: bool,
    /// Skip setup steps.
    ///
    /// By default, this command first invokes `compote setup` to complete any missing setup
    /// steps, like authenticating and installing the SDK. Use this flag to always skip setup.
    #[arg(long)]
    skip_setup: bool,
}

#[derive(Subcommand)]
enum SdkCommand {
    /// Install the Darwin SDK from Xcode.xip, Xcode.app or a darwin.xtoolsdk
    ///
    /// Copies the developer files of Xcode (download Xcode.xip from
    /// https://developer.apple.com/download/all/?q=Xcode) into compote's config directory. An
    /// SDK that is already installed stays in place until the new one is complete.
    Install(SdkInstallArgs),
    /// Build a slim darwin.xtoolsdk from Xcode.xip or Xcode.app, to install elsewhere
    Build {
        /// Path to Xcode.xip or Xcode.app
        path: std::path::PathBuf,
        /// Directory to write darwin.xtoolsdk in
        output_dir: std::path::PathBuf,
        /// The processor of the computers the SDK is for, which run the same system as this one
        #[arg(long, value_enum, default_value = "auto")]
        arch: sdk::Arch,
        /// Directory with bin/ld64.lld (and optionally OpenAppleMacrosServer and plugins/)
        /// to use instead of compote's
        #[arg(long)]
        toolset: Option<std::path::PathBuf>,
    },
    /// Update the installed Darwin SDK to this version of compote (not a slim one)
    Update {
        /// Directory with bin/ld64.lld (and optionally OpenAppleMacrosServer and plugins/)
        /// to use instead of compote's
        #[arg(long)]
        toolset: Option<std::path::PathBuf>,
    },
    /// Show the installed Darwin SDK
    Status,
    /// Remove the installed Darwin SDK
    Remove,
}

#[derive(Args)]
struct SdkInstallArgs {
    /// Path to Xcode.xip, Xcode.app, or a darwin.xtoolsdk of `compote sdk build`
    path: std::path::PathBuf,
    /// Keep all of Xcode's developer files, so that `compote sdk update` works. It uses
    /// about four times the disk space
    #[arg(long)]
    full: bool,
    /// Install a slim SDK, with only the iOS, watchOS, iOS Simulator and macOS SDKs and the
    /// Swift libraries. This is the default
    #[arg(long, conflicts_with = "full")]
    slim: bool,
    /// Report what would be installed, writing nothing
    #[arg(long)]
    dry_run: bool,
    /// Directory with bin/ld64.lld (and optionally OpenAppleMacrosServer and plugins/)
    /// to use instead of compote's
    #[arg(long)]
    toolset: Option<std::path::PathBuf>,
    /// List every path left out
    #[arg(short, long)]
    verbose: bool,
}

#[derive(Args)]
struct LoginArgs {
    /// Apple ID email; asked for when omitted
    #[arg(short = 'u', long, visible_alias = "username")]
    apple_id: Option<String>,
    /// Apple ID password; asked for when omitted
    #[arg(short, long)]
    password: Option<String>,
    /// Login mode; asked for when omitted
    #[arg(short, long, value_enum)]
    mode: Option<AuthMode>,
    /// Log in again even when a login is saved
    #[arg(long)]
    force: bool,
}

#[derive(Subcommand)]
enum AuthCommand {
    /// Log in with your Apple ID (password, then two-factor code)
    Login(LoginArgs),
    /// Show the saved login
    Status,
    /// Forget the saved login
    Logout {
        /// Reset 2-factor authentication data
        ///
        /// This resets the "pseudo-device" that compote presents itself as when authenticating
        /// with Apple using the password login mode.
        ///
        /// Effectively, this means you will be prompted to complete 2-factor authentication
        /// again the next time you log in.
        #[arg(short, long = "reset-2fa")]
        reset_2fa: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum AuthMode {
    /// API Key (requires paid Apple Developer Program membership)
    Key,
    /// Password (works with any Apple ID but uses private APIs)
    Password,
}

impl AuthMode {
    const ALL: [AuthMode; 2] = [AuthMode::Key, AuthMode::Password];

    fn description(self) -> &'static str {
        match self {
            AuthMode::Key => "API Key (requires paid Apple Developer Program membership)",
            AuthMode::Password => "Password (works with any Apple ID but uses private APIs)",
        }
    }
}

#[derive(Subcommand)]
enum DevCommand {
    /// Build and run iOS app
    ///
    /// Builds the app in the current directory, signs it for the device, installs it and
    /// launches it, then follows its output, logs and crash report until it exits or Ctrl-C
    /// is pressed. With --watch, builds, installs and relaunches it again each time a file of
    /// the project is saved: saves made during a build start one more build once it ends, and
    /// a failed build waits for the next save.
    Run(dev::RunArgs),
    /// Build iOS app
    ///
    /// Builds the Xcode workspace or project, or the Swift package, in the current directory
    /// into compote/<Product>.app.
    Build(BuildArgs),
    /// Generate an Xcode project for a Swift package
    ///
    /// Writes compote/<Product>.xcworkspace, to open the app in Xcode.
    GenerateXcodeProject,
    /// Sign a built app for a device with your Apple ID
    ///
    /// Registers the device and an App ID per bundle, gets the development certificate and
    /// signs the app in place with their profiles.
    Sign(SignArgs),
    /// Not there yet: the build server of editors, which 0.1.0 had
    #[command(hide = true)]
    BuildServer {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Args)]
struct SignArgs {
    #[command(flatten)]
    app_ids: appid::cli::AppIdArgs,
    /// The .app to sign, in place
    app: std::path::PathBuf,
    /// UDID of the device the app is for
    #[arg(long)]
    udid: String,
    /// UDID of the Apple Watch the app's watch app is for. Can be repeated.
    #[arg(long)]
    watch_udid: Vec<String>,
    /// Name the device is registered under, the first time
    #[arg(long, default_value = "compote device")]
    device_name: String,
}

impl SignArgs {
    fn destination(&self) -> appid::Destination {
        let watches = self.watch_udid.iter().map(|udid| Watch {
            udid: udid.clone(),
            name: None,
            model: None,
            version: None,
        });
        appid::Destination {
            udid: self.udid.clone(),
            name: self.device_name.clone(),
            installed: None,
            watches: (!self.watch_udid.is_empty()).then(|| watches.collect()),
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Configuration {
    Debug,
    Release,
}

/// Options for Xcode projects, of `dev build` and `dev run`.
#[derive(Args, Clone, Default)]
pub struct XcodeArgs {
    /// Xcode scheme to build (defaults to 'scheme' in compote.yml, then to the only app)
    #[arg(long)]
    pub scheme: Option<String>,
    /// What to do with the shell script phases of an Xcode project
    ///
    /// They run commands of the project on this computer: a build that has some stops until you
    /// choose.
    #[arg(long, value_enum)]
    pub scripts: Option<xcode::Scripts>,
}

#[derive(Args)]
struct BuildArgs {
    #[command(flatten)]
    app_ids: appid::cli::AppIdArgs,
    #[command(flatten)]
    xcode: XcodeArgs,
    /// Build with configuration
    #[arg(short, long, value_enum, default_value = "debug")]
    configuration: Configuration,
    /// Verbose output
    #[arg(short, long)]
    verbose: bool,
    /// Environment from compote.yml to build (defaults to its defaultEnvironment)
    #[arg(long = "env")]
    environment: Option<String>,
    /// Custom target triple to build for (defaults to 'arm64-apple-ios')
    #[arg(long)]
    triple: Option<String>,
    /// Codesign the built app
    ///
    /// Signs it with your Apple ID's development certificate and the team's profiles, for the
    /// devices the team has registered.
    #[arg(short, long)]
    sign: bool,
    /// Output a .ipa file instead of a .app
    #[arg(short, long)]
    ipa: bool,
}

fn main() -> ExitCode {
    pipe::guard(run)
}

/// What the Swift compote read in the environment and this one doesn't, with what to do.
fn outdated_variables(variable: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let set = |name: &str| {
        ["COMPOTE_", "XTL_"].iter().find_map(|prefix| {
            let name = format!("{prefix}{name}");
            variable(&name).map(|value| (name, value))
        })
    };
    let mut warnings = Vec::new();
    if let Some((name, value)) = set("HTTP_PROXY") {
        warnings.push(format!(
            "warning: {name} is no longer read. Set HTTPS_PROXY=http://{value} instead."
        ));
    }
    if let Some((name, value)) = set("ANISETTE_PROVIDER")
        && value != "local"
    {
        warnings.push(format!(
            "warning: {name} is no longer read: Anisette is always generated on this computer."
        ));
    }
    warnings
}

/// The login asked for, with `auth login` or `auth` alone; else the other subcommand.
fn login_args(command: Option<AuthCommand>, login: LoginArgs) -> Result<LoginArgs, AuthCommand> {
    match command {
        None => Ok(login),
        Some(AuthCommand::Login(login)) => Ok(login),
        Some(other) => Err(other),
    }
}

fn run() -> ExitCode {
    let cli = Cli::parse();
    for warning in outdated_variables(|name| std::env::var(name).ok()) {
        eprintln!("{warning}");
    }
    let result = match cli.command {
        Command::Setup {
            accept_msvc_license,
            airdrop: false,
        } => setup::run(false, accept_msvc_license),
        #[cfg(target_os = "linux")]
        Command::Setup { airdrop: true, .. } => airdrop::setup(),
        #[cfg(not(target_os = "linux"))]
        Command::Setup { airdrop: true, .. } => Err(anyhow::anyhow!(
            "compote uses the Wi-Fi card for AirDrop on Linux only"
        )),
        Command::Doctor {
            no_devices,
            devices: _,
            device_timeout,
        } => match doctor::run(&doctor::Options {
            devices: !no_devices,
            device_timeout,
        }) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::FAILURE,
            Err(error) => Err(error),
        },
        Command::Devices(args) => device::devices(args),
        Command::Launch(args) => match device::launch(args) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::FAILURE,
            Err(error) => Err(error),
        },
        Command::Debug(args) => match device::debug::debug(args) {
            Ok(code) => return code,
            Err(error) => Err(error),
        },
        Command::Logs(args) => device::logs(args),
        Command::Crashes(args) => device::crashes(args),
        Command::Install(args) => match device::manage::install(args) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::FAILURE,
            Err(error) => Err(error),
        },
        Command::Fetch(args) => device::fetch::fetch(args),
        Command::Refresh(args) => match refresh::run(args) {
            Ok(code) => return code,
            Err(error) => Err(error),
        },
        Command::Uninstall(args) => device::manage::uninstall(args),
        Command::Info(args) => device::info::info(args),
        Command::Photos { command } => device::photos::photos(command),
        Command::Capture { command } => device::capture::capture(command),
        Command::Reboot(args) => device::power::reboot(args),
        Command::Shutdown(args) => device::power::shutdown(args),
        Command::Wifi { command } => device::manage::wifi(command),
        Command::Watch { command } => device::watch::watch(command),
        Command::New(args) => new::run(&new::Options {
            name: args.name,
            template: args.template,
            bundle_id: args.bundle_id,
            org_id: args.org_id,
            git: !args.no_git,
            skip_setup: args.skip_setup,
        }),
        Command::Dev {
            command: None,
            run: args,
        }
        | Command::Dev {
            command: Some(DevCommand::Run(args)),
            ..
        } => match dev::run(args) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::FAILURE,
            Err(error) => Err(error),
        },
        Command::Dev {
            command: Some(DevCommand::Build(args)),
            ..
        } => dev_build(args),
        Command::Dev {
            command: Some(DevCommand::GenerateXcodeProject),
            ..
        } => build::generate_xcode_project(std::path::Path::new("."))
            .map(|workspace| println!("Wrote to {}", workspace.display())),
        Command::Dev {
            command: Some(DevCommand::Sign(args)),
            ..
        } => devsign::sign(&args.app, args.destination(), &args.app_ids)
            .map(|_| println!("Signed {}", args.app.display())),
        Command::Dev {
            command: Some(DevCommand::BuildServer { .. }),
            ..
        } => Err(anyhow::anyhow!(NO_BUILD_SERVER)),
        Command::AppId { command } => appid::cli::run(command),
        Command::MetalToolchain { command } => metal::run(&command),
        Command::Sdk { command, install } => match command
            .or(install.map(SdkCommand::Install))
            .expect("clap asks for a subcommand or a path")
        {
            SdkCommand::Install(args) => sdk::install(&sdk::InstallOptions {
                path: args.path,
                slim: !args.full,
                dry_run: args.dry_run,
                toolset: args.toolset,
                verbose: args.verbose,
            }),
            SdkCommand::Build {
                path,
                output_dir,
                arch,
                toolset,
            } => sdk::build(&path, &output_dir, arch, toolset),
            SdkCommand::Update { toolset } => sdk::update(toolset.as_deref()),
            SdkCommand::Status => sdk::status(),
            SdkCommand::Remove => sdk::remove(),
        },
        Command::Auth { command, login } => match login_args(command, login) {
            Ok(login) => auth_command(AuthCommand::Login(login)),
            Err(other) => auth_command(other),
        },
        Command::Ds { command } => match command {
            DsCommand::Teams { .. } => ds::teams(),
            DsCommand::Certificates { .. } => ds::list(ds::Resource::Certificates),
            DsCommand::Identifiers { .. } => ds::list(ds::Resource::Identifiers),
            DsCommand::Devices { .. } => ds::list(ds::Resource::Devices),
            DsCommand::Profiles { .. } => ds::list(ds::Resource::Profiles),
            DsCommand::Anisette => ds::anisette(),
        },
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// `compote dev build`: builds the app, then signs it with `--sign` and packs it with `--ipa`,
/// as Swift's `DevBuildCommand`.
fn dev_build(args: BuildArgs) -> anyhow::Result<()> {
    if !args.sign && args.app_ids.app_id.is_some() {
        anyhow::bail!("--app-id is for signing: add --sign");
    }
    if args.sign {
        // Checked before building, as Swift does.
        let config = paths::config_directory()?;
        if matches!(auth::token::load(&config)?, auth::token::Loaded::None) {
            anyhow::bail!("`build --sign` requires logging in with `compote auth`");
        }
        auth::token::saved(&config)?;
    }
    let options = build::BuildOptions {
        release: matches!(args.configuration, Configuration::Release),
        verbose: args.verbose,
        environment: args.environment,
        triple: args.triple,
        scheme: args.xcode.scheme,
        scripts: args.xcode.scripts,
    };
    let app = build::build(std::path::Path::new("."), &options)?.app;
    if args.sign {
        devsign::sign_for_team(&app, &args.app_ids)?;
    }
    let output = if args.ipa { ipa::package(&app)? } else { app };
    println!("Wrote to {}", output.display());
    Ok(())
}

fn auth_command(command: AuthCommand) -> anyhow::Result<()> {
    use auth::token::{self, Loaded};
    let config = paths::config_directory()?;
    match command {
        AuthCommand::Status => {
            match token::load(&config)? {
                Loaded::None => println!("Not logged in."),
                Loaded::Xcode(t) => print_login(&t),
                Loaded::OtherProvider(t) => {
                    print_login(&t);
                    println!("(made by another compote: log in again with `compote auth login`)");
                }
                Loaded::AppStoreConnect => println!("Logged in with an App Store Connect key."),
            }
            Ok(())
        }
        AuthCommand::Logout { reset_2fa } => {
            print!("{}", logout(&config, reset_2fa)?);
            Ok(())
        }
        AuthCommand::Login(LoginArgs {
            apple_id,
            password,
            mode,
            force,
        }) => {
            if !force
                && let Loaded::Xcode(t) = token::load(&config)?
                && !t.is_expired()
            {
                println!("Already logged in (`compote auth login --force` to log in again).");
                print_login(&t);
                return Ok(());
            }
            login(
                &config,
                LoginOptions {
                    apple_id,
                    password,
                    mode,
                },
            )
        }
    }
}

/// `compote auth logout`: forgets the login and, with `reset_2fa`, the Anisette device.
/// Returns what to print.
fn logout(config: &std::path::Path, reset_2fa: bool) -> anyhow::Result<String> {
    let mut out = String::from(if auth::token::clear(config)? {
        "Logged out.\n"
    } else {
        "Not logged in.\n"
    });
    if reset_2fa {
        auth::forget_device(config)?;
        out.push_str("Forgot device.\n");
    }
    Ok(out)
}

/// What `compote auth login` was given; what is missing is asked for.
#[derive(Default)]
pub struct LoginOptions {
    pub apple_id: Option<String>,
    pub password: Option<String>,
    pub mode: Option<AuthMode>,
}

/// Logs in, in the mode given or chosen, and saves the login.
fn login(config: &std::path::Path, options: LoginOptions) -> anyhow::Result<()> {
    let mode = match options.mode {
        Some(mode) => mode,
        None => choose_mode(&mut |label| prompt(label).map_err(Into::into))?,
    };
    match mode {
        AuthMode::Key => {
            let key = key_login(&mut |label| prompt(label).map_err(Into::into))?;
            auth::token::save_app_store_connect(config, &key)?;
            println!("Logged in.");
            println!("- ASC key ID: {}", key.id);
            println!("- Issuer ID: {}", key.issuer_id);
            println!(
                "compote doesn't sign apps with such a key yet: for that, log in with your Apple \
                 ID, `compote auth login --mode password`."
            );
            Ok(())
        }
        AuthMode::Password => password_login(
            config,
            options.apple_id,
            options.password,
            &mut |label| prompt(label).map_err(Into::into),
            |apple_id, password| {
                let runtime = auth::runtime()?;
                runtime.block_on(auth::login(
                    config,
                    apple_id,
                    password,
                    two_factor,
                    choose_team,
                ))
            },
        ),
    }
}

type Prompt<'a> = dyn FnMut(&str) -> anyhow::Result<String> + 'a;

/// Asks for the login mode as Swift's `Console.choose`: the modes numbered from 0.
fn choose_mode(read: &mut Prompt) -> anyhow::Result<AuthMode> {
    println!("Select login mode");
    for (index, mode) in AuthMode::ALL.iter().enumerate() {
        println!("{index}: {}", mode.description());
    }
    let last = AuthMode::ALL.len() - 1;
    loop {
        if let Ok(choice) = read(&format!("Choice (0-{last}): "))?.parse::<usize>()
            && let Some(mode) = AuthMode::ALL.get(choice)
        {
            return Ok(*mode);
        }
    }
}

/// Asks until the answer is not empty, as Swift's `Console.promptRequired`.
fn prompt_required(read: &mut Prompt, label: &str) -> anyhow::Result<String> {
    loop {
        let answer = read(label)?.trim().to_owned();
        if !answer.is_empty() {
            return Ok(answer);
        }
    }
}

/// `--mode key`: an App Store Connect API key, checked to be a P-256 private key.
fn key_login(read: &mut Prompt) -> anyhow::Result<auth::token::AscKey> {
    let id = prompt_required(read, "Key ID: ")?;
    let issuer_id = prompt_required(read, "Issuer ID: ")?;
    let path = prompt_required(read, "Key path: ")?;
    let pem = std::fs::read_to_string(&path)
        .map_err(|e| anyhow::anyhow!("Could not read the key {path}: {e}"))?;
    check_p256_key(&pem).map_err(|e| anyhow::anyhow!("Key is invalid: {e}"))?;
    Ok(auth::token::AscKey { id, issuer_id, pem })
}

/// Accepts a PKCS#8 (`.p8`, as App Store Connect gives) or SEC1 P-256 private key.
fn check_p256_key(pem: &str) -> Result<(), String> {
    use p256::pkcs8::DecodePrivateKey;
    if p256::SecretKey::from_pkcs8_pem(pem).is_ok() {
        return Ok(());
    }
    p256::SecretKey::from_sec1_pem(pem)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// `--mode password`: the Apple ID and password, given or asked for, sent to Apple by `apple`;
/// the login it returns is saved.
fn password_login(
    config: &std::path::Path,
    apple_id: Option<String>,
    password: Option<String>,
    read: &mut Prompt,
    apple: impl FnOnce(
        &str,
        &str,
    ) -> anyhow::Result<(
        auth::XcodeToken,
        isideload::dev::developer_session::DeveloperTeam,
    )>,
) -> anyhow::Result<()> {
    let apple_id = match apple_id {
        Some(id) => id,
        None => prompt_required(read, "Apple ID: ")?,
    };
    let password = match password {
        Some(password) => password,
        None => rpassword::prompt_password("Password: ")?,
    };
    if password.is_empty() {
        anyhow::bail!("Password cannot be empty.");
    }
    println!("Your password goes only to Apple. Anisette is generated on this machine.");
    let (login, team) = apple(&apple_id, &password)?;
    auth::token::save(config, &login)?;
    println!(
        "Logged in. Team: {} ({})",
        team.name.as_deref().unwrap_or("?"),
        team.team_id
    );
    print_login(&login);
    Ok(())
}

fn print_login(token: &auth::XcodeToken) {
    println!("- Apple ID: {}", token.apple_id);
    println!("- Team ID: {}", token.team_id);
    let days = (token.expiry_unix()
        - std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0))
        / 86_400.0;
    if days > 0.0 {
        println!("- Token expires in {days:.0} days");
    } else {
        println!("- Token expired: log in again with `compote auth login`");
    }
}

fn prompt(label: &str) -> std::io::Result<String> {
    use std::io::Write;
    eprint!("{label}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

fn choose_team(
    teams: &[isideload::dev::developer_session::DeveloperTeam],
) -> anyhow::Result<usize> {
    if teams.len() == 1 {
        return Ok(0);
    }
    for (index, team) in teams.iter().enumerate() {
        eprintln!(
            "  [{}] {} ({})",
            index + 1,
            team.name.as_deref().unwrap_or("?"),
            team.team_id
        );
    }
    let choice: usize = prompt("Team: ")?.parse()?;
    anyhow::ensure!((1..=teams.len()).contains(&choice), "No team {choice}");
    Ok(choice - 1)
}

async fn two_factor(
    params: isideload::auth::apple_account::TwoFactorCallbackParams,
) -> Result<isideload::auth::apple_account::TwoFactorCallbackResponse, rootcause::Report> {
    use isideload::auth::apple_account::TwoFactorCallbackResponse;
    if let Some(error) = params.last_error {
        eprintln!("Two-factor: {error}");
    }
    let code = prompt("Code shown on your trusted device (empty to get it by SMS): ")?;
    if !code.is_empty() {
        return Ok(TwoFactorCallbackResponse::SubmitCode(code));
    }
    for number in &params.numbers {
        eprintln!("  {number:?}");
    }
    let id = prompt("Trusted phone number id: ")?;
    Ok(TwoFactorCallbackResponse::SendSms(id.parse().unwrap_or(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(args).unwrap_or_else(|e| panic!("{args:?}: {e}"))
    }

    #[test]
    fn login_takes_swift_s_options() {
        for args in [
            &[
                "compote", "auth", "login", "-u", "a@b.c", "-p", "pw", "-m", "password",
            ][..],
            &[
                "compote",
                "auth",
                "login",
                "--username",
                "a@b.c",
                "--password",
                "pw",
                "--mode",
                "password",
            ],
        ] {
            let Command::Auth {
                command:
                    Some(AuthCommand::Login(LoginArgs {
                        apple_id,
                        password,
                        mode,
                        ..
                    })),
                ..
            } = parse(args).command
            else {
                panic!("not auth login");
            };
            assert_eq!(apple_id.as_deref(), Some("a@b.c"));
            assert_eq!(password.as_deref(), Some("pw"));
            assert_eq!(mode, Some(AuthMode::Password));
        }
        let Command::Auth {
            command: Some(AuthCommand::Login(LoginArgs { mode, .. })),
            ..
        } = parse(&["compote", "auth", "login", "-m", "key"]).command
        else {
            panic!("not auth login");
        };
        assert_eq!(mode, Some(AuthMode::Key));
        assert!(Cli::try_parse_from(["compote", "auth", "login", "-m", "token"]).is_err());
    }

    #[test]
    fn logout_takes_reset_2fa() {
        for flag in ["-r", "--reset-2fa"] {
            assert!(matches!(
                parse(&["compote", "auth", "logout", flag]).command,
                Command::Auth {
                    command: Some(AuthCommand::Logout { reset_2fa: true }),
                    ..
                }
            ));
        }
        assert!(matches!(
            parse(&["compote", "auth", "logout"]).command,
            Command::Auth {
                command: Some(AuthCommand::Logout { reset_2fa: false }),
                ..
            }
        ));
    }

    #[test]
    fn build_takes_sign_and_ipa() {
        for args in [
            &["compote", "dev", "build", "-s", "-i"][..],
            &["compote", "dev", "build", "--sign", "--ipa"],
        ] {
            let Command::Dev {
                command: Some(DevCommand::Build(build)),
                ..
            } = parse(args).command
            else {
                panic!("not dev build");
            };
            assert!(build.sign && build.ipa);
        }
    }

    #[test]
    fn ds_groups_list_by_default() {
        for args in [
            &["compote", "ds", "teams"][..],
            &["compote", "ds", "teams", "list"],
            &["compote", "ds", "certificates"],
            &["compote", "ds", "certificates", "list"],
            &["compote", "ds", "identifiers", "list"],
            &["compote", "ds", "devices", "list"],
            &["compote", "ds", "profiles", "list"],
            &["compote", "ds", "anisette"],
        ] {
            assert!(matches!(parse(args).command, Command::Ds { .. }));
        }
        assert!(Cli::try_parse_from(["compote", "ds", "devices", "add"]).is_err());
    }

    /// Answers prompts from a list, recording the labels.
    fn answers<'a>(
        answers: &'a [&'a str],
        labels: &'a mut Vec<String>,
    ) -> impl FnMut(&str) -> anyhow::Result<String> + 'a {
        let mut next = answers.iter();
        move |label| {
            labels.push(label.to_owned());
            Ok(next.next().expect("no more answers").to_string())
        }
    }

    fn team() -> isideload::dev::developer_session::DeveloperTeam {
        isideload::dev::developer_session::DeveloperTeam {
            name: Some("Test".into()),
            team_id: "TEAMID1234".into(),
            r#type: None,
            status: None,
        }
    }

    #[test]
    fn a_given_password_is_used_without_asking() {
        let dir = tempfile::tempdir().unwrap();
        let mut labels = vec![];
        let mut sent = None;
        password_login(
            dir.path(),
            Some("a@b.c".into()),
            Some("pw".into()),
            &mut answers(&[], &mut labels),
            |id, pw| {
                sent = Some((id.to_owned(), pw.to_owned()));
                Ok((
                    auth::XcodeToken::new(id, "ad", "tok", 4_102_444_800_000, "TEAMID1234"),
                    team(),
                ))
            },
        )
        .unwrap();
        assert!(labels.is_empty());
        assert_eq!(sent, Some(("a@b.c".into(), "pw".into())));
        assert!(matches!(
            auth::token::load(dir.path()).unwrap(),
            auth::token::Loaded::Xcode(t) if t.apple_id == "a@b.c"
        ));
    }

    #[test]
    fn the_apple_id_is_asked_for_and_an_empty_password_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut labels = vec![];
        let error = password_login(
            dir.path(),
            None,
            Some(String::new()),
            &mut answers(&["", "a@b.c"], &mut labels),
            |_, _| panic!("an empty password reached Apple"),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "Password cannot be empty.");
        assert_eq!(labels, ["Apple ID: ", "Apple ID: "]);
        assert!(matches!(
            auth::token::load(dir.path()).unwrap(),
            auth::token::Loaded::None
        ));
    }

    #[test]
    fn the_mode_is_chosen_by_number_from_zero() {
        let mut labels = vec![];
        let mode = choose_mode(&mut answers(&["2", "x", "1"], &mut labels)).unwrap();
        assert_eq!(mode, AuthMode::Password);
        assert_eq!(labels, ["Choice (0-1): "; 3]);
        assert_eq!(
            choose_mode(&mut answers(&["0"], &mut vec![])).unwrap(),
            AuthMode::Key
        );
    }

    /// A throwaway P-256 key made from a fixed scalar: not anyone's key.
    fn test_key_pem() -> String {
        use p256::pkcs8::EncodePrivateKey;
        p256::SecretKey::from_slice(&[7u8; 32])
            .unwrap()
            .to_pkcs8_pem(p256::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string()
    }

    #[test]
    fn key_mode_reads_and_checks_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("AuthKey.p8");
        std::fs::write(&path, test_key_pem()).unwrap();
        let path = path.to_string_lossy().into_owned();
        let mut labels = vec![];
        let key = key_login(&mut answers(&["KEY ", "ISSUER", &path], &mut labels)).unwrap();
        assert_eq!(labels, ["Key ID: ", "Issuer ID: ", "Key path: "]);
        assert_eq!((key.id.as_str(), key.issuer_id.as_str()), ("KEY", "ISSUER"));
        assert_eq!(key.pem, test_key_pem());

        let bad = dir.path().join("bad.p8");
        std::fs::write(
            &bad,
            "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
        )
        .unwrap();
        let bad = bad.to_string_lossy().into_owned();
        let error = key_login(&mut answers(&["K", "I", &bad], &mut vec![])).unwrap_err();
        assert!(error.to_string().starts_with("Key is invalid: "), "{error}");
    }

    #[test]
    fn logout_with_reset_forgets_the_device_too() {
        let dir = tempfile::tempdir().unwrap();
        let token = auth::XcodeToken::new("a@b.c", "ad", "tok", 4_102_444_800_000, "T");
        auth::token::save(dir.path(), &token).unwrap();
        let state = dir
            .path()
            .join("isideload")
            .join(isideload::anisette::remote_v3::ANISETTE_STATE_KEY);
        std::fs::create_dir_all(state.parent().unwrap()).unwrap();
        std::fs::write(&state, b"state").unwrap();

        assert_eq!(logout(dir.path(), false).unwrap(), "Logged out.\n");
        assert!(state.exists());
        assert_eq!(
            logout(dir.path(), true).unwrap(),
            "Not logged in.\nForgot device.\n"
        );
        assert!(!state.exists());
    }
}
