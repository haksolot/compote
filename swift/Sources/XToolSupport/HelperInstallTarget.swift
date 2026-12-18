import Foundation
import XKit

/// Installs through compote-device, over USB or, with `wifi`, through the Remote Pairing tunnel.
struct HelperInstallTarget: InstallTarget {
    var helper: DeviceHelper
    var wifi = false

    struct Stage: Equatable {
        var name: String
        var progress: Double?
    }

    /// The installer stage an event of the helper stands for.
    static func stage(for event: DeviceHelper.Event) -> Stage? {
        switch event {
        case .uploading: Stage(name: "Uploading", progress: nil)
        case .installProgress(let percent): Stage(name: "Installing", progress: Double(percent) / 100)
        case .installed: Stage(name: "Installing", progress: 1)
        default: nil
        }
    }

    func deviceName(udid: String) async throws -> String {
        try await helper.deviceName(udid: udid, wifi: wifi)
    }

    func install(ipa: URL, udid: String, progress: @escaping @Sendable (String, Double?) -> Void) async throws {
        try await helper.install(udid: udid, package: ipa, wifi: wifi) { event in
            if let stage = Self.stage(for: event) { progress(stage.name, stage.progress) }
        }
    }
}
