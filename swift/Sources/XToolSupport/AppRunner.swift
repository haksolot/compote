import ArgumentParser
import ConcurrencyExtras
import Foundation
import XCLIUtils
import XKit
import XUtils

/// Launches an installed app with its console attached, like Xcode's Run: the app's
/// standard output and error, its log messages, and its crash report if it crashes.
struct AppRunner {
    var client: ClientDevice
    var bundleID: String
    /// Where to save crash reports.
    var crashDirectory: URL
    var arguments: [String] = []
    var showFrameworkLogs = false

    func run() async throws {
        let helper = try DeviceHelper.locate()
        let ddi = try await DeveloperDiskImage.ensure()
        let processName = try await InstalledApps.executableName(matching: bundleID, udid: client.udid, helper: helper)

        // Reports already on the device, so that only a new one is shown afterwards.
        let previousReports = Set((try? await helper.crashReports(udid: client.udid, process: processName)) ?? [])

        d.out.print("Launching \(processName). Press Ctrl-C to stop following it; the app keeps running.", stream: .stderr)
        let logs = Task {
            try await streamLogs(helper: helper, processName: processName)
        }
        defer { logs.cancel() }

        let events = try await helper.launch(
            udid: client.udid,
            bundleID: bundleID,
            ddi: ddi,
            arguments: arguments
        )
        logs.cancel()
        guard events.contains(where: { if case .exited = $0 { true } else { false } }) else { return }

        d.out.print("\(processName) exited.", stream: .stderr)
        if let report = try await newCrashReport(helper: helper, processName: processName, excluding: previousReports) {
            d.out.print("")
            d.out.print(report.summary)
            d.out.print("")
            d.out.print("Full report: \(report.path.path)", stream: .stderr)
            throw ExitCode.failure
        }
    }

    private func streamLogs(helper: DeviceHelper, processName: String) async throws {
        var filter = SyslogFilter(processName: processName, match: nil, includeFrameworks: showFrameworkLogs)
        let formatter = SyslogFormatter(style: .current)
        for try await line in helper.syslog(udid: client.udid) {
            try Task.checkCancellation()
            guard let entry = filter.accept(line) else { continue }
            d.out.print(formatter.format(entry))
        }
    }

    /// iOS writes the report a moment after the process dies: wait a few seconds for it.
    private func newCrashReport(
        helper: DeviceHelper,
        processName: String,
        excluding previous: Set<String>
    ) async throws -> (summary: String, path: URL)? {
        for attempt in 0..<6 {
            if attempt > 0 { try await Task.sleep(for: .seconds(1)) }
            let reports = try await helper.crashReports(udid: client.udid, process: processName)
            guard let name = reports.first(where: { !previous.contains($0) }) else { continue }
            let paths = try await helper.pullCrashReports(udid: client.udid, names: [name], to: crashDirectory)
            guard let path = paths.first else { return nil }
            let contents = try String(contentsOf: path, encoding: .utf8)
            let summary = (try? CrashReport(contents: contents).summary(appImage: processName))
                ?? "\(processName) crashed."
            return (summary, path)
        }
        return nil
    }
}
