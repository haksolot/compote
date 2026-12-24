//! `compote doctor`: checks that everything compote needs is ready, as the Swift
//! implementation's `DoctorCommand` does (swift/Sources/XToolSupport/DoctorCommand.swift),
//! on Linux, Windows and macOS.
//!
//! Devices are reached through compote-device (ADR-b2de): `devices` lists them, `info` opens
//! a lockdown session, which is what tells a paired device from a locked or untrusting one.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::auth::token::{self, Loaded};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Fail,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub status: Status,
    pub title: String,
    pub detail: Option<String>,
    pub fix: Option<String>,
}

impl Check {
    pub fn ok(title: impl Into<String>) -> Self {
        Self {
            status: Status::Ok,
            title: title.into(),
            detail: None,
            fix: None,
        }
    }
    pub fn warn(title: impl Into<String>) -> Self {
        Self {
            status: Status::Warn,
            ..Self::ok(title)
        }
    }
    pub fn fail(title: impl Into<String>) -> Self {
        Self {
            status: Status::Fail,
            ..Self::ok(title)
        }
    }
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
    pub fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }
}

#[derive(Clone, Copy)]
pub struct Style {
    pub enabled: bool,
}

impl Style {
    pub fn current() -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some();
        let dumb = std::env::var("TERM").is_ok_and(|t| t == "dumb");
        Self {
            enabled: std::io::stdout().is_terminal() && !no_color && !dumb,
        }
    }
    fn wrap(self, code: &str, text: &str) -> String {
        if self.enabled {
            format!("\u{1b}[{code}m{text}\u{1b}[0m")
        } else {
            text.to_owned()
        }
    }
    pub fn bold(self, t: &str) -> String {
        self.wrap("1", t)
    }
    pub fn dim(self, t: &str) -> String {
        self.wrap("2", t)
    }
    pub fn green(self, t: &str) -> String {
        self.wrap("32", t)
    }
    pub fn yellow(self, t: &str) -> String {
        self.wrap("33", t)
    }
    pub fn red(self, t: &str) -> String {
        self.wrap("31", t)
    }
}

pub struct Report {
    pub checks: Vec<Check>,
    style: Style,
}

impl Report {
    pub fn new(style: Style) -> Self {
        Self {
            checks: Vec::new(),
            style,
        }
    }

    pub fn has_failures(&self) -> bool {
        self.checks.iter().any(|c| c.status == Status::Fail)
    }

    /// The section's lines, also kept for the summary.
    pub fn section(&mut self, name: &str, results: Vec<Check>) -> String {
        let mut out = vec![self.style.bold(name)];
        out.extend(results.iter().map(|c| self.format(c)));
        out.push(String::new());
        self.checks.extend(results);
        out.join("\n")
    }

    pub fn format(&self, check: &Check) -> String {
        let symbol = match check.status {
            Status::Ok => self.style.green("✓"),
            Status::Warn => self.style.yellow("!"),
            Status::Fail => self.style.red("✗"),
        };
        let mut lines = vec![format!("  {symbol} {}", check.title)];
        if let Some(detail) = &check.detail {
            lines.push(format!("    {}", self.style.dim(detail)));
        }
        if let Some(fix) = &check.fix {
            lines.push(format!("    → {fix}"));
        }
        lines.join("\n")
    }

    pub fn summary(&self) -> String {
        let failures = self
            .checks
            .iter()
            .filter(|c| c.status == Status::Fail)
            .count();
        let warnings = self
            .checks
            .iter()
            .filter(|c| c.status == Status::Warn)
            .count();
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        match (failures, warnings) {
            (0, 0) => self
                .style
                .green("Everything is ready. Run `compote dev` in a project."),
            (0, w) => self
                .style
                .yellow(&format!("Ready, with {w} warning{}.", plural(w))),
            (f, w) => {
                let warnings = if w > 0 {
                    format!(", {w} warning{}", plural(w))
                } else {
                    String::new()
                };
                self.style
                    .red(&format!("{f} problem{} to fix{warnings}.", plural(f)))
            }
        }
    }
}

pub struct Options {
    pub devices: bool,
    pub device_timeout: f64,
}

/// Runs every check and prints the report; `Ok(false)` when a check failed.
pub fn run(options: &Options) -> Result<bool> {
    let mut report = Report::new(Style::current());
    println!("{}", report.section("System", system_checks()));
    let config = crate::paths::config_directory()?;
    println!(
        "{}",
        report.section("Apple account", account_checks(&config))
    );
    let sdk_version = installed_sdk_version();
    println!(
        "{}",
        report.section("iOS SDK", sdk_checks(sdk_version.as_deref()))
    );
    if options.devices {
        let checks = device_checks(options.device_timeout, sdk_version.as_deref());
        println!("{}", report.section("Devices", checks));
    }
    println!("{}", report.summary());
    Ok(!report.has_failures())
}

// MARK: - System

const REINSTALL: &str = "Install compote again: compote-device comes beside it. \
                         Or set COMPOTE_DEVICE_HELPER to its path";

fn os_name() -> &'static str {
    match std::env::consts::OS {
        "linux" => "Linux",
        "windows" => "Windows",
        "macos" => "macOS",
        other => other,
    }
}

fn swift_install_url() -> &'static str {
    match std::env::consts::OS {
        "windows" => "https://swift.org/install/windows",
        "macos" => "https://swift.org/install/macos",
        _ => "https://swift.org/install/linux",
    }
}

/// How to get a working Swift: `compote setup` where compote downloads one for this host.
fn swift_fix(swift: &crate::toolchain::Swift) -> String {
    use crate::toolchain::Source;
    match swift.source {
        Source::Variable => format!(
            "COMPOTE_SWIFT names {}: point it at Swift 6.4 or later, or unset it",
            swift.exe.display()
        ),
        _ if crate::toolchain::pin_for_host().is_ok() => format!(
            "Run `compote setup`: it installs Swift {}",
            crate::toolchain::VERSION
        ),
        _ => format!("Install Swift 6.4 or later: {}", swift_install_url()),
    }
}

/// System checks; `compote setup` reads them too, to name what is missing.
pub fn system_checks() -> Vec<Check> {
    let mut checks = vec![Check::ok(format!(
        "{} {}",
        os_name(),
        std::env::consts::ARCH
    ))];
    checks.push(swift_check());
    if let Some(check) = msvc_check() {
        checks.push(check);
    }
    checks.push(usbmuxd_check());
    match locate_device_helper() {
        Some(helper) => {
            checks.push(Check::ok("compote-device found").detail(helper.display().to_string()))
        }
        None => checks.push(
            Check::warn("compote-device not found")
                .detail(
                    "compote doctor checks devices with it. The other commands work without it.",
                )
                .fix(REINSTALL),
        ),
    }
    checks.push(ddi_check());
    checks
}

/// `6.4.4` from `swift --version`'s `Swift version 6.4.4 (swift-6.4.4-RELEASE)`, padded to three
/// numbers as Swift's `SwiftVersion` describes itself.
pub fn parse_swift_version(output: &str) -> Option<(u32, u32, u32)> {
    let rest = &output[output.find("Swift version ")? + "Swift version ".len()..];
    let word = rest.split_whitespace().next()?;
    let mut numbers = word
        .split(['.', '-'])
        .map_while(|part| part.parse::<u32>().ok());
    let major = numbers.next()?;
    Some((
        major,
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
    ))
}

/// The Swift toolchain `compote dev build` runs.
/// On Windows with compote's toolchain: where Swift finds Microsoft's C runtime and Windows SDK.
fn msvc_check() -> Option<Check> {
    use crate::toolchain::{self, Source, msvc};
    if !matches!(toolchain::pin_for_host(), Ok(toolchain::Pin::Windows))
        || toolchain::resolve().source != Source::Compote
    {
        return None;
    }
    Some(match msvc::installed() {
        Some(dir) => Check::ok(format!(
            "MSVC {} and Windows SDK {} (from Microsoft, installed by compote)",
            msvc::MSVC_VERSION,
            msvc::SDK_VERSION
        ))
        .detail(dir.display().to_string()),
        None if std::env::var_os("INCLUDE").is_some() && std::env::var_os("LIB").is_some() => {
            Check::ok("MSVC and Windows SDK from INCLUDE and LIB")
        }
        None => Check::warn("Microsoft's C runtime and Windows SDK are not installed by compote")
            .detail("Building needs them; Swift looks for Visual Studio Build Tools instead.")
            .fix(msvc::declined()),
    })
}

fn swift_ok(version: &str, source: crate::toolchain::Source) -> Check {
    use crate::toolchain::{Source, VERSION, pin_for_host};
    match source {
        Source::Compote => Check::ok(format!("Swift {version}, compote's own")),
        Source::Variable => Check::ok(format!("Swift {version}, from COMPOTE_SWIFT")),
        Source::Path => {
            let check = Check::ok(format!("Swift {version}, from your PATH"));
            match pin_for_host() {
                Ok(pin) => check.detail(format!(
                    "`compote setup` would install its own Swift {VERSION} beside it: {:.1} GB to download.",
                    pin.download_size() as f64 / 1e9
                )),
                Err(_) => check,
            }
        }
    }
}

/// The version of `swift`, when it runs.
pub fn swift_version(swift: &crate::toolchain::Swift) -> Option<String> {
    let output = swift
        .command()
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let (major, minor, patch) = parse_swift_version(&String::from_utf8_lossy(&output.stdout))
        .or_else(|| parse_swift_version(&String::from_utf8_lossy(&output.stderr)))?;
    Some(format!("{major}.{minor}.{patch}"))
}

pub fn swift_check() -> Check {
    let swift = crate::toolchain::resolve();
    let fix = swift_fix(&swift);
    let output = swift
        .command()
        .arg("--version")
        .stdin(Stdio::null())
        .output();
    let text = match output {
        Ok(output) => {
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            text
        }
        Err(error) => {
            return Check::fail("Swift not found")
                .detail(format!("{}: {error}", swift.exe.display()))
                .fix(fix);
        }
    };
    match parse_swift_version(&text) {
        Some(v @ (major, minor, patch)) => {
            let version = format!("{major}.{minor}.{patch}");
            if v >= (6, 4, 0) {
                swift_ok(&version, swift.source)
            } else {
                Check::fail(format!("Swift {version} is too old")).fix(fix)
            }
        }
        None => Check::fail("Swift not found")
            .detail(format!(
                "`{} --version` printed no version",
                swift.exe.display()
            ))
            .fix(fix),
    }
}

/// The way to devices on USB. macOS: the socket of the system's usbmuxd. Linux: that of a
/// running usbmuxd, or the udev rule that lets compote speak to the device itself. Windows:
/// compote does so through Apple's USB driver, which Windows Update installs.
pub fn usbmuxd_check() -> Check {
    #[cfg(windows)]
    {
        match compote_device::usb::apple_driver() {
            Some(driver) => Check::ok("Apple's USB driver installed")
                .detail(driver.display().to_string()),
            None => Check::warn("Apple's USB driver is not installed")
                .detail("compote reaches the iPhone through it. Windows Update installs it when an iPhone is plugged in.")
                .fix("Plug in your iPhone, then look in Settings > Windows Update > Advanced options > Optional updates"),
        }
    }
    #[cfg(not(windows))]
    if usbmuxd_socket().exists() {
        return Check::ok("usbmuxd is running");
    }
    #[cfg(target_os = "linux")]
    {
        if crate::udev::installed() {
            Check::ok("compote may use iPhones over USB").detail(crate::udev::RULE_PATH)
        } else {
            Check::warn("compote may not use iPhones over USB yet")
                .detail("It takes a udev rule, which compote setup installs.")
                .fix("Run `compote setup`")
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Check::warn("usbmuxd is not running")
            .detail("It usually starts when an iPhone is plugged in over USB.")
            .fix("Plug in your iPhone")
    }
}

#[cfg(not(windows))]
pub fn usbmuxd_socket() -> PathBuf {
    std::env::var("USBMUXD_SOCKET_ADDRESS")
        .ok()
        .and_then(|a| a.strip_prefix("UNIX:").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/var/run/usbmuxd"))
}

/// compote-device: `COMPOTE_DEVICE_HELPER`, next to this executable, then on `PATH`.
pub fn locate_device_helper() -> Option<PathBuf> {
    let name = format!("compote-device{}", std::env::consts::EXE_SUFFIX);
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("COMPOTE_DEVICE_HELPER").filter(|p| !p.is_empty()) {
        candidates.push(PathBuf::from(path));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        // Symlinks resolved, as Swift's resolvingSymlinksInPath; Windows has none to resolve
        // here, and canonicalize would print its paths with a \\?\ prefix.
        .and_then(|exe| {
            if cfg!(windows) {
                Some(exe)
            } else {
                exe.canonicalize().ok()
            }
        })
        .and_then(|exe| exe.parent().map(Path::to_owned))
    {
        candidates.push(dir.join(&name));
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|dir| dir.join(&name)));
    }
    candidates.into_iter().find(|c| c.is_file())
}

/// The pinned developer disk image compote-device downloads (rust/crates/compote-device/src/ddi.rs):
/// its build and files, in `<cache>/ddi/iOS-<build>`.
const DDI_BUILD: &str = "27B52";
const DDI_FILES: [&str; 3] = ["BuildManifest.plist", "Image.dmg", "Image.dmg.trustcache"];

fn ddi_check() -> Check {
    let downloaded = compote_anisette::compote_cache_directory()
        .map(|cache| cache.join("ddi").join(format!("iOS-{DDI_BUILD}")))
        .is_some_and(|dir| DDI_FILES.iter().all(|f| dir.join(f).is_file()));
    if downloaded {
        Check::ok(format!("Developer disk image downloaded ({DDI_BUILD})"))
    } else {
        Check::ok("Developer disk image not downloaded yet")
            .detail("Downloaded automatically (17 MB) the first time an app is launched.")
    }
}

// MARK: - Account

/// `Dec 21, 2026`, as Swift's `formatted(date: .abbreviated, time: .omitted)` in English, in UTC.
pub fn abbreviated_date(unix: f64) -> String {
    let days = (unix / 86_400.0).floor() as i64;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{} {day}, {year}", MONTHS[(month - 1) as usize])
}

pub fn account_checks(config: &Path) -> Vec<Check> {
    let mut checks = Vec::new();
    match token::load(config) {
        Ok(Loaded::Xcode(t)) => {
            if t.is_expired() {
                checks.push(
                    Check::fail(format!("Login expired for {}", t.apple_id))
                        .fix("Run `compote auth`"),
                );
            } else {
                checks.push(
                    Check::ok(format!("Logged in as {}", t.apple_id)).detail(format!(
                        "Team {}, valid until {}",
                        t.team_id,
                        abbreviated_date(t.expiry_unix())
                    )),
                );
            }
        }
        // The Swift compote signs with such a key; this one does not yet (token::saved).
        Ok(Loaded::AppStoreConnect) => checks.push(
            Check::fail(
                "Logged in with an App Store Connect key, which this compote does not use yet",
            )
            .fix("Run `compote auth login`"),
        ),
        Ok(Loaded::OtherProvider(_)) => checks.push(
            Check::fail("Saved login was made with another Anisette provider")
                .fix("Run `compote auth`"),
        ),
        Ok(Loaded::None) => checks.push(Check::fail("Not logged in").fix("Run `compote auth`")),
        Err(error) => checks.push(
            Check::fail("Saved login is unreadable")
                .detail(format!("{error:#}"))
                .fix("Run `compote auth login --force`"),
        ),
    }

    checks.push(match compote_anisette::check_program() {
        Ok(version) => Check::ok(format!("compote-adi {version} found")),
        Err(error) => Check::fail("compote-adi can't be used").detail(error.to_string()),
    });

    // Anisette is always generated on this machine (compote-anisette): there is no remote
    // provider to warn about, as the Swift implementation does for COMPOTE_ANISETTE_PROVIDER.
    let ready = compote_anisette::default_anisette_directory()
        .map(|dir| compote_anisette::Anisette::assets_directory(&dir))
        .is_some_and(|dir| dir.is_dir());
    if ready {
        checks.push(Check::ok("Local Anisette ready"));
    } else {
        checks.push(
            Check::ok("Local Anisette")
                .detail("Its runtime files (~215 MB) are downloaded on first login."),
        );
    }
    checks
}

// MARK: - SDK

/// The iOS SDK version (`Version` of its SDKSettings.json), as the Swift implementation reads it.
fn installed_sdk_version() -> Option<String> {
    let bundle = crate::sdk::bundle_path().ok()?;
    let settings = bundle.join(
        "Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk/SDKSettings.json",
    );
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(settings).ok()?).ok()?;
    json.get("Version")?.as_str().map(str::to_owned)
}

pub fn sdk_checks(sdk_version: Option<&str>) -> Vec<Check> {
    let not_installed = || {
        Check::fail("iOS SDK not installed").fix(
            "Download Xcode.xip from https://developer.apple.com/download/all/?q=Xcode, \
             then run `compote sdk install <path to Xcode.xip>`",
        )
    };
    let Ok(bundle) = crate::sdk::bundle_path() else {
        return vec![not_installed()];
    };
    if !bundle.is_dir() {
        return vec![not_installed()];
    }
    let sdk = match crate::build::sdk::DarwinSdk::load(bundle.clone()) {
        Ok(sdk) => sdk,
        Err(error) => {
            return vec![
                Check::fail("iOS SDK is incomplete")
                    .detail(format!("{error:#}"))
                    .fix("Reinstall it: `compote sdk install <path to Xcode.xip>`"),
            ];
        }
    };
    let name = sdk_version.map_or("iOS SDK installed".to_owned(), |v| {
        format!("iOS {v} SDK installed")
    });
    let mut checks = vec![Check::ok(name).detail(sdk.bundle.display().to_string())];
    let linker = sdk
        .toolset_bin()
        .join(format!("ld64.lld{}", std::env::consts::EXE_SUFFIX));
    if !linker.is_file() {
        checks.push(
            Check::fail("The SDK has no ld64.lld to link with")
                .detail(linker.display().to_string())
                .fix("Reinstall it: `compote sdk install <path to Xcode.xip>`"),
        );
    }
    checks.push(watch_sdk_check(&sdk));
    checks
}

/// The watchOS SDK, which only watch apps need: an SDK installed before compote kept it is
/// still ready for the others.
fn watch_sdk_check(sdk: &crate::build::sdk::DarwinSdk) -> Check {
    match sdk.watch() {
        Ok(Some(watch)) => Check::ok(match watch.version {
            Some(version) => format!("watchOS {version} SDK installed"),
            None => "watchOS SDK installed".to_owned(),
        }),
        Ok(None) => Check::ok("watchOS SDK not installed").detail(format!(
            "Only Apple Watch apps need it. {}",
            crate::build::sdk::ADD_WATCHOS
        )),
        Err(error) => Check::warn("watchOS SDK is incomplete")
            .detail(format!("{error:#}"))
            .fix("Reinstall it: `compote sdk install <path to Xcode.xip>`"),
    }
}

// MARK: - Devices

#[derive(serde::Deserialize)]
struct ListedDevice {
    udid: String,
    name: String,
    connection: String,
}

/// What `compote-device info` says of one device, or why it could not say it.
#[derive(Debug, PartialEq)]
pub struct DeviceInfo {
    pub ios_version: Option<String>,
    pub developer_mode: Option<bool>,
}

pub fn parse_info(output: &str) -> DeviceInfo {
    let value = |key: &str| {
        output.lines().find_map(|line| {
            line.strip_prefix(key)?
                .strip_prefix(": ")
                .map(str::trim)
                .filter(|v| *v != "?" && *v != "None")
                .map(str::to_owned)
        })
    };
    DeviceInfo {
        ios_version: value("ProductVersion"),
        developer_mode: value("DeveloperModeStatus").and_then(|v| match v.as_str() {
            "true" | "Some(true)" => Some(true),
            "false" | "Some(false)" => Some(false),
            _ => None,
        }),
    }
}

/// Numeric comparison of dotted versions: `18.10` is after `18.9`.
pub fn version_is_newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (mut a, mut b) = (parse(a), parse(b));
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a > b
}

fn list_devices(helper: &Path, timeout: f64) -> Result<Vec<ListedDevice>, String> {
    let deadline = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
    loop {
        let output = Command::new(helper)
            .args(["devices", "--transport", "usb"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            let devices: Vec<ListedDevice> =
                serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
            if !devices.is_empty() || Instant::now() >= deadline {
                return Ok(devices);
            }
        } else if Instant::now() >= deadline {
            return Err(last_line(&output.stderr));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn last_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_owned()
}

fn device_checks(timeout: f64, sdk_version: Option<&str>) -> Vec<Check> {
    let Some(helper) = locate_device_helper() else {
        return vec![Check::warn("Devices not checked: compote-device not found").fix(REINSTALL)];
    };
    let devices = match list_devices(&helper, timeout) {
        Ok(devices) => devices,
        Err(error) => {
            return vec![Check::warn("Devices could not be listed").detail(error)];
        }
    };
    if devices.is_empty() {
        return vec![Check::warn("No device connected").fix(no_device_fix())];
    }
    let mut checks = Vec::new();
    for device in devices {
        let output = Command::new(&helper)
            .args(["--udid", &device.udid, "info"])
            .stdin(Stdio::null())
            .output();
        let (info, error) = match output {
            Ok(o) if o.status.success() => (parse_info(&String::from_utf8_lossy(&o.stdout)), None),
            Ok(o) => (parse_info(""), Some(last_line(&o.stderr))),
            Err(e) => (parse_info(""), Some(e.to_string())),
        };
        checks.extend(checks_for_device(
            &device.name,
            &device.udid,
            &device.connection,
            &info,
            error.as_deref(),
            sdk_version,
        ));
    }
    checks
}

fn no_device_fix() -> &'static str {
    if cfg!(windows) {
        "Connect your iPhone with a USB cable and unlock it. \
         If it still does not show, replug it, and check that Windows Update installed Apple's USB driver"
    } else {
        "Connect your iPhone with a USB cable and unlock it. \
         If you use usbmuxd and `lsusb` lists it but `idevice_id -l` doesn't, usbmuxd may have dropped it \
         after a stalled USB transfer ('RX transfer stalled' in `journalctl -u usbmuxd`): \
         replug it or run `sudo systemctl restart usbmuxd`"
    }
}

/// The checks of one device; `error` is the last line compote-device printed when its
/// lockdown session failed, whose idevice wording tells the cases apart.
pub fn checks_for_device(
    name: &str,
    udid: &str,
    connection: &str,
    info: &DeviceInfo,
    error: Option<&str>,
    sdk_version: Option<&str>,
) -> Vec<Check> {
    let version = info
        .ios_version
        .as_deref()
        .map_or("iOS version unknown".to_owned(), |v| format!("iOS {v}"));
    let title = format!("{name} ({connection}, {version})");
    if let Some(error) = error {
        let check = if error.contains("device is locked") {
            Check::fail(format!("{title} is locked"))
                .fix("Unlock the iPhone, then run `compote doctor` again")
        } else if error.contains("pairing trust dialog pending") {
            Check::fail(format!("{title} is waiting for you to trust this computer")).fix(
                "Tap Trust on the iPhone and enter your passcode, then run `compote doctor` again",
            )
        } else if error.contains("user denied pairing trust") {
            Check::fail(format!("{title} doesn't trust this computer"))
                .fix("Unplug and replug the iPhone, then tap Trust")
        } else {
            Check::fail(format!("{title} can't be reached")).detail(error)
        };
        return vec![check];
    }
    let mut checks = vec![Check::ok(title).detail(udid)];
    match info.developer_mode {
        Some(true) => checks.push(Check::ok("Developer Mode is on")),
        Some(false) => checks
            .push(Check::fail("Developer Mode is off").fix(
                "On the iPhone: Settings › Privacy & Security › Developer Mode, then restart",
            )),
        None => {}
    }
    if let (Some(device), Some(sdk)) = (info.ios_version.as_deref(), sdk_version)
        && version_is_newer(device, sdk)
    {
        checks.push(
            Check::warn(format!(
                "The iOS {sdk} SDK is older than iOS {device} on this device"
            ))
            .detail(format!(
                "Apps still run, but APIs added after iOS {sdk} aren't available."
            ))
            .fix("Install the SDK from a newer Xcode.xip"),
        );
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_whose_swift_it_is_and_what_setup_would_add() {
        use crate::toolchain::{Source, pin_for_host};
        let own = swift_ok("6.4.4", Source::Compote);
        assert_eq!(own.title, "Swift 6.4.4, compote's own");
        assert!(own.detail.is_none());
        assert!(swift_ok("6.4.4", Source::Variable).detail.is_none());
        let path = swift_ok("6.4.4", Source::Path);
        assert_eq!(path.status, Status::Ok);
        assert_eq!(path.title, "Swift 6.4.4, from your PATH");
        // Not where compote downloads none, as on macOS.
        assert_eq!(path.detail.is_some(), pin_for_host().is_ok());
        if let Some(detail) = path.detail {
            assert!(detail.contains("GB to download"), "{detail}");
        }
    }

    #[test]
    fn reports_the_watchos_sdk() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = crate::build::sdk::tests::fake_sdk(dir.path());
        let check = watch_sdk_check(&sdk);
        assert_eq!(check.status, Status::Ok);
        assert_eq!(check.title, "watchOS SDK not installed");
        assert!(check.detail.unwrap().contains("compote sdk install"));

        let watch = crate::build::sdk::tests::add_fake_watch(&sdk);
        let check = watch_sdk_check(&sdk);
        assert_eq!(check.status, Status::Ok);
        assert_eq!(check.title, "watchOS 27.3 SDK installed");

        std::fs::remove_file(watch.sdk_dir.join("SDKSettings.plist")).unwrap();
        assert_eq!(watch_sdk_check(&sdk).status, Status::Warn);
    }

    fn plain() -> Report {
        Report::new(Style { enabled: false })
    }

    #[test]
    fn formats_passing_check() {
        assert_eq!(plain().format(&Check::ok("Swift 6.4.4")), "  ✓ Swift 6.4.4");
    }

    #[test]
    fn formats_detail_and_fix() {
        let check = Check::fail("Not logged in")
            .detail("No saved login.")
            .fix("Run `compote auth`");
        assert_eq!(
            plain().format(&check),
            "  ✗ Not logged in\n    No saved login.\n    → Run `compote auth`"
        );
    }

    #[test]
    fn formats_warning() {
        assert_eq!(
            plain().format(&Check::warn("No device connected")),
            "  ! No device connected"
        );
    }

    #[test]
    fn colors_only_when_enabled() {
        assert_eq!(Style { enabled: true }.red("x"), "\u{1b}[31mx\u{1b}[0m");
        assert_eq!(Style { enabled: false }.red("x"), "x");
    }

    #[test]
    fn detects_failures_and_summarizes() {
        let mut report = plain();
        report.section("Test", vec![Check::ok("a"), Check::warn("b")]);
        assert!(!report.has_failures());
        assert_eq!(report.summary(), "Ready, with 1 warning.");
        report.section("Test", vec![Check::fail("c")]);
        assert!(report.has_failures());
        assert_eq!(report.summary(), "1 problem to fix, 1 warning.");
        let mut clean = plain();
        assert_eq!(clean.section("S", vec![Check::ok("a")]), "S\n  ✓ a\n");
        assert_eq!(
            clean.summary(),
            "Everything is ready. Run `compote dev` in a project."
        );
    }

    #[test]
    fn parses_swift_versions() {
        assert_eq!(
            parse_swift_version(
                "Swift version 6.4.4 (swift-6.4.4-RELEASE)\nTarget: x86_64-unknown-windows-msvc"
            ),
            Some((6, 4, 4))
        );
        assert_eq!(
            parse_swift_version("compnerd.org Swift version 6.3 (swift-6.3-RELEASE)"),
            Some((6, 3, 0))
        );
        assert_eq!(
            parse_swift_version("Apple Swift version 6.4-dev (LLVM abc)"),
            Some((6, 4, 0))
        );
        assert_eq!(parse_swift_version("command not found"), None);
    }

    #[test]
    fn formats_abbreviated_dates() {
        assert_eq!(abbreviated_date(0.0), "Jan 1, 1970");
        // 2026-12-21T12:00:00Z
        assert_eq!(abbreviated_date(1_797_854_400.0), "Dec 21, 2026");
        assert_eq!(abbreviated_date(951_782_400.0), "Feb 29, 2000");
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(version_is_newer("18.10", "18.9"));
        assert!(version_is_newer("26.1", "26"));
        assert!(!version_is_newer("26.0", "26"));
        assert!(!version_is_newer("17.5", "26.2"));
    }

    #[test]
    fn parses_device_info() {
        let info = parse_info(
            "DeviceName: iPhone\nProductVersion: 26.1\nWiFiAddress: aa\nEnableWifiConnections: Some(true)\nDeveloperModeStatus: true\n",
        );
        assert_eq!(
            info,
            DeviceInfo {
                ios_version: Some("26.1".into()),
                developer_mode: Some(true)
            }
        );
        assert_eq!(parse_info("ProductVersion: ?\n").ios_version, None);
    }

    #[test]
    fn reports_device_states() {
        let info = DeviceInfo {
            ios_version: Some("26.2".into()),
            developer_mode: Some(false),
        };
        let checks = checks_for_device("iPhone", "U", "usb", &info, None, Some("26.1"));
        assert_eq!(checks[0], Check::ok("iPhone (usb, iOS 26.2)").detail("U"));
        assert_eq!(checks[1].title, "Developer Mode is off");
        assert_eq!(
            checks[2].title,
            "The iOS 26.1 SDK is older than iOS 26.2 on this device"
        );
        assert_eq!(checks[2].status, Status::Warn);

        let unknown = DeviceInfo {
            ios_version: None,
            developer_mode: None,
        };
        let locked = checks_for_device(
            "iPhone",
            "U",
            "usb",
            &unknown,
            Some("Error: device is locked"),
            None,
        );
        assert_eq!(locked.len(), 1);
        assert_eq!(
            locked[0].title,
            "iPhone (usb, iOS version unknown) is locked"
        );
        let pending = checks_for_device(
            "P",
            "U",
            "usb",
            &unknown,
            Some("pairing trust dialog pending"),
            None,
        );
        assert_eq!(
            pending[0].title,
            "P (usb, iOS version unknown) is waiting for you to trust this computer"
        );
        let other = checks_for_device("P", "U", "usb", &unknown, Some("boom"), None);
        assert_eq!(
            other[0],
            Check::fail("P (usb, iOS version unknown) can't be reached").detail("boom")
        );
    }
}
