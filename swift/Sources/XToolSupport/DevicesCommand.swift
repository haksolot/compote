import XUtils
import Foundation
import XKit
import ArgumentParser

struct DevicesCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "devices",
        abstract: "List devices",
        discussion: """
        Lists the devices plugged in with a cable, and the devices paired for Wi-Fi \
        (with compote wifi enable) that answer on the local network.
        """
    )

    @Flag var transport: Transport = .all
    @Flag(
        inversion: .prefixedNo,
        help: "If no devices are found at first, wait until at least one is connected."
    ) var wait = true

    func run() async throws {
        let helper = try DeviceHelper.locate()
        var waiting = false
        while true {
            let devices = try await helper.devices(transport: transport.helperValue)
            if !devices.isEmpty || !wait {
                d.out.print(Self.describe(devices))
                return
            }
            if !waiting {
                waiting = true
                d.out.print(transport.waitingMessage)
            }
            try await Task.sleep(for: .seconds(1))
        }
    }

    static func describe(_ devices: [DeviceHelper.ListedDevice]) -> String {
        devices.map { device in
            let connection = device.wifi ? "Wi-Fi" + (device.host.map { " \($0)" } ?? "") : "USB"
            return "\(device.name) [\(connection)]: \(device.udid)"
        }.joined(separator: "\n")
    }
}
