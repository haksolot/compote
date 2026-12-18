import ArgumentParser
import Foundation
import XCLIUtils
import XKit
import XUtils

struct LaunchCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "launch",
        abstract: "Launch an installed app",
        discussion: """
        Launches the app and returns. With --console, follows its output, log messages \
        and crash report until it exits, like `compote dev`.

        The first launch downloads Apple's developer disk image (17 MB) and mounts it \
        on the device. The device must be unlocked.
        """
    )

    @OptionGroup var connectionOptions: ConnectionOptions

    @Argument(help: "Bundle ID or executable name of the app")
    var app: String

    @Flag(help: "Follow the app's output, logs and crash report until it exits")
    var console = false

    @Argument(
        parsing: .postTerminator,
        help: .init("Arguments to pass to the app, after --", valueName: "arg")
    ) var args: [String] = []

    func run() async throws {
        let device = try await connectionOptions.target()
        let helper = try DeviceHelper.locate()
        let app = try await InstalledApps.app(matching: self.app, udid: device.udid, helper: helper, wifi: device.wifi)

        if console {
            try await AppRunner(
                device: device,
                bundleID: app.bundleID,
                crashDirectory: URL(fileURLWithPath: "."),
                arguments: args
            ).run()
            return
        }

        let ddi = try await DeveloperDiskImage.ensure()
        let events = try await helper.launch(udid: device.udid, bundleID: app.bundleID, ddi: ddi, wifi: device.wifi, detach: true, arguments: args)
        for case .launched(let pid) in events {
            d.out.print("Launched \(app.executable ?? app.bundleID) (pid \(pid)).")
        }
    }
}
