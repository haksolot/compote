import ArgumentParser
import ConcurrencyExtras
import Foundation
import XCLIUtils
import XKit
import XUtils

struct LogsCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "logs",
        abstract: "Stream an app's logs from a device",
        discussion: """
        Streams the device's system log, keeping only the lines of the chosen app. \
        Without an argument, the app is taken from compote.yml in the current \
        directory.

        Messages written with Logger, os_log or NSLog appear here. Swift's print() \
        writes to the app's standard output, which iOS doesn't log. Messages that \
        system frameworks log inside the app are hidden unless you pass --frameworks.

        Press Ctrl-C to stop.
        """
    )

    @OptionGroup var connectionOptions: ConnectionOptions

    @Argument(help: "Bundle ID or executable name of the app. Defaults to the app in compote.yml.")
    var app: String?

    @Flag(help: "Show the logs of every process instead of a single app.")
    var allProcesses = false

    @Option(help: "Only show lines containing this text (case-insensitive).")
    var match: String?

    @Option(name: .customLong("env"), help: "Environment from compote.yml whose app to follow.")
    var environment: String?

    @Flag(help: "Also show messages logged by system frameworks inside the app, such as UIKit.")
    var frameworks = false

    func run() async throws {
        let target = try await allProcesses ? nil : resolveTarget()
        let device = try await connectionOptions.target()

        let helper = try DeviceHelper.locate()
        let processName: String?
        if let target {
            processName = try await InstalledApps.executableName(matching: target, udid: device.udid, helper: helper, wifi: device.wifi)
            d.out.print("Streaming logs of \(processName!) on \(device.name). Press Ctrl-C to stop.", stream: .stderr)
        } else {
            processName = nil
            d.out.print("Streaming all logs of \(device.name). Press Ctrl-C to stop.", stream: .stderr)
        }

        var filter = SyslogFilter(processName: processName, match: match, includeFrameworks: frameworks || processName == nil)
        let formatter = SyslogFormatter(style: .current)
        for try await line in helper.syslog(udid: device.udid, wifi: device.wifi) {
            guard let entry = filter.accept(line) else { continue }
            d.out.print(formatter.format(entry))
        }
    }

    private func resolveTarget() async throws -> String {
        try await ProjectApp.resolve(app, environment: environment, command: "logs")
    }
}

/// The app a command acts on: the one given, or the one in compote.yml.
enum ProjectApp {
    static func resolve(_ app: String?, environment: String?, command: String) async throws -> String {
        if let app { return app }
        let configURL = ["compote.yml", "xtool.yml"]
            .map { URL(fileURLWithPath: $0) }
            .first { FileManager.default.fileExists(atPath: $0.path) }
        guard let configURL else {
            throw Console.Error(
                "No app given and no compote.yml here. Pass a bundle ID: `compote \(command) com.you.App`."
            )
        }
        let schema = try await PackSchema(url: configURL).resolvingEnvironment(environment).schema
        switch schema.idSpecifier {
        case .bundleID(let bundleID):
            return bundleID
        case .orgID, nil:
            throw Console.Error("compote.yml has no bundleID. Pass the app's bundle ID: `compote \(command) com.you.App`.")
        }
    }
}

// MARK: - Installed apps

enum InstalledApps {
    struct App: Decodable, Sendable {
        var bundleID: String
        var executable: String?

        enum CodingKeys: String, CodingKey {
            case bundleID = "CFBundleIdentifier"
            case executable = "CFBundleExecutable"
        }
    }

    /// Prefix compote adds to bundle IDs when registering them (`ProvisioningIdentifiers.idPrefix` in XKit).
    static let signingPrefix = "XTL-"

    /// Matches a bundle ID exactly, a bundle ID with compote's `XTL-<team>.` prefix, or an executable name.
    static func find(_ query: String, in apps: [App]) -> App? {
        apps.first { $0.bundleID == query }
            ?? apps.first { $0.bundleID.hasPrefix(signingPrefix) && $0.bundleID.hasSuffix(".\(query)") }
            ?? apps.first { $0.executable == query }
    }

    static func executableName(matching query: String, udid: String, helper: DeviceHelper, wifi: Bool = false) async throws -> String {
        let app = try await app(matching: query, udid: udid, helper: helper, wifi: wifi)
        guard let executable = app.executable else {
            throw Console.Error("\(app.bundleID) has no executable.")
        }
        return executable
    }

    static func app(matching query: String, udid: String, helper: DeviceHelper, wifi: Bool = false) async throws -> App {
        try select(query, from: try await helper.apps(udid: udid, wifi: wifi))
    }

    /// The app matching `query`, or an error listing the installed apps.
    static func select(_ query: String, from apps: [App]) throws -> App {
        guard let app = find(query, in: apps) else {
            let installed = apps.map(\.bundleID).sorted().map { "  \($0)" }.joined(separator: "\n")
            throw Console.Error("""
            No installed app matches '\(query)'. Installed apps:
            \(installed.isEmpty ? "  (none)" : installed)
            """)
        }
        return app
    }
}

// MARK: - Syslog lines

/// Splits the raw relay stream into lines. Messages are separated by newlines and NUL bytes.
struct SyslogLineSplitter {
    private var pending: [UInt8] = []

    mutating func feed(_ bytes: [UInt8]) -> [String] {
        var lines: [String] = []
        for byte in bytes {
            if byte == 0x0A || byte == 0x00 {
                if !pending.isEmpty {
                    lines.append(Self.decode(pending))
                    pending.removeAll(keepingCapacity: true)
                }
            } else {
                pending.append(byte)
            }
        }
        return lines
    }

    /// Undoes the vis(3)-style escaping of the relay: `\M-x` is `x | 0x80`, `\M^x` is `(x ^ 0x40) | 0x80`.
    static func decode(_ bytes: [UInt8]) -> String {
        var out: [UInt8] = []
        out.reserveCapacity(bytes.count)
        var i = 0
        while i < bytes.count {
            if bytes[i] == UInt8(ascii: "\\"), i + 3 < bytes.count, bytes[i + 1] == UInt8(ascii: "M") {
                switch bytes[i + 2] {
                case UInt8(ascii: "-"):
                    out.append(bytes[i + 3] | 0x80)
                    i += 4
                    continue
                case UInt8(ascii: "^"):
                    out.append((bytes[i + 3] ^ 0x40) | 0x80)
                    i += 4
                    continue
                default:
                    break
                }
            }
            out.append(bytes[i])
            i += 1
        }
        return String(decoding: out, as: UTF8.self)
    }
}

// MARK: - Parsing and filtering

struct SyslogEntry: Equatable {
    var time: String
    var process: String
    var subsystem: String?
    var pid: Int
    var level: String
    var message: String
}

enum SyslogParser {
    // "Dec 18 20:25:05 iPhone Hello(UIKitCore)[1234] <Notice>: message"
    nonisolated(unsafe) private static let pattern =
        /^(?<time>[A-Z][a-z]{2} [ \d]\d \d{2}:\d{2}:\d{2}) \S+ (?<process>[^\[\(]+?)(?:\((?<subsystem>[^)]*)\))?\[(?<pid>\d+)\] <(?<level>\w+)>: ?(?<message>.*)$/

    static func parse(_ line: String) -> SyslogEntry? {
        guard let match = line.wholeMatch(of: pattern), let pid = Int(match.pid) else { return nil }
        return SyslogEntry(
            time: String(match.time),
            process: String(match.process),
            subsystem: match.subsystem.map(String.init),
            pid: pid,
            level: String(match.level),
            message: String(match.message)
        )
    }
}

struct SyslogFilter {
    var processName: String?
    var match: String?
    /// Whether to keep messages that system frameworks log inside the process.
    var includeFrameworks: Bool
    /// Whether the last entry was kept, so that its continuation lines are kept too.
    private var keepingContinuation = false

    init(processName: String?, match: String?, includeFrameworks: Bool = true) {
        self.processName = processName
        self.match = match
        self.includeFrameworks = includeFrameworks
    }

    mutating func accept(_ line: String) -> SyslogEntry? {
        guard let entry = SyslogParser.parse(line) else {
            // A line without a header continues the previous message.
            guard keepingContinuation else { return nil }
            return SyslogEntry(time: "", process: "", pid: 0, level: "", message: line)
        }
        var keep = processName.map { entry.process == $0 } ?? true
        if keep, !includeFrameworks, let image = entry.subsystem, image != entry.process {
            // Logged by a library loaded in the process (UIKitCore, CoreFoundation, …), not the app's code.
            keep = false
        }
        if keep, let match {
            keep = entry.message.localizedCaseInsensitiveContains(match)
        }
        keepingContinuation = keep
        return keep ? entry : nil
    }
}

struct SyslogFormatter {
    var style: TerminalStyle

    func format(_ entry: SyslogEntry) -> String {
        if entry.pid == 0 && entry.process.isEmpty {
            return "    \(entry.message)"
        }
        let time = entry.time.split(separator: " ").last.map(String.init) ?? entry.time
        let source = entry.subsystem.map { "\(entry.process)(\($0))" } ?? entry.process
        let level: String
        switch entry.level {
        case "Error": level = style.red("error")
        case "Fault": level = style.red("fault")
        case "Warning": level = style.yellow("warning")
        case "Debug": level = style.dim("debug")
        case "Info": level = style.dim("info")
        default: level = entry.level.lowercased()
        }
        return "\(style.dim(time)) \(style.dim("\(source)[\(entry.pid)]")) \(level) \(entry.message)"
    }
}
