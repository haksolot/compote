//! Generates `GeneratedAssetSymbols.swift`, with which code writes `Image(.logo)` and
//! `UIColor.brand`, as actool does for an iOS target.
//!
//! Ported from AssetKit (MIT, see LICENSE.AssetKit), whose output is actool 27.3's byte for
//! byte. AppKit's part is left out, and so are the private initializers actool adds for its own
//! use.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use super::Catalog;
use super::symbol_names::{COLOR, KEYWORDS, UI_COLOR, UI_IMAGE};

pub struct Options {
    /// Also `UIColor.brand`, `UIImage.logo` and `Color.brand`.
    pub extensions: bool,
    /// For an app that runs on iOS 16 and older, whose system has no `ColorResource`.
    pub backwards: bool,
}

/// The source, `None` when no catalog has a color or an image.
pub fn swift(catalogs: &[Catalog], options: &Options) -> Option<String> {
    let colors: BTreeSet<&str> = catalogs
        .iter()
        .flat_map(|c| &c.colors)
        .map(|s| s.name.as_str())
        .collect();
    let images: BTreeSet<&str> = catalogs
        .iter()
        .flat_map(|c| &c.images)
        .map(|s| s.name.as_str())
        .collect();
    if colors.is_empty() && images.is_empty() {
        return None;
    }
    Some(source(&colors, &images, options))
}

fn source(colors: &BTreeSet<&str>, images: &BTreeSet<&str>, options: &Options) -> String {
    let trees = [
        (COLORS, tree(colors, &COLORS)),
        (IMAGES, tree(images, &IMAGES)),
    ];
    let mut out = String::from("import Foundation\n");
    if options.extensions || options.backwards {
        out += "#if canImport(UIKit)\nimport UIKit\n#endif\n#if canImport(SwiftUI)\nimport SwiftUI\n#endif\n";
    }
    out += "#if canImport(DeveloperToolsSupport)\nimport DeveloperToolsSupport\n#endif\n\n";
    out += "#if SWIFT_PACKAGE\nprivate let resourceBundle = Foundation.Bundle.module\n#else\nprivate class ResourceBundleClass {}\nprivate let resourceBundle = Foundation.Bundle(for: ResourceBundleClass.self)\n#endif\n\n";
    for (kind, nodes) in &trees {
        let (module, availability) = if options.backwards {
            ("", kind.old_availability)
        } else {
            (
                "DeveloperToolsSupport.",
                "iOS 17.0, macOS 14.0, tvOS 17.0, watchOS 10.0, *",
            )
        };
        let class = format!("{module}{}Resource", kind.title);
        let _ = write!(
            out,
            "// MARK: - {} Symbols -\n\n@available({availability})\nextension {class} {{\n\n",
            kind.title
        );
        resources(&mut out, nodes, kind, &class, 1);
        out += "}\n\n";
    }
    if options.extensions {
        extensions(&mut out, &trees, options.backwards);
    }
    if options.backwards {
        out += BACKWARDS;
    }
    out
}

struct Kind {
    title: &'static str,
    word: &'static str,
    old_availability: &'static str,
}

const COLORS: Kind = Kind {
    title: "Color",
    word: "color",
    old_availability: "iOS 11.0, macOS 10.13, tvOS 11.0, *",
};
const IMAGES: Kind = Kind {
    title: "Image",
    word: "image",
    old_availability: "iOS 11.0, macOS 10.7, tvOS 11.0, *",
};

// MARK: Symbols

/// A folder of a catalog that provides a namespace, or an asset in one.
enum Node {
    Asset {
        name: String,
        symbol: String,
    },
    Namespace {
        name: String,
        symbol: String,
        children: Vec<Node>,
    },
}

#[derive(Default)]
struct Folder<'a> {
    assets: BTreeMap<&'a str, &'a str>,
    folders: BTreeMap<&'a str, Folder<'a>>,
}

fn tree(names: &BTreeSet<&str>, kind: &Kind) -> Vec<Node> {
    let mut root = Folder::default();
    for name in names {
        let mut folder = &mut root;
        let (path, leaf) = name.rsplit_once('/').unwrap_or(("", name));
        for component in path.split('/').filter(|c| !c.is_empty()) {
            folder = folder.folders.entry(component).or_default();
        }
        folder.assets.insert(leaf, name);
    }
    nodes(&root, "", kind)
}

/// In the order of the names. One that makes no symbol, or the symbol of another, is left out
/// with a warning.
fn nodes(folder: &Folder, path: &str, kind: &Kind) -> Vec<Node> {
    let names: BTreeSet<&str> = folder
        .assets
        .keys()
        .chain(folder.folders.keys())
        .copied()
        .collect();
    let mut taken = BTreeSet::new();
    let mut out = Vec::new();
    for leaf in names {
        let full = format!("{path}{leaf}");
        // A namespace wins over an asset of its name.
        let child = folder.folders.get(leaf);
        let symbol = symbol(leaf, child.is_some());
        let what = if child.is_some() {
            "namespace".to_owned()
        } else {
            format!("{} asset", kind.word)
        };
        if symbol.is_empty() {
            println!(
                "warning: The {what} '{full}' has no Swift symbol: its name has no letter or digit."
            );
        } else if !taken.insert((child.is_some(), symbol.clone())) {
            println!(
                "warning: The {what} '{full}' has no Swift symbol: another has '{symbol}'. Rename one."
            );
        } else if let Some(child) = child {
            out.push(Node::Namespace {
                children: nodes(child, &format!("{full}/"), kind),
                name: escaped(&full),
                symbol,
            });
        } else {
            out.push(Node::Asset {
                name: escaped(&full),
                symbol,
            });
        }
    }
    out
}

/// The words of a name: "myColor", "HTTPServer" and "ABC123" have two each.
fn words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let characters: Vec<char> = name.chars().collect();
    for (at, c) in characters.iter().copied().enumerate() {
        if !c.is_alphanumeric() {
            words.push(std::mem::take(&mut current));
            continue;
        }
        if let Some(last) = current.chars().last() {
            let lower_next = characters.get(at + 1).is_some_and(|c| c.is_lowercase());
            if (last.is_lowercase() && c.is_uppercase())
                || (last.is_uppercase() && c.is_uppercase() && lower_next)
                || last.is_alphabetic() != c.is_alphabetic()
            {
                words.push(std::mem::take(&mut current));
            }
        }
        current.push(c);
    }
    words.push(current);
    words.retain(|w| !w.is_empty());
    words
}

fn symbol(leaf: &str, is_namespace: bool) -> String {
    let mut words = words(leaf);
    while words.len() > 1
        && matches!(
            words[words.len() - 1].to_lowercase().as_str(),
            "color" | "image"
        )
    {
        words.pop();
    }
    let uncased = |w: &String| !w.chars().any(char::is_lowercase);
    let upper = |w: &String| {
        let mut rest = w.chars();
        let first = rest.next().into_iter().flat_map(char::to_uppercase);
        first.chain(rest).collect::<String>()
    };
    let mut symbol = if words.iter().all(uncased) {
        words.join("_")
    } else if is_namespace {
        words.iter().map(upper).collect()
    } else {
        let first = if uncased(&words[0]) {
            words[0].to_lowercase()
        } else {
            let mut rest = words[0].chars();
            let first = rest.next().into_iter().flat_map(char::to_lowercase);
            first.chain(rest).collect()
        };
        first + &words[1..].iter().map(upper).collect::<String>()
    };
    if symbol.starts_with(char::is_numeric) {
        symbol.insert(0, '_');
    }
    if KEYWORDS.contains(&symbol.as_str()) {
        symbol = format!("`{symbol}`");
    }
    symbol
}

/// For a string literal of Swift.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

// MARK: Swift

fn resources(out: &mut String, nodes: &[Node], kind: &Kind, class: &str, depth: usize) {
    let tab = "    ".repeat(depth);
    for node in nodes {
        match node {
            Node::Asset { name, symbol } => {
                let _ = write!(
                    out,
                    "{tab}/// The \"{name}\" asset catalog {} resource.\n{tab}static let {symbol} = {class}(name: \"{name}\", bundle: resourceBundle)\n\n",
                    kind.word
                );
            }
            Node::Namespace {
                name,
                symbol,
                children,
            } => {
                let _ = write!(
                    out,
                    "{tab}/// The \"{name}\" asset catalog resource namespace.\n{tab}enum {symbol} {{\n\n"
                );
                resources(out, children, kind, class, depth + 1);
                let _ = write!(out, "{tab}}}\n\n");
            }
        }
    }
}

/// A class that gets a member for each asset.
struct Extended {
    class: &'static str,
    framework: &'static str,
    /// Members it has already.
    members: &'static [&'static str],
}

const UIKIT_COLOR: Extended = Extended {
    class: "UIKit.UIColor",
    framework: "UIKit",
    members: UI_COLOR,
};
const UIKIT_IMAGE: Extended = Extended {
    class: "UIKit.UIImage",
    framework: "UIKit",
    members: UI_IMAGE,
};
const SWIFTUI_COLOR: Extended = Extended {
    class: "SwiftUI.Color",
    framework: "SwiftUI",
    members: COLOR,
};

fn extensions(out: &mut String, trees: &[(Kind, Vec<Node>); 2], backwards: bool) {
    for (kind, nodes) in trees {
        let _ = write!(out, "// MARK: - {} Symbol Extensions -\n\n", kind.title);
        // `Image(.logo)` needs nothing more in SwiftUI.
        let classes: &[Extended] = if kind.word == "color" {
            &[UIKIT_COLOR, SWIFTUI_COLOR]
        } else {
            &[UIKIT_IMAGE]
        };
        for class in classes {
            let is_uikit = class.framework == "UIKit";
            let attributes = match (is_uikit, backwards) {
                (true, true) => {
                    "@available(iOS 11.0, tvOS 11.0, *)\n@available(watchOS, unavailable)\n"
                }
                (true, false) => {
                    "@available(iOS 17.0, tvOS 17.0, *)\n@available(watchOS, unavailable)\n"
                }
                (false, true) => "@available(iOS 13.0, macOS 10.15, tvOS 13.0, watchOS 6.0, *)\n",
                (false, false) => "@available(iOS 17.0, macOS 14.0, tvOS 17.0, watchOS 10.0, *)\n",
            };
            let _ = write!(
                out,
                "#if canImport({})\n{attributes}extension {} {{\n\n",
                class.framework, class.class
            );
            members(out, nodes, kind, class, &mut Vec::new());
            out.push_str("}\n");
            if !is_uikit {
                // For `.foregroundStyle(.brand)`.
                let _ = write!(
                    out,
                    "\n{attributes}extension SwiftUI.ShapeStyle where Self == SwiftUI.Color {{\n\n"
                );
                for node in nodes {
                    if matches!(node, Node::Asset { .. }) {
                        members(
                            out,
                            std::slice::from_ref(node),
                            kind,
                            class,
                            &mut Vec::new(),
                        );
                    }
                }
                out.push_str("}\n");
            }
            out.push_str("#endif\n\n");
        }
    }
}

fn members<'a>(
    out: &mut String,
    nodes: &'a [Node],
    kind: &Kind,
    class: &Extended,
    path: &mut Vec<&'a str>,
) {
    let tab = "    ".repeat(path.len() + 1);
    for node in nodes {
        match node {
            Node::Asset { name, symbol } => {
                // `Color(.red)` works, and `Color.red` stays the system's.
                if path.is_empty() && class.members.contains(&symbol.trim_matches('`')) {
                    continue;
                }
                let full = path.iter().fold(String::new(), |all, p| all + "." + p) + "." + symbol;
                let _ = writeln!(out, "{tab}/// The \"{name}\" asset catalog {}.", kind.word);
                if class.framework == "UIKit" {
                    let _ = write!(
                        out,
                        "{tab}static var {symbol}: {} {{\n#if !os(watchOS)\n{tab}    .init(resource: {full})\n#else\n{tab}    .init()\n#endif\n{tab}}}\n\n",
                        class.class
                    );
                } else {
                    let _ = write!(
                        out,
                        "{tab}static var {symbol}: {} {{ .init({full}) }}\n\n",
                        class.class
                    );
                }
            }
            Node::Namespace {
                name,
                symbol,
                children,
            } => {
                let _ = write!(
                    out,
                    "{tab}/// The \"{name}\" asset catalog resource namespace.\n{tab}enum {symbol} {{\n\n"
                );
                path.push(symbol);
                members(out, children, kind, class, path);
                path.pop();
                let _ = write!(out, "{tab}}}\n\n");
            }
        }
    }
}

const BACKWARDS: &str = include_str!("backwards.swift");
