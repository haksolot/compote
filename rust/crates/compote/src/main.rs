//! compote, Rust implementation (work in progress).
//!
//! The working implementation lives in `swift/`. This crate replaces it subcommand
//! by subcommand; see ROADMAP.md (Phase 2).

mod build;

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
}

#[derive(Subcommand)]
enum DevCommand {
    /// Build iOS app
    ///
    /// Builds the Swift package in the current directory into compote/<Product>.app.
    Build(BuildArgs),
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
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
