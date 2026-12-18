import Foundation

package enum XToolCache {
    package static var directory: URL {
        let env = ProcessInfo.processInfo.environment
        if let tmpdir = env["XTL_TMPDIR"], !tmpdir.isEmpty {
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
