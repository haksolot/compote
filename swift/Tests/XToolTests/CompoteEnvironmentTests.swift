import Foundation
import Testing
@testable import XUtils

struct CompoteEnvironmentTests {
    @Test func readsTheCompoteName() {
        #expect(CompoteEnvironment.value("HTTP_PROXY", in: ["COMPOTE_HTTP_PROXY": "localhost:8080"]) == "localhost:8080")
    }

    @Test func readsTheXTLNameAsAnAlias() {
        #expect(CompoteEnvironment.value("HTTP_PROXY", in: ["XTL_HTTP_PROXY": "localhost:9090"]) == "localhost:9090")
    }

    @Test func compoteWinsWhenBothAreSet() {
        let env = ["COMPOTE_ANISETTE_PROVIDER": "local", "XTL_ANISETTE_PROVIDER": "omnisette"]
        #expect(CompoteEnvironment.value("ANISETTE_PROVIDER", in: env) == "local")
    }

    @Test func compoteWinsEvenWhenEmpty() {
        // An explicitly set COMPOTE_ variable overrides the old name, even to clear it.
        let env = ["COMPOTE_TMPDIR": "", "XTL_TMPDIR": "/tmp/old"]
        #expect(CompoteEnvironment.value("TMPDIR", in: env) == "")
    }

    @Test func neitherSet() {
        #expect(CompoteEnvironment.value("DEBUG_ERRORS", in: ["PATH": "/bin"]) == nil)
    }

    @Test func cacheDirectoryHonoursCompoteTmpdirOverXTL() {
        let env = ["COMPOTE_TMPDIR": "/tmp/new", "XTL_TMPDIR": "/tmp/old"]
        #expect(XToolCache.directory(environment: env).path == "/tmp/new/sh.compote")
    }

    @Test func cacheDirectoryStillHonoursXTLTmpdir() {
        #expect(XToolCache.directory(environment: ["XTL_TMPDIR": "/tmp/old"]).path == "/tmp/old/sh.compote")
    }
}
