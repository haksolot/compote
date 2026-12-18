import Foundation
import Testing
@testable import XToolSupport

struct NewCommandTests {
    @Test(arguments: ["Hello", "my-app", "_Private", "App2"])
    func acceptsValidNames(name: String) throws {
        try NewCommand.validate(name: name)
    }

    @Test(arguments: ["", "2App", "my app", "café", "a.b"])
    func rejectsInvalidNames(name: String) {
        #expect(throws: (any Error).self) { try NewCommand.validate(name: name) }
    }

    @Test func derivesModuleName() {
        #expect(NewCommand.moduleName(for: "my-app") == "my_app")
    }

    @Test func validatesReverseDNS() {
        #expect(NewCommand.isValidReverseDNS("com.yourname"))
        #expect(NewCommand.isValidReverseDNS("dev.you.My-App2"))
        #expect(!NewCommand.isValidReverseDNS("yourname"))
        #expect(!NewCommand.isValidReverseDNS("com..you"))
        #expect(!NewCommand.isValidReverseDNS("com.you_name"))
        #expect(!NewCommand.isValidReverseDNS("com.café"))
    }

    @Test(arguments: ProjectTemplate.allCases)
    func templateProducesValidConfig(template: ProjectTemplate) async throws {
        let context = ProjectTemplate.Context(name: "my-app", module: "my_app", bundleID: "com.you.my-app")
        let files = template.files(context)

        let paths = files.map(\.path)
        #expect(Set(paths).count == paths.count, "duplicate paths")
        for required in ["Package.swift", "compote.yml", ".gitignore", "README.md", "Sources/my_app/my_appApp.swift"] {
            #expect(paths.contains(required))
        }
        for file in files {
            #expect(!file.contents.contains("\\(c."), "unexpanded template placeholder in \(file.path)")
        }

        let directory = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let config = try #require(files.first { $0.path == "compote.yml" })
        let configURL = directory.appending(path: "compote.yml")
        try config.contents.write(to: configURL, atomically: true, encoding: .utf8)
        let schema = try await PackSchema(url: configURL)
        #expect(schema.bundleID == "com.you.my-app")
        #expect(schema.product == "my_app")
        #expect((schema.extensions?.count ?? 0) == (template == .widget ? 1 : 0))
    }

    @Test func widgetTemplateDeclaresExtensionPoint() throws {
        let context = ProjectTemplate.Context(name: "Hello", module: "Hello", bundleID: "com.you.Hello")
        let plist = try #require(ProjectTemplate.widget.files(context).first { $0.path == "HelloWidget-Info.plist" })
        let parsed = try PropertyListSerialization.propertyList(from: Data(plist.contents.utf8), format: nil)
        let extensionInfo = (parsed as? [String: Any])?["NSExtension"] as? [String: Any]
        #expect(extensionInfo?["NSExtensionPointIdentifier"] as? String == "com.apple.widgetkit-extension")
    }

    private func temporaryDirectory() throws -> URL {
        let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
            .resolvingSymlinksInPath()
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        return directory
    }
}
