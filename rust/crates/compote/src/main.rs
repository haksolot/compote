//! compote, Rust implementation (work in progress).
//!
//! The working implementation lives in `swift/`. This crate replaces it subcommand
//! by subcommand; see ROADMAP.md (Phase 2).

mod auth;
mod build;
mod dev;
mod device;
mod devsign;
mod doctor;
mod new;
mod paths;
mod sdk;
mod setup;
mod toolchain;
mod watch;

use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(name = "compote", version = concat!(env!("CARGO_PKG_VERSION"), " (rust, preview)"))]
#[command(about = "Build, sign and run native iOS apps (Rust implementation, preview)")]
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
    },
    /// Check that everything compote needs is ready
    ///
    /// Checks the Swift toolchain, usbmuxd, your Apple login, the iOS SDK and connected
    /// devices, and tells you how to fix what's missing.
    ///
    /// Checking a device whose computer isn't trusted yet asks the iPhone to trust this
    /// computer.
    Doctor {
        /// Check connected devices.
        #[arg(long = "no-devices", action = clap::ArgAction::SetFalse)]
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
    /// Uninstall an installed app
    Uninstall(device::manage::UninstallArgs),
    /// Pair devices for Wi-Fi
    ///
    /// Pairing is done once per device, with its USB cable plugged in. Once paired, a device
    /// on the same network can be used without its cable.
    Wifi {
        #[command(subcommand)]
        command: device::manage::WifiCommand,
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
    Sdk {
        #[command(subcommand)]
        command: SdkCommand,
    },
    /// Log in with your Apple ID, show the login, or log out
    Auth {
        #[command(subcommand)]
        command: Option<AuthCommand>,
    },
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
    #[arg(long = "no-git", action = clap::ArgAction::SetFalse)]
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
    /// Install the Darwin SDK from Xcode.xip
    ///
    /// Extracts the iOS, iOS Simulator and macOS SDKs and the Swift libraries of Xcode.xip
    /// (download it from https://developer.apple.com/download/all/?q=Xcode) into compote's
    /// config directory, without extracting the rest of Xcode.
    Install {
        /// Path to Xcode.xip
        path: std::path::PathBuf,
        /// Read the xip and report what would be installed, writing nothing
        #[arg(long)]
        dry_run: bool,
        /// Directory with bin/ld64.lld (and optionally OpenAppleMacrosServer and plugins/)
        /// to use instead of the installed Swift toolchain's linker
        #[arg(long)]
        toolset: Option<std::path::PathBuf>,
        /// List every path left out
        #[arg(short, long)]
        verbose: bool,
    },
    /// Show the installed Darwin SDK
    Status,
    /// Remove the installed Darwin SDK
    Remove,
}

#[derive(Subcommand)]
enum AuthCommand {
    /// Log in with your Apple ID (password, then two-factor code)
    Login {
        /// Apple ID email; asked for when omitted
        #[arg(short = 'u', long)]
        apple_id: Option<String>,
        /// Log in again even when a login is saved
        #[arg(long)]
        force: bool,
    },
    /// Show the saved login
    Status,
    /// Forget the saved login
    Logout,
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
    /// Builds the Swift package in the current directory into compote/<Product>.app.
    Build(BuildArgs),
    /// Sign a built app for a device with your Apple ID
    ///
    /// Registers the device and an App ID per bundle, gets the development certificate and
    /// signs the app in place with their profiles.
    Sign(SignArgs),
}

#[derive(Args)]
struct SignArgs {
    /// The .app to sign, in place
    app: std::path::PathBuf,
    /// UDID of the device the app is for
    #[arg(long)]
    udid: String,
    /// Name the device is registered under, the first time
    #[arg(long, default_value = "compote device")]
    device_name: String,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Configuration {
    Debug,
    Release,
}

#[derive(Args)]
struct BuildArgs {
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
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Setup {
            accept_msvc_license,
        } => setup::run(false, accept_msvc_license),
        Command::Doctor {
            devices,
            device_timeout,
        } => match doctor::run(&doctor::Options {
            devices,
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
        Command::Logs(args) => device::logs(args),
        Command::Crashes(args) => device::crashes(args),
        Command::Install(args) => match device::manage::install(args) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::FAILURE,
            Err(error) => Err(error),
        },
        Command::Uninstall(args) => device::manage::uninstall(args),
        Command::Wifi { command } => device::manage::wifi(command),
        Command::New(args) => new::run(&new::Options {
            name: args.name,
            template: args.template,
            bundle_id: args.bundle_id,
            org_id: args.org_id,
            git: args.git,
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
        } => {
            let options = build::BuildOptions {
                release: matches!(args.configuration, Configuration::Release),
                verbose: args.verbose,
                environment: args.environment,
                triple: args.triple,
            };
            build::build(std::path::Path::new("."), &options).map(|result| {
                println!("Wrote to {}", result.app.display());
            })
        }
        Command::Dev {
            command: Some(DevCommand::Sign(args)),
            ..
        } => devsign::sign(&args.app, &args.udid, &args.device_name)
            .map(|()| println!("Signed {}", args.app.display())),
        Command::Sdk { command } => match command {
            SdkCommand::Install {
                path,
                dry_run,
                toolset,
                verbose,
            } => sdk::install(&sdk::InstallOptions {
                xip: path,
                dry_run,
                toolset,
                verbose,
            }),
            SdkCommand::Status => sdk::status(),
            SdkCommand::Remove => sdk::remove(),
        },
        Command::Auth { command } => auth_command(command.unwrap_or(AuthCommand::Login {
            apple_id: None,
            force: false,
        })),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::FAILURE
        }
    }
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
        AuthCommand::Logout => {
            if token::clear(&config)? {
                println!("Logged out.");
            } else {
                println!("Not logged in.");
            }
            Ok(())
        }
        AuthCommand::Login { apple_id, force } => {
            if !force
                && let Loaded::Xcode(t) = token::load(&config)?
                && !t.is_expired()
            {
                println!("Already logged in (`compote auth login --force` to log in again).");
                print_login(&t);
                return Ok(());
            }
            login(&config, apple_id)
        }
    }
}

/// Logs in with an Apple ID (asked for when `apple_id` is None) and saves the login.
fn login(config: &std::path::Path, apple_id: Option<String>) -> anyhow::Result<()> {
    let apple_id = match apple_id {
        Some(id) => id,
        None => prompt("Apple ID: ")?,
    };
    let password = rpassword::prompt_password("Password: ")?;
    println!("Your password goes only to Apple. Anisette is generated on this machine.");
    let runtime = auth::runtime()?;
    let (login, team) = runtime.block_on(auth::login(
        config,
        &apple_id,
        &password,
        two_factor,
        choose_team,
    ))?;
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
