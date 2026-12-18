import XUtils
import Foundation
import XKit
import SwiftyMobileDevice
import ArgumentParser

struct UninstallCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "uninstall",
        abstract: "Uninstall an installed app",
        discussion: "The device must be plugged in with its cable."
    )

    @OptionGroup var device: ConnectionOptions.WithoutSearchMode

    @Argument(
        help: "The app to uninstall"
    ) var bundleID: String

    func run() async throws {
        let client = try await device.client(searchMode: .usb)
        let installProxy = try InstallationProxyClient(device: client.device, label: "compote-inst")
        do {
            try await installProxy.uninstall(
                bundleID: bundleID,
                progress: { _ in }
            )
        } catch {
            d.out.print("Failed: \(error)")
            return
        }
        d.out.print("Success!")
    }
}
