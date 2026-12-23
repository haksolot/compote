//! Signs a fixture .app holding an extension, with a test certificate, a
//! provisioning profile and per-bundle entitlements, then reads the result back.
//! The fixtures are described in tests/fixtures/README.md.

use std::{collections::BTreeMap, fs, path::Path};

use apple_codesign::{MachFile, SignatureReader};
use compote_sign::{
    BundleSigning, EMBEDDED_PROFILE, Identity, SigningIdentity, nested_bundles,
    profile_entitlements, read_entitlements, sign_app,
};

const EXECUTABLE: &[u8] = include_bytes!("fixtures/executable");
const CERTIFICATE: &[u8] = include_bytes!("fixtures/certificate.der");
const KEY: &[u8] = include_bytes!("fixtures/key.pem");
const PROFILE: &[u8] = include_bytes!("fixtures/profile.mobileprovision");

fn info_plist(id: &str, executable: &str, package_type: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleIdentifier</key><string>{id}</string>
	<key>CFBundleExecutable</key><string>{executable}</string>
	<key>CFBundlePackageType</key><string>{package_type}</string>
	<key>CFBundleName</key><string>{executable}</string>
	<key>CFBundleShortVersionString</key><string>1.0</string>
	<key>CFBundleVersion</key><string>1</string>
</dict>
</plist>
"#
    )
}

/// Fixture.app/{Fixture, Info.plist, asset.txt, PlugIns/Widget.appex/{Widget, Info.plist}}
fn fixture_app(root: &Path) -> std::path::PathBuf {
    let app = root.join("Fixture.app");
    let ext = app.join("PlugIns/Widget.appex");
    fs::create_dir_all(&ext).unwrap();
    fs::write(app.join("Fixture"), EXECUTABLE).unwrap();
    fs::write(
        app.join("Info.plist"),
        info_plist("old.fixture", "Fixture", "APPL"),
    )
    .unwrap();
    fs::write(app.join("asset.txt"), "resource").unwrap();
    fs::write(ext.join("Widget"), EXECUTABLE).unwrap();
    fs::write(
        ext.join("Info.plist"),
        info_plist("old.fixture.widget", "Widget", "XPC!"),
    )
    .unwrap();
    // A read-only resource, as copied out of a package cache.
    let mut permissions = fs::metadata(app.join("asset.txt")).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(app.join("asset.txt"), permissions).unwrap();
    app
}

fn bundle_id(bundle: &Path) -> String {
    plist::Value::from_file(bundle.join("Info.plist"))
        .unwrap()
        .into_dictionary()
        .unwrap()["CFBundleIdentifier"]
        .as_string()
        .unwrap()
        .to_owned()
}

/// The signing certificate's DER as embedded in the executable's CMS blob.
fn signer_certificates(executable: &Path) -> Vec<Vec<u8>> {
    let data = fs::read(executable).unwrap();
    let file = MachFile::parse(&data).unwrap();
    let macho = file.nth_macho(0).unwrap();
    let signature = macho.code_signature().unwrap().expect("signed");
    let cms = signature
        .signed_data()
        .unwrap()
        .expect("a CMS signature, not ad-hoc");
    cms.certificates()
        .map(|c| c.constructed_data().to_vec())
        .collect()
}

#[test]
fn signs_an_app_and_its_extension() {
    let tmp = tempfile::tempdir().unwrap();
    let app = fixture_app(tmp.path());
    assert_eq!(nested_bundles(&app).unwrap(), ["PlugIns/Widget.appex"]);

    let identity = Identity::Certificate(Box::new(SigningIdentity::new(CERTIFICATE, KEY).unwrap()));
    let app_entitlements = profile_entitlements(PROFILE).unwrap();
    assert_eq!(
        app_entitlements["application-identifier"].as_string(),
        Some("TESTTEAM01.dev.compote.fixture")
    );
    let mut widget_entitlements = plist::Dictionary::new();
    widget_entitlements.insert(
        "application-identifier".into(),
        "TESTTEAM01.dev.compote.fixture.widget".into(),
    );
    widget_entitlements.insert("get-task-allow".into(), true.into());

    let bundles = BTreeMap::from([
        (
            String::new(),
            BundleSigning {
                bundle_id: Some("dev.compote.fixture".into()),
                profile: Some(PROFILE.to_vec()),
                entitlements: Some(app_entitlements.clone()),
            },
        ),
        (
            "PlugIns/Widget.appex".into(),
            BundleSigning {
                bundle_id: Some("dev.compote.fixture.widget".into()),
                profile: Some(PROFILE.to_vec()),
                entitlements: Some(widget_entitlements.clone()),
            },
        ),
    ]);
    sign_app(&app, &identity, &bundles).unwrap();

    let ext = app.join("PlugIns/Widget.appex");
    assert_eq!(bundle_id(&app), "dev.compote.fixture");
    assert_eq!(bundle_id(&ext), "dev.compote.fixture.widget");
    assert_eq!(fs::read(app.join(EMBEDDED_PROFILE)).unwrap(), PROFILE);
    assert_eq!(fs::read(ext.join(EMBEDDED_PROFILE)).unwrap(), PROFILE);

    // Each bundle carries its own entitlements.
    assert_eq!(read_entitlements(&app).unwrap(), Some(app_entitlements));
    assert_eq!(read_entitlements(&ext).unwrap(), Some(widget_entitlements));

    // Signed with the certificate, not ad-hoc.
    for executable in [app.join("Fixture"), ext.join("Widget")] {
        assert!(
            signer_certificates(&executable).contains(&CERTIFICATE.to_vec()),
            "{} not signed with the test certificate",
            executable.display()
        );
    }

    // Resources are sealed, the extension included, and the profile with them.
    let resources = fs::read_to_string(app.join("_CodeSignature/CodeResources")).unwrap();
    for sealed in ["asset.txt", EMBEDDED_PROFILE, "PlugIns/Widget.appex"] {
        assert!(resources.contains(sealed), "{sealed} not sealed");
    }
    assert!(ext.join("_CodeSignature/CodeResources").is_file());

    // The read-only resource is read-only again.
    assert!(
        fs::metadata(app.join("asset.txt"))
            .unwrap()
            .permissions()
            .readonly()
    );

    // apple-codesign recognises the result as a signed bundle.
    assert!(matches!(
        SignatureReader::from_path(&app).unwrap(),
        SignatureReader::Bundle(_)
    ));
}

/// `compote refresh` signs again an app that is signed already.
#[test]
fn signs_a_signed_app_again() {
    let tmp = tempfile::tempdir().unwrap();
    let app = fixture_app(tmp.path());
    let identity = || {
        let identity = SigningIdentity::new(CERTIFICATE, KEY).unwrap();
        Identity::Certificate(Box::new(identity))
    };
    let signing = |profile: &[u8], entitlement: &str| {
        let bundle = |id: &str| BundleSigning {
            bundle_id: Some(id.into()),
            profile: Some(profile.to_vec()),
            entitlements: Some(plist::Dictionary::from_iter([(
                entitlement.to_owned(),
                plist::Value::from(true),
            )])),
        };
        BTreeMap::from([
            (String::new(), bundle("dev.compote.fixture")),
            (
                "PlugIns/Widget.appex".to_owned(),
                bundle("dev.compote.fixture.widget"),
            ),
        ])
    };
    sign_app(&app, &identity(), &signing(b"former", "former")).unwrap();
    let former = fs::read_to_string(app.join("_CodeSignature/CodeResources")).unwrap();
    sign_app(&app, &identity(), &signing(PROFILE, "get-task-allow")).unwrap();

    let ext = app.join("PlugIns/Widget.appex");
    for (bundle, executable) in [(&app, "Fixture"), (&ext, "Widget")] {
        assert_eq!(fs::read(bundle.join(EMBEDDED_PROFILE)).unwrap(), PROFILE);
        let entitlements = read_entitlements(bundle).unwrap().unwrap();
        assert_eq!(entitlements.keys().collect::<Vec<_>>(), ["get-task-allow"]);
        let certificates = signer_certificates(&bundle.join(executable));
        assert!(certificates.contains(&CERTIFICATE.to_vec()));
    }
    // The seal is the new profile's.
    let resources = fs::read_to_string(app.join("_CodeSignature/CodeResources")).unwrap();
    assert_ne!(resources, former);
}

#[test]
fn ad_hoc_signing_keeps_requested_entitlements() {
    let tmp = tempfile::tempdir().unwrap();
    let app = fixture_app(tmp.path());
    let mut entitlements = plist::Dictionary::new();
    entitlements.insert("get-task-allow".into(), true.into());
    let bundles = BTreeMap::from([(
        String::new(),
        BundleSigning {
            entitlements: Some(entitlements.clone()),
            ..Default::default()
        },
    )]);
    sign_app(&app, &Identity::AdHoc, &bundles).unwrap();
    assert_eq!(read_entitlements(&app).unwrap(), Some(entitlements));
    assert_eq!(bundle_id(&app), "old.fixture");
}

#[test]
fn refuses_bad_input_before_touching_the_bundle() {
    let tmp = tempfile::tempdir().unwrap();
    let app = fixture_app(tmp.path());
    let before = fs::read(app.join("Info.plist")).unwrap();
    let rename = BundleSigning {
        bundle_id: Some("dev.compote.renamed".into()),
        ..Default::default()
    };

    // A bundle that does not exist.
    let bundles = BTreeMap::from([
        (String::new(), rename.clone()),
        ("PlugIns/Missing.appex".into(), BundleSigning::default()),
    ]);
    assert!(matches!(
        sign_app(&app, &Identity::AdHoc, &bundles),
        Err(compote_sign::Error::MissingBundle(_))
    ));
    // A path escaping the app.
    let bundles = BTreeMap::from([
        (String::new(), rename),
        ("../x".into(), BundleSigning::default()),
    ]);
    assert!(matches!(
        sign_app(&app, &Identity::AdHoc, &bundles),
        Err(compote_sign::Error::BundlePath(_))
    ));
    assert_eq!(fs::read(app.join("Info.plist")).unwrap(), before);
}

#[test]
fn refuses_a_key_that_does_not_match_the_certificate() {
    let other = include_bytes!("fixtures/unrelated-key.pem");
    assert!(matches!(
        SigningIdentity::new(CERTIFICATE, other),
        Err(compote_sign::Error::KeyMismatch)
    ));
    assert!(SigningIdentity::new(CERTIFICATE, b"").is_err());
    assert!(SigningIdentity::new(b"", KEY).is_err());
}

#[test]
fn reads_a_profile() {
    let profile = compote_sign::decode_profile(PROFILE).unwrap();
    assert_eq!(
        profile["Name"].as_string(),
        Some("compote-sign test profile")
    );
    assert!(compote_sign::decode_profile(b"not cms").is_err());
}
