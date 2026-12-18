import Foundation
import Testing
@testable import XToolSupport

struct EnvironmentTests {
    private func schema(_ yaml: String) async throws -> PackSchema {
        let url = FileManager.default.temporaryDirectory.appending(path: "\(UUID().uuidString).yml")
        defer { try? FileManager.default.removeItem(at: url) }
        try Data(yaml.utf8).write(to: url)
        return try await PackSchema(url: url)
    }

    private let config = """
    version: 1
    bundleID: com.you.Hello
    displayName: Hello
    info:
      NSCameraUsageDescription: Scan codes
      ITSAppUsesNonExemptEncryption: false
    environments:
      dev:
        bundleIDSuffix: .dev
        displayName: Hello Dev
        values:
          API_URL: https://dev.example.com
      prod:
        values:
          API_URL: https://api.example.com
    defaultEnvironment: prod
    """

    @Test func appliesSelectedEnvironment() async throws {
        let (resolved, name) = try await schema(config).resolvingEnvironment("dev")
        #expect(name == "dev")
        #expect(resolved.bundleID == "com.you.Hello.dev")
        #expect(resolved.displayName == "Hello Dev")
        #expect(resolved.info?["NSCameraUsageDescription"] == .string("Scan codes"))
        #expect(resolved.info?[PackSchema.environmentInfoKey] == .dictionary([
            "Name": .string("dev"),
            "Values": .dictionary(["API_URL": .string("https://dev.example.com")]),
        ]))
    }

    @Test func usesDefaultEnvironment() async throws {
        let (resolved, name) = try await schema(config).resolvingEnvironment(nil)
        #expect(name == "prod")
        #expect(resolved.bundleID == "com.you.Hello")
        #expect(resolved.displayName == "Hello")
    }

    @Test func noEnvironmentLeavesSchemaUnchanged() async throws {
        let plain = try await schema("version: 1\nbundleID: com.you.Hello\n")
        let (resolved, name) = try plain.resolvingEnvironment(nil)
        #expect(name == nil)
        #expect(resolved.info == nil)
    }

    @Test func rejectsUnknownEnvironment() async throws {
        await #expect(throws: (any Error).self) { try await schema(config).resolvingEnvironment("staging") }
        await #expect(throws: (any Error).self) {
            try await schema("version: 1\nbundleID: com.you.Hello\n").resolvingEnvironment("dev")
        }
    }

    @Test func rejectsInvalidDefaultEnvironment() async {
        await #expect(throws: (any Error).self) {
            try await schema("version: 1\nbundleID: a.b\nenvironments:\n  dev: {}\ndefaultEnvironment: prod\n")
        }
    }

    @Test func decodesPlistValues() async throws {
        let decoded = try await schema(config)
        #expect(decoded.info?["ITSAppUsesNonExemptEncryption"] == .bool(false))
        let nested = try await schema("""
        version: 1
        bundleID: a.b
        info:
          UIBackgroundModes: [audio, fetch]
          Count: 3
          Ratio: 1.5
        """)
        #expect(nested.info?["UIBackgroundModes"] == .array([.string("audio"), .string("fetch")]))
        #expect(nested.info?["Count"] == .int(3))
        #expect(nested.info?["Ratio"] == .double(1.5))
    }

    @Test func extraInfoIncludesDisplayName() async throws {
        let (resolved, _) = try await schema(config).resolvingEnvironment("dev")
        let info = SwiftPMBuildDescriber.extraInfo(from: resolved)
        #expect(info["CFBundleDisplayName"] as? String == "Hello Dev")
        #expect(info["NSCameraUsageDescription"] as? String == "Scan codes")
    }
}
