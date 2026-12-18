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

struct DeviceHelperTests {
    @Test func parsesEvents() {
        #expect(DeviceHelper.Event(line: #"@compote {"event":"launched","pid":42}"#) == .launched(pid: 42))
        #expect(DeviceHelper.Event(line: #"@compote {"event":"exited","pid":42}"#) == .exited(pid: 42))
        #expect(DeviceHelper.Event(line: #"@compote {"event":"ddi-mounted"}"#) == .ddiMounted)
        #expect(DeviceHelper.Event(line: #"@compote {"event":"unknown"}"#) == nil)
        #expect(DeviceHelper.Event(line: "Mounting the developer disk image...") == nil)
        #expect(DeviceHelper.Event(line: "@compote not json") == nil)
    }

    @Test func locatesHelperFromEnvironment() throws {
        let helper = try DeviceHelper.locate(environment: ["COMPOTE_DEVICE_HELPER": "/bin/sh", "PATH": ""])
        #expect(helper.executable.path == "/bin/sh")
        #expect(throws: (any Error).self) {
            try DeviceHelper.locate(environment: ["COMPOTE_DEVICE_HELPER": "/nonexistent", "PATH": "/nonexistent"])
        }
    }
}

struct DeviceCommandParsingTests {
    @Test func parsesLaunchAndCrashes() throws {
        let launch = try LaunchCommand.parse(["Hello", "--console", "--", "-flag", "value"])
        #expect(launch.app == "Hello")
        #expect(launch.console)
        #expect(launch.args == ["-flag", "value"])
        let crashes = try CrashesCommand.parse(["--limit", "3", "Hello"])
        #expect(crashes.limit == 3)
    }

    @Test func parsesDevRunLaunchOptions() throws {
        let run = try DevRunCommand.parse(["--no-launch", "--frameworks", "--disable-console"])
        #expect(run.noLaunch)
        #expect(run.frameworks)
        #expect(run.console == false)
    }
}
