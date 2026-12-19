import ArgumentParser
import Dependencies
import Foundation
import SwiftyMobileDevice
import XKit
import XUtils

struct DoctorCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "doctor",
        abstract: "Check that everything compote needs is ready",
        discussion: """
        Checks the Swift toolchain, usbmuxd, your Apple login, the iOS SDK and \
        connected devices, and tells you how to fix what's missing.

        Checking a device whose computer isn't trusted yet asks the iPhone to trust \
        this computer.
        """
    )

    @Flag(inversion: .prefixedNo, help: "Check connected devices.")
    var devices = true

    @Option(help: "Seconds to wait for devices to appear.")
    var deviceTimeout: Double = 3

    func run() async throws {
        var report = DoctorReport()

        await report.section("System") { await Self.systemChecks() }
        await report.section("Apple account") { Self.accountChecks() }
        let sdkVersion = Self.installedSDKVersion()
        await report.section("iOS SDK") { Self.sdkChecks(sdkVersion: sdkVersion) }
        if devices {
            let found = await Self.connectedDevices(timeout: deviceTimeout)
            await report.section("Devices") { Self.deviceChecks(found, sdkVersion: sdkVersion) }
        }

        report.printSummary()
        if report.hasFailures {
            throw ExitCode.failure
        }
    }

    // MARK: - System

    private static func systemChecks() async -> [DoctorCheck] {
        var checks: [DoctorCheck] = []

        #if os(Linux)
        checks.append(.ok("Linux \(Self.machineArchitecture())"))
        #endif

        do {
            let toolchain = try await d.toolchain
            if toolchain.swiftVersion.supportsSwiftBuild {
                checks.append(.ok("Swift \(toolchain.swiftVersion)"))
            } else {
                checks.append(.fail(
                    "Swift \(toolchain.swiftVersion) is too old",
                    fix: "Install Swift 6.4 or later: https://swift.org/install/linux"
                ))
            }
        } catch {
            checks.append(.fail(
                "Swift not found",
                detail: "\(error)",
                fix: "Install Swift 6.4 or later: https://swift.org/install/linux"
            ))
        }

        #if os(Linux)
        let socketPath = ProcessInfo.processInfo.environment["USBMUXD_SOCKET_ADDRESS"]
            .flatMap { $0.hasPrefix("UNIX:") ? String($0.dropFirst("UNIX:".count)) : nil }
            ?? "/var/run/usbmuxd"
        if FileManager.default.fileExists(atPath: socketPath) {
            checks.append(.ok("usbmuxd is running"))
        } else {
            checks.append(.warn(
                "usbmuxd is not running",
                detail: "It usually starts when an iPhone is plugged in over USB.",
                fix: "Plug in your iPhone, or install usbmuxd (e.g. `sudo pacman -S usbmuxd`, `sudo apt-get install usbmuxd`)"
            ))
        }
        #endif

        if let helper = try? DeviceHelper.locate() {
            checks.append(.ok("compote-device found", detail: helper.executable.path))
        } else {
            checks.append(.warn(
                "compote-device not found",
                detail: "It launches apps and reads crash reports. Building and installing still work without it.",
                fix: "Reinstall with ./scripts/install.sh (needs Rust), or set COMPOTE_DEVICE_HELPER"
            ))
        }
        if DeveloperDiskImage.isDownloaded {
            checks.append(.ok("Developer disk image downloaded (\(DeveloperDiskImage.build))"))
        } else {
            checks.append(.ok(
                "Developer disk image not downloaded yet",
                detail: "Downloaded automatically (17 MB) the first time an app is launched."
            ))
        }

        return checks
    }

    private static func machineArchitecture() -> String {
        var info = utsname()
        uname(&info)
        return withUnsafeBytes(of: &info.machine) { raw in
            String(decoding: raw.prefix { $0 != 0 }, as: UTF8.self)
        }
    }

    // MARK: - Account

    private static func accountChecks() -> [DoctorCheck] {
        var checks: [DoctorCheck] = []

        switch (try? AuthToken.load()) ?? .none {
        case .token(.xcode(let token)):
            if token.expiry < Date() {
                checks.append(.fail(
                    "Login expired for \(token.appleID)",
                    fix: "Run `compote auth`"
                ))
            } else {
                checks.append(.ok(
                    "Logged in as \(token.appleID)",
                    detail: "Team \(token.teamID), valid until \(token.expiry.formatted(date: .abbreviated, time: .omitted))"
                ))
            }
        case .token(.appStoreConnect(let key)):
            checks.append(.ok("Logged in with App Store Connect key \(key.id)"))
        case .otherAnisetteProvider:
            checks.append(.fail(
                "Saved login was made with another Anisette provider",
                fix: "Run `compote auth`"
            ))
        case .none:
            checks.append(.fail("Not logged in", fix: "Run `compote auth`"))
        }

        let anisetteDirectory = XToolCache.directory.appending(component: "anisette")
        if d.rawADIProvider.isLocal {
            if FileManager.default.fileExists(atPath: anisetteDirectory.path) {
                checks.append(.ok("Local Anisette ready"))
            } else {
                checks.append(.ok(
                    "Local Anisette",
                    detail: "Its runtime files (~100 MB) are downloaded on first login."
                ))
            }
        } else {
            checks.append(.warn(
                "Using a remote Anisette server",
                detail: "COMPOTE_ANISETTE_PROVIDER (or XTL_ANISETTE_PROVIDER) selects a third-party server, which is often unavailable.",
                fix: "Unset COMPOTE_ANISETTE_PROVIDER and XTL_ANISETTE_PROVIDER, then run `compote auth`"
            ))
        }

        return checks
    }

    // MARK: - SDK

    private static func installedSDKVersion() -> String? {
        guard let sdk = try? DarwinSDK.current() else { return nil }
        let settings = sdk.developerDirectory.appending(
            path: "Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk/SDKSettings.json"
        )
        struct Settings: Decodable { var Version: String }
        guard let data = try? Data(contentsOf: settings),
              let decoded = try? JSONDecoder().decode(Settings.self, from: data) else {
            return nil
        }
        return decoded.Version
    }

    private static func sdkChecks(sdkVersion: String?) -> [DoctorCheck] {
        guard let sdk = try? DarwinSDK.current() else {
            return [.fail(
                "iOS SDK not installed",
                fix: "Download Xcode.xip from https://developer.apple.com/download/all/?q=Xcode, "
                    + "then run `compote sdk install <path to Xcode.xip>`"
            )]
        }
        let name = sdkVersion.map { "iOS \($0) SDK installed" } ?? "iOS SDK installed"
        return [.ok(name, detail: sdk.bundle.path)]
    }

    // MARK: - Devices

    private struct DeviceInfo {
        var name: String
        var udid: String
        var connection: ConnectionType
        var iOSVersion: String?
        var pairing: Result<Void, Error>
        var developerMode: Bool?
    }

    private static func connectedDevices(timeout: Double) async -> [DeviceInfo] {
        let clients: [ClientDevice] = await withTaskGroup(of: [ClientDevice]?.self) { group in
            group.addTask {
                guard let stream = try? await ClientDevice.search(mode: .all) else { return [] }
                for await devices in stream where !devices.isEmpty {
                    return devices
                }
                return []
            }
            group.addTask {
                try? await Task.sleep(for: .seconds(timeout))
                return nil
            }
            let first = await group.next() ?? nil
            group.cancelAll()
            return first ?? []
        }
        return clients.map(Self.inspect)
    }

    private static func inspect(_ client: ClientDevice) -> DeviceInfo {
        var info = DeviceInfo(
            name: client.deviceName,
            udid: client.udid,
            connection: client.connectionType,
            pairing: .success(())
        )
        if let lockdown = try? LockdownClient(device: client.device, label: "compote-doctor", performHandshake: false) {
            info.iOSVersion = try? lockdown.value(ofType: String.self, forDomain: nil, key: "ProductVersion")
        }
        do {
            let session = try LockdownClient(device: client.device, label: "compote-doctor", performHandshake: true)
            info.developerMode = try? session.value(
                ofType: Bool.self,
                forDomain: "com.apple.security.mac.amfi",
                key: "DeveloperModeStatus"
            )
        } catch {
            info.pairing = .failure(error)
        }
        return info
    }

    private static func deviceChecks(_ devices: [DeviceInfo], sdkVersion: String?) -> [DoctorCheck] {
        guard !devices.isEmpty else {
            return [.warn(
                "No device connected",
                fix: "Connect your iPhone with a USB cable and unlock it. "
                    + "If `lsusb` lists it but `idevice_id -l` doesn't, usbmuxd may have dropped it "
                    + "after a stalled USB transfer ('RX transfer stalled' in `journalctl -u usbmuxd`): "
                    + "replug it or run `sudo systemctl restart usbmuxd`"
            )]
        }
        return devices.flatMap { device in
            var checks: [DoctorCheck] = []
            let version = device.iOSVersion.map { "iOS \($0)" } ?? "iOS version unknown"
            let title = "\(device.name) (\(device.connection), \(version))"

            switch device.pairing {
            case .success:
                checks.append(.ok(title, detail: device.udid))
            case .failure(LockdownClient.Error.passwordProtected):
                checks.append(.fail("\(title) is locked", fix: "Unlock the iPhone, then run `compote doctor` again"))
                return checks
            case .failure(LockdownClient.Error.pairingDialogResponsePending):
                checks.append(.fail(
                    "\(title) is waiting for you to trust this computer",
                    fix: "Tap Trust on the iPhone and enter your passcode, then run `compote doctor` again"
                ))
                return checks
            case .failure(LockdownClient.Error.userDeniedPairing):
                checks.append(.fail(
                    "\(title) doesn't trust this computer",
                    fix: "Unplug and replug the iPhone, then tap Trust"
                ))
                return checks
            case .failure(let error):
                checks.append(.fail("\(title) can't be reached", detail: "\(error)"))
                return checks
            }

            switch device.developerMode {
            case true?:
                checks.append(.ok("Developer Mode is on"))
            case false?:
                checks.append(.fail(
                    "Developer Mode is off",
                    fix: "On the iPhone: Settings › Privacy & Security › Developer Mode, then restart"
                ))
            case nil:
                break
            }

            if let deviceVersion = device.iOSVersion, let sdkVersion,
               deviceVersion.compare(sdkVersion, options: .numeric) == .orderedDescending {
                checks.append(.warn(
                    "The iOS \(sdkVersion) SDK is older than iOS \(deviceVersion) on this device",
                    detail: "Apps still run, but APIs added after iOS \(sdkVersion) aren't available.",
                    fix: "Install the SDK from a newer Xcode.xip"
                ))
            }
            return checks
        }
    }
}

// MARK: - Report

struct DoctorCheck: Equatable {
    enum Status: Equatable {
        case ok, warn, fail
    }

    var status: Status
    var title: String
    var detail: String?
    var fix: String?

    static func ok(_ title: String, detail: String? = nil) -> Self {
        Self(status: .ok, title: title, detail: detail)
    }

    static func warn(_ title: String, detail: String? = nil, fix: String? = nil) -> Self {
        Self(status: .warn, title: title, detail: detail, fix: fix)
    }

    static func fail(_ title: String, detail: String? = nil, fix: String? = nil) -> Self {
        Self(status: .fail, title: title, detail: detail, fix: fix)
    }
}

struct DoctorReport {
    private(set) var checks: [DoctorCheck] = []
    private let style: TerminalStyle

    init(style: TerminalStyle = .current) {
        self.style = style
    }

    var hasFailures: Bool { checks.contains { $0.status == .fail } }

    mutating func section(_ name: String, _ body: () async -> [DoctorCheck]) async {
        let results = await body()
        d.out.print(style.bold(name))
        for check in results {
            d.out.print(format(check))
        }
        d.out.print()
        checks += results
    }

    func format(_ check: DoctorCheck) -> String {
        let symbol = switch check.status {
        case .ok: style.green("✓")
        case .warn: style.yellow("!")
        case .fail: style.red("✗")
        }
        var lines = ["  \(symbol) \(check.title)"]
        if let detail = check.detail {
            lines.append("    \(style.dim(detail))")
        }
        if let fix = check.fix {
            lines.append("    → \(fix)")
        }
        return lines.joined(separator: "\n")
    }

    func printSummary() {
        let failures = checks.filter { $0.status == .fail }.count
        let warnings = checks.filter { $0.status == .warn }.count
        switch (failures, warnings) {
        case (0, 0):
            d.out.print(style.green("Everything is ready. Run `compote dev` in a project."))
        case (0, _):
            d.out.print(style.yellow("Ready, with \(warnings) warning\(warnings == 1 ? "" : "s")."))
        default:
            d.out.print(style.red(
                "\(failures) problem\(failures == 1 ? "" : "s") to fix"
                    + (warnings > 0 ? ", \(warnings) warning\(warnings == 1 ? "" : "s")" : "")
                    + "."
            ))
        }
    }
}

struct TerminalStyle {
    var enabled: Bool

    static var current: Self {
        let env = ProcessInfo.processInfo.environment
        return Self(enabled: isatty(STDOUT_FILENO) != 0 && env["NO_COLOR"] == nil && env["TERM"] != "dumb")
    }

    private func wrap(_ code: String, _ text: String) -> String {
        enabled ? "\u{1B}[\(code)m\(text)\u{1B}[0m" : text
    }

    func bold(_ text: String) -> String { wrap("1", text) }
    func dim(_ text: String) -> String { wrap("2", text) }
    func green(_ text: String) -> String { wrap("32", text) }
    func yellow(_ text: String) -> String { wrap("33", text) }
    func red(_ text: String) -> String { wrap("31", text) }
}
