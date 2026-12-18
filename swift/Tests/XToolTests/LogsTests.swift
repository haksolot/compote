import Testing
@testable import XToolSupport

struct LogsTests {
    @Test func splitsOnNewlinesAndNulBytes() {
        var splitter = SyslogLineSplitter()
        #expect(splitter.feed(Array("first\nsec".utf8)) == ["first"])
        #expect(splitter.feed(Array("ond\0third\n".utf8)) == ["second", "third"])
        #expect(splitter.feed(Array("\n\n".utf8)).isEmpty)
    }

    @Test func decodesMetaEscapes() {
        // "é" is 0xC3 0xA9, which vis(3) writes as \M-C\M-) (0x43 | 0x80, 0x29 | 0x80)
        #expect(SyslogLineSplitter.decode(Array(#"Compot\M-C\M-) sur Linux"#.utf8)) == "Compoté sur Linux")
        // \M^ encodes meta-control characters: 0x80 = ('@' ^ 0x40) | 0x80
        #expect(SyslogLineSplitter.decode(Array(#"\M^@"#.utf8)) == String(decoding: [0x80], as: UTF8.self))
        #expect(SyslogLineSplitter.decode(Array(#"plain \n text"#.utf8)) == #"plain \n text"#)
    }

    @Test func parsesHeader() throws {
        let entry = try #require(SyslogParser.parse(
            "Dec 18 20:25:05 iPhone Hello(UIKitCore)[1234] <Notice>: Tapped 3 times"
        ))
        #expect(entry == SyslogEntry(
            time: "Dec 18 20:25:05", process: "Hello", subsystem: "UIKitCore",
            pid: 1234, level: "Notice", message: "Tapped 3 times"
        ))
    }

    @Test func parsesHeaderWithoutSubsystemAndPaddedDay() throws {
        let entry = try #require(SyslogParser.parse("Dec  8 09:01:02 iPhone backboardd[57] <Error>: oops"))
        #expect(entry.process == "backboardd")
        #expect(entry.subsystem == nil)
        #expect(entry.level == "Error")
    }

    @Test func rejectsLinesWithoutHeader() {
        #expect(SyslogParser.parse("  continuation of a message") == nil)
    }

    @Test func filtersByProcessAndKeepsContinuations() {
        var filter = SyslogFilter(processName: "Hello", match: nil)
        #expect(filter.accept("Dec 18 20:25:05 iPhone SpringBoard[10] <Notice>: other") == nil)
        #expect(filter.accept("second line of SpringBoard's message") == nil)
        #expect(filter.accept("Dec 18 20:25:06 iPhone Hello[1234] <Notice>: mine")?.message == "mine")
        #expect(filter.accept("second line of mine")?.message == "second line of mine")
    }

    @Test func hidesFrameworkMessagesUnlessAsked() {
        var appOnly = SyslogFilter(processName: "Hello", match: nil, includeFrameworks: false)
        #expect(appOnly.accept("Dec 18 20:25:05 iPhone Hello(UIKitCore)[1] <Notice>: event") == nil)
        #expect(appOnly.accept("continuation of the UIKit message") == nil)
        #expect(appOnly.accept("Dec 18 20:25:05 iPhone Hello[1] <Notice>: mine")?.message == "mine")
        #expect(appOnly.accept("Dec 18 20:25:05 iPhone Hello(Hello)[1] <Notice>: also mine") != nil)

        var everything = SyslogFilter(processName: "Hello", match: nil, includeFrameworks: true)
        #expect(everything.accept("Dec 18 20:25:05 iPhone Hello(UIKitCore)[1] <Notice>: event") != nil)
    }

    @Test func filtersByText() {
        var filter = SyslogFilter(processName: nil, match: "TAPPED")
        #expect(filter.accept("Dec 18 20:25:05 iPhone Hello[1] <Notice>: tapped once") != nil)
        #expect(filter.accept("Dec 18 20:25:05 iPhone Hello[1] <Notice>: launched") == nil)
    }

    @Test func findsAppsByBundleIDPrefixedIDOrExecutable() {
        let apps = [
            InstalledApps.App(bundleID: "com.apple.Maps", executable: "Maps"),
            InstalledApps.App(bundleID: "XTL-3F3S2CJA.dev.you.Hello", executable: "Hello"),
        ]
        #expect(InstalledApps.find("com.apple.Maps", in: apps)?.executable == "Maps")
        #expect(InstalledApps.find("dev.you.Hello", in: apps)?.executable == "Hello")
        #expect(InstalledApps.find("Hello", in: apps)?.bundleID == "XTL-3F3S2CJA.dev.you.Hello")
        #expect(InstalledApps.find("Maps", in: apps)?.bundleID == "com.apple.Maps")
        #expect(InstalledApps.find("you.Hello.Other", in: apps) == nil)
    }

    @Test func formatsEntry() {
        let formatter = SyslogFormatter(style: TerminalStyle(enabled: false))
        let entry = SyslogEntry(
            time: "Dec 18 20:25:05", process: "Hello", subsystem: nil,
            pid: 42, level: "Error", message: "boom"
        )
        #expect(formatter.format(entry) == "20:25:05 Hello[42] error boom")
    }
}
