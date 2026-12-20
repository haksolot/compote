//! compote, Rust implementation (work in progress).
//!
//! The working implementation lives in `swift/`. This crate replaces it subcommand
//! by subcommand; see ROADMAP.md (Phase 2).

mod auth;
mod build;
mod devsign;
mod paths;
mod sdk;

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
    /// Build and run the app in the current directory
    Dev {
        #[command(subcommand)]
        command: DevCommand,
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
enum Configuration {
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
        Command::Dev {
            command: DevCommand::Build(args),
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
            command: DevCommand::Sign(args),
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
            let apple_id = match apple_id {
                Some(id) => id,
                None => prompt("Apple ID: ")?,
            };
            let password = rpassword::prompt_password("Password: ")?;
            println!("Your password goes only to Apple. Anisette is generated on this machine.");
            let runtime = auth::runtime()?;
            let (login, team) = runtime.block_on(auth::login(
                &config,
                &apple_id,
                &password,
                two_factor,
                choose_team,
            ))?;
            token::save(&config, &login)?;
            println!(
                "Logged in. Team: {} ({})",
                team.name.as_deref().unwrap_or("?"),
                team.team_id
            );
            print_login(&login);
            Ok(())
        }
    }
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
