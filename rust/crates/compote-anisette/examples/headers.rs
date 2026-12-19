//! Prints fresh Anisette headers, provisioning an identity with Apple on first use.
//! No Apple ID is involved.
//!
//!     cargo run -p compote-anisette --example headers [identity.json]

use std::path::PathBuf;
use std::time::Instant;

use compote_anisette::{Anisette, Identity, default_anisette_directory};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            default_anisette_directory()
                .expect("a cache directory")
                .join("rust-identity.json")
        });
    let started = Instant::now();
    let anisette = Anisette::load()?;
    eprintln!("assets verified and prepared in {:.1?}", started.elapsed());
    let mut identity = match Identity::load(&path) {
        Ok(identity) => identity,
        Err(_) => {
            eprintln!("provisioning a new identity with Apple");
            let started = Instant::now();
            let identity = Identity::provision(&anisette)?;
            identity.save(&path)?;
            eprintln!(
                "provisioned in {:.1?}, saved to {}",
                started.elapsed(),
                path.display()
            );
            identity
        }
    };
    let started = Instant::now();
    let headers = identity.headers(&anisette)?;
    identity.save(&path)?;
    eprintln!("OTP generated in {:.1?}", started.elapsed());
    println!("User-Agent: {}", anisette.system().akd_user_agent());
    for (name, value) in headers {
        println!("{name}: {value}");
    }
    Ok(())
}
