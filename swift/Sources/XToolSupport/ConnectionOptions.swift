import XUtils
import XCLIUtils
import Foundation
import XKit
import ArgumentParser
import SwiftyMobileDevice

/// The device a command runs on, and how compote reaches it.
struct TargetDevice: Equatable, Sendable {
    var udid: String
    var name: String
    /// Through the Remote Pairing tunnel over the network, rather than USB.
    var wifi: Bool

    var description: String {
        "\(name) (\(wifi ? "Wi-Fi" : "USB"), udid: \(udid))"
    }
}

/// Which connections to look for a device on.
enum Transport: String, EnumerableFlag, Sendable {
    case usb
    case network
    case all

    static func help(for value: Transport) -> ArgumentHelp? {
        switch value {
        case .usb: "Only use a device plugged in with a cable."
        case .network: "Only use a device over Wi-Fi (paired with compote wifi enable)."
        case .all: "Use a device on USB, else a device paired for Wi-Fi on the same network."
        }
    }

    /// The value of compote-device's `devices --transport`.
    var helperValue: String {
        switch self {
        case .usb: "usb"
        case .network: "wifi"
        case .all: "any"
        }
    }

    /// What to tell the user while no device is found.
    var waitingMessage: String {
        switch self {
        case .usb: "Waiting for a device to be plugged in..."
        case .network: "Waiting for a device paired for Wi-Fi to appear on the network (unlock it, and check it is on the same Wi-Fi)..."
        case .all: "Waiting for a device: plug one in, or unlock one paired for Wi-Fi on the same network..."
        }
    }
}

struct ConnectionOptions: ParsableArguments {
    struct WithoutSearchMode: ParsableArguments {
        @Option(name: .shortAndLong) var udid: String?
    }

    @OptionGroup var base: WithoutSearchMode
    @Flag var transport: Transport = .all
    @Option(help: .init(
        "Reach the device over Wi-Fi at this address, e.g. 192.168.1.18 or 192.168.1.18:49152, instead of looking for it with mDNS. It is remembered for the next commands.",
        valueName: "address"
    ))
    var host: String?

    func validate() throws {
        if host != nil, transport == .usb {
            throw ValidationError("--host is for Wi-Fi; it can't be used with --usb")
        }
    }

    /// The device to use, over USB or Wi-Fi. Waits until one is reachable.
    func target() async throws -> TargetDevice {
        try await Self.target(udid: base.udid, transport: host == nil ? transport : .network, host: host, helper: try DeviceHelper.locate())
    }

    static func target(
        udid: String?,
        transport: Transport,
        host: String? = nil,
        helper: DeviceHelper,
        retryDelay: Duration = .seconds(1)
    ) async throws -> TargetDevice {
        var waiting = false
        while true {
            let listed = try await helper.devices(transport: transport.helperValue, host: host)
            let devices = Self.matching(listed, udid: udid)
            if !devices.isEmpty {
                let device = try await Console.choose(
                    from: devices,
                    onNoElement: { throw Console.Error("Device not found") },
                    multiPrompt: "Choose device",
                    formatter: { "\($0.name) (\($0.wifi ? "Wi-Fi" : "USB"), udid: \($0.udid))" }
                )
                return TargetDevice(udid: device.udid, name: device.name, wifi: device.wifi)
            }
            if !waiting {
                d.out.print(transport.waitingMessage)
                waiting = true
            }
            try await Task.sleep(for: retryDelay)
        }
    }

    /// The devices `udid` designates: all of them without one.
    static func matching(_ devices: [DeviceHelper.ListedDevice], udid: String?) -> [DeviceHelper.ListedDevice] {
        guard let udid else { return devices }
        return devices.filter { $0.udid == udid }
    }
}

extension ConnectionOptions.WithoutSearchMode {
    /// The device through usbmuxd and libimobiledevice, for commands not yet moved to compote-device.
    func client(searchMode search: ClientDevice.SearchMode) async throws -> ClientDevice {
        d.out.print("Waiting for device to be connected...")

        let stream = try await ClientDevice.search(mode: search)
        for await devices in stream {
            guard !devices.isEmpty else { continue }
            if let udid {
                guard let device = devices.first(where: { $0.udid == udid }) else {
                    continue
                }
                return device
            } else {
                return try await Console.choose(
                    from: devices,
                    onNoElement: { throw Console.Error("Device not found") },
                    multiPrompt: "Choose device",
                    formatter: { "\($0.deviceName) (\($0.connectionType), udid: \($0.udid))" }
                )
            }
        }

        throw CancellationError()
    }
}
