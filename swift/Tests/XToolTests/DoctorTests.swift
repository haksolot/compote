import Dependencies
import XUtils
import Testing
@testable import XToolSupport

struct DoctorTests {
    private let report = DoctorReport(style: TerminalStyle(enabled: false))

    @Test func formatsPassingCheck() {
        #expect(report.format(.ok("Swift 6.4.4")) == "  ✓ Swift 6.4.4")
    }

    @Test func formatsDetailAndFix() {
        let check = DoctorCheck.fail("Not logged in", detail: "No saved login.", fix: "Run `compote auth`")
        #expect(report.format(check) == """
              ✗ Not logged in
                No saved login.
                → Run `compote auth`
            """)
    }

    @Test func formatsWarning() {
        #expect(report.format(.warn("No device connected")) == "  ! No device connected")
    }

    @Test func colorsOnlyWhenEnabled() {
        let colored = TerminalStyle(enabled: true)
        #expect(colored.red("x") == "\u{1B}[31mx\u{1B}[0m")
        #expect(TerminalStyle(enabled: false).red("x") == "x")
    }

    @Test func detectsFailures() async {
        var report = DoctorReport(style: TerminalStyle(enabled: false))
        #expect(!report.hasFailures)
        await withDependencies {
            $0.out = .init { _, _, _ in }
        } operation: {
            await report.section("Test") { [.ok("a"), .warn("b")] }
        }
        #expect(!report.hasFailures)
        await withDependencies {
            $0.out = .init { _, _, _ in }
        } operation: {
            await report.section("Test") { [.fail("c")] }
        }
        #expect(report.hasFailures)
    }
}
