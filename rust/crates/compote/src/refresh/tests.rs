//! Made-up apps, devices and account. No network, no device, a config directory of their own.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use super::*;
use crate::appid::tests::{TEAM, made};
use store::{OnWatch, SignedBundle};

const PHONE: &str = "00008030-001A2B3C4D5E802E";
const PAD: &str = "00008110-000000000000001E";
const WATCH_APP: &str = "dev.a.Hello.watchkitapp";
const NOW: i64 = 1_800_000_000;
const HOUR: i64 = 3_600;
const DAY: i64 = 24 * HOUR;

/// What the fakes were asked, in order.
type Calls = Rc<RefCell<Vec<String>>>;

struct FakeApple {
    calls: Calls,
    team: Option<&'static str>,
    ids: Vec<AppId>,
    /// Why the session doesn't open.
    refusal: Option<Stop>,
    /// The end of the profiles it gives, and the devices they are for.
    ends: i64,
    devices: Vec<String>,
    /// Entitlements granted by its profiles.
    grants: plist::Dictionary,
    /// The plans it signed with.
    signed: Vec<BTreeMap<String, BundleSigning>>,
    /// Run while signing, as another compote would.
    meanwhile: Option<Box<dyn Fn()>>,
}

impl Apple for FakeApple {
    fn team(&mut self) -> Result<String, Stop> {
        self.team
            .map(str::to_owned)
            .ok_or_else(|| Stop::LogIn("your login has expired.".into()))
    }

    fn open(&mut self) -> Result<Vec<AppId>, Stop> {
        self.calls.borrow_mut().push("open".into());
        match self.refusal.take() {
            Some(stop) => Err(stop),
            None => Ok(self.ids.clone()),
        }
    }

    fn profile(&mut self, id: &AppId) -> Result<Profile, Stop> {
        let call = format!("profile {}", short(&id.identifier));
        self.calls.borrow_mut().push(call);
        Ok(Profile {
            data: b"profile".to_vec(),
            ends: self.ends,
            devices: Some(self.devices.clone()),
            entitlements: self.grants.clone(),
        })
    }

    fn sign(&mut self, app: &Path, plan: &BTreeMap<String, BundleSigning>) -> Result<()> {
        assert!(app.join("Info.plist").is_file());
        self.calls.borrow_mut().push("sign".into());
        std::fs::write(app.join("signed"), "again")?;
        self.signed.push(plan.clone());
        if let Some(meanwhile) = &self.meanwhile {
            meanwhile();
        }
        Ok(())
    }
}

struct FakeDevices {
    calls: Calls,
    /// The apps of each device that answers.
    apps: BTreeMap<String, Vec<App>>,
    /// Devices that refuse installs, as a locked one does.
    locked: BTreeSet<String>,
    /// The apps of the Apple Watch, and why it can't be reached.
    on_watch: BTreeSet<String>,
    watch_away: Option<&'static str>,
    /// An update of the iOS app removes its watch app from the watch.
    iphone_removes: bool,
}

impl Devices for FakeDevices {
    fn apps(&mut self, udid: &str) -> Result<Vec<App>> {
        self.calls.borrow_mut().push(format!("apps {udid}"));
        let apps = self.apps.get(udid);
        let apps = apps.with_context(|| format!("device {udid} is not connected"))?;
        Ok(apps
            .iter()
            .map(|a| on(&a.bundle_id, a.executable.as_deref()))
            .collect())
    }

    fn install(&mut self, udid: &str, app: &Path) -> Result<()> {
        assert!(app.join("signed").is_file(), "installed what wasn't signed");
        let file = app.file_name().unwrap().to_string_lossy().into_owned();
        self.calls
            .borrow_mut()
            .push(format!("install {file} {udid}"));
        if self.locked.contains(udid) {
            bail!("the device is locked");
        }
        if self.iphone_removes {
            self.on_watch.clear();
        }
        Ok(())
    }

    fn watch_has(&mut self, _: &str, identifier: &str) -> Result<bool> {
        let call = format!("watch has {}", short(identifier));
        self.calls.borrow_mut().push(call);
        match self.watch_away {
            Some(why) => bail!(why),
            None => Ok(self.on_watch.contains(identifier)),
        }
    }

    fn install_on_watch(&mut self, _: &str, app: &Path) -> Result<()> {
        assert!(
            app.join("../../signed").is_file(),
            "installed what wasn't signed"
        );
        let file = app.file_name().unwrap().to_string_lossy().into_owned();
        self.calls
            .borrow_mut()
            .push(format!("watch install {file}"));
        if let Some(why) = self.watch_away {
            bail!(why);
        }
        self.on_watch.insert(id(WATCH_APP));
        Ok(())
    }
}

fn on(identifier: &str, executable: Option<&str>) -> App {
    App {
        bundle_id: identifier.into(),
        executable: executable.map(str::to_owned),
    }
}

fn id(bundle: &str) -> String {
    auth::registered_identifier(bundle, TEAM)
}

struct World {
    dir: tempfile::TempDir,
    calls: Calls,
    apple: Option<FakeApple>,
    devices: Option<FakeDevices>,
}

impl World {
    fn new() -> Self {
        let calls = Calls::default();
        Self {
            dir: tempfile::tempdir().unwrap(),
            apple: Some(FakeApple {
                calls: calls.clone(),
                team: Some(TEAM),
                ids: Vec::new(),
                refusal: None,
                ends: NOW + 7 * DAY,
                devices: vec![PHONE.into(), PAD.into()],
                grants: plist::Dictionary::new(),
                signed: Vec::new(),
                meanwhile: None,
            }),
            devices: Some(FakeDevices {
                calls: calls.clone(),
                apps: BTreeMap::new(),
                locked: BTreeSet::new(),
                on_watch: BTreeSet::new(),
                watch_away: None,
                iphone_removes: true,
            }),
            calls,
        }
    }

    fn apple(&mut self) -> &mut FakeApple {
        self.apple.as_mut().unwrap()
    }

    fn devices(&mut self) -> &mut FakeDevices {
        self.devices.as_mut().unwrap()
    }

    fn store(&self) -> Store {
        Store::new(&self.dir.path().join("config"))
    }

    /// Installs the app `bundle`, with these extensions, as compote does: it is remembered, on
    /// the device, and the account has its App IDs.
    fn install(&mut self, udid: &str, bundle: &str, extensions: &[&str], ends: i64) -> Installed {
        let name = bundle.rsplit('.').next().unwrap();
        let app = self.dir.path().join("project").join(format!("{name}.app"));
        let mut bundles = vec![SignedBundle {
            path: String::new(),
            identifier: id(bundle),
        }];
        write_info(&app, &id(bundle), name);
        for extension in extensions {
            let identifier = id(&format!("{bundle}.{extension}"));
            write_info(
                &app.join("PlugIns").join(format!("{extension}.appex")),
                &identifier,
                extension,
            );
            bundles.push(SignedBundle {
                path: format!("PlugIns/{extension}.appex"),
                identifier,
            });
        }
        for signed in &bundles {
            let made = made(short(&signed.identifier));
            self.apple().ids.push(made);
        }
        let there = self.devices().apps.entry(udid.into()).or_default();
        there.push(on(&id(bundle), Some(name)));
        let record = Installed {
            udid: udid.into(),
            device: if udid == PHONE { "iPhone" } else { "iPad" }.into(),
            identifier: id(bundle),
            app: bundle.into(),
            executable: Some(name.into()),
            team: TEAM.into(),
            bundles,
            watches: Vec::new(),
            reused: false,
            ends,
            copy: None,
            on_watch: None,
        };
        self.store().remember(record, &app).unwrap();
        self.store().get(udid, &id(bundle)).unwrap().unwrap()
    }

    /// An app with a watch app, which compote put on the watch.
    fn install_with_watch(&mut self, ends: i64) -> Installed {
        let mut app = self.install(PHONE, "dev.a.Hello", &[], ends);
        let source = self.dir.path().join("project/Hello.app");
        let identifier = id(WATCH_APP);
        write_info(&source.join("Watch/W.app"), &identifier, "W");
        self.apple().ids.push(made(WATCH_APP));
        self.devices().on_watch.insert(identifier.clone());
        app.bundles.push(SignedBundle {
            path: "Watch/W.app".into(),
            identifier,
        });
        let store = self.store();
        store.remember(app.clone(), &source).unwrap();
        let there = OnWatch { ends, owed: false };
        store.watch_done(&app, Some(there)).unwrap();
        store.get(PHONE, &app.identifier).unwrap().unwrap()
    }

    fn on_watch(&self) -> Option<OnWatch> {
        let app = self.store().get(PHONE, &id("dev.a.Hello")).unwrap();
        app.unwrap().on_watch
    }

    fn run(&mut self, args: &[&str]) -> (Outcome, String) {
        let (outcome, text) = self.try_run(args);
        (outcome.unwrap(), text)
    }

    fn try_run(&mut self, args: &[&str]) -> (Result<Outcome>, String) {
        let args = parse(args);
        let store = self.store();
        let mut refresh = Refresh {
            args: &args,
            now: NOW,
            store: &store,
            apple: self.apple.take().unwrap(),
            devices: self.devices.take().unwrap(),
            out: Vec::new(),
        };
        let outcome = refresh.run();
        let text = String::from_utf8(refresh.out).unwrap();
        self.apple = Some(refresh.apple);
        self.devices = Some(refresh.devices);
        for secret in [TEAM, PHONE, PAD] {
            assert!(!text.contains(secret), "{text}");
        }
        (outcome, text)
    }

    fn calls(&self) -> Vec<String> {
        self.calls.take()
    }

    fn ends(&self, udid: &str, bundle: &str) -> Option<i64> {
        let app = self.store().get(udid, &id(bundle)).unwrap();
        app.map(|app| app.ends)
    }
}

fn write_info(bundle: &Path, identifier: &str, executable: &str) {
    std::fs::create_dir_all(bundle).unwrap();
    let info = plist::Dictionary::from_iter([
        (
            "CFBundleIdentifier".to_owned(),
            plist::Value::from(identifier),
        ),
        ("CFBundleExecutable".to_owned(), executable.into()),
    ]);
    plist::Value::Dictionary(info)
        .to_file_xml(bundle.join("Info.plist"))
        .unwrap();
}

fn parse(args: &[&str]) -> RefreshArgs {
    use clap::Parser;
    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: RefreshArgs,
    }
    Cli::try_parse_from([&["t"], args].concat()).unwrap().args
}

#[test]
fn an_app_due_within_a_day_is_signed_again_and_installed_over() {
    let mut world = World::new();
    world.install(PHONE, "dev.a.Hello", &["Widget"], NOW + 20 * HOUR);
    world.install(PHONE, "dev.a.Later", &[], NOW + 3 * DAY);
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Done);
    assert!(text.contains("dev.a.Hello on iPhone: ends "), "{text}");
    assert!(text.contains("dev.a.Later on iPhone: ends "), "{text}");
    assert!(text.contains("dev.a.Hello on iPhone: refreshed"), "{text}");
    assert_eq!(
        world.calls(),
        [
            format!("apps {PHONE}"),
            "open".into(),
            "profile dev.a.Hello".into(),
            "profile dev.a.Hello.Widget".into(),
            "sign".into(),
            format!("install Hello.app {PHONE}"),
        ]
    );
    assert_eq!(world.ends(PHONE, "dev.a.Hello"), Some(NOW + 7 * DAY));
    assert_eq!(world.ends(PHONE, "dev.a.Later"), Some(NOW + 3 * DAY));
    let plan = &world.apple().signed[0];
    assert_eq!(plan[""].bundle_id, Some(id("dev.a.Hello")));
    let widget = &plan["PlugIns/Widget.appex"];
    assert_eq!(widget.bundle_id, Some(id("dev.a.Hello.Widget")));

    // Nothing is due any more, and nobody is called.
    assert_eq!(world.run(&[]).0, Outcome::Done);
    assert!(world.calls().is_empty());
}

#[test]
fn an_app_already_ended_is_due() {
    let mut world = World::new();
    world.install(PHONE, "dev.a.Hello", &[], NOW - 2 * DAY);
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Done);
    assert!(text.contains("ended "), "{text}");
    assert_eq!(world.ends(PHONE, "dev.a.Hello"), Some(NOW + 7 * DAY));
}

#[test]
fn the_window_and_the_apps_can_be_chosen() {
    let mut world = World::new();
    for bundle in ["dev.a.One", "dev.a.Two"] {
        world.install(PHONE, bundle, &[], NOW + 3 * DAY);
    }
    assert!(
        world
            .run(&["--within", "2"])
            .1
            .contains("Nothing to refresh")
    );
    world.run(&["--within", "4", "Two"]);
    assert_eq!(world.ends(PHONE, "dev.a.One"), Some(NOW + 3 * DAY));
    assert_eq!(world.ends(PHONE, "dev.a.Two"), Some(NOW + 7 * DAY));
    let error = world.try_run(&["dev.a.Other"]).0.unwrap_err();
    assert!(error.to_string().contains("remembers no app dev.a.Other"));
}

#[test]
fn a_dry_run_reads_the_device_and_changes_nothing() {
    let mut world = World::new();
    world.install(PHONE, "dev.a.Hello", &[], NOW);
    world.install(PHONE, "dev.a.Gone", &[], NOW);
    world.devices().apps.get_mut(PHONE).unwrap().pop();
    let (outcome, text) = world.run(&["--dry-run"]);
    assert_eq!(outcome, Outcome::Done);
    assert!(
        text.contains("dev.a.Hello on iPhone: would be signed again"),
        "{text}"
    );
    assert!(
        text.contains("dev.a.Gone on iPhone: removed from the device"),
        "{text}"
    );
    assert_eq!(world.calls(), [format!("apps {PHONE}")]);
    assert_eq!(world.ends(PHONE, "dev.a.Hello"), Some(NOW));
    assert_eq!(world.ends(PHONE, "dev.a.Gone"), Some(NOW));
}

#[test]
fn an_app_removed_from_the_device_is_forgotten_and_not_put_back() {
    let mut world = World::new();
    let app = world.install(PHONE, "dev.a.Hello", &[], NOW);
    let copy = world.store().copy(&app).unwrap();
    world.devices().apps.get_mut(PHONE).unwrap().clear();
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Done);
    assert!(text.contains("not put back"), "{text}");
    assert_eq!(world.calls(), [format!("apps {PHONE}")]);
    assert_eq!(world.ends(PHONE, "dev.a.Hello"), None);
    assert!(!copy.exists());
}

#[test]
fn another_app_under_the_same_app_id_is_not_replaced() {
    let mut world = World::new();
    world.install(PHONE, "dev.a.Hello", &[], NOW);
    let there = vec![on(&id("dev.a.Hello"), Some("Notes"))];
    world.devices().apps.insert(PHONE.into(), there);
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Done);
    assert!(
        text.contains("another app, Notes, took its place"),
        "{text}"
    );
    assert_eq!(world.calls(), [format!("apps {PHONE}")]);
}

#[test]
fn an_absent_or_locked_device_does_not_stop_the_others() {
    let mut world = World::new();
    world.install(PAD, "dev.a.Hello", &[], NOW);
    world.install(PHONE, "dev.a.Hello", &[], NOW);
    let absent = world.devices().apps.remove(PAD);
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Incomplete);
    assert!(text.contains("iPad: not reached"), "{text}");
    assert_eq!(world.ends(PAD, "dev.a.Hello"), Some(NOW));
    assert_eq!(world.ends(PHONE, "dev.a.Hello"), Some(NOW + 7 * DAY));

    // Back, but locked: its app stays due.
    world.devices().apps.insert(PAD.into(), absent.unwrap());
    world.devices().locked.insert(PAD.into());
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Incomplete);
    assert!(
        text.contains("on iPad: not refreshed: the device is locked"),
        "{text}"
    );
    assert_eq!(world.ends(PAD, "dev.a.Hello"), Some(NOW));
}

#[test]
fn only_known_devices_are_reached() {
    let mut world = World::new();
    world.install(PHONE, "dev.a.Hello", &[], NOW);
    // Someone else's, plugged in, with an app of the same name.
    let theirs = vec![on(&id("dev.a.Hello"), Some("Hello"))];
    world.devices().apps.insert(PAD.into(), theirs);
    world.run(&[]);
    assert!(!world.calls().iter().any(|call| call.contains(PAD)));
}

#[test]
fn a_login_that_ended_stops_before_any_device() {
    let mut world = World::new();
    world.install(PHONE, "dev.a.Hello", &[], NOW);
    world.apple().team = None;
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::LogIn);
    assert!(text.contains("compote auth login"), "{text}");
    assert!(world.calls().is_empty());
}

#[test]
fn apple_is_asked_once_when_it_refuses_the_login_or_fails() {
    for (refusal, expected) in [
        (Stop::LogIn("session expired".into()), Outcome::LogIn),
        (
            Stop::Failed(anyhow!("no route to host")),
            Outcome::Incomplete,
        ),
    ] {
        let mut world = World::new();
        world.install(PHONE, "dev.a.One", &[], NOW);
        world.install(PHONE, "dev.a.Two", &[], NOW);
        world.install(PAD, "dev.a.One", &[], NOW);
        world.apple().refusal = Some(refusal);
        assert_eq!(world.run(&[]).0, expected);
        let calls = world.calls();
        assert_eq!(calls.iter().filter(|call| *call == "open").count(), 1);
        assert!(!calls.iter().any(|call| call.starts_with("install")));
    }
}

#[test]
fn a_missing_app_id_is_not_registered() {
    let mut world = World::new();
    world.install(PHONE, "dev.a.Hello", &["Widget"], NOW);
    world.install(PHONE, "dev.a.Other", &[], NOW);
    world
        .apple()
        .ids
        .retain(|i| i.identifier != id("dev.a.Hello.Widget"));
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Incomplete);
    assert!(
        text.contains("no longer has the App ID dev.a.Hello.Widget"),
        "{text}"
    );
    assert!(!world.calls().contains(&"profile dev.a.Hello".to_owned()));
    assert_eq!(world.ends(PHONE, "dev.a.Other"), Some(NOW + 7 * DAY));
}

/// The watch app needs a profile for the watch, which the others do not.
#[test]
fn the_profile_of_a_watch_app_must_be_for_the_watch() {
    const WATCH: &str = "the-UDID-of-the-watch";
    for (listed, expected) in [(false, Outcome::Incomplete), (true, Outcome::Done)] {
        let mut world = World::new();
        let mut app = world.install(PHONE, "dev.you.Hello", &[], NOW + HOUR);
        let copy = world.store().copy(&app).unwrap();
        let source = world.dir.path().join("again.app");
        crate::sdk::extract::copy_tree(&copy, &source).unwrap();
        let identifier = id("dev.you.Hello.watchkitapp");
        write_info(&source.join("Watch/W.app"), &identifier, "W");
        world.apple().ids.push(made("dev.you.Hello.watchkitapp"));
        app.bundles.push(SignedBundle {
            path: "Watch/W.app".into(),
            identifier,
        });
        app.watches = vec![WATCH.into()];
        world.store().remember(app, &source).unwrap();
        if listed {
            world.apple().devices.push(WATCH.into());
        }
        let (outcome, text) = world.run(&[]);
        assert_eq!(outcome, expected, "{text}");
        assert_eq!(text.contains("no longer for its Apple Watch"), !listed);
        assert_eq!(world.calls().contains(&"sign".to_owned()), listed);
    }
}

#[test]
fn a_watch_app_compote_installed_is_renewed_after_its_ios_app() {
    let mut world = World::new();
    world.install_with_watch(NOW + HOUR);
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Done, "{text}");
    assert!(
        text.contains("refreshed on the Apple Watch, ends"),
        "{text}"
    );
    let calls = world.calls();
    assert_eq!(calls[1], "watch has dev.a.Hello.watchkitapp");
    assert_eq!(
        calls[calls.len() - 2..],
        [
            format!("install Hello.app {PHONE}"),
            "watch install W.app".into()
        ]
    );
    let ends = NOW + 7 * DAY;
    assert_eq!(world.on_watch(), Some(OnWatch { ends, owed: false }));
    assert!(world.run(&[]).1.contains("Nothing to refresh"));
}

#[test]
fn a_watch_that_fails_is_tried_again_alone() {
    for why in ["it is asleep", "it no longer trusts compote"] {
        let mut world = World::new();
        world.install_with_watch(NOW);
        world.devices().watch_away = Some(why);
        let (outcome, text) = world.run(&[]);
        assert_eq!(outcome, Outcome::Incomplete);
        assert!(text.contains("dev.a.Hello on iPhone: refreshed"), "{text}");
        let left = format!("not refreshed on the Apple Watch, left for next time: {why}");
        assert!(text.contains(&left), "{text}");
        assert_eq!(world.ends(PHONE, "dev.a.Hello"), Some(NOW + 7 * DAY));
        assert!(world.on_watch().unwrap().owed);

        // Back. The iPhone removed the app from it, not the person: it is put there again, and
        // the iOS app, already renewed with the same end, isn't touched.
        world.calls();
        world.devices().watch_away = None;
        assert!(world.devices().on_watch.is_empty());
        let (outcome, text) = world.run(&[]);
        assert_eq!(outcome, Outcome::Done, "{text}");
        let calls = world.calls();
        assert!(
            calls.contains(&"watch install W.app".to_owned()),
            "{calls:?}"
        );
        assert!(!calls.iter().any(|call| call.starts_with("install")));
        assert!(!world.on_watch().unwrap().owed);
    }
}

#[test]
fn a_watch_app_removed_on_the_watch_is_not_put_back() {
    let mut world = World::new();
    world.install_with_watch(NOW);
    world.devices().on_watch.clear();
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Done);
    assert!(text.contains("It is not put back there"), "{text}");
    assert!(!world.calls().contains(&"watch install W.app".to_owned()));
    assert_eq!(world.on_watch(), None);
    assert_eq!(world.ends(PHONE, "dev.a.Hello"), Some(NOW + 7 * DAY));
}

#[test]
fn a_watch_app_the_iphone_transfers_is_left_to_it() {
    let mut world = World::new();
    let app = world.install_with_watch(NOW);
    world.store().watch_done(&app, None).unwrap();
    let (outcome, _) = world.run(&[]);
    assert_eq!(outcome, Outcome::Done);
    assert!(!world.calls().iter().any(|call| call.starts_with("watch")));
}

#[test]
fn an_ios_app_installed_again_owes_its_watch_app() {
    let mut world = World::new();
    let app = world.install_with_watch(NOW + 7 * DAY);
    let source = world.dir.path().join("project/Hello.app");
    let mut newer = app.clone();
    newer.on_watch = None;
    world.store().remember(newer.clone(), &source).unwrap();
    assert!(world.on_watch().unwrap().owed);
    // Due at once, though nothing ends soon and Apple's profile ends no later.
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Done, "{text}");
    let calls = world.calls();
    assert!(calls.contains(&"watch install W.app".to_owned()), "{text}");
    assert!(!world.on_watch().unwrap().owed);
    // Without its watch app, it owes nothing.
    newer.bundles.pop();
    world.store().remember(newer, &source).unwrap();
    assert_eq!(world.on_watch(), None);
}

#[test]
fn a_profile_that_would_not_help_is_not_installed() {
    let mut world = World::new();
    world.install(PHONE, "dev.a.Hello", &[], NOW + HOUR);
    world.apple().ends = NOW + HOUR;
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Incomplete);
    assert!(text.contains("no later than"), "{text}");
    world.apple().ends = NOW + 7 * DAY;
    world.apple().devices = vec![PAD.into()];
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Incomplete);
    assert!(text.contains("no longer for this device"), "{text}");
    assert!(!world.calls().iter().any(|call| call.starts_with("install")));
}

#[test]
fn what_was_installed_is_refreshed_whatever_became_of_the_build() {
    let mut world = World::new();
    let app = world.install(PHONE, "dev.a.Hello", &[], NOW);
    std::fs::remove_dir_all(world.dir.path().join("project")).unwrap();
    assert_eq!(world.run(&[]).0, Outcome::Done);

    // The copy itself, changed then deleted.
    let mut world_app = app;
    for damage in [
        (|copy: &Path| write_info(copy, "dev.other", "Hello")) as fn(&Path),
        |copy| std::fs::remove_dir_all(copy).unwrap(),
    ] {
        world.calls();
        world_app.ends = NOW + 7 * DAY;
        damage(&world.store().copy(&world_app).unwrap());
        let (outcome, text) = world.run(&["--within", "7"]);
        assert_eq!(outcome, Outcome::Incomplete);
        assert!(text.contains("Install it once more"), "{text}");
        assert_eq!(world.calls(), [format!("apps {PHONE}")]);
    }
}

#[test]
fn an_app_of_another_account_is_left() {
    let mut world = World::new();
    world.install(PHONE, "dev.a.Hello", &[], NOW);
    world.apple().team = Some("ZZZZZ99999");
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Incomplete);
    assert!(text.contains("another Apple account"), "{text}");
    assert_eq!(world.calls(), [format!("apps {PHONE}")]);
}

#[test]
fn an_app_installed_again_meanwhile_is_left() {
    let mut world = World::new();
    let app = world.install(PHONE, "dev.a.Hello", &[], NOW);
    let store = world.store();
    let build = world.dir.path().join("project").join("Hello.app");
    world.apple().meanwhile = Some(Box::new(move || {
        let mut newer = app.clone();
        newer.ends = NOW + 6 * DAY;
        store.remember(newer, &build).unwrap();
    }));
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Incomplete);
    assert!(text.contains("installed again meanwhile"), "{text}");
    assert!(!world.calls().iter().any(|call| call.starts_with("install")));
    assert_eq!(world.ends(PHONE, "dev.a.Hello"), Some(NOW + 6 * DAY));
}

#[test]
fn a_reused_app_id_keeps_only_what_the_app_asks_for() {
    let mut world = World::new();
    let mut app = world.install(PHONE, "dev.a.Old", &[], NOW);
    app.app = "dev.a.Hello".into();
    app.reused = true;
    let build = world.dir.path().join("project").join("Old.app");
    world.store().remember(app, &build).unwrap();
    let grants = [
        ("get-task-allow", true),
        ("com.apple.developer.homekit", true),
    ];
    world.apple().grants = grants
        .iter()
        .map(|(key, value)| ((*key).to_owned(), plist::Value::from(*value)))
        .collect();
    let (outcome, text) = world.run(&["dev.a.Hello"]);
    assert_eq!(outcome, Outcome::Done);
    assert!(
        text.contains("dev.a.Hello (as dev.a.Old) on iPhone: refreshed"),
        "{text}"
    );
    let plan = &world.apple().signed[0][""];
    assert_eq!(plan.bundle_id, Some(id("dev.a.Old")));
    let entitlements = plan.entitlements.as_ref().unwrap();
    assert_eq!(entitlements.keys().collect::<Vec<_>>(), ["get-task-allow"]);
}

#[test]
fn apps_compote_has_no_copy_of_are_named() {
    let mut world = World::new();
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Done);
    assert!(text.contains("install them once more"), "{text}");

    world.install(PHONE, "dev.a.Hello", &[], NOW);
    let there = world.devices().apps.get_mut(PHONE).unwrap();
    there.push(on(&id("dev.a.Before"), Some("Before")));
    there.push(on("com.example.Store", Some("Store")));
    let (outcome, text) = world.run(&[]);
    assert_eq!(outcome, Outcome::Done);
    assert!(
        text.contains("dev.a.Before on iPhone: not known here"),
        "{text}"
    );
    assert!(!text.contains("com.example.Store"), "{text}");
}

#[test]
fn a_new_install_replaces_the_copy() {
    let mut world = World::new();
    let first = world.install(PHONE, "dev.a.Hello", &["Widget"], NOW);
    // Read-only, as files out of a package cache are.
    let resource = world.dir.path().join("project/Hello.app/asset.txt");
    std::fs::write(&resource, "resource").unwrap();
    let mut permissions = std::fs::metadata(&resource).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&resource, permissions).unwrap();
    world.install(PHONE, "dev.a.Hello", &["Widget"], NOW);
    let second = world.install(PHONE, "dev.a.Hello", &[], NOW + 7 * DAY);
    assert_eq!(world.store().all().unwrap().len(), 1);
    assert_eq!(first.copy, second.copy);

    // A build without the extension leaves none of it in the copy.
    let build = world.dir.path().join("project").join("Hello.app");
    std::fs::remove_dir_all(build.join("PlugIns")).unwrap();
    world.store().remember(second.clone(), &build).unwrap();
    let copy = world.store().copy(&second).unwrap();
    assert!(!copy.join("PlugIns").exists());

    // The copy fails: the app is known, and the former copy isn't taken for it.
    let missing = PathBuf::from("no").join("Hello.app");
    assert!(world.store().remember(second, &missing).is_err());
    let app = world.store().all().unwrap().remove(0);
    assert_eq!(app.copy, None);
    assert!(!copy.exists());
}

#[test]
fn a_damaged_file_is_said() {
    let world = World::new();
    let config = world.dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("installs.json"), "{").unwrap();
    let error = world.store().all().unwrap_err();
    assert!(format!("{error:#}").contains("is damaged"));
}
