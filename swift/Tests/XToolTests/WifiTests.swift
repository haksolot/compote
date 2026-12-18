import Foundation
import Testing
@testable import XToolSupport

struct WifiTests {
    @Test func parsesWifiCommands() throws {
        let enable = try WifiEnableCommand.parse(["--udid", "00008130-0010393A366A001C"])
        #expect(enable.udid == "00008130-0010393A366A001C")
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
