//! compote, Rust implementation (work in progress).
//!
//! The working implementation lives in `swift/`. This crate replaces it subcommand
//! by subcommand; see ROADMAP.md (Phase 2).

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => println!("compote {} (rust, preview)", env!("CARGO_PKG_VERSION")),
        _ => {
            eprintln!("compote (rust) is a preview with no commands yet.");
            eprintln!("Use the Swift implementation for now: see README.md.");
            std::process::exit(2);
        }
    }
}
