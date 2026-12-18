import Foundation
import Testing
@testable import XToolSupport

/// Runs DeviceHelper against a fake compote-device: a shell script that prints fixtures.
struct HelperLogsTests {
    private func fakeHelper(_ body: String) throws -> DeviceHelper {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("fake-helper-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let script = dir.appendingPathComponent("compote-device")
        try "#!/bin/sh\n\(body)\n".write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        return DeviceHelper(executable: script)
    }

    @Test func listsInstalledApps() async throws {
        let helper = try fakeHelper(#"""
        [ "$3" = apps ] || { echo "error: unexpected $*" >&2; exit 1; }
        echo '[{"CFBundleIdentifier":"XTL-3F3S2CJARV.dev.haksolot.Hello","CFBundleExecutable":"Hello"},{"CFBundleIdentifier":"a.b"}]'
        """#)
        let apps = try await helper.apps(udid: "AAAA")
        #expect(apps.map(\.bundleID) == ["XTL-3F3S2CJARV.dev.haksolot.Hello", "a.b"])
        #expect(InstalledApps.find("dev.haksolot.Hello", in: apps)?.executable == "Hello")
    }

    @Test func passesWifiToTheHelper() async throws {
        let helper = try fakeHelper(#"""
        [ "$3" = --wifi ] && [ "$4" = apps ] || { echo "error: unexpected $*" >&2; exit 1; }
        echo '[]'
        """#)
        #expect(try await helper.apps(udid: "AAAA", wifi: true).isEmpty)
    }

    @Test func streamsDecodedSyslogLines() async throws {
        // A record split across writes, a vis-escaped é (\M-C\M-)), and a NUL separator.
        let helper = try fakeHelper(#"""
        printf 'Dec 18 22:58:53 iPhone Hello(Hello)[42] <Notice>: caf\\M-C\\M-)\n'
        printf 'Dec 18 22:58:54 iPhone Hello(Hello)[42] <Notice>: sec'
        sleep 0.2
        printf 'ond\n'
        """#)
        var lines: [String] = []
        for try await line in helper.syslog(udid: "AAAA") { lines.append(line) }
        #expect(lines == [
            "Dec 18 22:58:53 iPhone Hello(Hello)[42] <Notice>: café",
            "Dec 18 22:58:54 iPhone Hello(Hello)[42] <Notice>: second",
        ])
    }

    @Test func syslogFailureEndsTheStreamWithTheHelperError() async throws {
        let helper = try fakeHelper(#"echo "error: the device stopped sending logs" >&2; exit 1"#)
        await #expect(throws: (any Error).self) {
            for try await _ in helper.syslog(udid: "AAAA") {}
        }
    }

    /// AppRunner and compote logs stop following logs by cancelling the task that reads them.
    /// The fake helper inherits compote's blocked SIGTERM, so this also covers the SIGKILL fallback.
    @Test(.enabled(if: FileManager.default.fileExists(atPath: "/proc/self")))
    func cancellingTheReaderStopsTheHelper() async throws {
        let pidFile = FileManager.default.temporaryDirectory.appendingPathComponent("helper-\(UUID().uuidString).pid")
        let helper = try fakeHelper("""
        echo $$ > \(pidFile.path)
        while true; do echo 'Dec 18 22:58:53 iPhone a[1] <Notice>: tick'; sleep 0.05; done
        """)
        let reader = Task {
            for try await _ in helper.syslog(udid: "AAAA") {}
        }
        try await Task.sleep(for: .milliseconds(200))
        reader.cancel()
        let pid = try String(contentsOf: pidFile, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
        var alive = true
        for _ in 0..<40 {
            alive = FileManager.default.fileExists(atPath: "/proc/\(pid)")
                && !((try? String(contentsOfFile: "/proc/\(pid)/stat", encoding: .utf8))?.contains(") Z ") ?? true)
            if !alive { break }
            try await Task.sleep(for: .milliseconds(50))
        }
        #expect(!alive, "helper \(pid) still running")
    }

    /// Ctrl-C cancels compote dev while it follows the app: the launch helper must stop too.
    @Test func cancellingLaunchStopsTheHelper() async throws {
        let helper = try fakeHelper(#"""
        echo '@compote {"event":"launched","pid":42}' >&2
        while true; do sleep 0.05; done
        """#)
        let launch = Task { try await helper.launch(udid: "AAAA", bundleID: "a.b", ddi: nil) }
        try await Task.sleep(for: .milliseconds(300))
        let start = ContinuousClock.now
        launch.cancel()
        _ = await launch.result
        #expect(ContinuousClock.now - start < .seconds(3))
    }

    @Test func selectListsInstalledAppsWhenNothingMatches() throws {
        let apps = [InstalledApps.App(bundleID: "b.two", executable: "Two"), InstalledApps.App(bundleID: "a.one", executable: "One")]
        #expect(try InstalledApps.select("Two", from: apps).bundleID == "b.two")
        do {
            _ = try InstalledApps.select("Missing", from: apps)
            Issue.record("expected an error")
        } catch {
            #expect("\(error)".contains("No installed app matches 'Missing'. Installed apps:\n  a.one\n  b.two"))
        }
    }
}
