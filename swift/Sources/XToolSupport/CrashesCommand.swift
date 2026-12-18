import ArgumentParser
import Foundation
import XCLIUtils
import XKit
import XUtils

struct CrashesCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "crashes",
        abstract: "Show an app's crash reports from a device",
        discussion: """
        Lists the app's crash reports, newest first, and shows the latest one: what \
        happened and the crashed thread's backtrace. Without an argument, the app is \
        taken from compote.yml in the current directory.

        Reports are copied to the current directory, or the folder given with --out.
        """
    )

    @OptionGroup var connectionOptions: ConnectionOptions

    @Argument(help: "Bundle ID or executable name of the app. Defaults to the app in compote.yml.")
    var app: String?

    @Option(name: .customLong("env"), help: "Environment from compote.yml whose app to use.")
    var environment: String?

    @Option(help: "Number of reports to list.")
    var limit = 10

    @Option(help: "Folder to copy the latest report to.")
    var out: String = "."

    func run() async throws {
        let target = try await ProjectApp.resolve(app, environment: environment, command: "crashes")
        let device = try await connectionOptions.target()
        let helper = try DeviceHelper.locate()
        let processName = try await InstalledApps.executableName(matching: target, udid: device.udid, helper: helper, wifi: device.wifi)

        let reports = try await helper.crashReports(udid: device.udid, process: processName, wifi: device.wifi)
        guard let latest = reports.first else {
            d.out.print("No crash reports for \(processName) on \(device.name).")
            return
        }
        d.out.print("Crash reports for \(processName), newest first:")
        for name in reports.prefix(limit) {
            d.out.print("  \(name)")
        }
        if reports.count > limit {
            d.out.print("  … \(reports.count - limit) more")
        }

        let paths = try await helper.pullCrashReports(
            udid: device.udid,
            names: [latest],
            to: URL(fileURLWithPath: out),
            wifi: device.wifi
        )
        guard let path = paths.first else { return }
        let contents = try String(contentsOf: path, encoding: .utf8)
        d.out.print("")
        if let report = try? CrashReport(contents: contents) {
            d.out.print(report.summary(appImage: processName))
            d.out.print("")
        }
        d.out.print("Full report: \(path.path)")
    }
}
