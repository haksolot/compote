import Foundation
import Dependencies

private struct PersistentDirectoryProvider: DependencyKey, Sendable {
    var directory: URL

    static let liveValue = PersistentDirectoryProvider(directory: defaultDirectory())

    /// `$XDG_CONFIG_HOME/compote` when `XDG_CONFIG_HOME` is an absolute path, else `~/.config/compote`.
    static func defaultDirectory(environment: [String: String] = ProcessInfo.processInfo.environment) -> URL {
        if let xdgConfig = environment["XDG_CONFIG_HOME"], (xdgConfig as NSString).isAbsolutePath {
            return URL(fileURLWithPath: xdgConfig).appendingPathComponent("compote")
        }
        return URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(".config/compote")
    }
}

extension DependencyValues {
    public var persistentDirectory: URL {
        get { self[PersistentDirectoryProvider.self].directory }
        set { self[PersistentDirectoryProvider.self].directory = newValue }
    }
}
