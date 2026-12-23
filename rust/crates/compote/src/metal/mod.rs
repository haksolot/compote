//! Apple's Metal compiler: `compote metal-toolchain`, and finding it for builds.
//!
//! Apple publishes it for Windows as an installer behind its developer login, which compote
//! can neither carry nor download (ADR-4d50): the user gives the file. On Windows the tools run
//! natively and Apple's installer puts them where it wants, for every user of the computer. On
//! Linux they run through Wine, in a prefix that is compote's alone. On macOS they are Xcode's.

pub mod compile;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const DOWNLOAD_PAGE: &str =
    "https://developer.apple.com/download/all/?q=metal%20developer%20tools%20for%20windows";

/// Where the tools are when they are not where Apple's installer puts them, on Windows.
const VARIABLE: &str = "COMPOTE_METAL";

/// Below the directory Apple's installer makes; older versions have a compiler per platform.
const COMPILERS: &[&str] = &[
    "bin/metal.exe",
    "metal/ios/bin/metal.exe",
    "ios/bin/metal.exe",
];

/// Where Apple's installer puts the tools, in `Program Files`.
const DIRECTORY: &str = "Metal Developer Tools";

#[derive(Subcommand)]
pub enum MetalCommand {
    /// Install the Metal toolchain
    ///
    /// Takes Apple's installer, "Metal Developer Tools for Windows", which you download with
    /// your Apple ID from
    /// https://developer.apple.com/download/all/?q=metal%20developer%20tools%20for%20windows
    ///
    /// On Windows it runs the installer, which asks for administrator rights and installs for
    /// every user. On Linux it runs it through Wine, in a directory of compote's own.
    Install {
        /// Path to the installer (.exe)
        installer: PathBuf,
    },
    /// Uninstall the Metal toolchain
    ///
    /// Removes only what `compote metal-toolchain install` installed.
    Uninstall,
    /// Show whether the Metal toolchain is installed
    Status,
}

pub fn run(command: &MetalCommand) -> Result<()> {
    if cfg!(target_os = "macos") {
        println!(
            "This command is not supported on macOS, use `xcodebuild {} metalToolchain`",
            match command {
                MetalCommand::Install { .. } => "-downloadComponent",
                MetalCommand::Uninstall => "-deleteComponent",
                MetalCommand::Status => "-showComponent",
            }
        );
        return Ok(());
    }
    let host = Host::current()?;
    match command {
        MetalCommand::Install { installer } => {
            if !installer.is_file() {
                bail!(
                    "Installer not found at '{}': no such file. Download \"Metal Developer Tools for Windows\" from\n  {DOWNLOAD_PAGE}",
                    installer.display()
                );
            }
            let version = host.install(&std::path::absolute(installer)?)?;
            println!("Installed {version}");
        }
        MetalCommand::Uninstall => println!("{}", host.uninstall()?),
        MetalCommand::Status => match host.find()? {
            None => {
                println!("Metal toolchain status: not installed");
                println!("{}", how_to_install());
            }
            Some(metal) => {
                println!("Metal toolchain status: installed");
                println!("Path: {}", metal.compiler.display());
                println!(
                    "Installed by: {}",
                    if host.is_ours(&metal) {
                        "compote"
                    } else {
                        "you (compote uses it and never removes it)"
                    }
                );
                println!("Version: {}", metal.version()?);
            }
        },
    }
    Ok(())
}

fn how_to_install() -> String {
    if cfg!(target_os = "macos") {
        return "Install it with\n  xcodebuild -downloadComponent metalToolchain".into();
    }
    format!(
        "Download \"Metal Developer Tools for Windows\" with your Apple ID from\n  {DOWNLOAD_PAGE}\nthen run\n  compote metal-toolchain install <path to the .exe>"
    )
}

/// The compiler for a build that has shaders: without it the build stops here.
pub fn required(first_shader: &str) -> Result<Metal> {
    let found = if cfg!(target_os = "macos") {
        Metal::of_xcode()
    } else {
        Host::current()?.find()?
    };
    found.with_context(|| {
        format!(
            "{first_shader} is a Metal shader, and Apple's Metal compiler is not installed. {}",
            how_to_install()
        )
    })
}

/// A Metal compiler that can be run.
#[derive(Debug, Clone)]
pub struct Metal {
    /// `metal`, or `metal.exe`.
    pub compiler: PathBuf,
    wine: Option<Wine>,
}

#[derive(Debug, Clone)]
struct Wine {
    program: PathBuf,
    prefix: PathBuf,
}

impl Wine {
    fn command(&self, program: &std::ffi::OsStr) -> Command {
        let mut command = Command::new(&self.program);
        command
            .arg(program)
            .env("WINEPREFIX", &self.prefix)
            // No offer to install Mono and Gecko, no entries in the desktop's menus.
            .env("WINEDLLOVERRIDES", "mscoree=;mshtml=;winemenubuilder.exe=d");
        if std::env::var_os("WINEDEBUG").is_none() {
            command.env("WINEDEBUG", "-all");
        }
        command
    }
}

impl Metal {
    pub fn native(compiler: PathBuf) -> Self {
        Self {
            compiler,
            wine: None,
        }
    }

    /// Xcode's, a component of its own that `xcrun` finds.
    fn of_xcode() -> Option<Self> {
        let output = Command::new("/usr/bin/xcrun")
            .args(["-f", "metal"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let path = String::from_utf8(output.stdout).ok()?;
        let metal = Self::native(PathBuf::from(path.trim()));
        // Without the component there is a stub, which only says how to get it.
        metal.version().is_ok().then_some(metal)
    }

    pub fn command(&self) -> Command {
        match &self.wine {
            Some(wine) => wine.command(self.compiler.as_os_str()),
            None => Command::new(&self.compiler),
        }
    }

    /// `Apple metal version 32023.619 (metalfe-32023.619)`
    pub fn version(&self) -> Result<String> {
        let output = self
            .command()
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .with_context(|| format!("Could not run {}", self.compiler.display()))?;
        let text = String::from_utf8_lossy(&output.stdout);
        let first = text.lines().next().unwrap_or_default().trim();
        if !output.status.success() || !first.starts_with("Apple metal version") {
            bail!(
                "{} --version failed ({}){}",
                self.compiler.display(),
                output.status,
                explain(output.status.code())
            );
        }
        Ok(first.to_owned())
    }
}

/// What Windows' own exit codes mean for the tools.
pub fn explain(code: Option<i32>) -> &'static str {
    // STATUS_DLL_NOT_FOUND
    if code == Some(0xC000_0135_u32.cast_signed()) {
        "\nWindows did not find a DLL it needs: install Microsoft's Visual C++ Redistributable (x64) from\n  https://aka.ms/vs/17/release/vc_redist.x64.exe"
    } else {
        ""
    }
}

/// What `install` leaves on Windows, to tell compote's copy from the user's.
#[derive(Serialize, Deserialize)]
struct Record {
    compiler: PathBuf,
    /// Of the compiler: another version installed over it by hand is not compote's.
    sha256: String,
}

/// Where the tools are looked for and installed, on Windows and on Linux.
struct Host {
    /// Compote's own: the Wine prefix on Linux, only the record on Windows.
    directory: PathBuf,
    kind: Kind,
}

enum Kind {
    Windows {
        program_files: Vec<PathBuf>,
        path: Vec<PathBuf>,
        variable: Option<PathBuf>,
        run: fn(&Path) -> Result<()>,
    },
    Wine {
        /// None when it is not installed.
        program: Option<PathBuf>,
    },
}

impl Host {
    fn current() -> Result<Self> {
        let path: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        let kind = if cfg!(windows) {
            let mut program_files = Vec::new();
            for name in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
                if let Some(value) = std::env::var_os(name).map(PathBuf::from)
                    && value.is_absolute()
                    && !program_files.contains(&value)
                {
                    program_files.push(value);
                }
            }
            Kind::Windows {
                program_files,
                path,
                variable: std::env::var_os(VARIABLE)
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from),
                run: run_as_administrator,
            }
        } else {
            Kind::Wine {
                program: in_path(&path, "wine"),
            }
        };
        Ok(Self {
            directory: crate::paths::config_directory()?.join("metal"),
            kind,
        })
    }

    fn record(&self) -> Option<Record> {
        serde_json::from_slice(&std::fs::read(self.record_path()).ok()?).ok()
    }

    fn record_path(&self) -> PathBuf {
        self.directory.join("installed.json")
    }

    /// The Swift implementation's, whose Wine prefix this one shares.
    fn wine_marker(&self) -> PathBuf {
        self.directory.join("installed")
    }

    fn wine(&self, program: Option<&PathBuf>) -> Result<Wine> {
        Ok(Wine {
            program: program
                .context("compote could not locate Wine, which runs Apple's Metal compiler on Linux. Please install it first, with your distribution's package manager.")?
                .clone(),
            prefix: self.directory.join("wine"),
        })
    }

    fn wine_compiler(&self) -> Option<PathBuf> {
        compiler_in(
            &self
                .directory
                .join("wine/drive_c/Program Files")
                .join(DIRECTORY),
        )
    }

    fn find(&self) -> Result<Option<Metal>> {
        match &self.kind {
            Kind::Wine { program } => {
                if !self.wine_marker().is_file() {
                    return Ok(None);
                }
                let Some(compiler) = self.wine_compiler() else {
                    return Ok(None);
                };
                Ok(Some(Metal {
                    compiler,
                    wine: Some(self.wine(program.as_ref())?),
                }))
            }
            Kind::Windows {
                program_files,
                path,
                variable,
                ..
            } => {
                if let Some(given) = variable {
                    let found = if given.is_file() {
                        Some(given.clone())
                    } else {
                        compiler_in(given).or_else(|| in_path(std::slice::from_ref(given), "metal"))
                    };
                    let found = found.with_context(|| {
                        format!(
                            "{VARIABLE} is '{}', which has no metal.exe",
                            given.display()
                        )
                    })?;
                    return Ok(Some(Metal::native(std::path::absolute(found)?)));
                }
                let recorded = self.record().map(|r| r.compiler).filter(|c| c.is_file());
                Ok(recorded
                    .or_else(|| installed_in(program_files))
                    .or_else(|| in_path(path, "metal"))
                    .map(Metal::native))
            }
        }
    }

    /// Whether `install` put this copy there, and nobody changed it since.
    fn is_ours(&self, metal: &Metal) -> bool {
        match self.kind {
            Kind::Wine { .. } => true,
            Kind::Windows { .. } => self.record().is_some_and(|r| {
                r.compiler == metal.compiler && digest(&metal.compiler).is_ok_and(|d| d == r.sha256)
            }),
        }
    }

    fn install(&self, installer: &Path) -> Result<String> {
        match &self.kind {
            Kind::Wine { program } => {
                // Before removing the one that works.
                let wine = self.wine(program.as_ref())?;
                self.uninstall()?;
                std::fs::create_dir_all(&self.directory)?;
                println!("Initializing Wine");
                let shell = r"C:\Windows\System32\cmd.exe";
                succeed(
                    wine.command(shell.as_ref()).args(["/c", "exit", "0"]),
                    "Wine could not start",
                )?;
                println!("Running Metal installer. This might take a few minutes.");
                succeed(
                    wine.command(installer.as_os_str()).arg("/S"),
                    "The Metal installer failed",
                )?;
                let compiler = self
                    .wine_compiler()
                    .context("The Metal installer ended and left no metal.exe: is it Apple's \"Metal Developer Tools for Windows\"?")?;
                let metal = Metal {
                    compiler,
                    wine: Some(wine),
                };
                let version = metal.version()?;
                std::fs::write(self.wine_marker(), "")?;
                Ok(version)
            }
            Kind::Windows {
                program_files, run, ..
            } => {
                let already = installed_in(program_files).map(Metal::native);
                if let Some(metal) = already.filter(|m| !self.is_ours(m)) {
                    bail!(
                        "The Metal toolchain is already installed, not by compote, in {}: compote uses it as it is. To replace it, uninstall it first in Windows Settings > Apps > Installed apps.",
                        metal.compiler.display()
                    );
                }
                println!(
                    "Running Apple's Metal installer. Windows asks for administrator rights: it installs for every user, in Program Files\\{DIRECTORY}. This might take a few minutes."
                );
                run(installer)?;
                let compiler = installed_in(program_files).context(
                    "The Metal installer ended and left no metal.exe in Program Files: is it Apple's \"Metal Developer Tools for Windows\"?",
                )?;
                // Before trying it: it is compote's to remove even when it does not start.
                let record = Record {
                    sha256: digest(&compiler)?,
                    compiler: compiler.clone(),
                };
                std::fs::create_dir_all(&self.directory)?;
                std::fs::write(self.record_path(), serde_json::to_vec_pretty(&record)?)?;
                Metal::native(compiler).version()
            }
        }
    }

    /// Gives what to tell the user.
    fn uninstall(&self) -> Result<String> {
        let Kind::Windows {
            program_files, run, ..
        } = &self.kind
        else {
            if !self.directory.exists() {
                return Ok("Metal toolchain is not installed".into());
            }
            // The links of the prefix are removed, not followed.
            std::fs::remove_dir_all(&self.directory)
                .with_context(|| format!("Could not remove {}", self.directory.display()))?;
            return Ok("Uninstalled Metal toolchain".into());
        };
        let forget = || match std::fs::remove_file(self.record_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
        let recorded = self.record().map(|r| Metal::native(r.compiler));
        let Some(metal) = recorded.filter(|m| self.is_ours(m)) else {
            forget()?;
            return Ok(match self.find()? {
                Some(metal) => format!(
                    "compote did not install the Metal toolchain in {}, and leaves it. To remove it, use Windows Settings > Apps > Installed apps.",
                    metal.compiler.display()
                ),
                None => "Metal toolchain is not installed".into(),
            });
        };
        let uninstaller = program_files
            .iter()
            .map(|p| p.join(DIRECTORY))
            .filter(|d| metal.compiler.starts_with(d))
            .find_map(|d| uninstaller_in(&d));
        let Some(uninstaller) = uninstaller else {
            bail!(
                "compote found no uninstaller beside {}: remove \"{DIRECTORY}\" in Windows Settings > Apps > Installed apps.",
                metal.compiler.display()
            );
        };
        println!("Running Apple's uninstaller. Windows asks for administrator rights.");
        run(&uninstaller)?;
        // An NSIS uninstaller goes on in a copy of itself after it has returned.
        for _ in 0..120 {
            if !metal.compiler.exists() {
                forget()?;
                return Ok("Uninstalled Metal toolchain".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        bail!(
            "The uninstaller ended and {} is still there: remove \"{DIRECTORY}\" in Windows Settings > Apps > Installed apps.",
            metal.compiler.display()
        )
    }
}

fn installed_in(program_files: &[PathBuf]) -> Option<PathBuf> {
    program_files
        .iter()
        .find_map(|p| compiler_in(&p.join(DIRECTORY)))
}

fn compiler_in(directory: &Path) -> Option<PathBuf> {
    COMPILERS
        .iter()
        .map(|c| {
            c.split('/')
                .fold(directory.to_owned(), |d, part| d.join(part))
        })
        .find(|p| p.is_file())
}

fn uninstaller_in(directory: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(directory).ok()?;
    entries.filter_map(|e| Some(e.ok()?.path())).find(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        let name = name.to_lowercase();
        name.starts_with("unins") && name.ends_with(".exe")
    })
}

/// A program of the PATH. Relative entries are left out: they would run what a project holds.
fn in_path(path: &[PathBuf], name: &str) -> Option<PathBuf> {
    path.iter()
        .filter(|d| d.is_absolute())
        .map(|d| d.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
        .find(|p| p.is_file())
}

fn digest(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn succeed(command: &mut Command, failure: &str) -> Result<()> {
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .with_context(|| format!("Could not run {}", command.get_program().to_string_lossy()))?;
    if !status.success() {
        bail!("{failure} ({status})");
    }
    Ok(())
}

/// Runs an installer silently, through Windows' own request for administrator rights.
fn run_as_administrator(program: &Path) -> Result<()> {
    // The path goes in a variable: no quoting, and nothing of it is read as a command.
    let script = "$ErrorActionPreference = 'Stop'
try { $p = Start-Process -FilePath $env:COMPOTE_PROGRAM -ArgumentList '/S' -Verb RunAs -Wait -PassThru }
catch { [Console]::Error.WriteLine($_.Exception.Message); exit 250 }
exit $p.ExitCode";
    let root = std::env::var_os("SystemRoot").context("SystemRoot is not set")?;
    let powershell = PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let status = Command::new(&powershell)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("COMPOTE_PROGRAM", program)
        .stdin(Stdio::null())
        .status()
        .with_context(|| format!("Could not run {}", powershell.display()))?;
    match status.code() {
        Some(0) => Ok(()),
        Some(250) => bail!(
            "{} was not started: administrator rights were refused, or Windows could not run it.",
            program.display()
        ),
        _ => bail!("{} failed ({status})", program.display()),
    }
}

#[cfg(test)]
pub mod tests;
