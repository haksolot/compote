//! `compote ds`: read-only views of Apple Developer Services, as the Swift implementation's
//! `ds` commands print them (swift/Sources/XToolSupport/DSCommands).
//!
//! Teams come from the Xcode API (QH65B2 `listTeams`). Certificates, devices, bundle IDs and
//! profiles come from the developer API's v1 endpoints, which take the App Store Connect
//! JSON:API shape: Swift reaches them with the saved Apple ID login through
//! `DeveloperAPIXcodeAuthMiddleware`, a POST with `X-HTTP-Method-Override: GET` and the query in
//! the body, and so does this module, so ids and fields are the ones Swift prints.

use std::collections::BTreeMap;
use std::future::Future;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use isideload::dev::developer_session::DeveloperSession;
use reqwest::header::{HeaderName, HeaderValue};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::auth::{self, Developer};

/// The developer API's base URL with the Xcode login, as Swift's middleware sets it.
const V1_URL: &str = "https://developerservices2.apple.com/services/v1";
/// The Xcode version Swift's requests announce (`DeviceInfo.xcodeVersion`).
const XCODE_VERSION: &str = "26.5 (17F42)";
const LIST_TEAMS_URL: &str =
    "https://developerservices2.apple.com/services/QH65B2/listTeams.action?clientId=XABBG36SBA";

/// A resource of the developer API that `ds` lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resource {
    Certificates,
    Devices,
    Identifiers,
    Profiles,
}

impl Resource {
    /// The path under `/v1`.
    fn path(self) -> &'static str {
        match self {
            Resource::Certificates => "certificates",
            Resource::Devices => "devices",
            Resource::Identifiers => "bundleIds",
            Resource::Profiles => "profiles",
        }
    }

    /// Swift's lines for the listed items.
    pub fn format(self, items: &[Value]) -> String {
        match self {
            Resource::Certificates => format_certificates(items),
            Resource::Devices => format_devices(items),
            Resource::Identifiers => format_identifiers(items),
            Resource::Profiles => format_profiles(items),
        }
    }
}

/// One page of a v1 collection: `query` holds the cursor and limit of a next link, raw.
pub trait Pages {
    fn page(&mut self, path: &str, query: &[String]) -> impl Future<Output = Result<Value>> + Send;
}

/// Every item of a paginated collection, following `links.next` as Swift's
/// `DeveloperAPIPages` does: a next link equal to the one just used ends it.
pub async fn fetch_all<P: Pages>(pages: &mut P, resource: Resource) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    let mut link: Option<String> = None;
    loop {
        let query = match &link {
            Some(link) => next_query(link)?,
            None => Vec::new(),
        };
        let page = pages.page(resource.path(), &query).await?;
        let data = page
            .get("data")
            .and_then(Value::as_array)
            .with_context(|| format!("The developer API's {} page has no data", resource.path()))?;
        items.extend(data.iter().cloned());
        match page.pointer("/links/next").and_then(Value::as_str) {
            Some(next) if Some(next) != link.as_deref() => link = Some(next.to_owned()),
            _ => return Ok(items),
        }
    }
}

/// The `cursor` and `limit` query items of a next link, kept encoded. Both are needed: the
/// cursor is not respected without the limit (as Swift's `withNextLink` notes).
fn next_query(link: &str) -> Result<Vec<String>> {
    let query = link.split_once('?').map_or("", |(_, q)| q);
    let query = query.split('#').next().unwrap_or_default();
    let item = |name: &str| {
        query
            .split('&')
            .find(|item| item.split('=').next() == Some(name))
            .map(str::to_owned)
    };
    match (item("cursor"), item("limit")) {
        (Some(cursor), Some(limit)) => Ok(vec![cursor, limit]),
        _ => bail!("The developer API gave a next link without a cursor and a limit: {link}"),
    }
}

/// The body Swift's middleware sends for a GET: the query, with the team, URL-encoded.
fn query_body(query: &[String], team_id: &str) -> String {
    let mut items: Vec<String> = query.to_vec();
    items.push(format!("teamId={team_id}"));
    json!({ "urlEncodedQueryParams": items.join("&") }).to_string()
}

/// v1 pages through a restored developer session.
struct SessionPages<'a> {
    session: &'a mut DeveloperSession,
    team_id: String,
}

impl Pages for SessionPages<'_> {
    async fn page(&mut self, path: &str, query: &[String]) -> Result<Value> {
        let mut headers = self
            .session
            .get_headers()
            .await
            .map_err(|e| anyhow!("{e}"))?;
        // Replaces the plist headers GrandSlam's builder sets with the JSON:API ones.
        for (name, value) in [
            ("accept", "application/vnd.api+json"),
            ("content-type", "application/vnd.api+json"),
            ("user-agent", "Xcode"),
            ("x-xcode-version", XCODE_VERSION),
            ("x-apple-app-info", "com.apple.gs.xcode.auth"),
            ("x-http-method-override", "GET"),
        ] {
            headers.insert(
                HeaderName::from_static(name),
                HeaderValue::from_static(value),
            );
        }
        let response = self
            .session
            .get_grandslam_client()
            .post(&format!("{V1_URL}/{path}"))
            .map_err(|e| anyhow!("{e}"))?
            .headers(headers)
            .body(query_body(query, &self.team_id))
            .send()
            .await
            .with_context(|| format!("Could not reach the developer API ({path})"))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .with_context(|| format!("Could not read the developer API's answer ({path})"))?;
        if !status.is_success() {
            bail!(
                "The developer API refused {path}: {}",
                api_error(status.as_u16(), &text)
            );
        }
        serde_json::from_str(&text)
            .with_context(|| format!("The developer API's answer to {path} is not JSON"))
    }
}

/// A JSON:API error answer, in one line.
fn api_error(status: u16, body: &str) -> String {
    let errors: Vec<String> = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("errors").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .map(|e| {
            let field = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default();
            match (field("title"), field("detail")) {
                ("", "") => field("code").to_owned(),
                (title, "") => title.to_owned(),
                ("", detail) => detail.to_owned(),
                (title, detail) => format!("{title}: {detail}"),
            }
        })
        .filter(|e| !e.is_empty())
        .collect();
    if errors.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {}", errors.join("; "))
    }
}

/// Lists `resource` with the saved login and prints it as Swift does.
pub fn list(resource: Resource) -> Result<()> {
    let items = with_developer(|developer| {
        Box::pin(async move {
            let mut pages = SessionPages {
                team_id: developer.team.team_id.clone(),
                session: &mut developer.session,
            };
            fetch_all(&mut pages, resource).await
        })
    })?;
    print!("{}", resource.format(&items));
    Ok(())
}

/// A team as the Xcode API's `listTeams` returns it, with the memberships Swift prints.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Team {
    pub team_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub memberships: Vec<Membership>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Membership {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub platform: String,
}

/// Swift's `ds teams list`: `<name> [<status>]: <id>`, then `- <membership> (<platform>)`.
pub fn format_teams(teams: &[Team]) -> String {
    let teams: Vec<String> = teams
        .iter()
        .map(|team| {
            let mut text = format!("{} [{}]: {}", team.name, team.status, team.team_id);
            for membership in &team.memberships {
                text.push_str(&format!(
                    "\n- {} ({})",
                    membership.name,
                    platform_case(&membership.platform)
                ));
            }
            text
        })
        .collect();
    format!("{}\n", teams.join("\n"))
}

/// How Swift prints a `DeveloperServicesPlatform`: its case name.
fn platform_case(raw: &str) -> String {
    match raw {
        "mac" => "macOS".into(),
        "ios" => "iOS".into(),
        "watchOS" => "watchOS".into(),
        "tvOS" => "tvOS".into(),
        "safari" => "safari".into(),
        other => format!("unknown(\"{other}\")"),
    }
}

/// Swift's `ds teams list`.
pub fn teams() -> Result<()> {
    let teams = with_developer(|developer| {
        Box::pin(async move {
            developer
                .session
                .send_dev_request::<Vec<Team>>(LIST_TEAMS_URL, None, "teams")
                .await
                .map_err(|e| anyhow!("{e}"))
        })
    })?;
    print!("{}", format_teams(&teams));
    Ok(())
}

/// Swift's `ds anisette`: the Anisette headers, `key: value`, sorted by key.
pub fn anisette() -> Result<()> {
    let config = crate::paths::config_directory()?;
    let runtime = auth::runtime()?;
    let headers = runtime.block_on(auth::anisette_headers(&config))?;
    print!("{}", format_headers(&headers));
    Ok(())
}

pub fn format_headers(headers: &BTreeMap<String, String>) -> String {
    headers
        .iter()
        .map(|(key, value)| format!("{key}: {value}\n"))
        .collect()
}

/// Restores the saved login and runs `action` with it.
fn with_developer<T>(
    action: impl for<'a> FnOnce(
        &'a mut Developer,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<T>> + 'a>>,
) -> Result<T> {
    let config = crate::paths::config_directory()?;
    let token = auth::token::saved(&config)?;
    let runtime = auth::runtime()?;
    runtime.block_on(async {
        let mut developer = Developer::restore(&config, &token).await?;
        action(&mut developer).await
    })
}

/// The `attributes` of a JSON:API item, and a string attribute of it.
fn attributes(item: &Value) -> Option<&serde_json::Map<String, Value>> {
    item.get("attributes").and_then(Value::as_object)
}

fn text<'a>(attributes: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    attributes.get(key).and_then(Value::as_str)
}

fn id(item: &Value) -> &str {
    item.get("id").and_then(Value::as_str).unwrap_or_default()
}

/// Prints the string attributes `fields` (attribute, label) that are present, dates formatted.
fn push_fields(
    out: &mut String,
    attributes: &serde_json::Map<String, Value>,
    fields: &[(&str, &str)],
) {
    for (key, label) in fields {
        if let Some(value) = text(attributes, key) {
            let value = if is_date_field(key) {
                format_date(value)
            } else {
                value.to_owned()
            };
            out.push_str(&format!("  {label}: {value}\n"));
        }
    }
}

fn is_date_field(key: &str) -> bool {
    key.ends_with("Date")
}

/// A date as Swift's `.formatted(.dateTime)` prints it in the en_US locale, in local time:
/// `12/22/2026, 3:04 PM`. A date that does not parse is printed as Apple sent it.
pub fn format_date(value: &str) -> String {
    format_date_in(value, &chrono::Local)
}

fn format_date_in<Tz: chrono::TimeZone>(value: &str, zone: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    match chrono::DateTime::parse_from_rfc3339(value) {
        Ok(date) => date
            .with_timezone(zone)
            .format("%-m/%-d/%Y, %-I:%M %p")
            .to_string(),
        Err(_) => value.to_owned(),
    }
}

fn format_devices(items: &[Value]) -> String {
    let mut out = String::new();
    for item in items {
        out.push_str(&format!("- id: {}\n", id(item)));
        let Some(attributes) = attributes(item) else {
            continue;
        };
        push_fields(
            &mut out,
            attributes,
            &[
                ("name", "name"),
                ("platform", "platform"),
                ("udid", "udid"),
                ("deviceClass", "device class"),
                ("status", "status"),
                ("model", "model"),
                ("addedDate", "added date"),
            ],
        );
    }
    out
}

fn format_identifiers(items: &[Value]) -> String {
    let mut out = String::new();
    for item in items {
        out.push_str(&format!("- id: {}\n", id(item)));
        let Some(attributes) = attributes(item) else {
            continue;
        };
        push_fields(
            &mut out,
            attributes,
            &[
                ("name", "name"),
                ("identifier", "identifier"),
                ("platform", "platform"),
                ("seedId", "seedId"),
            ],
        );
    }
    out
}

fn format_certificates(items: &[Value]) -> String {
    let mut out = String::new();
    for item in items {
        out.push_str(&format!("- id: {}\n", id(item)));
        let Some(attributes) = attributes(item) else {
            continue;
        };
        push_fields(
            &mut out,
            attributes,
            &[
                ("name", "name"),
                ("certificateType", "type"),
                ("displayName", "display name"),
                ("serialNumber", "serial number"),
                ("platform", "platform"),
                ("expirationDate", "expiry"),
            ],
        );
        let Some(content) = text(attributes, "certificateContent") else {
            continue;
        };
        let Ok(der) = STANDARD.decode(content) else {
            out.push_str("  content: error: bad base64\n");
            continue;
        };
        match Certificate::parse(&der) {
            Ok(certificate) => {
                out.push_str("  content:\n");
                match certificate.subject(OID_COMMON_NAME, "common name") {
                    Ok(name) => out.push_str(&format!("    common name: {name}\n")),
                    Err(e) => out.push_str(&format!("    common name: error: {e}\n")),
                }
                match certificate.subject(OID_ORGANIZATIONAL_UNIT, "organizational unit") {
                    Ok(team) => out.push_str(&format!("    team id: {team}\n")),
                    Err(e) => out.push_str(&format!("    team id: error: {e}\n")),
                }
            }
            Err(e) => out.push_str(&format!("  content: error: {e}\n")),
        }
    }
    out
}

fn format_profiles(items: &[Value]) -> String {
    let mut out = String::new();
    for item in items {
        out.push_str(&format!("- id: {}\n", id(item)));
        let Some(attributes) = attributes(item) else {
            continue;
        };
        push_fields(
            &mut out,
            attributes,
            &[
                ("name", "name"),
                ("platform", "platform"),
                ("profileType", "profile type"),
                ("profileState", "profile state"),
                ("uuid", "uuid"),
                ("createdDate", "created date"),
                ("expirationDate", "expiration date"),
            ],
        );
        let Some(content) = text(attributes, "profileContent") else {
            continue;
        };
        let Ok(data) = STANDARD.decode(content) else {
            out.push_str("  content: error: bad base64\n");
            continue;
        };
        match profile_digest(&data) {
            // Swift prints the digest at this depth, without a `content:` line.
            Ok(digest) => out.push_str(&digest),
            Err(e) => out.push_str(&format!("  content: error: {e:#}\n")),
        }
    }
    out
}

/// The team identifiers, certificate serial numbers, devices and entitlements of a
/// provisioning profile, as Swift's `Mobileprovision.digest()` lines.
fn profile_digest(profile: &[u8]) -> Result<String> {
    let plist = compote_sign::decode_profile(profile)?;
    let array = |key: &str| {
        plist
            .get(key)
            .and_then(plist::Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let mut out = String::from("    team identifiers:\n");
    for team in array("TeamIdentifier") {
        out.push_str(&format!("    - {}\n", team.as_string().unwrap_or_default()));
    }
    out.push_str("    certificates:\n");
    for certificate in array("DeveloperCertificates") {
        let der = certificate
            .as_data()
            .context("A DeveloperCertificates entry is not data")?;
        out.push_str(&format!(
            "    - {}\n",
            Certificate::parse(der)?.serial_number()
        ));
    }
    out.push_str("    devices:\n");
    for device in array("ProvisionedDevices") {
        out.push_str(&format!(
            "    - {}\n",
            device.as_string().unwrap_or_default()
        ));
    }
    let entitlements = plist
        .get("Entitlements")
        .context("The profile has no Entitlements")?;
    let entitlements = serde_json::to_string(entitlements)
        .map_or_else(|_| "<error>".to_owned(), |json| json.replace('/', "\\/"));
    out.push_str(&format!("    entitlements: {entitlements}\n"));
    Ok(out)
}

const OID_COMMON_NAME: &str = "2.5.4.3";
const OID_ORGANIZATIONAL_UNIT: &str = "2.5.4.11";

/// The parts of an X.509 certificate the lists print.
struct Certificate(x509_cert::Certificate);

impl Certificate {
    fn parse(der: &[u8]) -> Result<Self> {
        use x509_cert::der::Decode;
        Ok(Self(
            x509_cert::Certificate::from_der(der).context("Not a DER certificate")?,
        ))
    }

    /// The subject attribute `oid` as text.
    fn subject(&self, oid: &str, name: &str) -> Result<String> {
        use x509_cert::der::asn1::{PrintableStringRef, Utf8StringRef};
        let oid = x509_cert::der::oid::ObjectIdentifier::new_unwrap(oid);
        let value = self
            .0
            .tbs_certificate
            .subject
            .0
            .iter()
            .flat_map(|rdn| rdn.0.iter())
            .find(|attribute| attribute.oid == oid)
            .with_context(|| format!("the subject has no {name}"))?;
        if let Ok(text) = value.value.decode_as::<Utf8StringRef>() {
            return Ok(text.as_str().to_owned());
        }
        if let Ok(text) = value.value.decode_as::<PrintableStringRef>() {
            return Ok(text.as_str().to_owned());
        }
        bail!("the subject's {name} is not text")
    }

    /// Big-endian hex, upper case, leading zero bytes dropped but not a leading zero nibble,
    /// as Swift's `Certificate.serialNumber()`.
    fn serial_number(&self) -> String {
        self.0
            .tbs_certificate
            .serial_number
            .as_bytes()
            .iter()
            .skip_while(|b| **b == 0)
            .map(|b| format!("{b:02X}"))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Pages served from a queue, recording each request.
    struct FakePages {
        pages: VecDeque<Value>,
        requests: Vec<(String, Vec<String>)>,
    }

    impl Pages for FakePages {
        async fn page(&mut self, path: &str, query: &[String]) -> Result<Value> {
            self.requests.push((path.to_owned(), query.to_vec()));
            self.pages.pop_front().context("no more pages")
        }
    }

    fn run<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn follows_next_links_until_they_stop() {
        let next = "https://developerservices2.apple.com/services/v1/devices?cursor=Mg&limit=2";
        let mut pages = FakePages {
            pages: VecDeque::from([
                json!({ "data": [{"id": "A"}, {"id": "B"}], "links": { "self": "x", "next": next } }),
                json!({ "data": [{"id": "C"}], "links": { "self": next } }),
            ]),
            requests: vec![],
        };
        let items = run(fetch_all(&mut pages, Resource::Devices)).unwrap();
        assert_eq!(items.iter().map(id).collect::<Vec<_>>(), ["A", "B", "C"]);
        assert_eq!(
            pages.requests,
            [
                ("devices".to_owned(), vec![]),
                (
                    "devices".to_owned(),
                    vec!["cursor=Mg".to_owned(), "limit=2".to_owned()]
                ),
            ]
        );
    }

    #[test]
    fn a_repeated_next_link_ends_the_list() {
        let next = "https://x/v1/profiles?limit=1&cursor=AQ";
        let page = json!({ "data": [{"id": "P"}], "links": { "next": next } });
        let mut pages = FakePages {
            pages: VecDeque::from([page.clone(), page]),
            requests: vec![],
        };
        let items = run(fetch_all(&mut pages, Resource::Profiles)).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(pages.requests.len(), 2);
    }

    #[test]
    fn a_next_link_without_a_cursor_is_an_error() {
        assert!(next_query("https://x/v1/devices?limit=2").is_err());
    }

    #[test]
    fn the_query_goes_in_the_body_with_the_team() {
        assert_eq!(
            query_body(&[], "TEAMID1234"),
            r#"{"urlEncodedQueryParams":"teamId=TEAMID1234"}"#
        );
        assert_eq!(
            query_body(&["cursor=Mg".into(), "limit=2".into()], "T"),
            r#"{"urlEncodedQueryParams":"cursor=Mg&limit=2&teamId=T"}"#
        );
    }

    #[test]
    fn api_errors_read_in_one_line() {
        let body = r#"{"errors":[{"status":"403","code":"FORBIDDEN","title":"Access denied","detail":"No team"}]}"#;
        assert_eq!(api_error(403, body), "HTTP 403: Access denied: No team");
        assert_eq!(api_error(502, "<html>"), "HTTP 502");
    }

    #[test]
    fn dates_print_as_swift_en_us() {
        assert_eq!(
            format_date_in("2026-12-22T15:04:05.000+00:00", &chrono::Utc),
            "12/22/2026, 3:04 PM"
        );
        assert_eq!(
            format_date_in("2027-01-02T00:30:00Z", &chrono::Utc),
            "1/2/2027, 12:30 AM"
        );
        assert_eq!(format_date_in("not a date", &chrono::Utc), "not a date");
    }

    #[test]
    fn devices_print_their_present_fields_in_swift_order() {
        let items = [
            json!({ "id": "D1", "attributes": {
                "addedDate": "not a date", "name": "iPhone", "platform": "IOS",
                "udid": "00008030-001A2B3C4D5E802E", "deviceClass": "IPHONE",
                "status": "ENABLED", "model": "iPhone 15"
            }}),
            json!({ "id": "D2" }),
        ];
        assert_eq!(
            Resource::Devices.format(&items),
            "- id: D1\n  name: iPhone\n  platform: IOS\n  udid: 00008030-001A2B3C4D5E802E\n  \
             device class: IPHONE\n  status: ENABLED\n  model: iPhone 15\n  added date: not a date\n\
             - id: D2\n"
        );
    }

    #[test]
    fn identifiers_print_as_swift() {
        let items = [json!({ "id": "B1", "attributes": {
            "name": "XTool sh compote wintest", "identifier": "XTL-TEAMID1234.sh.compote.wintest",
            "platform": "IOS", "seedId": "TEAMID1234", "bundleType": "bundle"
        }})];
        assert_eq!(
            Resource::Identifiers.format(&items),
            "- id: B1\n  name: XTool sh compote wintest\n  identifier: \
             XTL-TEAMID1234.sh.compote.wintest\n  platform: IOS\n  seedId: TEAMID1234\n"
        );
    }

    #[test]
    fn certificates_print_the_subject_of_their_content() {
        let der = test_certificate("Apple Development: Test (ABCDE12345)", "TEAMID1234");
        let items = [
            json!({ "id": "C1", "attributes": {
                "name": "iOS Development: Test", "certificateType": "DEVELOPMENT",
                "displayName": "Test", "serialNumber": "0102", "platform": "IOS",
                "certificateContent": STANDARD.encode(&der)
            }}),
            json!({ "id": "C2", "attributes": { "certificateContent": "%%%" } }),
            json!({ "id": "C3", "attributes": { "certificateContent": "AAAA" } }),
        ];
        let text = Resource::Certificates.format(&items);
        assert!(
            text.starts_with(
                "- id: C1\n  name: iOS Development: Test\n  type: DEVELOPMENT\n  display name: \
                 Test\n  serial number: 0102\n  platform: IOS\n  content:\n    common name: \
                 Apple Development: Test (ABCDE12345)\n    team id: TEAMID1234\n\
                 - id: C2\n  content: error: bad base64\n- id: C3\n  content: error: "
            ),
            "{text}"
        );
    }

    #[test]
    fn serial_numbers_drop_zero_bytes_but_not_a_zero_nibble() {
        let serial = |bytes: &[u8]| {
            Certificate::parse(&test_certificate_with("CN", "OU", bytes))
                .unwrap()
                .serial_number()
        };
        assert_eq!(serial(&[0x03, 0xab]), "03AB");
        assert_eq!(serial(&[0x00, 0x83, 0xab]), "83AB");
    }

    #[test]
    fn profiles_print_their_fields_and_a_content_error() {
        let items = [json!({ "id": "P1", "attributes": {
            "name": "XC sh compote wintest", "platform": "IOS", "profileType": "IOS_APP_DEVELOPMENT",
            "profileState": "ACTIVE", "uuid": "1234", "createdDate": "x", "expirationDate": "y",
            "profileContent": "AAAA"
        }})];
        let text = Resource::Profiles.format(&items);
        assert!(
            text.starts_with(
                "- id: P1\n  name: XC sh compote wintest\n  platform: IOS\n  profile type: \
                 IOS_APP_DEVELOPMENT\n  profile state: ACTIVE\n  uuid: 1234\n  created date: x\n  \
                 expiration date: y\n  content: error: "
            ),
            "{text}"
        );
    }

    #[test]
    fn teams_print_with_their_memberships() {
        let teams: Vec<Team> = serde_json::from_value(json!([
            { "teamId": "TEAMID1234", "status": "active", "name": "Test Team",
              "memberships": [{ "name": "Free Developer Program", "platform": "ios" }] },
            { "teamId": "T2", "status": "active", "name": "Other", "memberships": [] }
        ]))
        .unwrap();
        assert_eq!(
            format_teams(&teams),
            "Test Team [active]: TEAMID1234\n- Free Developer Program (iOS)\nOther [active]: T2\n"
        );
        assert_eq!(platform_case("mac"), "macOS");
        assert_eq!(platform_case("visionOS"), "unknown(\"visionOS\")");
    }

    #[test]
    fn headers_print_sorted() {
        let headers = BTreeMap::from([
            ("X-Apple-I-MD-M".to_owned(), "m".to_owned()),
            ("X-Apple-I-MD".to_owned(), "otp".to_owned()),
        ]);
        assert_eq!(
            format_headers(&headers),
            "X-Apple-I-MD: otp\nX-Apple-I-MD-M: m\n"
        );
    }

    fn test_certificate(cn: &str, ou: &str) -> Vec<u8> {
        test_certificate_with(cn, ou, &[0x01, 0x02])
    }

    /// A self-made DER certificate with `serial` and subject CN, OU (UTF8String), signed with
    /// nothing that matters: only its fields are read.
    fn test_certificate_with(cn: &str, ou: &str, serial: &[u8]) -> Vec<u8> {
        fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
            let mut out = vec![tag];
            let len = content.len();
            if len < 0x80 {
                out.push(len as u8);
            } else if len < 0x100 {
                out.extend([0x81, len as u8]);
            } else {
                out.extend([0x82, (len >> 8) as u8, len as u8]);
            }
            out.extend_from_slice(content);
            out
        }
        let seq = |parts: &[Vec<u8>]| tlv(0x30, &parts.concat());
        let attribute = |oid: &[u8], value: &str| {
            tlv(0x31, &seq(&[tlv(0x06, oid), tlv(0x0c, value.as_bytes())]))
        };
        let name = seq(&[
            attribute(&[0x55, 0x04, 0x03], cn),
            attribute(&[0x55, 0x04, 0x0b], ou),
        ]);
        // ecdsa-with-SHA256
        let algorithm = seq(&[tlv(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02])]);
        let time = |t: &str| tlv(0x17, t.as_bytes());
        let validity = seq(&[time("260101000000Z"), time("270101000000Z")]);
        // id-ecPublicKey, prime256v1, and an uncompressed point that is never checked.
        let mut point = vec![0x00, 0x04];
        point.extend([1u8; 64]);
        let spki = seq(&[
            seq(&[
                tlv(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01]),
                tlv(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07]),
            ]),
            tlv(0x03, &point),
        ]);
        let tbs = seq(&[
            tlv(0xa0, &tlv(0x02, &[2])),
            tlv(0x02, serial),
            algorithm.clone(),
            name.clone(),
            validity,
            name,
            spki,
        ]);
        seq(&[tbs, algorithm, tlv(0x03, &[0x00, 0x30, 0x00])])
    }
}
