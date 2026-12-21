//! The starting points of `compote new`, byte for byte those of the Swift implementation
//! (swift/Sources/XToolSupport/ProjectTemplate.swift).
//!
//! Each file is a text with three placeholders: `@NAME@` (the package name as typed),
//! `@MODULE@` (the Swift module derived from it) and `@BUNDLE_ID@`.

use clap::ValueEnum;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Template {
    /// A SwiftUI app with one screen
    App,
    /// A SwiftUI app with tabs, navigation and a list
    Tabs,
    /// A SwiftUI app with a Home Screen widget
    Widget,
}

impl Template {
    #[cfg(test)]
    pub const ALL: [Template; 3] = [Template::App, Template::Tabs, Template::Widget];

    pub fn name(self) -> &'static str {
        match self {
            Template::App => "app",
            Template::Tabs => "tabs",
            Template::Widget => "widget",
        }
    }
}

pub struct Context<'a> {
    /// Package name, as typed by the user.
    pub name: &'a str,
    /// Swift module name derived from `name`.
    pub module: &'a str,
    pub bundle_id: &'a str,
}

impl Context<'_> {
    fn fill(&self, text: &str) -> String {
        text.replace("@NAME@", self.name)
            .replace("@MODULE@", self.module)
            .replace("@BUNDLE_ID@", self.bundle_id)
    }
}

/// The files of `template`, as (path, contents without the final newline).
pub fn files(template: Template, c: &Context) -> Vec<(String, String)> {
    let widget = template == Template::Widget;
    let m = c.module;
    let mut files = vec![
        ("Package.swift".to_owned(), package_manifest(c, widget)),
        ("compote.yml".to_owned(), config(c, widget)),
        (".gitignore".to_owned(), GITIGNORE.to_owned()),
        (".editorconfig".to_owned(), EDITORCONFIG.to_owned()),
        (
            ".vscode/extensions.json".to_owned(),
            VSCODE_EXTENSIONS.to_owned(),
        ),
        ("README.md".to_owned(), readme(c, widget)),
        (
            format!("Sources/{m}/AppEnvironment.swift"),
            APP_ENVIRONMENT.to_owned(),
        ),
        (format!("Sources/{m}/{m}App.swift"), c.fill(APP_FILE)),
    ];
    match template {
        Template::App => {
            files.push((
                format!("Sources/{m}/ContentView.swift"),
                c.fill(APP_CONTENT_VIEW),
            ));
        }
        Template::Tabs => {
            files.push((
                format!("Sources/{m}/ContentView.swift"),
                c.fill(TABS_CONTENT_VIEW),
            ));
            files.push((
                format!("Sources/{m}/ItemsView.swift"),
                c.fill(TABS_ITEMS_VIEW),
            ));
            files.push((
                format!("Sources/{m}/SettingsView.swift"),
                c.fill(TABS_SETTINGS_VIEW),
            ));
        }
        Template::Widget => {
            files.push((
                format!("Sources/{m}/ContentView.swift"),
                c.fill(APP_CONTENT_VIEW),
            ));
            files.push((
                format!("Sources/{m}Widget/Widget.swift"),
                c.fill(WIDGET_SOURCE),
            ));
            files.push((
                format!("{m}Widget-Info.plist"),
                WIDGET_INFO_PLIST.to_owned(),
            ));
        }
    }
    files
}

fn package_manifest(c: &Context, widget: bool) -> String {
    let (product, target) = if widget {
        (
            "\n        .library(name: \"@MODULE@Widget\", targets: [\"@MODULE@Widget\"]),",
            "\n        .target(name: \"@MODULE@Widget\"),",
        )
    } else {
        ("", "")
    };
    c.fill(
        &PACKAGE_MANIFEST
            .replace("@WIDGET_PRODUCT@", product)
            .replace("@WIDGET_TARGET@", target),
    )
}

fn config(c: &Context, widget: bool) -> String {
    let extensions = if widget { CONFIG_EXTENSIONS } else { "" };
    c.fill(&CONFIG.replace("@EXTENSIONS@", extensions))
}

fn readme(c: &Context, widget: bool) -> String {
    let note = if widget { README_WIDGET } else { "" };
    c.fill(&README.replace("@WIDGET_NOTE@", note))
}

const PACKAGE_MANIFEST: &str = r#"// swift-tools-version: 6.0

import PackageDescription

let package = Package(
    name: "@NAME@",
    platforms: [
        .iOS(.v17),
        .macOS(.v14),
    ],
    products: [
        // The app. compote builds the library product named in compote.yml.
        .library(name: "@MODULE@", targets: ["@MODULE@"]),@WIDGET_PRODUCT@
    ],
    targets: [
        .target(name: "@MODULE@"),@WIDGET_TARGET@
    ]
)"#;

const CONFIG: &str = r#"version: 1
bundleID: @BUNDLE_ID@
product: @MODULE@
displayName: @NAME@@EXTENSIONS@

# Variants of the app, selected with `compote dev --env <name>`.
# The app reads its values with AppEnvironment.value("API_URL").
# environments:
#   dev:
#     bundleIDSuffix: .dev        # installs next to the main app
#     displayName: @NAME@ Dev
#     values:
#       API_URL: https://dev.example.com
#   prod:
#     values:
#       API_URL: https://api.example.com
# defaultEnvironment: dev"#;

const CONFIG_EXTENSIONS: &str = r#"
extensions:
  - product: @MODULE@Widget
    infoPath: @MODULE@Widget-Info.plist"#;

const GITIGNORE: &str = r#".DS_Store
/.build
/Packages
xcuserdata/
DerivedData/
.swiftpm/configuration/registries.json
.swiftpm/xcode/package.xcworkspace/contents.xcworkspacedata
.netrc

# compote build output
/compote"#;

const EDITORCONFIG: &str = r#"root = true

[*]
charset = utf-8
end_of_line = lf
insert_final_newline = true
trim_trailing_whitespace = true

[*.swift]
indent_style = space
indent_size = 4

[*.{yml,yaml,json,plist}]
indent_style = space
indent_size = 2"#;

const VSCODE_EXTENSIONS: &str = r#"{
  "recommendations": ["swiftlang.swift-vscode"]
}"#;

const README: &str = r#"# @NAME@

An iOS app built with [compote](https://github.com/haksolot/compote).

## Run

Connect your iPhone with a USB cable, unlock it, then:

```bash
compote dev          # build, sign and install on the iPhone
compote logs         # stream the app's logs (Logger, os_log, NSLog)
```

Run `compote doctor` if something doesn't work.

## Project layout

- `Sources/@MODULE@/`: the app's code
- `compote.yml`: app settings such as the bundle ID (`@BUNDLE_ID@`)
- `Package.swift`: Swift package manifest@WIDGET_NOTE@"#;

const README_WIDGET: &str = r#"

## Widget

The widget lives in `Sources/@MODULE@Widget`. After installing the app, add it
from the Home Screen: touch and hold an empty area, tap **Edit › Add Widget**, then
search for @NAME@."#;

const APP_ENVIRONMENT: &str = r#"import Foundation

/// The environment selected with `compote dev --env <name>`, read from Info.plist.
/// Environments are declared in compote.yml.
enum AppEnvironment {
    private static var info: [String: Any]? {
        Bundle.main.object(forInfoDictionaryKey: "CompoteEnvironment") as? [String: Any]
    }

    /// The environment's name, or "default" when the app was built without one.
    static var name: String { info?["Name"] as? String ?? "default" }

    /// A value from the environment's `values` in compote.yml.
    static func value(_ key: String) -> String? {
        (info?["Values"] as? [String: String])?[key]
    }
}"#;

const APP_FILE: &str = r#"import SwiftUI

@main
struct @MODULE@App: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
    }
}"#;

const APP_CONTENT_VIEW: &str = r#"import OSLog
import SwiftUI

// Messages logged here appear in `compote logs`. print() output does not.
private let logger = Logger(subsystem: "@BUNDLE_ID@", category: "ui")

struct ContentView: View {
    @State private var count = 0

    var body: some View {
        VStack(spacing: 24) {
            Image(systemName: "swift")
                .font(.system(size: 64))
                .foregroundStyle(.tint)
            Text("Hello, @NAME@!")
                .font(.title.bold())
            Text("Tapped \(count) times")
                .font(.title3.monospacedDigit())
                .contentTransition(.numericText())
            Button("Tap me") {
                withAnimation { count += 1 }
                logger.notice("Tapped \(count, privacy: .public) times")
            }
            .buttonStyle(.borderedProminent)
        }
        .padding()
        .onAppear { logger.notice("ContentView appeared") }
    }
}"#;

const TABS_CONTENT_VIEW: &str = r#"import SwiftUI

struct ContentView: View {
    var body: some View {
        TabView {
            ItemsView()
                .tabItem { Label("Items", systemImage: "list.bullet") }
            SettingsView()
                .tabItem { Label("Settings", systemImage: "gear") }
        }
    }
}"#;

const TABS_ITEMS_VIEW: &str = r#"import OSLog
import SwiftUI

// Messages logged here appear in `compote logs`. print() output does not.
private let logger = Logger(subsystem: "@BUNDLE_ID@", category: "items")

struct Item: Identifiable, Hashable {
    let id = UUID()
    var title: String
    var created = Date()
}

struct ItemsView: View {
    @State private var items: [Item] = [
        Item(title: "First item"),
        Item(title: "Second item"),
    ]

    var body: some View {
        NavigationStack {
            List {
                ForEach(items) { item in
                    NavigationLink(value: item) {
                        Text(item.title)
                    }
                }
                .onDelete { items.remove(atOffsets: $0) }
            }
            .navigationTitle("Items")
            .navigationDestination(for: Item.self) { item in
                ItemDetailView(item: item)
            }
            .toolbar {
                Button("Add", systemImage: "plus") {
                    items.append(Item(title: "Item \(items.count + 1)"))
                    logger.notice("Added an item, now \(items.count, privacy: .public)")
                }
            }
        }
    }
}

struct ItemDetailView: View {
    let item: Item

    var body: some View {
        Form {
            LabeledContent("Title", value: item.title)
            LabeledContent("Created", value: item.created.formatted(date: .abbreviated, time: .shortened))
        }
        .navigationTitle(item.title)
    }
}"#;

const TABS_SETTINGS_VIEW: &str = r#"import SwiftUI

struct SettingsView: View {
    @AppStorage("notificationsEnabled") private var notificationsEnabled = true

    private var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
    }

    var body: some View {
        NavigationStack {
            Form {
                Toggle("Notifications", isOn: $notificationsEnabled)
                Section("About") {
                    LabeledContent("Version", value: version)
                }
            }
            .navigationTitle("Settings")
        }
    }
}"#;

const WIDGET_SOURCE: &str = r#"import SwiftUI
import WidgetKit

@main
struct @MODULE@WidgetBundle: WidgetBundle {
    var body: some Widget {
        @MODULE@Widget()
    }
}

struct @MODULE@Widget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "@MODULE@Widget", provider: Provider()) { entry in
            VStack(spacing: 4) {
                Text("@NAME@")
                    .font(.headline)
                Text(entry.date, style: .time)
                    .font(.title2.monospacedDigit())
            }
            .containerBackground(.fill.tertiary, for: .widget)
        }
        .configurationDisplayName("@NAME@")
        .description("Shows the current time.")
        .supportedFamilies([.systemSmall])
    }

    struct Entry: TimelineEntry {
        var date = Date()
    }

    struct Provider: TimelineProvider {
        func placeholder(in context: Context) -> Entry {
            Entry()
        }

        func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) {
            completion(Entry())
        }

        func getTimeline(in context: Context, completion: @escaping (Timeline<Entry>) -> Void) {
            // One entry per minute for the next hour.
            let now = Date()
            let entries = (0..<60).map { Entry(date: now.addingTimeInterval(Double($0) * 60)) }
            completion(Timeline(entries: entries, policy: .atEnd))
        }
    }
}"#;

const WIDGET_INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>NSExtension</key>
    <dict>
        <key>NSExtensionPointIdentifier</key>
        <string>com.apple.widgetkit-extension</string>
    </dict>
</dict>
</plist>"#;
