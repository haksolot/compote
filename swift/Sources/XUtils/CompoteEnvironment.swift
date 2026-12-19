import Foundation

/// Reads compote's environment variables.
///
/// Each variable is read as `COMPOTE_<name>`, falling back to the xtool-era
/// `XTL_<name>`. When both are set, the `COMPOTE_` one wins.
package enum CompoteEnvironment {
    package static func value(
        _ name: String,
        in environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> String? {
        environment["COMPOTE_\(name)"] ?? environment["XTL_\(name)"]
    }
}
