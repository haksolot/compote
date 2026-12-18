import XUtils
import XCLIUtils
import XKit
import ArgumentParser
import Foundation

struct NewCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "new",
        abstract: "Create a new iOS app project",
        discussion: """
        Creates a Swift package ready to build with `compote dev`: app sources, \
        compote.yml, a git repository, editor support and a README.

        The bundle ID is <organization ID>.<name>. compote asks for your \
        organization ID once (for example com.yourname) and remembers it.
        """
    )

    @Argument(help: "Project name. Letters, digits, '_' and '-'.")
    var name: String?

    @Option(name: .shortAndLong, help: "Starting point. \(ProjectTemplate.helpText).")
    var template: ProjectTemplate = .app

    @Option(help: "Bundle ID of the app. Overrides --org-id.")
    var bundleID: String?

    @Option(help: "Organization ID in reverse-DNS form, e.g. com.yourname. Remembered for next time.")
    var orgID: String?

    @Flag(inversion: .prefixedNo, help: "Initialize a git repository.")
    var git = true

    @Flag(
        help: ArgumentHelp(
            "Skip setup steps. (default: false)",
            discussion: """
            By default, this command first invokes `compote setup` to complete \
            any missing setup steps, like authenticating and installing the SDK. Use \
            this flag to always skip setup.
            """
        )
    ) var skipSetup = false

    static let orgIDStorageKey = "CompoteOrgID"

    func run() async throws {
        if !skipSetup {
            // perform any remaining setup steps first
            try await SetupOperation(quiet: true).run()
        }

        let name = try await Console.promptRequired("Project name: ", existing: self.name)
        try Self.validate(name: name)

        let baseURL = URL(fileURLWithPath: name)
        guard !baseURL.exists else {
            throw Console.Error("Cannot create \(name): a file already exists at that path.")
        }

        let module = Self.moduleName(for: name)
        let bundleID = try await resolveBundleID(module: module)

        d.out.print("Creating \(name) from the '\(template.rawValue)' template (bundle ID \(bundleID))")

        let context = ProjectTemplate.Context(name: name, module: module, bundleID: bundleID)
        for (path, contents) in template.files(context) {
            let url = baseURL.appendingPathComponent(path)
            try FileManager.default.createDirectory(
                at: url.deletingLastPathComponent(),
                withIntermediateDirectories: true
            )
            try "\(contents)\n".write(to: url, atomically: true, encoding: .utf8)
            d.out.print("  \(path)")
        }

        await LSPConfig.tryEnsure(
            using: .default,
            quiet: true,
            currentDirectory: baseURL,
        )

        if git {
            if Self.initializeGit(at: baseURL) {
                d.out.print("  git repository initialized")
            } else {
                d.out.print("  skipped `git init`: git is missing or the folder is already in a repository")
            }
        }

        d.out.print("""

        Created \(name). Next steps:
          cd \(name)
          compote dev      # build and install on your iPhone
          compote logs     # stream the app's logs
        """)
    }

    // MARK: - Naming

    static func validate(name: String) throws {
        var allowedFirstCharacters: CharacterSet = ["_"]
        allowedFirstCharacters.insert(charactersIn: "a"..."z")
        allowedFirstCharacters.insert(charactersIn: "A"..."Z")

        var allowedOtherCharacters = allowedFirstCharacters
        allowedOtherCharacters.insert(charactersIn: "0"..."9")
        allowedOtherCharacters.insert("-")

        guard let firstScalar = name.unicodeScalars.first else {
            throw Console.Error("The project name cannot be empty.")
        }
        guard allowedFirstCharacters.contains(firstScalar) else {
            throw Console.Error("""
            Project name '\(name)' is invalid. \
            It must start with one of [a-z, A-Z, _]. Found '\(firstScalar)'.
            """)
        }
        if let firstInvalid = name.rangeOfCharacter(from: allowedOtherCharacters.inverted) {
            throw Console.Error("""
            Project name '\(name)' is invalid. \
            It may only contain [a-z, A-Z, 0-9, _, -]. Found '\(name[firstInvalid])'.
            """)
        }
    }

    static func moduleName(for name: String) -> String {
        name.replacingOccurrences(of: "-", with: "_")
    }

    /// Reverse-DNS identifier: at least two dot-separated parts of ASCII letters, digits and '-'.
    static func isValidReverseDNS(_ identifier: String) -> Bool {
        let parts = identifier.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count >= 2 else { return false }
        return parts.allSatisfy { part in
            !part.isEmpty && part.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") }
        }
    }

    // MARK: - Bundle ID

    private func resolveBundleID(module: String) async throws -> String {
        if let bundleID {
            guard Self.isValidReverseDNS(bundleID) else {
                throw Console.Error("Bundle ID '\(bundleID)' is invalid. Use reverse-DNS form, e.g. com.yourname.App.")
            }
            return bundleID
        }

        let storage = d.keyValueStorage
        let orgID: String
        if let given = self.orgID {
            orgID = given
        } else if let saved = try? storage.string(forKey: Self.orgIDStorageKey) {
            orgID = saved
        } else if isatty(STDIN_FILENO) != 0 {
            d.out.print("""
            compote needs an organization ID to build bundle IDs, in reverse-DNS form \
            (for example com.yourname). It is remembered for your next projects.
            """)
            orgID = try await Console.promptRequired("Organization ID: ", existing: nil)
        } else {
            throw Console.Error("Pass --org-id com.yourname or --bundle-id com.yourname.App.")
        }

        guard Self.isValidReverseDNS(orgID) else {
            throw Console.Error("Organization ID '\(orgID)' is invalid. Use reverse-DNS form, e.g. com.yourname.")
        }
        if orgID.lowercased().hasPrefix("com.example") {
            d.out.print("warning: Apple may reject com.example bundle IDs when registering your app.", stream: .stderr)
        }
        try? storage.setString(orgID, forKey: Self.orgIDStorageKey)

        return "\(orgID).\(module.replacingOccurrences(of: "_", with: "-"))"
    }

    // MARK: - Git

    /// Runs `git init` unless git is missing or the directory is already inside a work tree.
    private static func initializeGit(at directory: URL) -> Bool {
        func git(_ arguments: [String]) -> Int32? {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
            process.arguments = ["git"] + arguments
            process.currentDirectoryURL = directory
            process.standardOutput = FileHandle.nullDevice
            process.standardError = FileHandle.nullDevice
            do {
                try process.run()
            } catch {
                return nil
            }
            process.waitUntilExit()
            return process.terminationStatus
        }
        if git(["rev-parse", "--is-inside-work-tree"]) == 0 {
            return false
        }
        return git(["init", "--quiet"]) == 0
    }
}
