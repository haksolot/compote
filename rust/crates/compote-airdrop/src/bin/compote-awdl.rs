//! `compote-awdl`: takes the Wi-Fi card for AirDrop and gives it back. compote installs it
//! (`compote setup --airdrop`) and runs it. See `compote_airdrop::radio`.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    compote_airdrop::radio::helper::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("compote takes the Wi-Fi card for AirDrop on Linux only");
    std::process::ExitCode::FAILURE
}
