import XCLIUtils
import Foundation
import XKit
import ArgumentParser
import XUtils
import Dependencies
@_spi(SourceKitLSP) import SKLogging

public enum XTool {
    public static func run(arguments: [String]? = nil) async throws {
        configureLogging()
        TemporaryDirectory.prepare()
        migrateXtoolConfig(arguments: arguments ?? Array(CommandLine.arguments.dropFirst()))
        await XToolCommand.cancellableMain(arguments)
    }

    /// Reuses `~/.config/xtool` on first run. Skipped for internal and informational
    /// invocations, and never fatal: compote then simply starts from scratch.
    private static func migrateXtoolConfig(arguments: [String]) {
        let informational: Set<String> = ["-h", "--help", "help", "--version", "--generate-completion-script"]
        if arguments.first?.hasPrefix("_") == true || arguments.contains(where: informational.contains) {
            return
        }
        let migration = XtoolConfigMigration(
            home: URL(fileURLWithPath: NSHomeDirectory()),
            environment: ProcessInfo.processInfo.environment
        )
        guard migration.isNeeded else { return }
        do {
            _ = try migration.run(
                interactive: isatty(STDIN_FILENO) != 0 && isatty(STDERR_FILENO) != 0,
                ask: { question in
                    stderrPrint(question, terminator: "")
                    let answer = readLine()?.trimmingCharacters(in: .whitespaces).lowercased() ?? ""
                    return answer.isEmpty || answer == "y" || answer == "yes"
                },
                log: { stderrPrint($0) }
            )
        } catch {
            stderrPrint("warning: Could not reuse \(migration.source.path): \(error)")
        }
    }
}

private struct XToolCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "compote",
        abstract: "Build, sign and run native iOS apps from Linux",
        version: "compote \(XTool.version)",
        subcommands: [
            EmulateToolCommand.self,
        ],
        groupedSubcommands: [
            CommandGroup(
                name: "Configuration",
                subcommands: [
                    SetupCommand.self,
                    DoctorCommand.self,
                    AuthCommand.self,
                    SDKCommand.self,
                    MetalToolchainCommand.self,
                ]
            ),
            CommandGroup(
                name: "Development",
                subcommands: [
                    NewCommand.self,
                    DevCommand.self,
                    DSCommand.self,
                ]
            ),
            CommandGroup(
                name: "Device",
                subcommands: [
                    DevicesCommand.self,
                    InstallCommand.self,
                    UninstallCommand.self,
                    LaunchCommand.self,
                    LogsCommand.self,
                    CrashesCommand.self,
                    WifiCommand.self,
                ]
            )
        ]
    )
}

#if compiler(<6.2)
private typealias SendableMetatype = Any
#endif

extension ParsableCommand where Self: SendableMetatype {
    fileprivate static func cancellableMain(_ arguments: [String]? = nil) async {
        let (canStart, cont) = AsyncStream.makeStream(of: Never.self)
        let task = Task {
            for await _ in canStart {}
            guard !Task.isCancelled else { return }
            do {
                @Dependency(\.shutdownRegistry) var shutdownRegistry
                defer { await shutdownRegistry.shutdown() }
                var command = try self.parseAsRoot(arguments)
                if var asyncCommand = command as? AsyncParsableCommand {
                    try await asyncCommand.run()
                } else {
                    try command.run()
                }
            } catch where error is CancellationError || Task.isCancelled {
                d.out.print("Cancelled.", stream: .stderr)
                self.exit()
            } catch {
                if CompoteEnvironment.value("DEBUG_ERRORS") != nil {
                    d.out.print("ERROR DETAILS:")
                    d.out.print(String(reflecting: error))
                }
                self.exit(withError: error)
            }
        }

        signal(SIGINT, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: SIGINT)
        source.setEventHandler { task.cancel() }
        source.resume()

        cont.finish()

        await task.value
    }
}

extension XTool {
    fileprivate static func configureLogging() {
        // SKLogging (for swift-tools-protocols)
        LoggingScope.configureDefaultLoggingSubsystem("sh.compote")
        LogConfig.logLevel = .default
        // xtool
        Signposter.setup()
    }
}
