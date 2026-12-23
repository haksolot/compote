//! Reads back what is written, with a small reader of `Assets.car`.

use std::path::Path;

use super::*;

mod samples;

/// A rendition as a reader sees it.
#[derive(Debug)]
struct Found {
    key: BTreeMap<u32, u16>,
    csi: Vec<u8>,
}

use std::collections::BTreeMap;

const APPEARANCE: u32 = 7;
const SIZE: u32 = 9;
const SCALE: u32 = 12;
const IDIOM: u32 = 15;
const IDENTIFIER: u32 = 17;
const PART: u32 = 2;

fn be(data: &[u8], at: usize) -> usize {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize
}

fn be16(data: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes(data[at..at + 2].try_into().unwrap()))
}

fn le(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize
}

fn le16(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(data[at..at + 2].try_into().unwrap())
}

struct Car<'a> {
    data: &'a [u8],
}

impl Car<'_> {
    fn block(&self, number: usize) -> &[u8] {
        let at = be(self.data, 16) + 4 + number * 8;
        let start = be(self.data, at);
        &self.data[start..start + be(self.data, at + 4)]
    }

    fn variables(&self) -> Vec<(String, usize)> {
        let mut at = be(self.data, 24);
        let count = be(self.data, at);
        at += 4;
        (0..count)
            .map(|_| {
                let length = usize::from(self.data[at + 4]);
                let name = String::from_utf8(self.data[at + 5..at + 5 + length].to_vec()).unwrap();
                let number = be(self.data, at);
                at += 5 + length;
                (name, number)
            })
            .collect()
    }

    fn named(&self, name: &str) -> &[u8] {
        let found = self.variables().into_iter().find(|(n, _)| n == name);
        self.block(found.unwrap().1)
    }

    /// Every entry of a tree, from its first leaf on, and the same by going down from the root.
    fn tree(&self, name: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
        let header = self.named(name);
        assert_eq!(&header[..4], b"tree");
        let numbers = header[20] == 1;
        let mut page = be(header, 8);
        let mut down = Vec::new();
        self.descend(page, &mut down);
        while be16(self.block(page), 0) == 0 {
            page = be(self.block(page), 12);
        }
        let mut out = Vec::new();
        let mut leaves = Vec::new();
        loop {
            leaves.push(page);
            let block = self.block(page);
            for at in (0..be16(block, 2)).map(|n| 12 + n * 8) {
                let key = if numbers {
                    block[at + 4..at + 8].to_vec()
                } else {
                    self.block(be(block, at + 4)).to_vec()
                };
                out.push((key, self.block(be(block, at)).to_vec()));
            }
            page = be(block, 4);
            if page == 0 {
                break;
            }
        }
        assert_eq!(leaves, down);
        assert_eq!(out.len(), be(header, 16));
        assert!(out.is_sorted());
        out
    }

    fn descend(&self, page: usize, leaves: &mut Vec<usize>) {
        let block = self.block(page);
        if be16(block, 0) == 1 {
            leaves.push(page);
            return;
        }
        for n in 0..=be16(block, 2) {
            self.descend(be(block, 12 + n * 8), leaves);
        }
    }

    fn renditions(&self) -> Vec<Found> {
        let format = self.named("KEYFORMAT");
        let attributes: Vec<u32> = (0..le(format, 8))
            .map(|n| le(format, 12 + n * 4) as u32)
            .collect();
        self.tree("RENDITIONS")
            .into_iter()
            .map(|(key, csi)| Found {
                key: attributes
                    .iter()
                    .enumerate()
                    .map(|(n, a)| (*a, le16(&key, n * 2)))
                    .collect(),
                csi,
            })
            .collect()
    }

    /// What `UIImage(named:)` and the others start with: the renditions of a name.
    fn named_asset(&self, name: &str) -> Vec<Found> {
        let facets = self.tree("FACETKEYS");
        let facet = facets.into_iter().find(|(n, _)| n == name.as_bytes());
        let value = facet.unwrap_or_else(|| panic!("no {name}")).1;
        let identifier = le16(&value, 16);
        let mut found = self.renditions();
        found.retain(|r| r.key[&IDENTIFIER] == identifier);
        found
    }
}

impl Found {
    fn get(&self, attribute: u32) -> u16 {
        self.key.get(&attribute).copied().unwrap_or(0)
    }

    fn flags(&self) -> usize {
        le(&self.csi, 8)
    }

    fn body(&self) -> &[u8] {
        &self.csi[184 + le(&self.csi, 168)..]
    }

    fn entry(&self, kind: usize) -> Vec<u32> {
        let mut at = 184;
        while at < 184 + le(&self.csi, 168) {
            let length = le(&self.csi, at + 4);
            if le(&self.csi, at) == kind {
                let data = &self.csi[at + 8..at + 8 + length];
                return (0..length / 4).map(|n| le(data, n * 4) as u32).collect();
            }
            at += 8 + length;
        }
        panic!("no entry {kind}");
    }

    /// The width, the height and the pixels of a bitmap.
    fn pixels(&self) -> (usize, usize, Vec<[u8; 4]>) {
        let (width, height) = (le(&self.csi, 12), le(&self.csi, 16));
        let body = self.body();
        assert_eq!((&body[..4], le(body, 8)), (&b"MLEC"[..], 4));
        let row = self.entry(1007)[0] as usize;
        let mut out = Vec::new();
        if le(body, 4) & 1 == 0 {
            let mut raw = Vec::new();
            assert_eq!(le(body, 12), body.len() - 16);
            lzfse_rust::decode_bytes(&body[16..], &mut raw).unwrap();
            assert_eq!(raw.len(), height * row);
            for line in raw.chunks_exact(row) {
                out.extend(line[..width * 4].as_chunks::<4>().0);
            }
            return (width, height, out);
        }
        let mut at = 16;
        for _ in 0..le(body, 12) {
            assert_eq!(&body[at..at + 4], b"KCBC");
            let (rows, length) = (le(body, at + 12), le(body, at + 16));
            let mut raw = Vec::new();
            lzfse_rust::decode_bytes(&body[at + 20..at + 20 + length], &mut raw).unwrap();
            assert_eq!(raw.len(), rows * row);
            for line in raw.chunks_exact(row) {
                out.extend(line[..width * 4].as_chunks::<4>().0);
            }
            at += 20 + length;
        }
        assert_eq!(at, body.len());
        assert_eq!(out.len(), width * height);
        (width, height, out)
    }

    fn color(&self) -> (usize, Vec<f64>) {
        let body = self.body();
        assert_eq!(&body[..4], b"RLOC");
        let values = body[16..16 + le(body, 12) * 8].as_chunks::<8>().0;
        (
            le(body, 8),
            values.iter().map(|v| f64::from_le_bytes(*v)).collect(),
        )
    }
}

/// A catalog written for a test.
struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn file(&self, path: &str, content: impl AsRef<[u8]>) -> &Self {
        let path = self.0.path().join("A.xcassets").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
        self
    }

    fn set(&self, path: &str, contents: &str) -> &Self {
        self.file(&format!("{path}/Contents.json"), contents)
    }

    fn compile_with(&self, options: &Options) -> Result<Compiled> {
        let catalog = Catalog::load(&self.0.path().join("A.xcassets"))?;
        compile(&[catalog], options)
    }

    fn compile(&self) -> Result<Compiled> {
        self.compile_with(&options(None))
    }

    fn error(&self) -> String {
        match self.compile() {
            Ok(_) => panic!("it was compiled"),
            Err(error) => format!("{error:#}"),
        }
    }
}

fn options(icon: Option<&str>) -> Options<'_> {
    Options {
        deployment_target: "17.0",
        icon,
        alternate_icons: Vec::new(),
        colors: Vec::new(),
    }
}

fn png_of(side: (u32, u32), color: png::ColorType, pixel: impl Fn(u32, u32) -> Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, side.0, side.1);
    encoder.set_color(color);
    let mut writer = encoder.write_header().unwrap();
    let data: Vec<u8> = (0..side.1)
        .flat_map(|y| (0..side.0).map(move |x| (x, y)))
        .flat_map(|(x, y)| pixel(x, y))
        .collect();
    writer.write_image_data(&data).unwrap();
    writer.finish().unwrap();
    out
}

fn plain(side: u32, rgba: [u8; 4]) -> Vec<u8> {
    png_of((side, side), png::ColorType::Rgba, |_, _| rgba.to_vec())
}

#[test]
fn an_image_has_its_scales_pixels_and_dark_variant() {
    let fixture = Fixture::new();
    fixture
        .file("Logo.imageset/l.png", png_of((5, 6), png::ColorType::Rgba, |x, y| {
            vec![200, x as u8, y as u8, if x == 0 { 128 } else { 255 }]
        }))
        .file("Logo.imageset/l@2x.png", png_of((10, 11), png::ColorType::Rgb, |x, y| {
            vec![1, x as u8, y as u8]
        }))
        .file("Logo.imageset/d@2x.png", plain(10, [0, 0, 9, 255]))
        .set(
            "Logo.imageset",
            r#"{"images":[
            {"idiom":"universal","scale":"1x","filename":"l.png"},
            {"idiom":"universal","scale":"2x","filename":"l@2x.png"},
            {"idiom":"universal","scale":"2x","filename":"d@2x.png","appearances":[{"appearance":"luminosity","value":"dark"}]},
            {"idiom":"universal","scale":"3x"}],
            "properties":{"template-rendering-intent":"template"}}"#,
        );
    let compiled = fixture.compile().unwrap();
    let car = Car {
        data: compiled.car.as_ref().unwrap(),
    };
    let names: Vec<String> = car.variables().into_iter().map(|v| v.0).collect();
    assert_eq!(
        names,
        [
            "CARHEADER",
            "RENDITIONS",
            "FACETKEYS",
            "APPEARANCEKEYS",
            "KEYFORMAT",
            "EXTENDED_METADATA",
            "BITMAPKEYS"
        ]
    );
    assert_eq!(
        car.tree("APPEARANCEKEYS"),
        [
            (b"UIAppearanceAny".to_vec(), vec![0, 0]),
            (b"UIAppearanceDark".to_vec(), vec![1, 0])
        ]
    );
    let found = car.named_asset("Logo");
    let keys: Vec<_> = found
        .iter()
        .map(|r| (r.get(APPEARANCE), r.get(SCALE), r.get(PART)))
        .collect();
    assert_eq!(keys, [(0, 1, 181), (0, 2, 181), (1, 2, 181)]);
    assert!(found.iter().all(|r| r.flags() == 0x8));

    // Premultiplied blue, green, red, alpha.
    let (width, height, pixels) = found[0].pixels();
    assert_eq!((width, height), (5, 6));
    assert_eq!(pixels[5 * 2], [1, 0, 100, 128]);
    assert_eq!(pixels[5 * 5 + 3], [5, 3, 200, 255]);
    assert_eq!(le(found[0].body(), 4), 0);
    let (width, height, pixels) = found[1].pixels();
    assert_eq!((width, height), (10, 11));
    assert_eq!(pixels[10 * 10 + 9], [10, 9, 1, 255]);
    assert_eq!(le(found[1].body(), 4), 2);
    assert_eq!(found[2].pixels().2[0], [9, 0, 0, 255]);
}

#[test]
fn colors_have_their_space_and_variants() {
    let fixture = Fixture::new();
    fixture
        .set("Group/Contents-is-a-folder.colorset", r#"{"colors":[{"idiom":"universal"}]}"#)
        .file("Space/Contents.json", r#"{"properties":{"provides-namespace":true}}"#)
        .set(
            "Space/Brand.colorset",
            r#"{"colors":[
            {"idiom":"universal","color":{"color-space":"srgb","components":{"red":"0x80","green":"255","blue":"0.500","alpha":"1.000"}}},
            {"idiom":"universal","appearances":[{"appearance":"luminosity","value":"dark"},{"appearance":"contrast","value":"high"}],
             "color":{"color-space":"display-p3","components":{"red":"1","green":"0.0","blue":"0","alpha":"0.250"}}}]}"#,
        )
        .set(
            "Sys.colorset",
            r#"{"colors":[{"idiom":"universal","color":{"platform":"ios","reference":"systemBlueColor"}}]}"#,
        );
    let compiled = fixture
        .compile_with(&Options {
            colors: vec![
                ("NSAccentColorName", "Sys".into()),
                ("NSWidgetBackgroundColorName", "Contents-is-a-folder".into()),
            ],
            ..options(None)
        })
        .unwrap();
    // Not for a color no one chose: it would make everything black.
    assert_eq!(
        compiled.info.keys().collect::<Vec<_>>(),
        ["NSAccentColorName"]
    );
    let car = Car {
        data: compiled.car.as_ref().unwrap(),
    };
    let brand = car.named_asset("Space/Brand");
    assert_eq!(brand[0].color(), (1, vec![128.0 / 255.0, 1.0, 0.5, 1.0]));
    assert_eq!(brand[1].get(APPEARANCE), 3);
    assert_eq!(brand[1].color(), (3, vec![1.0 / 255.0, 0.0, 0.0, 0.25]));
    let system = &car.named_asset("Sys")[0];
    assert_eq!(system.color(), (0x101, vec![0.0, 0.0, 0.0, 1.0]));
    assert!(system.body().ends_with(b"systemBlueColor"));
}

#[test]
fn an_icon_of_one_image_is_kept_whole_for_each_device() {
    let fixture = Fixture::new();
    fixture
        .file("AppIcon.appiconset/i.png", plain(1024, [255, 0, 0, 255]))
        .file("AppIcon.appiconset/d.png", plain(1024, [0, 0, 255, 255]))
        .file("AppIcon.appiconset/t.png", plain(1024, [90, 90, 90, 255]))
        .set(
            "AppIcon.appiconset",
            r#"{"images":[
            {"idiom":"universal","platform":"ios","size":"1024x1024","filename":"i.png"},
            {"idiom":"universal","platform":"ios","size":"1024x1024","filename":"d.png","appearances":[{"appearance":"luminosity","value":"dark"}]},
            {"idiom":"universal","platform":"ios","size":"1024x1024","filename":"t.png","appearances":[{"appearance":"luminosity","value":"tinted"}]}]}"#,
        )
        .file("Other.appiconset/o.png", plain(512, [0, 255, 0, 255]))
        .set(
            "Other.appiconset",
            r#"{"images":[{"idiom":"universal","platform":"ios","size":"1024x1024","filename":"o.png"}]}"#,
        );
    let compiled = fixture
        .compile_with(&Options {
            alternate_icons: vec!["AppIcon".into(), "Other".into()],
            ..options(Some("AppIcon"))
        })
        .unwrap();
    let car = Car {
        data: compiled.car.as_ref().unwrap(),
    };
    let found = car.named_asset("AppIcon");
    let icon = |appearance, idiom, size, scale| {
        found
            .iter()
            .find(|r| {
                (
                    r.get(PART),
                    r.get(APPEARANCE),
                    r.get(IDIOM),
                    r.get(SIZE),
                    r.get(SCALE),
                ) == (220, appearance, idiom, size, scale)
            })
            .unwrap()
            .pixels()
    };
    // As in the apps Xcode builds: whole for the iPhone and the iPad, in each appearance.
    for device in [1, 2] {
        for (appearance, pixel) in [
            (0, [0, 0, 255, 255]),
            (1, [255, 0, 0, 255]),
            (10, [90, 90, 90, 255]),
        ] {
            let (width, _, pixels) = icon(appearance, device, 1, 1);
            assert_eq!((width, pixels[0]), (1024, pixel));
        }
    }
    assert_eq!(found.iter().filter(|r| r.get(PART) == 220).count(), 6);
    assert_eq!(found.iter().filter(|r| r.get(PART) == 218).count(), 2);
    let sizes = found
        .iter()
        .find(|r| (r.get(PART), r.get(IDIOM), r.get(SCALE)) == (218, 1, 1))
        .unwrap();
    let body = sizes.body();
    assert_eq!((&body[..4], le(body, 8)), (&b"SISM"[..], 1));
    assert_eq!((le(body, 12), le(body, 16), le(body, 20)), (1024, 1024, 1));

    let files: Vec<&str> = compiled.files.iter().map(|f| f.0.as_str()).collect();
    assert!(
        files.contains(&"AppIcon60x60@3x.png") && files.contains(&"AppIcon83.5x83.5@2x~ipad.png")
    );
    let file = &compiled
        .files
        .iter()
        .find(|f| f.0 == "AppIcon60x60@2x.png")
        .unwrap()
        .1;
    let read = image::png(file).unwrap();
    assert_eq!((read.width, &read.bgra[..4]), (120, &[0, 0, 255, 255][..]));

    let mut info = Dictionary::new();
    info.insert("CFBundleIcons".into(), {
        let mut old = Dictionary::new();
        old.insert("Kept".into(), true.into());
        Value::Dictionary(old)
    });
    compiled.merge_info(&mut info);
    assert_eq!(info["CFBundleIconName"].as_string(), Some("AppIcon"));
    let icons = info["CFBundleIcons"].as_dictionary().unwrap();
    assert!(icons.contains_key("Kept"));
    let primary = icons["CFBundlePrimaryIcon"].as_dictionary().unwrap();
    assert_eq!(primary["CFBundleIconFiles"].as_array().unwrap().len(), 1);
    let others = icons["CFBundleAlternateIcons"].as_dictionary().unwrap();
    assert_eq!(others.keys().collect::<Vec<_>>(), ["Other"]);
    let other = others["Other"].as_dictionary().unwrap();
    assert_eq!(other.keys().collect::<Vec<_>>(), ["CFBundleIconName"]);
    let pad = info["CFBundleIcons~ipad"].as_dictionary().unwrap();
    let pad = pad["CFBundlePrimaryIcon"].as_dictionary().unwrap();
    assert_eq!(pad["CFBundleIconFiles"].as_array().unwrap().len(), 3);
}

#[test]
fn an_icon_of_many_sizes_uses_each() {
    let fixture = Fixture::new();
    fixture
        .file("I.appiconset/60@3x.png", plain(180, [1, 2, 3, 255]))
        .file("I.appiconset/83@2x.png", plain(167, [4, 5, 6, 255]))
        .file("I.appiconset/store.png", plain(1024, [7, 8, 9, 255]))
        .set(
            "I.appiconset",
            r#"{"images":[
            {"idiom":"iphone","size":"60x60","scale":"3x","filename":"60@3x.png"},
            {"idiom":"iphone","size":"60x60","scale":"2x"},
            {"idiom":"ipad","size":"83.5x83.5","scale":"2x","filename":"83@2x.png"},
            {"idiom":"ios-marketing","size":"1024x1024","scale":"1x","filename":"store.png"}]}"#,
        );
    let compiled = fixture.compile_with(&options(Some("I"))).unwrap();
    let car = Car {
        data: compiled.car.as_ref().unwrap(),
    };
    let found = car.named_asset("I");
    assert_eq!(found.iter().filter(|r| r.get(PART) == 220).count(), 3);
    assert_eq!(compiled.files.len(), 2);
    // An icon that is not there stops the build, and says which there are.
    let error = fixture
        .compile_with(&options(Some("AppIcon")))
        .err()
        .unwrap();
    assert!(error.to_string().contains("they have I"), "{error}");
}

#[test]
fn an_empty_catalog_makes_nothing() {
    let fixture = Fixture::new();
    fixture
        .set(
            "AppIcon.appiconset",
            r#"{"images":[{"idiom":"universal","platform":"ios","size":"1024x1024"}]}"#,
        )
        .set(
            "AccentColor.colorset",
            r#"{"colors":[{"idiom":"universal"}]}"#,
        );
    let compiled = fixture.compile_with(&options(Some("AppIcon"))).unwrap();
    assert!(compiled.car.is_none() && compiled.files.is_empty() && compiled.info.is_empty());
}

/// The same records as actool's, from AssetKit's reference files.
#[test]
fn jpeg_and_svg_are_written_as_actool_does() {
    let reference = include_bytes!("fixtures/Jpg.csi.bin");
    let jpeg = &reference[184 + 92 + 12..];
    let fixture = Fixture::new();
    fixture.file("Jpg.imageset/Jpg@2x.jpg", jpeg).set(
        "Jpg.imageset",
        r#"{"images":[{"filename":"Jpg@2x.jpg","idiom":"universal","scale":"2x"}]}"#,
    );
    let reference_svg = include_bytes!("fixtures/Svg.csi.bin");
    let body = &reference_svg[184 + le(reference_svg, 168)..];
    let mut svg = Vec::new();
    lzfse_rust::decode_bytes(&body[12..], &mut svg).unwrap();
    fixture.file("Svg.imageset/Svg.svg", &svg).set(
        "Svg.imageset",
        r#"{"images":[{"filename":"Svg.svg","idiom":"universal"}],"properties":{"preserves-vector-representation":true}}"#,
    );
    let compiled = fixture.compile().unwrap();
    let car = Car {
        data: compiled.car.as_ref().unwrap(),
    };
    assert!(car.named_asset("Jpg")[0].csi == reference);

    let found = car.named_asset("Svg");
    let drawing = found.iter().find(|r| r.get(PART) == 42).unwrap();
    // All but the lengths of the compressed file, which another LZFSE encoder made.
    let same = |r: &[u8]| (r[..180].to_vec(), r[184..184 + le(r, 168) + 8].to_vec());
    assert_eq!(same(&drawing.csi), same(reference_svg));
    let mut read = Vec::new();
    lzfse_rust::decode_bytes(&drawing.body()[12..], &mut read).unwrap();
    assert_eq!(read, svg);
    let scales: Vec<_> = found
        .iter()
        .filter(|r| r.get(PART) == 181)
        .map(|r| (r.get(SCALE), r.pixels().0))
        .collect();
    assert_eq!(scales.len(), 3);
    assert_eq!(scales[2].1, scales[0].1 * 3);
    assert!(
        found
            .iter()
            .all(|r| r.get(PART) == 42 || r.flags() == 0x114)
    );
}

#[test]
fn an_svg_is_drawn_at_each_scale() {
    let fixture = Fixture::new();
    fixture
        .file(
            "S.imageset/s.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"><rect width="2" height="2" fill="#ff8000"/></svg>"##,
        )
        .set("S.imageset", r#"{"images":[{"filename":"s.svg","idiom":"universal"}]}"#);
    let compiled = fixture.compile().unwrap();
    let car = Car {
        data: compiled.car.as_ref().unwrap(),
    };
    let found = car.named_asset("S");
    let (width, height, pixels) = found[2].pixels();
    assert_eq!((width, height), (12, 6));
    assert_eq!((pixels[5], pixels[6]), ([0, 128, 255, 255], [0; 4]));
}

#[test]
fn slices_are_nine_rectangles_from_the_top() {
    let fixture = Fixture::new();
    fixture.file("B.imageset/b.png", plain(20, [0, 0, 0, 255])).set(
        "B.imageset",
        r#"{"images":[{"idiom":"universal","scale":"1x","filename":"b.png","resizing":{"mode":"9-part",
        "center":{"mode":"tile","width":2,"height":1},"cap-insets":{"top":3,"left":4,"bottom":5,"right":6}}}]}"#,
    );
    let compiled = fixture.compile().unwrap();
    let car = Car {
        data: compiled.car.as_ref().unwrap(),
    };
    let slices = car.named_asset("B")[0].entry(1001);
    assert_eq!(slices[..5], [9, 0, 17, 4, 3]);
    assert_eq!(slices[17..21], [4, 16, 2, 1]);
    assert_eq!(slices[33..37], [14, 0, 6, 5]);
}

#[test]
fn a_catalog_of_many_sets_has_pages() {
    let fixture = Fixture::new();
    for n in 0..1300 {
        fixture.set(
            &format!("c{n}.colorset"),
            &format!(r#"{{"colors":[{{"idiom":"universal","color":{{"components":{{"red":"0.0","green":"0.0","blue":"0.{n:04}"}}}}}}]}}"#),
        );
    }
    let compiled = fixture.compile().unwrap();
    let car = Car {
        data: compiled.car.as_ref().unwrap(),
    };
    assert_eq!(car.tree("RENDITIONS").len(), 1300);
    assert_eq!(car.tree("FACETKEYS").len(), 1300);
    // Two names of these have one hash.
    assert_eq!(car.tree("BITMAPKEYS").len(), 1300);
    for n in [0, 509, 510, 1299] {
        let blue = car.named_asset(&format!("c{n}"))[0].color().1[2];
        assert!(
            (blue - f64::from(n) / 10000.0).abs() < 1e-6,
            "c{n} is {blue}"
        );
    }
}

#[test]
fn a_profile_of_display_p3_is_converted() {
    let mut data = Vec::new();
    let mut info = png::Info::with_size(1, 1);
    info.color_type = png::ColorType::Rgb;
    info.icc_profile = Some(b"desc Display P3".to_vec().into());
    let mut writer = png::Encoder::with_info(&mut data, info)
        .unwrap()
        .write_header()
        .unwrap();
    writer.write_image_data(&[234, 51, 35]).unwrap();
    writer.finish().unwrap();
    // The red of sRGB, as Display P3 writes it.
    let [b, g, r, a] = image::png(&data).unwrap().bgra[..] else {
        panic!()
    };
    assert!(r >= 254 && g <= 6 && b <= 6 && a == 255, "{r} {g} {b}");
}

// MARK: What is refused

#[test]
fn a_kind_of_set_that_is_not_compiled_stops_the_build() {
    for (set, says) in [
        ("Song.dataset", "Bundle"),
        ("Heart.symbolset", "SVG"),
        ("Room.arresourcegroup", "AR"),
        ("Atlas.spriteatlas", "sprite"),
        ("New.thingset", "does not know this kind of set"),
    ] {
        let fixture = Fixture::new();
        fixture.set(set, r#"{"things":[]}"#);
        let error = fixture.error();
        assert!(error.contains(set) && error.contains(says), "{error}");
    }
}

#[test]
fn broken_catalogs_are_errors() {
    let image = r#"{"images":[{"idiom":"universal","filename":"i.png"}]}"#;
    let whole = plain(8, [1, 2, 3, 4]);
    let mut huge = whole.clone();
    huge[16..24].copy_from_slice(&[0, 0, 200, 0, 0, 0, 200, 0]);
    let mut crc = flate2::Crc::new();
    crc.update(&huge[12..29]);
    huge[29..33].copy_from_slice(&crc.sum().to_be_bytes());
    let cases: &[(&str, &[u8], &str)] = &[
        ("{", &whole, "not valid JSON"),
        ("[]", &whole, "not a JSON object"),
        (r#"{"images":{"a":1}}"#, &whole, "not a list"),
        (r#"{"images":[1]}"#, &whole, "not a list"),
        (r#"{"images":[{"filename":3}]}"#, &whole, "not a string"),
        (
            r#"{"images":[{"filename":"../A.png"}]}"#,
            &whole,
            "../A.png",
        ),
        (
            r#"{"images":[{"filename":"C:\\Windows\\a.png"}]}"#,
            &whole,
            "Windows",
        ),
        (
            r#"{"images":[{"filename":"none.png"}]}"#,
            &whole,
            "not beside it",
        ),
        (
            r#"{"images":[{"filename":"i.png","idiom":"fridge"}]}"#,
            &whole,
            "fridge",
        ),
        (
            r#"{"images":[{"filename":"i.png","scale":"9x"}]}"#,
            &whole,
            "9x",
        ),
        (
            r#"{"images":[{"filename":"i.png","width-class":"compact"}]}"#,
            &whole,
            "width-class",
        ),
        (
            r#"{"images":[{"filename":"i.png"},{"filename":"i.png"}]}"#,
            &whole,
            "two variants",
        ),
        (
            r#"{"images":[{"filename":"i.png","resizing":{"mode":"9-part","cap-insets":{"left":9}}}]}"#,
            &whole,
            "larger than",
        ),
        (
            r#"{"images":[{"filename":"i.png","resizing":{"mode":"9-part","cap-insets":{"left":-1e99}}}]}"#,
            &whole,
            "left",
        ),
        (image, &whole[..50], "i.png"),
        (image, &huge, "more than compote reads"),
        (image, b"", "not a PNG"),
        (image, b"%PDF-1.4", "PDF"),
        (image, b"\xff\xd8\xff", "cut short"),
        (image, b"\xff\xd8\xff\xe1\x00\x01", "damaged"),
        (
            image,
            b"\xff\xd8\xff\xc0\x00\x08\x08\x00\x00\x00\x00\x01",
            "0 x 0",
        ),
    ];
    for (json, data, says) in cases {
        let fixture = Fixture::new();
        fixture
            .file("I.imageset/i.png", data)
            .set("I.imageset", json);
        let error = fixture.error();
        assert!(error.contains(says), "{json}: {error}");
        assert!(error.contains("I"), "{error}");
    }
}

#[test]
fn an_svg_reads_no_file_and_ends() {
    let svg = |body: &str, size: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" {size}>{body}</svg>"#
        )
    };
    let bomb = r#"<!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;"><!ENTITY c "&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;"><!ENTITY d "&c;&c;&c;&c;&c;&c;&c;&c;&c;&c;"><!ENTITY e "&d;&d;&d;&d;&d;&d;&d;&d;&d;&d;"><!ENTITY f "&e;&e;&e;&e;&e;&e;&e;&e;&e;&e;">]><svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><title>&f;&f;&f;&f;&f;&f;&f;&f;</title></svg>"#;
    let nested = "<g>".repeat(100_000) + &"</g>".repeat(100_000);
    let multiplied: String = (1..10)
        .map(|n| {
            let used = format!(r##"<use xlink:href="#a{}"/>"##, n - 1).repeat(10);
            format!(r#"<g id="a{n}">{used}</g>"#)
        })
        .collect();
    let multiplied = r#"<g id="a0"><path d="M0 0h1v1"/></g>"#.to_owned() + &multiplied;
    let cases = [
        (svg(&nested, r#"width="4" height="4""#), "S.svg"),
        (svg(&multiplied, r#"width="4" height="4""#), "S.svg"),
        (
            svg(
                r#"<image xlink:href="C:/secret.png" width="1" height="1"/>"#,
                r#"width="4" height="4""#,
            ),
            "an image",
        ),
        (svg("<text>a</text>", r#"width="4" height="4""#), "text"),
        (
            svg("", r#"width="900000" height="900000""#),
            "make it smaller",
        ),
        ("<svg".to_owned(), "S.svg"),
        (bomb.to_owned(), "S.svg"),
    ];
    for (data, says) in cases {
        let fixture = Fixture::new();
        fixture
            .file("S.imageset/S.svg", &data)
            .set("S.imageset", r#"{"images":[{"filename":"S.svg"}]}"#);
        let error = fixture.error();
        assert!(error.contains(says), "{error}");
    }
}

#[test]
fn broken_colors_and_icons_are_errors() {
    for (color, says) in [
        (
            r#"{"components":{"red":"x","green":"0","blue":"0"}}"#,
            "'x'",
        ),
        (
            r#"{"components":{"red":"NaN","green":"0","blue":"0"}}"#,
            "NaN",
        ),
        (r#"{"components":{"red":"1"}}"#, "green"),
        (r#"{"color-space":"cmyk"}"#, "cmyk"),
        (r#"{"reference":"../x"}"#, "../x"),
        ("3", "no 'red'"),
    ] {
        let fixture = Fixture::new();
        fixture.set(
            "C.colorset",
            &format!(r#"{{"colors":[{{"color":{color}}}]}}"#),
        );
        let error = fixture.error();
        assert!(
            error.contains(says) && error.contains("C.colorset"),
            "{error}"
        );
    }
    let fixture = Fixture::new();
    fixture.file(
        "I.appiconset/i.png",
        png_of((8, 9), png::ColorType::Rgb, |_, _| vec![0; 3]),
    );
    for (entry, says) in [
        (r#""size":"1024x1024""#, "square"),
        (r#""size":"60x61""#, "60x61"),
        (r#""size":"1e9x1e9""#, "1e9x1e9"),
        (
            r#""appearances":[{"appearance":"contrast","value":"high"}]"#,
            "dark and tinted",
        ),
    ] {
        fixture.set(
            "I.appiconset",
            &format!(r#"{{"images":[{{"filename":"i.png",{entry}}}]}}"#),
        );
        let error = format!(
            "{:#}",
            fixture.compile_with(&options(Some("I"))).err().unwrap()
        );
        assert!(error.contains(says), "{error}");
    }
}

#[test]
fn a_catalog_can_have_no_end() {
    let fixture = Fixture::new();
    fixture.file(&format!("{}x", "a/".repeat(40)), "");
    assert!(fixture.error().contains("deep"));
}

// MARK: Symbols

fn symbols_catalog() -> (Fixture, Vec<Catalog>) {
    let fixture = Fixture::new();
    let namespace = r#"{"properties":{"provides-namespace":true}}"#;
    for folder in ["---", "Brand", "Brand/Dark", "Icons"] {
        fixture.file(&format!("{folder}/Contents.json"), namespace);
    }
    for set in [
        "+.colorset",
        "---/Lost.colorset",
        "1stColor.colorset",
        "Accent Color.colorset",
        "Brand/Dark/Shadow.colorset",
        "Brand/Plain/Inner.colorset",
        "Brand/Primary.colorset",
        "checkmark.imageset",
        "default.colorset",
        "Gray.colorset",
        "HTTPServer Image.imageset",
        "Icons/Star.imageset",
        "label.colorset",
        "Logo.imageset",
        "my_color.colorset",
        "Red Color.colorset",
        "RedColor.colorset",
        "Sys.colorset",
    ] {
        fixture.set(set, "{}");
    }
    let catalog = Catalog::load(&fixture.0.path().join("A.xcassets")).unwrap();
    (fixture, vec![catalog])
}

fn assert_same_lines(made: &str, wanted: &str) {
    for (n, (a, b)) in made.lines().zip(wanted.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(made.lines().count(), wanted.lines().count());
}

#[test]
fn symbols_are_those_of_actool() {
    let (_fixture, catalogs) = symbols_catalog();
    let made = symbols::swift(
        &catalogs,
        &symbols::Options {
            extensions: false,
            backwards: true,
        },
    )
    .unwrap();
    assert_same_lines(
        &made,
        &(include_str!("fixtures/symbols.swift").to_owned() + include_str!("backwards.swift")),
    );
    let made = symbols::swift(
        &catalogs,
        &symbols::Options {
            extensions: true,
            backwards: false,
        },
    )
    .unwrap();
    assert_same_lines(&made, include_str!("fixtures/extensions.swift"));
}

/// Writes only in the bundle.
#[test]
fn writes_beside_the_app_only() {
    let fixture = Fixture::new();
    fixture.file("I.appiconset/i.png", plain(1024, [1, 2, 3, 255])).set(
        "I.appiconset",
        r#"{"images":[{"idiom":"universal","platform":"ios","size":"1024x1024","filename":"i.png"}]}"#,
    );
    let compiled = fixture.compile_with(&options(Some("I"))).unwrap();
    let out = fixture.0.path().join("App.app");
    std::fs::create_dir(&out).unwrap();
    let written = compiled.write(&out).unwrap();
    assert!(
        written
            .iter()
            .all(|p| p.parent() == Some(Path::new(&out)) && p.is_file())
    );
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), written.len());
}

// MARK: What stops a process of iOS

/// Made by compote before the fix. On an iPhone it aborted `iconservicesagent` in a loop.
const CRASHES_IOS: &[u8] = include_bytes!("fixtures/IconIndexOverflow.car");

#[test]
fn the_catalog_that_crashed_ios_is_refused() {
    let car = Car { data: CRASHES_IOS };
    let sizes = car.named_asset("AppIcon");
    let pad = sizes
        .iter()
        .find(|r| (r.get(PART), r.get(IDIOM)) == (218, 2))
        .unwrap();
    assert_eq!(le(pad.body(), 20), 0x20001);
    // The container is wrong too: the check of the index is tried on a catalog of today's.
    assert!(check::check(CRASHES_IOS).is_err());
}

#[test]
fn the_samples_keep_the_rules_of_apples_catalogs() {
    for (name, _, compiled) in samples::all() {
        let data = compiled.car.unwrap();
        check::check(&data).with_context(|| name).unwrap();
        if name != "icon" {
            continue;
        }
        let car = Car { data: &data };
        let mut sizes = Vec::new();
        for r in car.named_asset("AppIcon") {
            if r.get(PART) == 218 {
                let body = r.body();
                let indexes: Vec<usize> = (0..le(body, 8)).map(|n| le(body, 20 + n * 12)).collect();
                sizes.push((r.get(IDIOM), r.get(SCALE), indexes));
            }
        }
        assert_eq!(sizes, [(1, 1, vec![1]), (2, 1, vec![1])]);

        // The device in the upper half of an index, as before the fix, and other damage.
        let at = |what: &[u8]| data.windows(what.len()).position(|w| w == what).unwrap();
        let refuses = |at: usize, value: u8, why: &str| {
            let mut broken = data.clone();
            assert_ne!(broken[at], value);
            broken[at] = value;
            let error = format!("{:#}", check::check(&broken).unwrap_err());
            assert!(error.contains(why), "{error}");
        };
        refuses(at(b"SISM") + 22, 1, "over 16 bits");
        refuses(at(b"SISM") + 20, 0, "the sizes listed for the icons");
        refuses(at(b"SISM") + 8, 200, "its count is wrong");
        refuses(at(b"tmfk") + 8, 22, "KEYFORMAT");
        refuses(at(b"RATC") + 16, 0, "the number of renditions");
        refuses(at(b"KCBC") + 12, 1, "a part");
        for cut in [0, 20, 600, data.len() / 2, data.len() - 1] {
            assert!(check::check(&data[..cut]).is_err());
        }
    }
}

/// `COMPOTE_APPLE_CARS` is a directory of catalogs of iOS apps made by actool since Xcode 14;
/// none is in this repo.
#[test]
#[ignore = "needs catalogs of Apple's"]
fn apples_catalogs_keep_the_rules() {
    let directory = std::env::var_os("COMPOTE_APPLE_CARS").unwrap();
    let mut broken = 0;
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        match check::read(&std::fs::read(&path).unwrap()) {
            Ok(foreign) => println!("kept: {} ({} foreign)", path.display(), foreign.len()),
            Err(error) => {
                broken += 1;
                println!("BROKEN: {}: {error:#}", path.display());
            }
        }
    }
    assert_eq!(broken, 0);
}
