import XUtils
import Foundation
import XKit
import SwiftyMobileDevice
import ArgumentParser

struct InstallCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "install",
        abstract: "Install an ipa file to your device"
    )

    @OptionGroup var connectionOptions: ConnectionOptions

    @Argument(
        help: "The path to a custom app/ipa to install"
    ) var path: String

    func run() async throws {
        let token = try AuthToken.saved()

        let device = try await connectionOptions.target()

        d.out.print("Installing to device: \(device.description)")

        let installDelegate = XToolInstallerDelegate()
        let installer = IntegratedInstaller(
            auth: token.authData(),
            delegate: installDelegate,
            target: HelperInstallTarget(helper: try DeviceHelper.locate(), wifi: device.wifi)
        )

        do {
            try await installer.install(
                app: URL(fileURLWithPath: path),
                udid: device.udid,
                lookupMode: .only(.usb), // unused: the helper reaches the device
                configureDevice: false,
            )
            d.out.print("\nSuccessfully installed!")
        } catch let error as CancellationError {
            throw error
        } catch {
            d.out.print("\nError: \(error)")
            throw ExitCode.failure
        }
    }
}
