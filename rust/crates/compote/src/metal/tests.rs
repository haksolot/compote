//! Against a made-up `metal`, a program these tests compile: it records its arguments, writes
//! what it is asked for, and fails on `#error` as clang does. Apple's own is never run.

use std::sync::OnceLock;

use super::compile::{Job, Source, check_flags, compile, sources_below};
use super::*;

/// As `wine` too, when its first argument is a program: `/S` "installs" itself in the prefix.
const FAKE: &str = r##"
use std::{env, fs, io::Write, path::{Path, PathBuf}, process::exit};
fn main() {
    let me = env::current_exe().unwrap();
    let mut args: Vec<String> = env::args().skip(1).collect();
    let log = me.with_file_name("log.txt");
    let line = args.join("\u{1f}") + "\n";
    fs::OpenOptions::new().create(true).append(true).open(log).unwrap().write_all(line.as_bytes()).unwrap();
    if let Some(prefix) = env::var_os("WINEPREFIX") {
        args.remove(0);
        if args == ["/S"] {
            let bin = PathBuf::from(prefix).join("drive_c/Program Files/Metal Developer Tools/bin");
            fs::create_dir_all(&bin).unwrap();
            fs::copy(&me, bin.join("metal.exe")).unwrap();
        }
    }
    if args == ["--version"] { println!("Apple metal version 1.2 (fake)\r\nTarget: x"); return; }
    let after = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].clone());
    let Some(output) = after("-o") else { return };
    if !args.iter().any(|a| a == "-c") {
        let mut all = String::from("LIB");
        for air in args.iter().filter(|a| a.ends_with(".air")) { all += &fs::read_to_string(air).unwrap(); }
        fs::write(output, all).unwrap();
        return;
    }
    let source = args.last().unwrap();
    let text = fs::read_to_string(source).unwrap();
    let mut rule = format!("dependencies: {}", source.replace(' ', "\\ "));
    for (at, line) in text.lines().enumerate() {
        if line.starts_with("#error") { eprintln!("{source}:{}:2: error: {line}", at + 1); exit(1); }
        if let Some(name) = line.strip_prefix("#include \"") {
            let header = Path::new(source).with_file_name(name.trim_end_matches('"'));
            rule += &format!(" \\\n  {}", header.display().to_string().replace('\\', "/").replace(' ', "\\ "));
        }
    }
    fs::write(after("-MF").unwrap(), rule + "\n").unwrap();
    fs::write(output, format!("AIR({text})")).unwrap();
}
"##;

/// The fake, compiled once, in a directory of its own.
pub fn fake(directory: &Path) -> Metal {
    static BUILT: OnceLock<tempfile::TempDir> = OnceLock::new();
    let name = format!("metal{}", std::env::consts::EXE_SUFFIX);
    let built = BUILT.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("fake.rs"), FAKE).unwrap();
        let status = Command::new("rustc")
            .args(["--edition", "2024", "fake.rs", "-o", &name])
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(status.success());
        dir
    });
    std::fs::create_dir_all(directory).unwrap();
    let to = directory.join(&name);
    let built = built.path().join(&name);
    if cfg!(windows) {
        std::fs::copy(built, &to).unwrap();
    } else {
        // By another program: one that another test starts meanwhile would hold the copy open for
        // writing, had this process made it, and Linux doesn't start such a file.
        let copied = Command::new("cp").arg(built).arg(&to).status().unwrap();
        assert!(copied.success());
    }
    Metal::native(to)
}

/// The arguments of each run so far.
pub fn runs(metal: &Metal) -> Vec<Vec<String>> {
    let log = metal.compiler.with_file_name("log.txt");
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(|l| l.split('\u{1f}').map(str::to_owned).collect())
        .collect()
}

struct Shaders {
    dir: tempfile::TempDir,
    metal: Metal,
    sources: Vec<Source>,
    flags: Vec<String>,
}

impl Shaders {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut this = Self {
            metal: fake(&dir.path().join("tool")),
            dir,
            sources: Vec::new(),
            flags: Vec::new(),
        };
        for (path, text) in files {
            this.write(path, text);
            if path.ends_with(".metal") {
                this.sources.push(Source {
                    path: this.dir.path().join(path),
                    flags: Vec::new(),
                });
            }
        }
        this
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn compile(&self) -> Result<String> {
        let zone = self.dir.path().join("zone");
        let library = compile(
            &self.metal,
            &Job {
                name: "App",
                sources: &self.sources,
                deployment_target: "17.0",
                sdk: Path::new("/sdk"),
                compiler_flags: self.flags.clone(),
                linker_flags: Vec::new(),
                directory: &zone.join("Metal"),
                zone: &zone,
                root: self.dir.path(),
            },
        )?;
        Ok(std::fs::read_to_string(library)?)
    }
}

#[test]
fn compiles_then_links_with_whole_arguments() {
    let mut shaders = Shaders::new(&[("my app/a b.metal", "one"), ("other/A B.metal", "two")]);
    // Never read by a shell, nor split.
    let hostile = "-DX=\"a b\" & calc.exe | $(id) `id` %PATH% ^";
    shaders.flags = vec![hostile.into()];
    assert_eq!(shaders.compile().unwrap(), "LIBAIR(one)AIR(two)");
    let runs = runs(&shaders.metal);
    assert_eq!(runs.len(), 3);
    for run in &runs[..2] {
        assert_eq!(
            run[..5],
            ["-c", "-target", "air64-apple-ios17.0", "-isysroot", "/sdk"]
        );
        assert!(run.contains(&hostile.to_owned()), "{run:?}");
        assert!(run.last().unwrap().ends_with(".metal"));
    }
    assert_eq!(runs[2][..3], ["-target", "air64-apple-ios17.0", "-o"]);
}

#[test]
fn only_what_changed_is_compiled_again() {
    let mut shaders = Shaders::new(&[
        ("a.metal", "#include \"my types.h\"\n"),
        ("my types.h", "x"),
        ("b.metal", "b"),
    ]);
    let count = |shaders: &Shaders| {
        let before = runs(&shaders.metal).len();
        shaders.compile().unwrap();
        runs(&shaders.metal).len() - before
    };
    assert_eq!(count(&shaders), 3);
    assert_eq!(count(&shaders), 0);
    // Dates of files have a limited precision.
    std::thread::sleep(std::time::Duration::from_millis(50));
    shaders.write("my types.h", "y");
    assert_eq!(count(&shaders), 2, "the header's user, and the link");
    shaders.sources.pop();
    assert_eq!(count(&shaders), 1, "the link");
    shaders.flags.push("-DX".into());
    assert_eq!(count(&shaders), 2);
}

#[test]
fn an_error_leaves_nothing_that_looks_built() {
    let shaders = Shaders::new(&[("a.metal", "fine"), ("b.metal", "\n#error no\n")]);
    for _ in 0..2 {
        let error = shaders.compile().unwrap_err().to_string();
        assert!(error.contains("Metal shaders of App"), "{error}");
    }
    assert!(
        !shaders
            .dir
            .path()
            .join("zone/Metal/library.metallib")
            .exists()
    );
    shaders.write("b.metal", "mended");
    assert_eq!(shaders.compile().unwrap(), "LIBAIR(fine)AIR(mended)");
}

#[test]
fn writes_through_no_link() {
    let shaders = Shaders::new(&[("a.metal", "x")]);
    let (zone, victim) = (
        shaders.dir.path().join("zone"),
        shaders.dir.path().join("victim"),
    );
    std::fs::create_dir_all(&zone).unwrap();
    std::fs::create_dir_all(&victim).unwrap();
    crate::build::guard::tests::link(&victim, &zone.join("Metal"));
    assert!(shaders.compile().is_err());
    assert_eq!(std::fs::read_dir(victim).unwrap().count(), 0);
}

#[test]
fn flags_that_write_or_load_are_refused() {
    let check = |flags: &[&str]| {
        let flags: Vec<String> = flags.iter().map(|f| (*f).to_owned()).collect();
        check_flags("MTL_COMPILER_FLAGS", &flags)
    };
    check(&[
        "-DX=1",
        "-I",
        "include",
        "-Wno-unused",
        "-fcikernel",
        "-std=metal3.1",
        "-Os",
    ])
    .unwrap();
    for flags in [
        &["-o", "../../victim"][..],
        &["-MF", "x"],
        &["-Wp,-MD,x"],
        &["-Wl,-o,x"],
        &["-serialize-diagnostics", "x"],
        &["-index-store-path", "x"],
        &["-fplugin=x.dll"],
        &["-fmodules-cache-path=x"],
        &["-Xclang", "-load"],
        &["-save-temps"],
        &["@file"],
        &["other.metal"],
        &["-I"],
    ] {
        let error = check(flags).unwrap_err().to_string();
        assert!(error.contains(flags[0]), "{error}");
    }
}

#[test]
fn finds_sources_but_not_the_excluded() {
    let shaders = Shaders::new(&[
        ("t/a.metal", ""),
        ("t/x/b.metal", ""),
        ("t/.b/c.metal", ""),
        ("t/d.txt", ""),
    ]);
    let directory = shaders.dir.path().join("t");
    assert_eq!(sources_below(&directory, &[]).unwrap().len(), 2);
    assert_eq!(
        sources_below(&directory, &[directory.join("x")]).unwrap(),
        [directory.join("a.metal")]
    );
}

// MARK: Installing

fn windows(root: &Path, run: fn(&Path) -> Result<()>) -> Host {
    Host {
        directory: root.join("compote/metal"),
        kind: Kind::Windows {
            program_files: vec![root.join("Program Files")],
            path: vec![PathBuf::from("."), root.join("on path")],
            variable: None,
            run,
        },
    }
}

/// What the fake installer, `<root>/setup.exe`, and its uninstaller do.
fn fake_installer(program: &Path) -> Result<()> {
    if program.ends_with("Uninstall.exe") {
        std::fs::remove_dir_all(program.parent().unwrap())?;
        return Ok(());
    }
    let tools = program.with_file_name("Program Files").join(DIRECTORY);
    let metal = fake(&tools.join("bin"));
    std::fs::rename(metal.compiler, tools.join("bin/metal.exe"))?;
    std::fs::write(tools.join("Uninstall.exe"), "")?;
    Ok(())
}

#[test]
fn installs_and_uninstalls_on_windows() {
    let dir = tempfile::tempdir().unwrap();
    let host = windows(dir.path(), fake_installer);
    assert!(host.find().unwrap().is_none());
    assert_eq!(
        host.uninstall().unwrap(),
        "Metal toolchain is not installed"
    );
    let setup = dir.path().join("setup.exe");
    assert_eq!(
        host.install(&setup).unwrap(),
        "Apple metal version 1.2 (fake)"
    );
    let found = host.find().unwrap().unwrap();
    assert!(host.is_ours(&found) && found.compiler.ends_with("bin/metal.exe"));
    // Again, over its own.
    host.install(&setup).unwrap();
    assert_eq!(host.uninstall().unwrap(), "Uninstalled Metal toolchain");
    assert!(host.find().unwrap().is_none() && host.record().is_none());
}

#[test]
fn never_removes_a_copy_of_the_users() {
    fn never(program: &Path) -> Result<()> {
        panic!("{} should not run", program.display())
    }
    let dir = tempfile::tempdir().unwrap();
    let setup = dir.path().join("setup.exe");
    fake_installer(&setup).unwrap();
    let host = windows(dir.path(), never);
    let found = host.find().unwrap().unwrap();
    assert!(!host.is_ours(&found));
    let error = host.install(&setup).unwrap_err().to_string();
    assert!(
        error.contains("already installed, not by compote"),
        "{error}"
    );
    assert!(host.uninstall().unwrap().contains("did not install"));
    assert!(found.compiler.is_file());

    // One compote installed, which the user replaced since with another version.
    std::fs::remove_dir_all(dir.path().join("Program Files")).unwrap();
    windows(dir.path(), fake_installer).install(&setup).unwrap();
    std::fs::write(&found.compiler, "newer").unwrap();
    assert!(host.uninstall().unwrap().contains("did not install"));
    assert!(found.compiler.is_file());
}

#[test]
fn an_installer_that_installs_nothing_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let host = windows(dir.path(), |_| Ok(()));
    let error = host
        .install(&dir.path().join("x.exe"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("left no metal.exe"), "{error}");
    assert!(host.record().is_none());
}

#[test]
fn looks_on_the_path_and_where_the_variable_says() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = windows(dir.path(), fake_installer);
    let on_path = fake(&dir.path().join("on path"));
    assert_eq!(host.find().unwrap().unwrap().compiler, on_path.compiler);
    let Kind::Windows { variable, .. } = &mut host.kind else {
        unreachable!()
    };
    *variable = Some(dir.path().join("nowhere"));
    assert!(host.find().unwrap_err().to_string().contains(VARIABLE));
}

#[test]
fn installs_and_uninstalls_through_wine() {
    let dir = tempfile::tempdir().unwrap();
    let wine = fake(&dir.path().join("wine-bin"));
    let host = |program| Host {
        directory: dir.path().join("metal"),
        kind: Kind::Wine { program },
    };
    let setup = dir.path().join("setup.exe");
    let error = host(None).install(&setup).unwrap_err().to_string();
    assert!(error.contains("could not locate Wine"), "{error}");
    let host = host(Some(wine.compiler.clone()));
    assert_eq!(
        host.install(&setup).unwrap(),
        "Apple metal version 1.2 (fake)"
    );
    let runs = runs(&wine);
    assert_eq!(runs[0][1..], ["/c", "exit", "0"]);
    assert_eq!(runs[1], [setup.to_str().unwrap(), "/S"]);
    let found = host.find().unwrap().unwrap();
    assert!(host.is_ours(&found));
    assert_eq!(found.version().unwrap(), "Apple metal version 1.2 (fake)");
    assert_eq!(host.uninstall().unwrap(), "Uninstalled Metal toolchain");
    assert!(!dir.path().join("metal").exists());
    assert_eq!(
        host.uninstall().unwrap(),
        "Metal toolchain is not installed"
    );
}
