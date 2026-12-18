import ArgumentParser
import Foundation
import XUtils

struct WifiCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "wifi",
        abstract: "Pair devices for Wi-Fi",
        discussion: """
        Pairing is done once per device, with its USB cable plugged in. compote's commands \
        don't use Wi-Fi yet: this prepares the device for it.
        """,
        subcommands: [WifiEnableCommand.self, WifiStatusCommand.self]
    )
}

struct WifiEnableCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "enable",
        abstract: "Pair a device on USB for Wi-Fi",
        discussion: """
        Allows network connections on the device and saves a Remote Pairing record, readable \
        only by you, in compote's config directory. Running it again is harmless.
        """
    )

    @Option(name: .shortAndLong, help: "UDID of the device. Defaults to the only device on USB.")
    var udid: String?

    func run() async throws {
        let helper = try DeviceHelper.locate()
        let events = try await helper.wifiEnable(udid: udid, configDirectory: d.persistentDirectory)
        for case let .wifiEnabled(udid, record) in events {
            d.out.print("\(udid) is paired for Wi-Fi.\nRecord: \(record)")
        }
    }
}

struct WifiStatusCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "status",
        abstract: "Show which devices are paired for Wi-Fi"
    )

    func run() async throws {
        let helper = try DeviceHelper.locate()
        let statuses = try await helper.wifiStatus(configDirectory: d.persistentDirectory)
        d.out.print(Self.describe(statuses).joined(separator: "\n"))
    }

    static func describe(_ statuses: [DeviceHelper.WifiStatus]) -> [String] {
        guard !statuses.isEmpty else {
            return ["No device is paired for Wi-Fi. Plug one in and run compote wifi enable."]
        }
        return statuses.map { status in
            let onUSB = status.networkConnections != nil
            switch (status.paired, status.networkConnections) {
            case (true, false?):
                return "\(status.udid): paired, but network connections are off (on USB; run compote wifi enable)"
            case (true, _):
                return "\(status.udid): paired for Wi-Fi" + (onUSB ? " (on USB)" : "")
            case (false, _):
                return "\(status.udid): not paired for Wi-Fi (on USB; run compote wifi enable)"
            }
        }
    }
}
