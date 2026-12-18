import Foundation
import XCLIUtils

/// Runs `compote-device`, the Rust helper that talks to iOS 17+ CoreDevice services:
/// developer disk image, app launch with console, crash reports.
struct DeviceHelper: Sendable {
    let executable: URL

    static let name = "compote-device"

    /// Looks for the helper in `COMPOTE_DEVICE_HELPER`, next to this executable, then in `PATH`.
    static func locate(environment: [String: String] = ProcessInfo.processInfo.environment) throws -> DeviceHelper {
        var candidates: [URL] = []
        if let path = environment["COMPOTE_DEVICE_HELPER"], !path.isEmpty {
            candidates.append(URL(fileURLWithPath: path))
        }
        if let executable = Bundle.main.executableURL?.resolvingSymlinksInPath() {
            candidates.append(executable.deletingLastPathComponent().appendingPathComponent(name))
        }
        for directory in (environment["PATH"] ?? "").split(separator: ":") {
            candidates.append(URL(fileURLWithPath: String(directory)).appendingPathComponent(name))
        }
        guard let found = candidates.first(where: { FileManager.default.isExecutableFile(atPath: $0.path) }) else {
            throw Console.Error("""
            \(name) not found. It launches apps and reads crash reports. Reinstall compote with \
            ./scripts/install.sh, or set COMPOTE_DEVICE_HELPER to its path.
            """)
        }
        return DeviceHelper(executable: found)
    }

    enum Event: Equatable, Sendable {
        case launched(pid: Int)
        case exited(pid: Int)
        case detached(pid: Int)
        case ddiMounted
        case wifiEnabled(udid: String, record: String)
        case uploading
        case installProgress(percent: Int)
        case installed

        static let prefix = "@compote "

        /// Parses a `@compote {json}` line written by the helper on stderr.
        init?(line: String) {
            guard line.hasPrefix(Self.prefix),
                  let object = try? JSONSerialization.jsonObject(with: Data(line.dropFirst(Self.prefix.count).utf8)),
                  let json = object as? [String: Any],
                  let name = json["event"] as? String
            else { return nil }
            let pid = json["pid"] as? Int ?? 0
            switch name {
            case "launched": self = .launched(pid: pid)
            case "exited": self = .exited(pid: pid)
            case "detached": self = .detached(pid: pid)
            case "ddi-mounted": self = .ddiMounted
            case "uploading": self = .uploading
            case "install-progress": self = .installProgress(percent: json["percent"] as? Int ?? 0)
            case "installed": self = .installed
            case "wifi-enabled":
                guard let udid = json["udid"] as? String, let record = json["record"] as? String else { return nil }
                self = .wifiEnabled(udid: udid, record: record)
            default: return nil
            }
        }
    }

    /// Arguments that run `command` on the device `udid`, over Wi-Fi if `wifi` is set.
    static func arguments(udid: String, wifi: Bool, _ command: [String]) -> [String] {
        ["--udid", udid] + (wifi ? ["--wifi"] : []) + command
    }

    /// A device compote can reach, as `compote-device devices` lists it.
    struct ListedDevice: Decodable, Equatable, Sendable {
        var udid: String
        var name: String
        /// `usb` or `wifi`.
        var connection: String
        /// Over Wi-Fi, the address and port the device answered at.
        var host: String?

        var wifi: Bool { connection == "wifi" }
    }

    /// The devices on USB and the paired devices reachable over Wi-Fi, USB first.
    /// `transport` is `any`, `usb` or `wifi`. With `host`, only a paired device at that
    /// address is looked for, and the helper remembers it there for the next commands.
    func devices(transport: String, host: String? = nil) async throws -> [ListedDevice] {
        let arguments = host.map { ["--wifi", "--host", $0, "devices", "--transport", "wifi"] }
            ?? ["devices", "--transport", transport]
        let output = try await run(arguments, captureStdout: true).stdout
        return try JSONDecoder().decode([ListedDevice].self, from: output)
    }

    struct WifiStatus: Decodable, Equatable, Sendable {
        var udid: String
        var paired: Bool
        var networkConnections: Bool?
    }

    /// Launches the app. Its standard output and error go to ours; returns when the app
    /// exits, or right after launch when `detach` is set.
    @discardableResult
    func launch(
        udid: String,
        bundleID: String,
        ddi: URL?,
        wifi: Bool = false,
        detach: Bool = false,
        arguments: [String] = [],
        onEvent: @escaping @Sendable (Event) -> Void = { _ in }
    ) async throws -> [Event] {
        var args = Self.arguments(udid: udid, wifi: wifi, ["launch", bundleID])
        if let ddi { args += ["--ddi", ddi.path] }
        if detach { args.append("--detach") }
        if !arguments.isEmpty { args += ["--"] + arguments }
        return try await run(args, captureStdout: false, onEvent: onEvent).events
    }

    /// The device's name.
    func deviceName(udid: String, wifi: Bool = false) async throws -> String {
        let output = try await run(Self.arguments(udid: udid, wifi: wifi, ["name"]), captureStdout: true).stdout
        return String(decoding: output, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Installs a signed `.ipa` or `.app`, replacing the installed version.
    func install(
        udid: String,
        package: URL,
        wifi: Bool = false,
        onEvent: @escaping @Sendable (Event) -> Void = { _ in }
    ) async throws {
        _ = try await run(Self.arguments(udid: udid, wifi: wifi, ["install", package.path]), captureStdout: false, onEvent: onEvent)
    }

    /// The user apps installed on the device.
    func apps(udid: String, wifi: Bool = false) async throws -> [InstalledApps.App] {
        let output = try await run(Self.arguments(udid: udid, wifi: wifi, ["apps"]), captureStdout: true).stdout
        return try JSONDecoder().decode([InstalledApps.App].self, from: output)
    }

    /// Lines of the device's system log, until the stream is dropped or the helper stops.
    func syslog(udid: String, wifi: Bool = false) -> HelperLines {
        let arguments = Self.arguments(udid: udid, wifi: wifi, ["syslog"])
        let executable = executable
        let process = Process()
        let stream = AsyncThrowingStream<String, Error> { continuation in
            process.executableURL = executable
            process.arguments = arguments
            let stdout = Pipe()
            let stderr = Pipe()
            process.standardOutput = stdout
            process.standardError = stderr
            continuation.onTermination = { _ in
                if process.isRunning { process.terminate() }
            }
            do {
                try process.run()
            } catch {
                continuation.finish(throwing: error)
                return
            }
            Thread {
                var splitter = SyslogLineSplitter()
                while true {
                    let chunk = stdout.fileHandleForReading.availableData
                    if chunk.isEmpty { break }
                    for line in splitter.feed([UInt8](chunk)) { continuation.yield(line) }
                }
                process.waitUntilExit()
                let errors = String(decoding: stderr.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
                if process.terminationReason == .exit, process.terminationStatus != 0 {
                    let message = errors.split(separator: "\n").last { $0.hasPrefix("error: ") }
                        .map { String($0.dropFirst("error: ".count)) }
                    continuation.finish(throwing: Console.Error(message ?? "\(Self.name) stopped with status \(process.terminationStatus)"))
                } else {
                    continuation.finish()
                }
            }.start()
        }
        return HelperLines(stream: stream) {
            Self.stop(process)
        }
    }

    /// Pairs the device on USB for Wi-Fi and saves its Remote Pairing record in `configDirectory`.
    func wifiEnable(udid: String?, configDirectory: URL) async throws -> [Event] {
        var args = ["--config-dir", configDirectory.path]
        if let udid { args += ["--udid", udid] }
        return try await run(args + ["wifi-enable"], captureStdout: false).events
    }

    /// Devices paired for Wi-Fi, and devices on USB.
    func wifiStatus(configDirectory: URL) async throws -> [WifiStatus] {
        let output = try await run(["--config-dir", configDirectory.path, "wifi-status"], captureStdout: true).stdout
        return try JSONDecoder().decode([WifiStatus].self, from: output)
    }

    /// Crash report names on the device, newest first.
    func crashReports(udid: String, process: String?, wifi: Bool = false) async throws -> [String] {
        var args = Self.arguments(udid: udid, wifi: wifi, ["crashes"])
        if let process { args += ["--process", process] }
        let output = try await run(args, captureStdout: true).stdout
        return try JSONDecoder().decode([String].self, from: output)
    }

    /// Copies crash reports to `directory` and returns their paths.
    func pullCrashReports(udid: String, names: [String], to directory: URL, wifi: Bool = false) async throws -> [URL] {
        let arguments = Self.arguments(udid: udid, wifi: wifi, ["pull-crash", "--out", directory.path] + names)
        let output = try await run(arguments, captureStdout: true).stdout
        return String(decoding: output, as: UTF8.self)
            .split(separator: "\n")
            .map { URL(fileURLWithPath: String($0)) }
    }

    private func run(
        _ arguments: [String],
        captureStdout: Bool,
        onEvent: @escaping @Sendable (Event) -> Void = { _ in }
    ) async throws -> (stdout: Data, events: [Event]) {
        let process = Process()
        process.executableURL = executable
        process.arguments = arguments
        let stdout = Pipe()
        if captureStdout { process.standardOutput = stdout }
        let stderr = Pipe()
        process.standardError = stderr

        let exited = AsyncStream<Int32> { continuation in
            process.terminationHandler = { process in
                continuation.yield(process.terminationStatus)
                continuation.finish()
            }
        }
        try await Task { try process.run() }.value

        // Read both pipes on their own threads so a full pipe never blocks the helper.
        async let output: Data = captureStdout ? await Self.readAll(stdout.fileHandleForReading) : Data()
        async let result: (events: [Event], errors: [String]) = Self.readEvents(stderr.fileHandleForReading, onEvent: onEvent)

        // Ctrl-C cancels the task: pass it on as SIGINT, which `launch` takes as "stop following".
        var status: Int32 = 0
        await withTaskCancellationHandler {
            for await code in exited { status = code }
        } onCancel: {
            Self.stop(process, signal: SIGINT)
        }
        let (events, errors) = await result
        let data = await output
        guard status == 0 else {
            let message = errors.last { $0.hasPrefix("error: ") }.map { String($0.dropFirst("error: ".count)) }
            throw Console.Error(message ?? "\(Self.name) failed with status \(status)")
        }
        return (data, events)
    }

    /// `signal` (SIGTERM by default), then SIGKILL if the process is still there half a second later: a helper
    /// built before it unblocked its signals, or any child that inherited compote's blocked
    /// SIGTERM, would ignore the first.
    static func stop(_ process: Process, signal: Int32 = SIGTERM) {
        guard process.isRunning else { return }
        let pid = process.processIdentifier
        kill(pid, signal)
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.5) {
            if process.isRunning { kill(pid, SIGKILL) }
        }
    }

    private static func readAll(_ handle: FileHandle) async -> Data {
        await Task.detached { handle.readDataToEndOfFile() }.value
    }

    /// Forwards the helper's messages to stderr, except `@compote` events and errors, which are returned.
    private static func readEvents(
        _ fileHandle: FileHandle,
        onEvent: @escaping @Sendable (Event) -> Void
    ) async -> (events: [Event], errors: [String]) {
        await Task.detached {
            var events: [Event] = []
            var errors: [String] = []
            var buffer = Data()
            func handle(line: String) {
                if let event = Event(line: line) {
                    events.append(event)
                    onEvent(event)
                } else if line.hasPrefix("error: ") {
                    errors.append(line)
                } else if !line.hasPrefix(Event.prefix) {
                    FileHandle.standardError.write(Data((line + "\n").utf8))
                }
            }
            while true {
                let chunk = fileHandle.availableData
                if chunk.isEmpty { break }
                buffer.append(chunk)
                while let newline = buffer.firstIndex(of: UInt8(ascii: "\n")) {
                    handle(line: String(decoding: buffer[buffer.startIndex..<newline], as: UTF8.self))
                    buffer.removeSubrange(buffer.startIndex...newline)
                }
            }
            if !buffer.isEmpty { handle(line: String(decoding: buffer, as: UTF8.self)) }
            return (events, errors)
        }.value
    }
}

/// Lines a long-running helper command prints. The helper is stopped when the reading task
/// is cancelled or the lines are no longer read, even if lines are still buffered.
struct HelperLines: AsyncSequence, Sendable {
    typealias Element = String

    let stream: AsyncThrowingStream<String, Error>
    let stop: @Sendable () -> Void

    final class AsyncIterator: AsyncIteratorProtocol {
        private var inner: AsyncThrowingStream<String, Error>.AsyncIterator
        private let stop: @Sendable () -> Void

        init(inner: AsyncThrowingStream<String, Error>.AsyncIterator, stop: @escaping @Sendable () -> Void) {
            self.inner = inner
            self.stop = stop
        }

        deinit { stop() }

        func next() async throws -> String? {
            // A full buffer never suspends, so cancellation has to be checked here.
            try Task.checkCancellation()
            return try await withTaskCancellationHandler {
                try await inner.next()
            } onCancel: { [stop] in
                stop()
            }
        }
    }

    func makeAsyncIterator() -> AsyncIterator {
        AsyncIterator(inner: stream.makeAsyncIterator(), stop: stop)
    }
}
