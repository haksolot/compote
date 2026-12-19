//! Runs against the Apple assets in compote's cache when they are there (they are
//! downloaded by the Swift compote's first login); skipped otherwise, as on CI.

use compote_anisette::{Anisette, Error, default_anisette_directory, read_assets};

fn cached() -> Option<Anisette> {
    let directory = Anisette::assets_directory(&default_anisette_directory()?);
    if !directory.exists() {
        eprintln!("skipped: no Apple assets in {}", directory.display());
        return None;
    }
    Some(Anisette::load().expect("the cached assets load"))
}

#[test]
fn cached_assets_verify() {
    let Some(directory) = default_anisette_directory().map(|d| Anisette::assets_directory(&d))
    else {
        return;
    };
    if !directory.exists() {
        eprintln!("skipped: no Apple assets in {}", directory.display());
        return;
    }
    assert_eq!(read_assets(&directory).unwrap().len(), 7);
}

#[test]
fn prepared_images_match_swift_anisette() {
    let Some(anisette) = cached() else { return };
    for (name, expected) in anisette.prepared_image_hashes() {
        assert_eq!(
            anisette.prepared_image_hash(name).as_deref(),
            Some(expected.as_str()),
            "{name}"
        );
    }
}

#[test]
fn an_unprovisioned_identity_is_reported_as_such() {
    let Some(anisette) = cached() else { return };
    let context = anisette.open([0x42; 16], &[]).expect("ADI starts");
    let error = context.request_otp().unwrap_err();
    assert!(error.is_not_provisioned(), "{error}");
    assert_eq!(error.adi_status(), Some(Error::NOT_PROVISIONED));
}
