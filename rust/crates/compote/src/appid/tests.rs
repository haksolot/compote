use std::time::{Duration, SystemTime};

use super::*;

pub const TEAM: &str = "ABCDE12345";

/// An account that makes App IDs until `room` runs out.
pub struct FakeApple {
    pub account: ListAppIdsResponse,
    pub room: usize,
    pub added: Vec<String>,
    pub devices: Vec<String>,
}

impl Apple for FakeApple {
    async fn list(&mut self) -> Result<ListAppIdsResponse> {
        Ok(self.account.clone())
    }

    async fn add(&mut self, name: &str, identifier: &str) -> Result<Added> {
        if self.room == 0 {
            return Ok(Added::LimitReached);
        }
        self.room -= 1;
        self.added.push(identifier.to_owned());
        let mut id = made(short(identifier));
        id.name = name.to_owned();
        Ok(Added::Made(id))
    }

    async fn devices(&mut self) -> Result<Vec<String>> {
        Ok(self.devices.clone())
    }

    async fn register(&mut self, udid: &str, name: &str) -> Result<()> {
        self.devices.push(format!("{udid} {name}"));
        Ok(())
    }
}

/// Someone who gives these answers, or nobody.
#[derive(Default)]
pub struct FakePerson {
    pub answers: Vec<&'static str>,
    pub present: bool,
    pub seen: String,
}

impl Person for FakePerson {
    fn present(&self) -> bool {
        self.present
    }
    fn say(&mut self, text: &str) {
        self.seen.push_str(text);
        self.seen.push('\n');
    }
    fn ask(&mut self, question: &str) -> Result<String> {
        assert!(self.present, "asked nobody: {question}");
        self.say(question);
        Ok(self.answers.remove(0).to_owned())
    }
}

pub fn answering(answers: &[&'static str]) -> FakePerson {
    FakePerson {
        answers: answers.to_vec(),
        present: true,
        seen: String::new(),
    }
}

/// The App ID compote makes for `bundle`.
pub fn made(bundle: &str) -> AppId {
    AppId {
        app_id_id: format!("ID{bundle}"),
        identifier: auth::registered_identifier(bundle, TEAM),
        name: auth::app_id_name(bundle),
        features: plist::Dictionary::new(),
        expiration_date: None,
    }
}

pub fn apple(ids: &[&str], quota: Option<(u64, i64)>, room: usize) -> FakeApple {
    FakeApple {
        account: ListAppIdsResponse {
            app_ids: ids.iter().map(|id| made(id)).collect(),
            max_quantity: quota.map(|q| q.0),
            available_quantity: quota.map(|q| q.1),
        },
        room,
        added: Vec::new(),
        devices: Vec::new(),
    }
}

pub fn app(ids: &[&str]) -> Vec<Bundle> {
    ids.iter()
        .enumerate()
        .map(|(i, id)| Bundle {
            path: match i {
                0 => String::new(),
                _ => format!("PlugIns/E{i}.appex"),
            },
            original: (*id).to_owned(),
            entitlements: plist::Dictionary::new(),
        })
        .collect()
}

pub fn phone(ids: &[&str]) -> Destination {
    Destination {
        udid: "00008030-001A2B3C4D5E802E".into(),
        name: "iPhone".into(),
        installed: Some(
            ids.iter()
                .map(|id| App {
                    bundle_id: auth::registered_identifier(id, TEAM),
                    executable: Some("Old".into()),
                })
                .collect(),
        ),
        watches: None,
    }
}

/// An app with a watch app, and a phone with a watch.
fn with_watch() -> (Vec<Bundle>, Destination) {
    let mut bundles = app(&["dev.you.Hello", "dev.you.Hello.watchkitapp"]);
    bundles[1].path = "Watch/HelloWatch.app".into();
    let watch = Watch {
        udid: WATCH.into(),
        name: Some("My Watch".into()),
        model: None,
        version: None,
    };
    let phone = Destination {
        watches: Some(vec![watch]),
        ..phone(&[])
    };
    (bundles, phone)
}

const WATCH: &str = "the-UDID-of-the-watch";

/// What is said before the first registration, and what is registered.
async fn registering(
    apple: &mut FakeApple,
    request: &Request<'_>,
) -> Result<(String, Vec<String>)> {
    let dir = tempfile::tempdir()?;
    let mut person = FakePerson::default();
    let choices = Choices::load(dir.path())?;
    apple.devices.clear();
    register_devices(apple, &mut person, &choices, request).await?;
    assert!(apple.added.is_empty());
    Ok((person.seen, apple.devices.clone()))
}

#[tokio::test]
async fn the_watch_is_registered_once_it_was_said() {
    let (bundles, phone) = with_watch();
    let request = request(&bundles, Some(&phone));
    let mut apple = apple(&["dev.you.Hello"], Some((10, 4)), 5);
    let (said, devices) = registering(&mut apple, &request).await.unwrap();
    assert_eq!(
        devices,
        [
            format!("{} iPhone", phone.udid),
            format!("{WATCH} My Watch")
        ]
    );
    let (before, _) = said.split_once("Registering").unwrap();
    for line in [
        "the device iPhone: would be registered",
        "the Apple Watch My Watch: would be registered",
        "  dev.you.Hello: registered already",
        "  dev.you.Hello.watchkitapp: would be new",
        "it can make 4 more, of 10",
        // A free account, as its count says.
        "put them on the watch themselves",
    ] {
        assert!(before.contains(line), "{line}: {before}");
    }
    for secret in [TEAM, WATCH, &phone.udid] {
        assert!(!said.contains(secret), "{said}");
    }

    let known = [phone.udid.clone(), WATCH.to_lowercase()];
    let paid = ListAppIdsResponse {
        max_quantity: None,
        ..apple.account.clone()
    };
    let lines = watch_lines(&paid, &known, &request).join(
        "
",
    );
    assert!(!lines.contains("would be registered"), "{lines}");
    assert!(!lines.contains("free"), "{lines}");
}

#[tokio::test]
async fn an_app_without_a_watch_app_registers_the_device_alone() {
    let (bundles, phone) = with_watch();
    let alone = Destination {
        watches: None,
        ..phone
    };
    let request = request(&bundles[..1], Some(&alone));
    let mut apple = apple(&[], None, 5);
    let (said, devices) = registering(&mut apple, &request).await.unwrap();
    assert_eq!(devices, [format!("{} iPhone", alone.udid)]);
    assert_eq!(
        said,
        "Registering the device iPhone...
"
    );
}

/// An `.ipa` may hold a watch app, and the iPhone have no watch.
#[tokio::test]
async fn no_watch_is_said_and_refuses_nothing() {
    let (bundles, phone) = with_watch();
    let without = Destination {
        watches: Some(Vec::new()),
        ..phone
    };
    let request = request(&bundles, Some(&without));
    let mut apple = apple(&[], None, 5);
    let (said, devices) = registering(&mut apple, &request).await.unwrap();
    assert_eq!(devices.len(), 1);
    assert!(said.contains("none is paired with this device"), "{said}");
}

/// At the limit of the account, an App ID with another one under it takes the app and its
/// watch app; one that can't be used stops before a device is registered.
#[tokio::test]
async fn a_watch_app_reuses_app_ids() {
    let (bundles, phone) = with_watch();
    let mut apple = apple(
        &["dev.Old", "dev.Old.Widget", "dev.Alone"],
        Some((10, 0)),
        0,
    );
    let request = request(&bundles, Some(&phone));
    let text = plan(
        &apple.account,
        &Choices::load(Path::new("none")).unwrap(),
        &request,
    );
    assert!(
        text.contains("its watch app dev.you.Hello.watchkitapp as dev.Old.Widget"),
        "{text}"
    );
    assert!(!text.contains("[2]"), "{text}");

    let args = under("dev.Old");
    let reusing = Request {
        args: &args,
        ..request
    };
    let (said, _) = registering(&mut apple, &reusing).await.unwrap();
    assert!(!said.contains("would be new"), "{said}");
    let mut person = FakePerson::default();
    let placement = place_new(&mut apple, &mut person, &reusing).await.unwrap();
    assert_eq!(names(&placement), ["dev.Old", "dev.Old.Widget"]);

    let args = under("dev.Missing");
    let missing = Request {
        args: &args,
        ..reusing
    };
    registering(&mut apple, &missing).await.unwrap_err();
    assert!(apple.devices.is_empty());
}

fn request<'a>(bundles: &'a [Bundle], destination: Option<&'a Destination>) -> Request<'a> {
    static NONE: AppIdArgs = AppIdArgs {
        app_id: None,
        remember_app_id: false,
        replace_app: false,
    };
    Request {
        team: TEAM,
        bundles,
        destination,
        args: &NONE,
    }
}

fn under(app_id: &str) -> AppIdArgs {
    AppIdArgs {
        app_id: Some(app_id.into()),
        ..Default::default()
    }
}

/// [`place`], with nothing chosen before.
async fn place_new(
    apple: &mut FakeApple,
    person: &mut FakePerson,
    request: &Request<'_>,
) -> Result<Placement> {
    let dir = tempfile::tempdir()?;
    place(apple, person, &mut Choices::load(dir.path())?, request).await
}

fn names(placement: &Placement) -> Vec<&str> {
    placement
        .ids
        .iter()
        .map(|id| short(&id.identifier))
        .collect()
}

#[tokio::test]
async fn registers_only_what_the_account_lacks() {
    let bundles = app(&["dev.you.Hello", "dev.you.Hello.Widget"]);
    let mut apple = apple(&["dev.you.Hello"], None, 5);
    let ids = place_new(
        &mut apple,
        &mut FakePerson::default(),
        &request(&bundles, None),
    )
    .await
    .unwrap();
    assert_eq!(apple.added, ["XTL-ABCDE12345.dev.you.Hello.Widget"]);
    assert_eq!(ids.ids[0].app_id_id, "IDdev.you.Hello");
    assert_eq!(ids.ids[1].app_id_id, "IDdev.you.Hello.Widget");
}

#[tokio::test]
async fn the_last_app_id_is_not_spent_on_half_an_app() {
    let bundles = app(&["dev.you.Hello", "dev.you.Hello.Widget"]);
    let mut apple = apple(&[], Some((10, 1)), 1);
    let error = place_new(
        &mut apple,
        &mut FakePerson::default(),
        &request(&bundles, None),
    )
    .await
    .unwrap_err();
    assert!(apple.added.is_empty());
    let text = error.downcast_ref::<Refused>().unwrap().to_string();
    assert!(text.contains("only 1 more App ID for now"), "{text}");
    assert!(
        text.contains("dev.you.Hello, dev.you.Hello.Widget"),
        "{text}"
    );
    assert!(!text.contains(TEAM), "{text}");
}

#[tokio::test]
async fn without_a_count_the_refusal_says_what_was_made() {
    let bundles = app(&["dev.you.Hello", "dev.you.Hello.Widget"]);
    let mut apple = apple(&[], None, 1);
    let text = place_new(
        &mut apple,
        &mut FakePerson::default(),
        &request(&bundles, None),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(text.contains("error 9120"), "{text}");
    assert!(
        text.contains("still needs 1: dev.you.Hello.Widget"),
        "{text}"
    );
    assert!(
        text.contains("1 other of this app had just been registered"),
        "{text}"
    );
    assert!(text.contains("doesn't say when"), "{text}");
}

#[test]
fn the_date_is_when_enough_app_ids_have_expired() {
    let mut account = apple(&["a", "b", "c"], Some((10, 0)), 0).account;
    let at = |days: u64| SystemTime::now() + Duration::from_secs(days * 86400);
    for (id, days) in account.app_ids.iter_mut().zip([3, 1, 2]) {
        id.expiration_date = Some(at(days).into());
    }
    let missing = ["x".to_owned(), "y".to_owned()];
    let text = limits::app_ids(&account, &missing, 0);
    assert!(text.contains(&limits::day(at(2))), "{text}");
    let text = limits::app_ids(&account, &missing[..1], 0);
    assert!(text.contains(&limits::day(at(1))), "{text}");
}

#[tokio::test]
async fn a_full_device_is_said_before_app_ids_are_spent() {
    let bundles = app(&["dev.you.Hello"]);
    let phone = phone(&["dev.a", "dev.b", "dev.c"]);
    let mut full = apple(&[], Some((10, 4)), 4);
    let text = place_new(
        &mut full,
        &mut FakePerson::default(),
        &request(&bundles, Some(&phone)),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(full.added.is_empty());
    assert!(text.contains("compote uninstall dev.b"), "{text}");
    assert!(!text.contains(TEAM), "{text}");

    // Said yes to, or only updating an app that is there.
    let mut person = answering(&["y"]);
    let request_new = request(&bundles, Some(&phone));
    place_new(&mut full, &mut person, &request_new)
        .await
        .unwrap();
    let update = app(&["dev.a"]);
    let mut account = apple(&["dev.a"], Some((10, 4)), 4);
    let mut nobody = FakePerson::default();
    place_new(&mut account, &mut nobody, &request(&update, Some(&phone)))
        .await
        .unwrap();
    assert_eq!(nobody.seen, "");

    // An account whose App IDs aren't counted isn't taken for a free one.
    let mut paid = apple(&[], None, 4);
    place_new(&mut paid, &mut nobody, &request_new)
        .await
        .unwrap();
}

#[test]
fn the_device_s_refusal_past_three_apps_is_explained() {
    let phone = phone(&["dev.a", "dev.b"]);
    let explain = |text: &str| limits::explain_install(text, phone.installed.as_deref(), TEAM);
    for refusal in [
        "Application verification failed: Failed to verify code signature: 0xe8008021 (The maximum number of apps for free development profiles has been reached.)",
        "This device has reached the maximum number of installed apps using a free developer profile: {( \"ABCDE12345.XTL-ABCDE12345.dev.a\" )}",
    ] {
        let text = explain(refusal).unwrap();
        assert!(text.contains("may have 3 apps"), "{text}");
        assert!(text.contains("compote uninstall dev.a"), "{text}");
        assert!(!text.contains(TEAM), "{text}");
    }
    assert_eq!(explain("Developer Mode is not enabled"), None);
}

const HELLO: [&str; 2] = ["dev.you.Hello", "dev.you.Hello.Widget"];

#[tokio::test]
async fn at_the_limit_the_user_chooses_among_the_unused_ones_of_compote() {
    let bundles = app(&HELLO);
    // Old is installed, Lone has nothing for the widget, Clock has a widget of another name.
    let mut apple = apple(
        &[
            "dev.Old",
            "dev.Old.W",
            "dev.Lone",
            "dev.Clock",
            "dev.Clock.Face",
        ],
        Some((10, 0)),
        0,
    );
    let mut mine = made("dev.Mine");
    mine.name = "My own".into();
    apple.account.app_ids.push(mine);
    let phone = phone(&["dev.Old"]);
    let mut person = answering(&["1", ""]);
    let placement = place_new(&mut apple, &mut person, &request(&bundles, Some(&phone)))
        .await
        .unwrap();
    assert!(placement.reused);
    assert_eq!(names(&placement), ["dev.Clock", "dev.Clock.Face"]);
    assert!(apple.added.is_empty());
    let seen = &person.seen;
    assert!(seen.contains("[1] dev.Clock\n"), "{seen}");
    assert!(
        seen.contains("dev.you.Hello.Widget as dev.Clock.Face"),
        "{seen}"
    );
    assert!(!seen.contains("[2]"), "{seen}");
    assert!(seen.contains("2 used by apps on this device"), "{seen}");
    assert!(seen.contains("2 with no App IDs under them"), "{seen}");
    assert!(seen.contains("1 that compote can't tell it made"), "{seen}");
    assert!(
        seen.contains("Other devices may still have an app"),
        "{seen}"
    );
    assert!(!seen.contains(TEAM), "{seen}");
}

#[tokio::test]
async fn compote_never_chooses_by_itself() {
    let bundles = app(&["dev.you.Hello"]);
    let mut apple = apple(&["dev.Old"], Some((10, 0)), 0);
    let text = place_new(
        &mut apple,
        &mut FakePerson::default(),
        &request(&bundles, None),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(text.contains("pass --app-id <App ID>"), "{text}");
    assert!(text.contains("[1] dev.Old"), "{text}");
    for answer in ["", "0", "2", "x"] {
        let error = place_new(
            &mut apple,
            &mut answering(&[answer]),
            &request(&bundles, None),
        )
        .await
        .err()
        .unwrap();
        assert!(error.is::<Refused>());
    }
}

#[tokio::test]
async fn app_id_names_one_that_compote_made() {
    let bundles = app(&HELLO);
    let mut account = apple(&["dev.Old", "dev.Old.Widget", "dev.Lone"], Some((10, 0)), 0);
    account.account.app_ids[2].name = "Mine".into();
    let nobody = &mut FakePerson::default();
    for ok in ["dev.Old", "XTL-ABCDE12345.dev.Old"] {
        let args = under(ok);
        let request = Request {
            args: &args,
            ..request(&bundles, None)
        };
        let placement = place_new(&mut account, nobody, &request).await.unwrap();
        assert_eq!(names(&placement), ["dev.Old", "dev.Old.Widget"]);
    }
    for refused in ["dev.Lone", "dev.Missing"] {
        let args = under(refused);
        let request = Request {
            args: &args,
            ..request(&bundles, None)
        };
        assert!(place_new(&mut account, nobody, &request).await.is_err());
    }
}

#[test]
fn a_plan_says_what_is_needed_and_offered() {
    let bundles = app(&HELLO);
    let account = apple(
        &["dev.you.Hello", "dev.Old", "dev.Old.Widget"],
        Some((10, 0)),
        0,
    )
    .account;
    let text = plan(&account, &Choices::default(), &request(&bundles, None));
    assert!(text.contains("dev.you.Hello: registered already"), "{text}");
    assert!(
        text.contains("dev.you.Hello.Widget: would be new"),
        "{text}"
    );
    assert!(text.contains("can make 0 more, of 10"), "{text}");
    assert!(text.contains("would stop at the limit"), "{text}");
    assert!(text.contains("[1] dev.Old\n"), "{text}");
    assert!(text.contains("No device was looked at"), "{text}");
    assert!(text.ends_with("Nothing was changed."), "{text}");
    assert!(!text.contains(TEAM), "{text}");
}

#[test]
fn capabilities_are_compared_before_and_after_the_choice() {
    let mut bundles = app(&["dev.you.Hello"]);
    let groups = "com.apple.security.application-groups";
    let group = |name: &str| plist::Value::Array(vec![name.into()]);
    bundles[0]
        .entitlements
        .insert(groups.into(), group("group.a"));
    bundles[0]
        .entitlements
        .insert("aps-environment".into(), "development".into());
    bundles[0]
        .entitlements
        .insert("com.apple.new-thing".into(), true.into());
    let mut account = apple(&["dev.Old"], None, 0).account;
    account.app_ids[0]
        .features
        .insert("APG3427HIY".into(), true.into());
    account.app_ids[0]
        .features
        .insert("push".into(), false.into());
    let text = plan(&account, &Choices::default(), &request(&bundles, None));
    assert!(
        text.contains(
            "dev.Old: lacks aps-environment; Apple's list doesn't say if it has com.apple.new-thing"
        ),
        "{text}"
    );

    // The profile grants the old app's health data and group: neither goes to this app.
    let granted = plist::Dictionary::from_iter([
        ("get-task-allow".to_owned(), plist::Value::from(true)),
        ("com.apple.developer.healthkit".to_owned(), true.into()),
        (groups.to_owned(), group("group.old")),
        ("aps-environment".to_owned(), "development".into()),
    ]);
    let (kept, mut lacks) = offer::fit(granted, &bundles[0].entitlements);
    lacks.sort();
    assert_eq!(lacks, ["com.apple.new-thing", groups]);
    let mut keys: Vec<_> = kept.keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["aps-environment", "get-task-allow"]);
}

#[tokio::test]
async fn a_choice_is_remembered_for_the_app_only_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let mut choices = Choices::load(dir.path()).unwrap();
    let bundles = app(&HELLO);
    let mut account = apple(&["dev.Old", "dev.Old.Face"], Some((10, 0)), 0);
    let plain = request(&bundles, None);

    let mut once = answering(&["1", "once"]);
    place(&mut account, &mut once, &mut choices, &plain)
        .await
        .unwrap();
    assert_eq!(choices.all().count(), 0);

    let mut always = answering(&["1", "always"]);
    place(&mut account, &mut always, &mut choices, &plain)
        .await
        .unwrap();
    assert!(
        always
            .seen
            .contains("compote app-id forget dev.you.Hello undoes it")
    );

    // From then on nobody is asked, and the plan says so.
    let mut choices = Choices::load(dir.path()).unwrap();
    let mut nobody = FakePerson::default();
    let placement = place(&mut account, &mut nobody, &mut choices, &plain)
        .await
        .unwrap();
    assert_eq!(names(&placement), ["dev.Old", "dev.Old.Face"]);
    assert!(nobody.seen.contains("under the App ID dev.Old"));
    let text = plan(&account.account, &choices, &plain);
    assert!(text.contains("You chose them"), "{text}");
    assert!(text.contains("would register nothing"), "{text}");

    // --app-id own is for once, and with --remember-app-id for good.
    let mut own = apple(&["dev.Old", "dev.Old.Face"], None, 9);
    for remember_app_id in [false, true] {
        let args = AppIdArgs {
            app_id: Some(OWN.into()),
            remember_app_id,
            ..Default::default()
        };
        let request = Request {
            args: &args,
            ..request(&bundles, None)
        };
        let placement = place(&mut own, &mut nobody, &mut choices, &request)
            .await
            .unwrap();
        assert!(!placement.reused);
        assert_eq!(choices.all().count(), usize::from(!remember_app_id));
    }
}

#[tokio::test]
async fn an_app_on_the_device_is_replaced_only_on_a_yes() {
    let dir = tempfile::tempdir().unwrap();
    let mut choices = Choices::load(dir.path()).unwrap();
    let bundles = app(&["dev.you.Hello"]);
    let phone = phone(&["dev.Old", "dev.you.Hello"]);
    let mut account = apple(&["dev.Old", "dev.you.Hello"], Some((10, 0)), 0);
    let args = under("dev.Old");
    let reusing = Request {
        args: &args,
        ..request(&bundles, Some(&phone))
    };

    let mut nobody = FakePerson::default();
    let error = place(&mut account, &mut nobody, &mut choices, &reusing)
        .await
        .unwrap_err();
    let text = error.downcast_ref::<Refused>().unwrap().to_string();
    assert!(text.contains("destroys its data"), "{text}");
    assert!(text.contains("--replace-app"), "{text}");
    assert!(
        !text.contains(TEAM) && !text.contains(&phone.udid),
        "{text}"
    );
    for no in ["", "n"] {
        let mut person = answering(&[no]);
        assert!(
            place(&mut account, &mut person, &mut choices, &reusing)
                .await
                .is_err()
        );
    }
    let mut person = answering(&["y"]);
    place(&mut account, &mut person, &mut choices, &reusing)
        .await
        .unwrap();
    let flag = AppIdArgs {
        replace_app: true,
        ..under("dev.Old")
    };
    let flagged = Request {
        args: &flag,
        ..request(&bundles, Some(&phone))
    };
    place(&mut account, &mut nobody, &mut choices, &flagged)
        .await
        .unwrap();

    // Once installed it is this app: updating it asks nothing, on this device only.
    let old = auth::registered_identifier("dev.Old", TEAM);
    choices
        .installed(&phone.udid, &old, "dev.you.Hello")
        .unwrap();
    let mut choices = Choices::load(dir.path()).unwrap();
    place(&mut account, &mut nobody, &mut choices, &reusing)
        .await
        .unwrap();
    let other = Destination {
        udid: "other".into(),
        name: "iPad".into(),
        installed: Some(vec![App {
            bundle_id: old.clone(),
            executable: None,
        }]),
        watches: None,
    };
    let elsewhere = Request {
        args: &args,
        ..request(&bundles, Some(&other))
    };
    assert!(
        place(&mut account, &mut nobody, &mut choices, &elsewhere)
            .await
            .is_err()
    );

    // The app that App ID was made for would now replace this one.
    let old_app = app(&["dev.Old"]);
    let back = request(&old_app, Some(&phone));
    let error = place(&mut account, &mut nobody, &mut choices, &back)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("compote installed dev.you.Hello there"),
        "{error}"
    );

    // An app under its own App ID, never reused, is updated as before.
    place(
        &mut account,
        &mut nobody,
        &mut choices,
        &request(&bundles, Some(&phone)),
    )
    .await
    .unwrap();
}

#[test]
fn errors_don_t_show_the_account_nor_the_device() {
    let private = Private::of(
        TEAM,
        "you@example.com",
        &["00008030-001A2B3C4D5E802E", WATCH],
    );
    let error = anyhow::anyhow!("team ABCDE12345, you@example.com, {WATCH}")
        .context("XTL-ABCDE12345.dev.you.Hello on 00008030-001A2B3C4D5E802E");
    assert_eq!(
        private.hide(error).to_string(),
        "dev.you.Hello on <udid>: team <team>, <Apple ID>, <udid>"
    );
    assert!(private.hide(Refused("no".into()).into()).is::<Refused>());
}
