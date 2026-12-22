import Foundation
import Testing
@testable import XToolSupport

struct WifiTests {
    @Test func parsesWifiCommands() throws {
        let enable = try WifiEnableCommand.parse(["--udid", "00008030-001A2B3C4D5E802E"])
        #expect(enable.udid == "00008030-001A2B3C4D5E802E")
        _ = try WifiStatusCommand.parse([])
    }

    @Test func parsesWifiEnabledEvent() {
        let line = #"@compote {"event":"wifi-enabled","udid":"AAAA","record":"/c/devices/AAAA/remote-pairing.plist"}"#
        #expect(DeviceHelper.Event(line: line) == .wifiEnabled(udid: "AAAA", record: "/c/devices/AAAA/remote-pairing.plist"))
    }

    @Test func decodesWifiStatus() throws {
        let json = #"[{"udid":"AAAA","paired":true,"networkConnections":null},{"udid":"BBBB","paired":false,"networkConnections":true}]"#
        let statuses = try JSONDecoder().decode([DeviceHelper.WifiStatus].self, from: Data(json.utf8))
        #expect(statuses == [
            .init(udid: "AAAA", paired: true, networkConnections: nil),
            .init(udid: "BBBB", paired: false, networkConnections: true),
        ])
    }

    @Test func describesWifiStatus() {
        let lines = WifiStatusCommand.describe([
            .init(udid: "AAAA", paired: true, networkConnections: true),
            .init(udid: "BBBB", paired: true, networkConnections: nil),
            .init(udid: "CCCC", paired: false, networkConnections: false),
        ])
        #expect(lines == [
            "AAAA: paired for Wi-Fi (on USB)",
            "BBBB: paired for Wi-Fi",
            "CCCC: not paired for Wi-Fi (on USB; run compote wifi enable)",
        ])
        #expect(WifiStatusCommand.describe([]) == [
            "No device is paired for Wi-Fi. Plug one in and run compote wifi enable.",
        ])
    }

    @Test func pairedDeviceWithNetworkConnectionsOffIsFlagged() {
        let lines = WifiStatusCommand.describe([.init(udid: "AAAA", paired: true, networkConnections: false)])
        #expect(lines == ["AAAA: paired, but network connections are off (on USB; run compote wifi enable)"])
    }
}

struct HelperInstallTests {
    @Test func parsesInstallEvents() {
        #expect(DeviceHelper.Event(line: #"@compote {"event":"uploading"}"#) == .uploading)
        #expect(DeviceHelper.Event(line: #"@compote {"event":"install-progress","percent":90}"#) == .installProgress(percent: 90))
        #expect(DeviceHelper.Event(line: #"@compote {"event":"installed"}"#) == .installed)
    }

    @Test func buildsInstallArguments() {
        let ipa = URL(fileURLWithPath: "/tmp/Hello.ipa")
        #expect(DeviceHelper.arguments(udid: "AAAA", wifi: false, ["install", ipa.path]) == ["--udid", "AAAA", "install", "/tmp/Hello.ipa"])
        #expect(DeviceHelper.arguments(udid: "AAAA", wifi: true, ["name"]) == ["--udid", "AAAA", "--wifi", "name"])
    }

    @Test func mapsInstallEventsToStages() {
        #expect(HelperInstallTarget.stage(for: .uploading) == .init(name: "Uploading", progress: nil))
        #expect(HelperInstallTarget.stage(for: .installProgress(percent: 90)) == .init(name: "Installing", progress: 0.9))
        #expect(HelperInstallTarget.stage(for: .installed) == .init(name: "Installing", progress: 1))
        #expect(HelperInstallTarget.stage(for: .ddiMounted) == nil)
    }
}
