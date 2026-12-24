//! What a user of compote 0.1.0, the Swift implementation, types and has on disk: every command
//! line below is one its --help gives, and still works, or says what to type instead.

use clap::Parser;

use crate::{AuthCommand, AuthMode, Cli, Command, DevCommand, SdkCommand, auth::token};

/// The subcommands and options of swift/Sources/XToolSupport at the tag v0.1.0.
const COMMANDS: &str = "
setup
doctor
doctor --devices --device-timeout 5
doctor --no-devices
auth
auth -u a@b.c -p pw -m password
auth --username a@b.c --password pw --mode key
auth login -u a@b.c -p pw -m password
auth logout
auth logout -r
auth logout --reset-2fa
auth status
sdk Xcode.xip
sdk --slim Xcode.app
sdk install Xcode.xip
sdk install --slim darwin.xtoolsdk
sdk update
sdk remove
sdk build Xcode.xip out
sdk build Xcode.app out --arch auto
sdk build Xcode.app out --arch x86_64
sdk build Xcode.app out --arch arm64
sdk status
metal-toolchain install metal.exe
metal-toolchain uninstall
metal-toolchain status
new
new Hello -t app
new Hello --template tabs --bundle-id com.you.Hello
new Hello --template widget --org-id com.you --git
new Hello --no-git --skip-setup
dev
dev -c release -v --scheme App --env prod
dev -u UDID --usb --no-launch
dev run --configuration debug --verbose --network
dev run --udid UDID --all --enable-console --frameworks
dev run --disable-console --host 192.168.1.18
dev run -s
dev run --simulator
dev -s
dev run -w
dev --watch
dev build -c release -v --scheme App --env prod
dev build -s -i --triple arm64-apple-ios
dev build --sign --ipa
dev generate-xcode-project
dev build-server
dev build-server --triple arm64-apple-ios --scheme App
ds teams
ds teams list
ds certificates list
ds identifiers list
ds devices list
ds profiles list
ds anisette
devices
devices --usb --wait
devices --network --no-wait
devices --all
install -u UDID --usb App.ipa
install --host 192.168.1.18:49152 App.app
uninstall com.you.Hello
uninstall -u UDID com.you.Hello
launch Hello
launch --udid UDID --network --console Hello -- -flag value
logs
logs Hello --match error --env dev --frameworks
logs --all-processes --usb
crashes
crashes Hello --env dev --limit 3 --out reports
wifi enable
wifi enable -u UDID
wifi status
";

fn parse(line: &str) -> Result<Command, String> {
    Cli::try_parse_from(std::iter::once("compote").chain(line.split_whitespace()))
        .map(|cli| cli.command)
        .map_err(|error| error.to_string())
}

#[test]
fn every_command_line_of_0_1_0_is_understood() {
    let refused: Vec<String> = COMMANDS
        .lines()
        .filter(|line| !line.is_empty())
        .filter_map(|line| Some(format!("compote {line}\n{}", parse(line).err()?)))
        .collect();
    assert!(refused.is_empty(), "{}", refused.join("\n"));
}

#[test]
fn auth_without_a_subcommand_logs_in_with_the_options_given() {
    let Ok(Command::Auth { command, login }) = parse("auth -u a@b.c -m password") else {
        panic!("not auth");
    };
    let login = crate::login_args(command, login).ok().expect("not a login");
    assert_eq!(login.apple_id.as_deref(), Some("a@b.c"));
    assert_eq!(login.mode, Some(AuthMode::Password));

    let Ok(Command::Auth { command, login }) = parse("auth login -u c@d.e") else {
        panic!("not auth");
    };
    let login = crate::login_args(command, login).ok().expect("not a login");
    assert_eq!(login.apple_id.as_deref(), Some("c@d.e"));

    let Ok(Command::Auth { command, login }) = parse("auth status") else {
        panic!("not auth");
    };
    assert!(matches!(
        crate::login_args(command, login),
        Err(AuthCommand::Status)
    ));
}

#[test]
fn sdk_without_a_subcommand_installs() {
    let Ok(Command::Sdk { command, install }) = parse("sdk Xcode.xip") else {
        panic!("not sdk");
    };
    assert!(command.is_none());
    assert_eq!(install.unwrap().path.to_str(), Some("Xcode.xip"));

    let Ok(Command::Sdk { command, install }) = parse("sdk status") else {
        panic!("not sdk");
    };
    assert!(matches!(command, Some(SdkCommand::Status)));
    assert!(install.is_none());
}

#[test]
fn the_last_of_a_flag_and_its_opposite_wins() {
    let git = |line: &str| match parse(line) {
        Ok(Command::New(args)) => !args.no_git,
        _ => panic!("{line}"),
    };
    assert!(git("new Hello"));
    assert!(!git("new Hello --no-git"));
    assert!(git("new Hello --no-git --git"));
    let devices = |line: &str| match parse(line) {
        Ok(Command::Doctor { no_devices, .. }) => !no_devices,
        _ => panic!("{line}"),
    };
    assert!(devices("doctor"));
    assert!(!devices("doctor --devices --no-devices"));
    assert!(devices("doctor --no-devices --devices"));
}

#[test]
fn what_is_not_there_yet_says_what_to_do() {
    let Ok(Command::Dev {
        command: Some(DevCommand::BuildServer { .. }),
        ..
    }) = parse("dev build-server --scheme App")
    else {
        panic!("not dev build-server");
    };
    assert!(crate::NO_BUILD_SERVER.contains(".bsp/compote.json"));

    for line in ["dev -s", "dev run --simulator"] {
        let (Ok(Command::Dev {
            command: Some(DevCommand::Run(args)),
            ..
        })
        | Ok(Command::Dev { run: args, .. })) = parse(line)
        else {
            panic!("{line}");
        };
        // Before anything is read, built or looked for.
        let error = crate::dev::run(args).unwrap_err().to_string();
        assert!(error.contains("--simulator"), "{error}");
    }
}

/// The login of 0.1.0 is bound to an Anisette identity this compote doesn't have.
#[test]
fn the_login_of_0_1_0_is_to_be_made_again() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    std::fs::write(
        dir.path().join("data/XTLAuthToken"),
        r#"{"xcode":{"_0":{"appleID":"a@b.c","adsid":"1","token":"t","expiry":4000000000,"teamID":"TEAMID1234","anisetteProviderID":"local"}}}"#,
    )
    .unwrap();
    let error = token::saved(dir.path()).unwrap_err().to_string();
    assert!(error.contains("`compote auth login`"), "{error}");
}

#[test]
fn variables_of_0_1_0_no_longer_read_are_named() {
    let warnings = |set: &[(&str, &str)]| {
        crate::outdated_variables(|name| {
            set.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, value)| value.to_string())
        })
    };
    assert!(warnings(&[]).is_empty());
    assert!(warnings(&[("XTL_ANISETTE_PROVIDER", "local")]).is_empty());
    let proxy = warnings(&[("XTL_HTTP_PROXY", "proxy.lan:3128")]);
    assert_eq!(proxy.len(), 1);
    assert!(
        proxy[0].contains("XTL_HTTP_PROXY")
            && proxy[0].contains("HTTPS_PROXY=http://proxy.lan:3128"),
        "{proxy:?}"
    );
    let anisette = warnings(&[("COMPOTE_ANISETTE_PROVIDER", "omnisette")]);
    assert_eq!(anisette.len(), 1);
    assert!(anisette[0].contains("on this computer"), "{anisette:?}");
}
