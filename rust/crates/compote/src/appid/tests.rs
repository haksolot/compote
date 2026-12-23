use std::time::{Duration, SystemTime};

use super::*;

pub const TEAM: &str = "ABCDE12345";

/// An account that makes App IDs until `room` runs out.
pub struct FakeApple {
    pub account: ListAppIdsResponse,
    pub room: usize,
    pub added: Vec<String>,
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
    }
}

fn request<'a>(bundles: &'a [Bundle], destination: Option<&'a Destination>) -> Request<'a> {
    Request {
        team: TEAM,
        bundles,
        destination,
    }
}

#[tokio::test]
async fn registers_only_what_the_account_lacks() {
    let bundles = app(&["dev.you.Hello", "dev.you.Hello.Widget"]);
    let mut apple = apple(&["dev.you.Hello"], None, 5);
    let ids = place(
        &mut apple,
        &mut FakePerson::default(),
        &request(&bundles, None),
    )
    .await
    .unwrap();
    assert_eq!(apple.added, ["XTL-ABCDE12345.dev.you.Hello.Widget"]);
    assert_eq!(ids[0].app_id_id, "IDdev.you.Hello");
    assert_eq!(ids[1].app_id_id, "IDdev.you.Hello.Widget");
}

#[tokio::test]
async fn the_last_app_id_is_not_spent_on_half_an_app() {
    let bundles = app(&["dev.you.Hello", "dev.you.Hello.Widget"]);
    let mut apple = apple(&[], Some((10, 1)), 1);
    let error = place(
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
    let text = place(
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
    let text = place(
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
    place(&mut full, &mut person, &request_new).await.unwrap();
    let update = app(&["dev.a"]);
    let mut account = apple(&["dev.a"], Some((10, 4)), 4);
    let mut nobody = FakePerson::default();
    place(&mut account, &mut nobody, &request(&update, Some(&phone)))
        .await
        .unwrap();
    assert_eq!(nobody.seen, "");

    // An account whose App IDs aren't counted isn't taken for a free one.
    let mut paid = apple(&[], None, 4);
    place(&mut paid, &mut nobody, &request_new).await.unwrap();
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
