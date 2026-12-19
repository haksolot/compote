#if os(Linux)
import AssetKit
import Foundation

/// Xcode's actool only runs on macOS. On Linux, Swift Build's ActoolCompilerSpec
/// (`--version`, `--print-asset-tag-combinations`, the asset symbol pass and
/// `--compile`) is answered in process by AssetKit, which writes Assets.car, the loose
/// app icon PNGs and the partial Info.plist. See xtool-org/xtool#502.
struct ActoolTool: EmulatedTool {
    var name: String { "actool" }

    func execute(
        commandLine: [String],
        workingDirectory: String?,
        environment: [String: String]
    ) async throws -> EmulatedToolResult {
        let cwd = URL(
            fileURLWithPath: workingDirectory ?? FileManager.default.currentDirectoryPath,
            isDirectory: true
        )
        do {
            let tool = try ACTool(arguments: Array(commandLine.dropFirst()))
            let output = try await tool.run(workingDirectory: cwd)
            return .result(status: .exit(0), stdout: output, stderr: Data())
        } catch {
            return .result(status: .exit(error.exitCode), stdout: error.output, stderr: Data())
        }
    }
}
#endif
