import Foundation
import Testing
@testable import XToolSupport

/// Runs the first-run migration against a fake home directory.
struct XtoolConfigMigrationTests {
    private let home: URL
    private var xtool: URL { home.appending(path: ".config/xtool") }
    private var compote: URL { home.appending(path: ".config/compote") }

    init() throws {
        home = FileManager.default.temporaryDirectory.appending(path: "fake-home-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
    }

    private func write(_ text: String, to path: String, in base: URL) throws {
        let url = base.appending(path: path)
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(text.utf8).write(to: url)
    }

    private func read(_ path: String, in base: URL) -> String? {
        (try? Data(contentsOf: base.appending(path: path))).map { String(decoding: $0, as: UTF8.self) }
    }

    /// A login and an SDK, as xtool leaves them.
    private func makeXtoolConfig() throws {
        try write("token", to: "data/XTLAuthToken", in: xtool)
        try write("26.0", to: "darwin.xtoolsdk/darwin-sdk-version.txt", in: xtool)
        try write("lib", to: "darwin.xtoolsdk/lib/libfoo.so.1", in: xtool)
        try FileManager.default.createSymbolicLink(
            atPath: xtool.appending(path: "darwin.xtoolsdk/lib/libfoo.so").path,
            withDestinationPath: "libfoo.so.1"
        )
        try write("", to: "anisette-state.lock", in: xtool)
    }

    private func migrate(
        interactive: Bool,
        answer: Bool = true,
        environment: [String: String] = [:],
        asked: inout Int,
        messages: inout [String]
    ) throws -> XtoolConfigMigration.Outcome {
        var askedCount = asked
        var log = messages
        defer { asked = askedCount; messages = log }
        return try XtoolConfigMigration(home: home, environment: environment).run(
            interactive: interactive,
            ask: { _ in askedCount += 1; return answer },
            log: { log.append($0) }
        )
    }

    @Test func nonInteractiveReusesLoginAndSDKWithAMessage() throws {
        try makeXtoolConfig()
        var asked = 0, messages: [String] = []
        let outcome = try migrate(interactive: false, asked: &asked, messages: &messages)

        #expect(outcome == .migrated)
        #expect(asked == 0)
        #expect(read("data/XTLAuthToken", in: compote) == "token")
        #expect(read("darwin.xtoolsdk/darwin-sdk-version.txt", in: compote) == "26.0")
        #expect(read("darwin.xtoolsdk/lib/libfoo.so", in: compote) == "lib")
        #expect(messages.count == 1)
        #expect(messages.first?.contains(xtool.path) == true)
    }

    @Test func neverDeletesTheXtoolData() throws {
        try makeXtoolConfig()
        var asked = 0, messages: [String] = []
        _ = try migrate(interactive: false, asked: &asked, messages: &messages)

        // compote logging out or removing its SDK must not touch xtool's copy.
        try FileManager.default.removeItem(at: compote.appending(path: "data/XTLAuthToken"))
        try FileManager.default.removeItem(at: compote.appending(path: "darwin.xtoolsdk"))
        // nor must compote saving a new login (written atomically, like DirectoryStorage does).
        try FileManager.default.createDirectory(at: compote.appending(path: "data"), withIntermediateDirectories: true)
        try Data("new".utf8).write(to: compote.appending(path: "data/XTLAuthToken"), options: .atomic)

        #expect(read("data/XTLAuthToken", in: xtool) == "token")
        #expect(read("darwin.xtoolsdk/darwin-sdk-version.txt", in: xtool) == "26.0")
        #expect(read("darwin.xtoolsdk/lib/libfoo.so", in: xtool) == "lib")
        #expect(read("anisette-state.lock", in: xtool) == "")
    }

    @Test func interactiveAsksOnceAndMigratesOnYes() throws {
        try makeXtoolConfig()
        var asked = 0, messages: [String] = []
        #expect(try migrate(interactive: true, answer: true, asked: &asked, messages: &messages) == .migrated)
        #expect(try migrate(interactive: true, answer: true, asked: &asked, messages: &messages) == .notNeeded)
        #expect(asked == 1)
        #expect(read("data/XTLAuthToken", in: compote) == "token")
    }

    @Test func interactiveNoIsRememberedAndKeepsXtool() throws {
        try makeXtoolConfig()
        var asked = 0, messages: [String] = []
        #expect(try migrate(interactive: true, answer: false, asked: &asked, messages: &messages) == .declined)
        #expect(try migrate(interactive: true, answer: false, asked: &asked, messages: &messages) == .notNeeded)
        #expect(asked == 1)
        #expect(read("data/XTLAuthToken", in: compote) == nil)
        #expect(read("data/XTLAuthToken", in: xtool) == "token")
    }

    @Test func doesNothingWhenCompoteConfigExists() throws {
        try makeXtoolConfig()
        try write("mine", to: "data/XTLAuthToken", in: compote)
        var asked = 0, messages: [String] = []
        #expect(try migrate(interactive: false, asked: &asked, messages: &messages) == .notNeeded)
        #expect(read("data/XTLAuthToken", in: compote) == "mine")
        #expect(messages.isEmpty)
    }

    @Test func doesNothingWithoutXtoolConfig() throws {
        var asked = 0, messages: [String] = []
        #expect(try migrate(interactive: true, asked: &asked, messages: &messages) == .notNeeded)
        #expect(asked == 0)
        #expect(!FileManager.default.fileExists(atPath: compote.path))
    }

    @Test func honoursXDGConfigHome() throws {
        let xdg = home.appending(path: "xdg")
        try write("token", to: "xtool/data/XTLAuthToken", in: xdg)
        var asked = 0, messages: [String] = []
        let outcome = try migrate(
            interactive: false, environment: ["XDG_CONFIG_HOME": xdg.path], asked: &asked, messages: &messages
        )
        #expect(outcome == .migrated)
        #expect(read("compote/data/XTLAuthToken", in: xdg) == "token")
    }
}
