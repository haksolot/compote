import ArgumentParser
import Testing
@testable import XToolSupport

/// ArgumentParser validates option names when parsing; a clash only shows up at runtime otherwise.
struct CommandParsingTests {
    @Test func parsesDoctor() throws {
        _ = try DoctorCommand.parse(["--no-devices"])
    }

    @Test func parsesLogs() throws {
        let command = try LogsCommand.parse(["--usb", "--env", "dev", "--frameworks", "--match", "tap", "Hello"])
        #expect(command.app == "Hello")
        #expect(command.environment == "dev")
        _ = try LogsCommand.parse(["--all-processes"])
    }

    @Test func parsesNew() throws {
        let command = try NewCommand.parse(["Hello", "-t", "widget", "--org-id", "com.you", "--no-git"])
        #expect(command.template == .widget)
        #expect(!command.git)
    }

    @Test func parsesDevEnvironment() throws {
        let command = try DevBuildCommand.parse(["--env", "staging"])
        #expect(command.packOptions.environment == "staging")
    }
}
