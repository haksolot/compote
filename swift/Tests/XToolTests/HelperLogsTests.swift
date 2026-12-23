import ConcurrencyExtras
import Dependencies
import Foundation
import Testing
import XUtils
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
        echo '[{"CFBundleIdentifier":"XTL-TEAMID1234.dev.haksolot.Hello","CFBundleExecutable":"Hello"},{"CFBundleIdentifier":"a.b"}]'
        """#)
        let apps = try await helper.apps(udid: "AAAA")
        #expect(apps.map(\.bundleID) == ["XTL-TEAMID1234.dev.haksolot.Hello", "a.b"])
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
    @Test(.enabled(if: FileManager.default.fileExists(atPath: "/proc/self")), .timeLimit(.minutes(1)))
    func cancellingTheReaderStopsTheHelper() async throws {
        let pidFile = FileManager.default.temporaryDirectory.appendingPathComponent("helper-\(UUID().uuidString).pid")
        let helper = try fakeHelper("""
        echo $$ > \(pidFile.path)
        while true; do echo 'Dec 18 22:58:53 iPhone a[1] <Notice>: tick'; sleep 0.05; done
        """)
        let (ticks, tick) = AsyncStream.makeStream(of: Void.self)
        let reader = Task {
            defer { tick.finish() }
            for try await _ in helper.syslog(udid: "AAAA") { tick.yield() }
        }
        // The helper prints its first line after it wrote its pid, however late it starts.
        let started: Void? = await ticks.first { true }
        reader.cancel()
        try #require(started != nil, "the helper printed nothing")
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
    @Test(.timeLimit(.minutes(1)))
    func cancellingLaunchStopsTheHelper() async throws {
        let helper = try fakeHelper(#"""
        echo '@compote {"event":"launched","pid":42}' >&2
        while true; do sleep 0.05; done
        """#)
        let (events, event) = AsyncStream.makeStream(of: DeviceHelper.Event.self)
        let launch = Task {
            defer { event.finish() }
            return try await helper.launch(udid: "AAAA", bundleID: "a.b", ddi: nil) { event.yield($0) }
        }
        // Cancel once the helper runs, however late it starts.
        let launched = await events.first { _ in true }
        let start = ContinuousClock.now
        launch.cancel()
        #expect(launched == .launched(pid: 42))
        _ = await launch.result
        #expect(ContinuousClock.now - start < .seconds(3))
    }

    @Test func targetPicksTheReachableDeviceAndItsTransport() async throws {
        let helper = try fakeHelper(#"""
        [ "$1" = devices ] && [ "$2" = --transport ] && [ "$3" = wifi ] || { echo "error: unexpected $*" >&2; exit 1; }
        echo '[{"udid":"AAAA","name":"iPhone","connection":"wifi","host":"192.168.1.18:49152"}]'
        """#)
        let device = try await ConnectionOptions.target(udid: nil, transport: .network, helper: helper)
        #expect(device == TargetDevice(udid: "AAAA", name: "iPhone", wifi: true))
        #expect(device.description == "iPhone (Wi-Fi, udid: AAAA)")
    }

    @Test func targetAtAHostAsksTheHelperThere() async throws {
        let helper = try fakeHelper(#"""
        [ "$*" = "--wifi --host 192.168.1.18 devices --transport wifi" ] || { echo "error: unexpected $*" >&2; exit 1; }
        echo '[{"udid":"AAAA","name":"iPhone","connection":"wifi","host":"192.168.1.18:49152"}]'
        """#)
        let device = try await ConnectionOptions.target(udid: nil, transport: .network, host: "192.168.1.18", helper: helper)
        #expect(device.wifi)
    }

    @Test func hostCantBeUsedWithUSB() {
        #expect(throws: (any Error).self) { try ConnectionOptions.parse(["--usb", "--host", "192.168.1.18"]) }
        #expect(throws: Never.self) { try ConnectionOptions.parse(["--host", "192.168.1.18"]) }
    }

    @Test func targetWaitsUntilTheWantedDeviceAppears() async throws {
        let counter = FileManager.default.temporaryDirectory.appendingPathComponent("calls-\(UUID().uuidString)")
        let helper = try fakeHelper("""
        [ "$3" = any ] || { echo "error: unexpected $*" >&2; exit 1; }
        echo x >> \(counter.path)
        if [ $(wc -l < \(counter.path)) -lt 3 ]; then
          echo '[{"udid":"OTHER","name":"iPad","connection":"usb"}]'
        else
          echo '[{"udid":"OTHER","name":"iPad","connection":"usb"},{"udid":"BBBB","name":"iPhone","connection":"usb"}]'
        fi
        """)
        let printed = LockIsolated("")
        let device = try await withDependencies {
            $0.out = CommandOutput { data, _, _ in printed.withValue { $0 += String(decoding: data, as: UTF8.self) } }
        } operation: {
            try await ConnectionOptions.target(udid: "BBBB", transport: .all, helper: helper, retryDelay: .milliseconds(10))
        }
        #expect(device == TargetDevice(udid: "BBBB", name: "iPhone", wifi: false))
        // Said once, not on every retry.
        #expect(printed.value == Transport.all.waitingMessage + "\n")
    }

    @Test func launchOverWifiPassesTheFlag() async throws {
        let helper = try fakeHelper(#"""
        [ "$1 $2 $3 $4 $5" = "--udid AAAA --wifi launch a.b" ] && [ "$6" = --detach ] || { echo "error: unexpected $*" >&2; exit 1; }
        echo '@compote {"event":"launched","pid":7}' >&2
        """#)
        let events = try await helper.launch(udid: "AAAA", bundleID: "a.b", ddi: nil, wifi: true, detach: true)
        #expect(events.count == 1)
    }

    @Test func crashesOverWifiPassTheFlag() async throws {
        let helper = try fakeHelper(#"""
        case "$*" in
          "--udid AAAA --wifi crashes --process Hello") echo '["Hello-2026-12-19-002744.ips"]' ;;
          "--udid AAAA --wifi pull-crash --out /tmp Hello-2026-12-19-002744.ips") echo /tmp/Hello-2026-12-19-002744.ips ;;
          *) echo "error: unexpected $*" >&2; exit 1 ;;
        esac
        """#)
        let names = try await helper.crashReports(udid: "AAAA", process: "Hello", wifi: true)
        #expect(names == ["Hello-2026-12-19-002744.ips"])
        let paths = try await helper.pullCrashReports(udid: "AAAA", names: names, to: URL(fileURLWithPath: "/tmp"), wifi: true)
        #expect(paths.map(\.path) == ["/tmp/Hello-2026-12-19-002744.ips"])
    }

    @Test func devicesListsTheTransport() {
        let devices = [
            DeviceHelper.ListedDevice(udid: "A", name: "iPhone", connection: "usb"),
            DeviceHelper.ListedDevice(udid: "B", name: "iPad", connection: "wifi", host: "192.168.1.18:49152"),
        ]
        #expect(DevicesCommand.describe(devices) == "iPhone [USB]: A\niPad [Wi-Fi 192.168.1.18:49152]: B")
        #expect(ConnectionOptions.matching(devices, udid: "B").map(\.name) == ["iPad"])
        #expect(ConnectionOptions.matching(devices, udid: nil).count == 2)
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
