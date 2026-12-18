import ArgumentParser
import Foundation

/// A starting point for `compote new`.
enum ProjectTemplate: String, CaseIterable, ExpressibleByArgument, Sendable {
    case app
    case tabs
    case widget

    var summary: String {
        switch self {
        case .app: "A SwiftUI app with one screen"
        case .tabs: "A SwiftUI app with tabs, navigation and a list"
        case .widget: "A SwiftUI app with a Home Screen widget"
        }
    }

    static var helpText: String {
        allCases.map { "\($0.rawValue): \($0.summary)" }.joined(separator: "; ")
    }

    struct Context: Sendable {
        /// Package name, as typed by the user.
        var name: String
        /// Swift module name derived from `name`.
        var module: String
        var bundleID: String
    }

    func files(_ c: Context) -> [(path: String, contents: String)] {
        var files = Self.commonFiles(c, template: self)
        files.append(("Sources/\(c.module)/AppEnvironment.swift", Self.appEnvironment))
        switch self {
        case .app:
            files += [
                Self.appFile(c),
                ("Sources/\(c.module)/ContentView.swift", Self.appContentView(c)),
            ]
        case .tabs:
            files += [
                Self.appFile(c),
                ("Sources/\(c.module)/ContentView.swift", Self.tabsContentView(c)),
                ("Sources/\(c.module)/ItemsView.swift", Self.tabsItemsView(c)),
                ("Sources/\(c.module)/SettingsView.swift", Self.tabsSettingsView(c)),
            ]
        case .widget:
            files += [
                Self.appFile(c),
                ("Sources/\(c.module)/ContentView.swift", Self.appContentView(c)),
                ("Sources/\(c.module)Widget/Widget.swift", Self.widgetSource(c)),
                ("\(c.module)Widget-Info.plist", Self.widgetInfoPlist),
            ]
        }
        return files
    }

    // MARK: - Shared files

    private static func commonFiles(_ c: Context, template: ProjectTemplate) -> [(String, String)] {
        [
            ("Package.swift", packageManifest(c, withWidget: template == .widget)),
            ("compote.yml", config(c, withWidget: template == .widget)),
            (".gitignore", gitignore),
            (".editorconfig", editorconfig),
            (".vscode/extensions.json", vscodeExtensions),
            ("README.md", readme(c, template: template)),
        ]
    }

    private static func packageManifest(_ c: Context, withWidget: Bool) -> String {
        let widgetProduct = withWidget ? """

                .library(name: "\(c.module)Widget", targets: ["\(c.module)Widget"]),
        """ : ""
        let widgetTarget = withWidget ? """

                .target(name: "\(c.module)Widget"),
        """ : ""
        return """
        // swift-tools-version: 6.0

        import PackageDescription

        let package = Package(
            name: "\(c.name)",
            platforms: [
                .iOS(.v17),
                .macOS(.v14),
            ],
            products: [
                // The app. compote builds the library product named in compote.yml.
                .library(name: "\(c.module)", targets: ["\(c.module)"]),\(widgetProduct)
            ],
            targets: [
                .target(name: "\(c.module)"),\(widgetTarget)
            ]
        )
        """
    }

    private static func config(_ c: Context, withWidget: Bool) -> String {
        var config = """
        version: 1
        bundleID: \(c.bundleID)
        product: \(c.module)
        displayName: \(c.name)
        """
        if withWidget {
            config += """

            extensions:
              - product: \(c.module)Widget
                infoPath: \(c.module)Widget-Info.plist
            """
        }
        config += """


        # Variants of the app, selected with `compote dev --env <name>`.
        # The app reads its values with AppEnvironment.value("API_URL").
        # environments:
        #   dev:
        #     bundleIDSuffix: .dev        # installs next to the main app
        #     displayName: \(c.name) Dev
        #     values:
        #       API_URL: https://dev.example.com
        #   prod:
        #     values:
        #       API_URL: https://api.example.com
        # defaultEnvironment: dev
        """
        return config
    }

    private static let gitignore = """
    .DS_Store
    /.build
    /Packages
    xcuserdata/
    DerivedData/
    .swiftpm/configuration/registries.json
    .swiftpm/xcode/package.xcworkspace/contents.xcworkspacedata
    .netrc

    # compote build output
    /compote
    """

    private static let editorconfig = """
    root = true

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
    indent_size = 2
    """

    private static let vscodeExtensions = """
    {
      "recommendations": ["swiftlang.swift-vscode"]
    }
    """

    private static func readme(_ c: Context, template: ProjectTemplate) -> String {
        let widgetNote = template == .widget ? """


        ## Widget

        The widget lives in `Sources/\(c.module)Widget`. After installing the app, add it
        from the Home Screen: touch and hold an empty area, tap **Edit › Add Widget**, then
        search for \(c.name).
        """ : ""
        return """
        # \(c.name)

        An iOS app built with [compote](https://github.com/haksolot/compote).

        ## Run

        Connect your iPhone with a USB cable, unlock it, then:

        ```bash
        compote dev          # build, sign and install on the iPhone
        compote logs         # stream the app's logs (Logger, os_log, NSLog)
        ```

        Run `compote doctor` if something doesn't work.

        ## Project layout

        - `Sources/\(c.module)/`: the app's code
        - `compote.yml`: app settings such as the bundle ID (`\(c.bundleID)`)
        - `Package.swift`: Swift package manifest\(widgetNote)
        """
    }

    // MARK: - App

    private static let appEnvironment = """
    import Foundation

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
    }
    """

    private static func appFile(_ c: Context) -> (String, String) {
        ("Sources/\(c.module)/\(c.module)App.swift", """
        import SwiftUI

        @main
        struct \(c.module)App: App {
            var body: some Scene {
                WindowGroup {
                    ContentView()
                }
            }
        }
        """)
    }

    private static func appContentView(_ c: Context) -> String {
        """
        import OSLog
        import SwiftUI

        // Messages logged here appear in `compote logs`. print() output does not.
        private let logger = Logger(subsystem: "\(c.bundleID)", category: "ui")

        struct ContentView: View {
            @State private var count = 0

            var body: some View {
                VStack(spacing: 24) {
                    Image(systemName: "swift")
                        .font(.system(size: 64))
                        .foregroundStyle(.tint)
                    Text("Hello, \(c.name)!")
                        .font(.title.bold())
                    Text("Tapped \\(count) times")
                        .font(.title3.monospacedDigit())
                        .contentTransition(.numericText())
                    Button("Tap me") {
                        withAnimation { count += 1 }
                        logger.notice("Tapped \\(count, privacy: .public) times")
                    }
                    .buttonStyle(.borderedProminent)
                }
                .padding()
                .onAppear { logger.notice("ContentView appeared") }
            }
        }
        """
    }

    // MARK: - Tabs

    private static func tabsContentView(_ c: Context) -> String {
        """
        import SwiftUI

        struct ContentView: View {
            var body: some View {
                TabView {
                    ItemsView()
                        .tabItem { Label("Items", systemImage: "list.bullet") }
                    SettingsView()
                        .tabItem { Label("Settings", systemImage: "gear") }
                }
            }
        }
        """
    }

    private static func tabsItemsView(_ c: Context) -> String {
        """
        import OSLog
        import SwiftUI

        // Messages logged here appear in `compote logs`. print() output does not.
        private let logger = Logger(subsystem: "\(c.bundleID)", category: "items")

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
                            items.append(Item(title: "Item \\(items.count + 1)"))
                            logger.notice("Added an item, now \\(items.count, privacy: .public)")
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
        }
        """
    }

    private static func tabsSettingsView(_ c: Context) -> String {
        """
        import SwiftUI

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
        }
        """
    }

    // MARK: - Widget

    private static func widgetSource(_ c: Context) -> String {
        """
        import SwiftUI
        import WidgetKit

        @main
        struct \(c.module)WidgetBundle: WidgetBundle {
            var body: some Widget {
                \(c.module)Widget()
            }
        }

        struct \(c.module)Widget: Widget {
            var body: some WidgetConfiguration {
                StaticConfiguration(kind: "\(c.module)Widget", provider: Provider()) { entry in
                    VStack(spacing: 4) {
                        Text("\(c.name)")
                            .font(.headline)
                        Text(entry.date, style: .time)
                            .font(.title2.monospacedDigit())
                    }
                    .containerBackground(.fill.tertiary, for: .widget)
                }
                .configurationDisplayName("\(c.name)")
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
        }
        """
    }

    private static let widgetInfoPlist = """
    <?xml version="1.0" encoding="UTF-8"?>
    <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
    <plist version="1.0">
    <dict>
        <key>NSExtension</key>
        <dict>
            <key>NSExtensionPointIdentifier</key>
            <string>com.apple.widgetkit-extension</string>
        </dict>
    </dict>
    </plist>
    """
}
