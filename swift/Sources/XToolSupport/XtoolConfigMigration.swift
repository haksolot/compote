import Foundation
import XUtils

/// Offers, on first run, to reuse the login and SDK that xtool left in `~/.config/xtool`.
///
/// It runs only while `~/.config/compote` doesn't exist. The entries are hard-linked
/// (copied when the two folders are on different file systems) into a new
/// `~/.config/compote`, so xtool's data is never moved, changed or deleted: compote
/// writes its files atomically, which replaces its own link and leaves xtool's file.
/// Declining creates an empty `~/.config/compote`, so the offer is made once.
struct XtoolConfigMigration {
    enum Outcome: Equatable {
        case notNeeded
        case declined
        case migrated
    }

    /// What compote reuses: the login and saved settings, and the Darwin SDK.
    static let entries = ["data", "darwin.xtoolsdk"]

    let source: URL
    let destination: URL

    init(home: URL, environment: [String: String]) {
        let config: URL
        if let xdg = environment["XDG_CONFIG_HOME"], (xdg as NSString).isAbsolutePath {
            config = URL(fileURLWithPath: xdg)
        } else {
            config = home.appending(path: ".config")
        }
        source = config.appending(path: "xtool")
        destination = config.appending(path: "compote")
    }

    var isNeeded: Bool {
        let fm = FileManager.default
        return !fm.fileExists(atPath: destination.path) && source.dirExists
    }

    func run(
        interactive: Bool,
        ask: (String) -> Bool,
        log: (String) -> Void
    ) throws -> Outcome {
        guard isNeeded else { return .notNeeded }
        let fm = FileManager.default

        if interactive {
            let question = "Found an xtool configuration in \(source.path).\n"
                + "Reuse its login and SDK for compote? xtool's copy is kept. [Y/n] "
            guard ask(question) else {
                try fm.createDirectory(at: destination, withIntermediateDirectories: true)
                log("Not reusing \(source.path). Copy it later as described in docs/migrating-from-xtool.md.")
                return .declined
            }
        }

        // Built next to the destination and renamed into place, so a concurrent
        // compote either sees the whole result or none of it.
        let staging = destination.deletingLastPathComponent()
            .appending(path: ".compote-migrating-\(UUID().uuidString)")
        try fm.createDirectory(at: staging, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: staging) }

        var reused: [String] = []
        for entry in Self.entries {
            let from = source.appending(path: entry)
            guard fm.fileExists(atPath: from.path) else { continue }
            try Self.link(from, to: staging.appending(path: entry))
            reused.append(entry)
        }

        do {
            try fm.moveItem(at: staging, to: destination)
        } catch where fm.fileExists(atPath: destination.path) {
            // Another compote got there first.
            return .notNeeded
        }

        let what = reused.isEmpty ? "nothing to reuse" : reused.joined(separator: ", ")
        log("Reused your xtool configuration from \(source.path) (\(what)) in \(destination.path). xtool's copy is unchanged.")
        return .migrated
    }

    /// Recreates `source` at `destination`: directories and symlinks as such,
    /// regular files as hard links, or copies when linking isn't possible.
    private static func link(_ source: URL, to destination: URL) throws {
        let fm = FileManager.default
        let attributes = try fm.attributesOfItem(atPath: source.path)
        switch attributes[.type] as? FileAttributeType {
        case .typeSymbolicLink:
            let target = try fm.destinationOfSymbolicLink(atPath: source.path)
            try fm.createSymbolicLink(atPath: destination.path, withDestinationPath: target)
        case .typeDirectory:
            try fm.createDirectory(at: destination, withIntermediateDirectories: false)
            if let permissions = attributes[.posixPermissions] {
                try fm.setAttributes([.posixPermissions: permissions], ofItemAtPath: destination.path)
            }
            for child in try fm.contentsOfDirectory(atPath: source.path) {
                try link(source.appending(path: child), to: destination.appending(path: child))
            }
        default:
            do {
                try fm.linkItem(at: source, to: destination)
            } catch {
                try fm.copyItem(at: source, to: destination)
            }
        }
    }
}
