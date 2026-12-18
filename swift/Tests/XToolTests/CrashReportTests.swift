import Testing
@testable import XToolSupport

struct CrashReportTests {
    private let swiftCrash = """
    {"app_name":"Hello","timestamp":"2026-12-18 20:43:06.00 +0100","bundleID":"XTL-ABC.dev.you.Hello","name":"Hello","bug_type":"309"}
    {
      "procName" : "Hello",
      "exception" : {"codes":"0x0000000000000001, 0x0000000102a8c1f0","type":"EXC_BREAKPOINT","signal":"SIGTRAP"},
      "termination" : {"namespace":"SIGNAL","indicator":"Trace/BPT trap: 5","code":5},
      "faultingThread" : 0,
      "threads" : [
        {"triggered":true,"frames":[
          {"imageOffset":49648,"symbol":"closure #1 in ContentView.body.getter","symbolLocation":40,"imageIndex":0},
          {"imageOffset":123456,"imageIndex":1}
        ]},
        {"frames":[{"imageOffset":1,"imageIndex":1}]}
      ],
      "usedImages" : [{"name":"Hello"},{"name":"SwiftUI"}]
    }
    """

    @Test func parsesSwiftCrash() throws {
        let report = try CrashReport(contents: swiftCrash)
        #expect(report.process == "Hello")
        #expect(report.bundleID == "XTL-ABC.dev.you.Hello")
        #expect(report.exceptionType == "EXC_BREAKPOINT")
        #expect(report.signal == "SIGTRAP")
        #expect(report.termination == "Trace/BPT trap: 5")
        #expect(report.crashedThread == 0)
        #expect(report.frames == [
            .init(image: "Hello", symbol: "closure #1 in ContentView.body.getter", symbolOffset: 40, imageOffset: 49648),
            .init(image: "SwiftUI", symbol: nil, symbolOffset: nil, imageOffset: 123456),
        ])
    }

    @Test func summarizesCrash() throws {
        let summary = try CrashReport(contents: swiftCrash).summary()
        #expect(summary.contains("Hello crashed: EXC_BREAKPOINT (SIGTRAP)"))
        #expect(summary.contains(">  0 Hello   closure #1 in ContentView.body.getter + 40"))
        #expect(summary.contains("   1 SwiftUI 0x1e240"))
    }

    @Test func prefersExceptionBacktrace() throws {
        let report = try CrashReport(contents: """
        {"name":"Hello"}
        {"exception":{"type":"EXC_CRASH","signal":"SIGABRT"},"faultingThread":0,
         "threads":[{"frames":[{"imageOffset":1,"imageIndex":0,"symbol":"__pthread_kill"}]}],
         "lastExceptionBacktrace":[{"imageOffset":2,"imageIndex":1,"symbol":"objc_exception_throw"}],
         "usedImages":[{"name":"libsystem_kernel.dylib"},{"name":"libobjc.A.dylib"}]}
        """)
        #expect(report.frames.map(\.symbol) == ["objc_exception_throw"])
    }

    @Test func rejectsOtherFiles() {
        #expect(throws: CrashReportError.self) { try CrashReport(contents: "not json") }
    }
}
