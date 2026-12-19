#if os(Linux)
import Foundation
import Testing
@testable import XToolSupport

struct ActoolToolTests {
    @Test func isRegisteredAndAnswersVersion() async throws {
        let tools = EmulatedTools.liveValue
        let result = try await tools.execute(
            commandLine: ["/sdk/usr/bin/actool", "--version", "--output-format", "xml1"],
            workingDirectory: nil,
            environment: [:]
        )
        guard case .result(.exit(0), let stdout, _) = result else {
            Issue.record("unexpected result \(result)")
            return
        }
        let plist = try #require(
            try PropertyListSerialization.propertyList(from: stdout, format: nil) as? [String: Any]
        )
        #expect(plist["com.apple.actool.version"] != nil)
    }

    @Test func compilesColorSetIntoAssetsCar() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("actool-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let color = root.appendingPathComponent("Assets.xcassets/Accent.colorset", isDirectory: true)
        try FileManager.default.createDirectory(at: color, withIntermediateDirectories: true)
        try Data(#"{"info":{"author":"xcode","version":1}}"#.utf8)
            .write(to: root.appendingPathComponent("Assets.xcassets/Contents.json"))
        try Data(#"""
        {"colors":[{"idiom":"universal","color":{"color-space":"srgb",
        "components":{"red":"0.1","green":"0.8","blue":"0.2","alpha":"1.0"}}}],
        "info":{"author":"xcode","version":1}}
        """#.utf8).write(to: color.appendingPathComponent("Contents.json"))

        let result = try await EmulatedTools.liveValue.execute(
            commandLine: [
                "actool", "--compile", "out", "--platform", "iphoneos",
                "--minimum-deployment-target", "17.0",
                "--output-partial-info-plist", "partial.plist", "Assets.xcassets",
            ],
            workingDirectory: root.path,
            environment: [:]
        )
        guard case .result(.exit(0), _, _) = result else {
            Issue.record("unexpected result \(result)")
            return
        }
        let car = try Data(contentsOf: root.appendingPathComponent("out/Assets.car"))
        #expect(car.starts(with: Data("BOMStore".utf8)))
        #expect(car.range(of: Data("Accent".utf8)) != nil)
    }
}
#endif
