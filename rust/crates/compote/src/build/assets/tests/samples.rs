//! Catalogs of each kind compote compiles, for Apple's own reader: `scripts/check-assets-car.sh`
//! opens them with CoreUI on a Mac.

use super::*;

const DARK: &str = r#","appearances":[{"appearance":"luminosity","value":"dark"}]"#;
const TINTED: &str = r#","appearances":[{"appearance":"luminosity","value":"tinted"}]"#;

fn icon(fixture: &Fixture, name: &str, rgb: [u8; 3], variants: bool) {
    let set = format!("{name}.appiconset");
    let [r, g, b] = rgb;
    let mut images = Vec::new();
    let mut add = |file: &str, pixel: [u8; 4], appearance: &str| {
        fixture.file(&format!("{set}/{file}"), plain(1024, pixel));
        images.push(format!(
            r#"{{"idiom":"universal","platform":"ios","size":"1024x1024","filename":"{file}"{appearance}}}"#
        ));
    };
    add("any.png", [r, g, b, 255], "");
    if variants {
        add("dark.png", [r / 4, g / 4, b / 4, 255], DARK);
        add("tinted.png", [120, 120, 120, 255], TINTED);
    }
    fixture.set(&set, &format!(r#"{{"images":[{}]}}"#, images.join(",")));
}

fn colors(fixture: &Fixture) {
    let brand = r#""color":{"color-space":"srgb","components":{"red":"1.000","green":"0.420","blue":"0.000","alpha":"1.000"}}"#;
    let wide = r#""color":{"color-space":"display-p3","components":{"red":"0.1","green":"0.9","blue":"0.2","alpha":"1.0"}}"#;
    fixture
        .set(
            "Brand.colorset",
            &format!(
                r#"{{"colors":[{{"idiom":"universal",{brand}}},{{"idiom":"universal",{wide}{DARK}}}]}}"#
            ),
        )
        .set(
            "Gray.colorset",
            r#"{"colors":[{"idiom":"universal","color":{"color-space":"gray-gamma-22","components":{"white":"0.5","alpha":"1.0"}}}]}"#,
        )
        .set(
            "System.colorset",
            r#"{"colors":[{"idiom":"universal","color":{"platform":"ios","reference":"systemBlueColor"}}]}"#,
        );
}

fn images(fixture: &Fixture) {
    // Under 64 rows, a multiple of 3, and neither.
    for (scale, side) in [(1, 20), (2, 120), (3, 100)] {
        fixture.file(
            &format!("Logo.imageset/{scale}.png"),
            plain(side, [200, 30, 60, 128]),
        );
    }
    fixture
        .set(
            "Logo.imageset",
            r#"{"images":[
            {"idiom":"universal","scale":"1x","filename":"1.png"},
            {"idiom":"universal","scale":"2x","filename":"2.png"},
            {"idiom":"universal","scale":"3x","filename":"3.png"}]}"#,
        )
        .file(
            "Drawn.imageset/s.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><rect width="20" height="20" fill="#ff8000"/></svg>"##,
        )
        .set(
            "Drawn.imageset",
            r#"{"images":[{"filename":"s.svg","idiom":"universal"}],"properties":{"preserves-vector-representation":true}}"#,
        )
        .file("Bubble.imageset/b.png", plain(20, [0, 0, 0, 255]))
        .set(
            "Bubble.imageset",
            r#"{"images":[{"idiom":"universal","scale":"1x","filename":"b.png","resizing":{"mode":"9-part",
            "center":{"mode":"tile","width":2,"height":1},"cap-insets":{"top":3,"left":4,"bottom":5,"right":6}}}]}"#,
        );
}

type Icons = &'static [(&'static str, [u8; 3], bool)];
type More = &'static [fn(&Fixture)];

const BLUE: [u8; 3] = [20, 90, 220];
const RED: [u8; 3] = [200, 40, 90];
/// The name of each catalog, its icons (with a dark and a tinted variant or not), and the rest.
const SAMPLES: [(&str, Icons, More); 6] = [
    ("icon", &[("AppIcon", BLUE, false)], &[]),
    ("variants", &[("AppIcon", BLUE, true)], &[]),
    (
        "alternates",
        &[("AppIcon", BLUE, false), ("Other", RED, true)],
        &[],
    ),
    ("colors", &[], &[colors]),
    ("images", &[], &[images]),
    (
        "all",
        &[("AppIcon", BLUE, true), ("Other", RED, true)],
        &[colors, images],
    ),
];

fn build(icons: Icons, more: More) -> (Fixture, Compiled) {
    let fixture = Fixture::new();
    for (name, color, variants) in icons {
        icon(&fixture, name, *color, *variants);
    }
    for add in more {
        add(&fixture);
    }
    let compiled = fixture
        .compile_with(&Options {
            alternate_icons: icons.iter().skip(1).map(|i| i.0.to_owned()).collect(),
            ..options(icons.first().map(|i| i.0))
        })
        .unwrap();
    (fixture, compiled)
}

/// The names of the catalogs, with their sources and what compote makes of them.
pub fn all() -> Vec<(&'static str, Fixture, Compiled)> {
    // Each in a thread: a debug build is slow at this.
    std::thread::scope(|scope| {
        let made = SAMPLES.map(|(name, icons, more)| (name, scope.spawn(|| build(icons, more))));
        made.into_iter()
            .map(|(name, thread)| {
                let (fixture, compiled) = thread.join().unwrap();
                (name, fixture, compiled)
            })
            .collect()
    })
}

/// Run by `scripts/check-assets-car.sh`, with the directory to write them to.
#[test]
#[ignore = "writes files for scripts/check-assets-car.sh"]
fn writes_the_samples() {
    let out = std::path::PathBuf::from(std::env::var_os("COMPOTE_SAMPLES").unwrap());
    std::fs::create_dir_all(&out).unwrap();
    for (name, fixture, compiled) in all() {
        std::fs::write(out.join(format!("{name}.car")), compiled.car.unwrap()).unwrap();
        // For actool.
        if name == "all" {
            let sources = fixture.0.path().join("A.xcassets");
            copy(&sources, &out.join("all.xcassets"));
        }
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let to = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy(&path, &to);
        } else {
            std::fs::copy(&path, &to).unwrap();
        }
    }
}
