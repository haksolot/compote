import Foundation
import Yams
import XUtils

public struct PackSchemaBase: Codable, Sendable {
    public enum Version: Int, Codable, Sendable {
        case v1 = 1
    }

    public var version: Version

    public var orgID: String?
    public var bundleID: String?

    public var product: String?

    /// Path to Package.swift, an Xcode workspace, or an Xcode project, relative to xtool.yml.
    public var project: String?

    /// Xcode scheme to select when building an Xcode project or workspace.
    public var scheme: String?

    public var infoPath: String?
    public var entitlementsPath: String?

    public var iconPath: String?
    public var resources: [String]?

    public var extensions: [Extension]?

    /// Skip auto-creating the LSP support file if it's missing.
    public var skipLSP: Bool?

    /// Name shown under the app icon (`CFBundleDisplayName`).
    public var displayName: String?

    /// Extra Info.plist keys for the app. Take precedence over the file at `infoPath`.
    public var info: [String: PlistValue]?

    /// Named variants of the app (for example dev, staging, prod). Select one with `--env`.
    public var environments: [String: Environment]?

    /// Environment used when `--env` is not given.
    public var defaultEnvironment: String?

    public struct Environment: Codable, Sendable, Equatable {
        /// Replaces the app's bundle ID.
        public var bundleID: String?
        /// Appended to the app's bundle ID, e.g. `.dev`. Ignored when `bundleID` is set.
        public var bundleIDSuffix: String?
        public var displayName: String?
        public var iconPath: String?
        public var infoPath: String?
        public var entitlementsPath: String?
        /// Extra Info.plist keys, merged over the app's `info`.
        public var info: [String: PlistValue]?
        /// Values the app reads at runtime, stored in Info.plist under `CompoteEnvironment`.
        public var values: [String: String]?
    }

    public struct Extension: Codable, Sendable {
        public var product: String
        public var bundleID: String?
        public var infoPath: String
        public var resources: [String]?
        public var entitlementsPath: String?
    }
}

/// A property list value written in YAML: string, boolean, number, list or dictionary.
public enum PlistValue: Codable, Sendable, Equatable {
    case string(String)
    case bool(Bool)
    case int(Int)
    case double(Double)
    case array([PlistValue])
    case dictionary([String: PlistValue])

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let value = try? container.decode(Bool.self) {
            self = .bool(value)
        } else if let value = try? container.decode(Int.self) {
            self = .int(value)
        } else if let value = try? container.decode(Double.self) {
            self = .double(value)
        } else if let value = try? container.decode(String.self) {
            self = .string(value)
        } else if let value = try? container.decode([PlistValue].self) {
            self = .array(value)
        } else if let value = try? container.decode([String: PlistValue].self) {
            self = .dictionary(value)
        } else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "Expected a string, boolean, number, list or dictionary."
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .string(let value): try container.encode(value)
        case .bool(let value): try container.encode(value)
        case .int(let value): try container.encode(value)
        case .double(let value): try container.encode(value)
        case .array(let value): try container.encode(value)
        case .dictionary(let value): try container.encode(value)
        }
    }

    /// The value as a Foundation property list object.
    public var propertyListObject: Any {
        switch self {
        case .string(let value): value
        case .bool(let value): value
        case .int(let value): value
        case .double(let value): value
        case .array(let value): value.map(\.propertyListObject)
        case .dictionary(let value): value.mapValues(\.propertyListObject)
        }
    }
}

@dynamicMemberLookup
public struct PackSchema: Sendable {
    public typealias Extension = PackSchemaBase.Extension

    public enum IDSpecifier: Sendable {
        case orgID(String)
        case bundleID(String)

        public func formBundleID(product: String) -> String {
            switch self {
            case .orgID(let orgID): "\(orgID).\(product)"
            case .bundleID(let bundleID): bundleID
            }
        }
    }

    public let base: PackSchemaBase
    public let idSpecifier: IDSpecifier?

    public init(validating base: PackSchemaBase) throws {
        self.base = base

        if base.version != .v1 {
            throw StringError("compote.yml: Unsupported schema version: \(base.version.rawValue)")
        }

        switch (base.bundleID, base.orgID) {
        case (let bundleID?, _):
            idSpecifier = .bundleID(bundleID)
        case (nil, let orgID?):
            idSpecifier = .orgID(orgID)
        case (nil, nil):
            idSpecifier = nil
        }

        if let iconPath = base.iconPath {
            let ext = URL(fileURLWithPath: iconPath).pathExtension
            guard ext == "png" else {
                throw StringError("compote.yml: iconPath should have a 'png' path extension. Got '\(ext)'.")
            }
        }

        if let environments = base.environments {
            for (name, environment) in environments {
                if let iconPath = environment.iconPath, URL(fileURLWithPath: iconPath).pathExtension != "png" {
                    throw StringError("compote.yml: environments.\(name).iconPath should have a 'png' path extension.")
                }
                if environment.bundleIDSuffix != nil, environment.bundleID == nil, base.bundleID == nil {
                    throw StringError("compote.yml: environments.\(name).bundleIDSuffix requires a top-level bundleID.")
                }
            }
        }
        if let defaultEnvironment = base.defaultEnvironment, base.environments?[defaultEnvironment] == nil {
            throw StringError("compote.yml: defaultEnvironment '\(defaultEnvironment)' is not one of the environments.")
        }

        if let project = base.project {
            let url = URL(fileURLWithPath: project)
            guard url.lastPathComponent == "Package.swift"
                || ["xcworkspace", "xcodeproj"].contains(url.pathExtension) else {
                throw StringError("compote.yml: project must point to Package.swift, an .xcworkspace, or an .xcodeproj.")
            }
        }
    }

    // swiftlint:disable:next force_try
    public static let `default` = try! PackSchema(validating: .init(
        version: .v1,
        orgID: "com.example"
    ))

    public init(url: URL) async throws {
        let data = try await Data(reading: url)
        let base = try YAMLDecoder().decode(PackSchemaBase.self, from: data)
        try self.init(validating: base)
    }

    /// Info.plist key holding the selected environment's name and values.
    public static let environmentInfoKey = "CompoteEnvironment"

    /// The schema with the named environment applied: `name` if given, else `defaultEnvironment`.
    /// Returns the schema unchanged when no environment applies.
    public func resolvingEnvironment(_ name: String?) throws -> (schema: PackSchema, environment: String?) {
        let environments = base.environments ?? [:]
        guard let selected = name ?? base.defaultEnvironment else {
            return (self, nil)
        }
        guard let environment = environments[selected] else {
            let known = environments.keys.sorted()
            throw StringError(known.isEmpty
                ? "compote.yml defines no environments, so --env \(selected) can't be used."
                : "Unknown environment '\(selected)'. compote.yml defines: \(known.joined(separator: ", ")).")
        }

        var resolved = base
        if let bundleID = environment.bundleID {
            resolved.bundleID = bundleID
        } else if let suffix = environment.bundleIDSuffix, let bundleID = base.bundleID {
            resolved.bundleID = bundleID + suffix
        }
        resolved.displayName = environment.displayName ?? base.displayName
        resolved.iconPath = environment.iconPath ?? base.iconPath
        resolved.infoPath = environment.infoPath ?? base.infoPath
        resolved.entitlementsPath = environment.entitlementsPath ?? base.entitlementsPath

        var info = base.info ?? [:]
        info.merge(environment.info ?? [:]) { _, new in new }
        info[Self.environmentInfoKey] = .dictionary([
            "Name": .string(selected),
            "Values": .dictionary((environment.values ?? [:]).mapValues(PlistValue.string)),
        ])
        resolved.info = info

        return (try PackSchema(validating: resolved), selected)
    }

    public subscript<Subject>(dynamicMember keyPath: KeyPath<PackSchemaBase, Subject>) -> Subject {
        self.base[keyPath: keyPath]
    }
}
