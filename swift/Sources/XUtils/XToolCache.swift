import Foundation

package enum XToolCache {
    package static var directory: URL {
        directory(environment: ProcessInfo.processInfo.environment)
    }

    package static func directory(environment env: [String: String]) -> URL {
        if let tmpdir = CompoteEnvironment.value("TMPDIR", in: env), !tmpdir.isEmpty {
            return URL(fileURLWithPath: tmpdir).appendingPathComponent("sh.compote")
        }
        #if os(Linux)
        let xdgCache: URL
        if let xdgCachePath = env["XDG_CACHE_HOME"],
           (xdgCachePath as NSString).isAbsolutePath {
            xdgCache = URL(filePath: xdgCachePath)
        } else {
            xdgCache = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".cache")
        }
        return xdgCache.appending(component: "compote")
        #else
        return URL.cachesDirectory.appending(component: "sh.compote")
        #endif
    }
}
