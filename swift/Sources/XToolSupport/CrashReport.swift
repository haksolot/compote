import Foundation

/// A crash report in iOS's `.ips` format: a one-line JSON header, then a JSON body.
struct CrashReport: Sendable {
    struct Frame: Sendable, Equatable {
        var image: String
        var symbol: String?
        var symbolOffset: Int?
        var imageOffset: Int
    }

    var process: String
    var bundleID: String?
    var timestamp: String?
    var exceptionType: String?
    var signal: String?
    var termination: String?
    var crashedThread: Int?
    var frames: [Frame]

    init(contents: String) throws {
        guard let newline = contents.firstIndex(of: "\n") else {
            throw CrashReportError.notIPS
        }
        guard let header = try JSONSerialization.jsonObject(with: Data(contents[..<newline].utf8)) as? [String: Any],
              let body = try JSONSerialization.jsonObject(with: Data(contents[newline...].utf8)) as? [String: Any]
        else { throw CrashReportError.notIPS }

        process = header["name"] as? String ?? header["app_name"] as? String ?? body["procName"] as? String ?? "?"
        bundleID = header["bundleID"] as? String
        timestamp = header["timestamp"] as? String

        let exception = body["exception"] as? [String: Any]
        exceptionType = exception?["type"] as? String
        signal = exception?["signal"] as? String
        let termination = body["termination"] as? [String: Any]
        self.termination = termination?["indicator"] as? String

        let images = (body["usedImages"] as? [[String: Any]] ?? []).map { $0["name"] as? String ?? "???" }
        func frames(_ raw: [[String: Any]]) -> [Frame] {
            raw.map { frame in
                let index = frame["imageIndex"] as? Int ?? -1
                return Frame(
                    image: images.indices.contains(index) ? images[index] : "???",
                    symbol: frame["symbol"] as? String,
                    symbolOffset: frame["symbolLocation"] as? Int,
                    imageOffset: frame["imageOffset"] as? Int ?? 0
                )
            }
        }

        let threads = body["threads"] as? [[String: Any]] ?? []
        let faulting = body["faultingThread"] as? Int ?? threads.firstIndex { $0["triggered"] as? Bool == true }
        crashedThread = faulting
        // An uncaught Objective-C exception records where it was thrown separately.
        if let backtrace = body["lastExceptionBacktrace"] as? [[String: Any]], !backtrace.isEmpty {
            self.frames = frames(backtrace)
        } else if let faulting, threads.indices.contains(faulting) {
            self.frames = frames(threads[faulting]["frames"] as? [[String: Any]] ?? [])
        } else {
            self.frames = []
        }
    }

    /// A short summary: what happened and the crashed thread's backtrace.
    func summary(appImage: String? = nil, maxFrames: Int = 25) -> String {
        var lines: [String] = []
        let what = [exceptionType, signal.map { "(\($0))" }].compactMap { $0 }.joined(separator: " ")
        lines.append("\(process) crashed\(what.isEmpty ? "" : ": \(what)")")
        if let termination, termination != signal {
            lines.append("Termination: \(termination)")
        }
        if !frames.isEmpty {
            lines.append("Thread \(crashedThread.map(String.init) ?? "?"):")
            let width = min(frames.map(\.image.count).max() ?? 0, 28)
            for (index, frame) in frames.prefix(maxFrames).enumerated() {
                let marker = frame.image == (appImage ?? process) ? ">" : " "
                let image = frame.image.padding(toLength: width, withPad: " ", startingAt: 0)
                let location = frame.symbol.map { symbol in
                    "\(symbol) + \(frame.symbolOffset ?? 0)"
                } ?? String(format: "0x%x", frame.imageOffset)
                lines.append("\(marker)\(String(index).leftPadded(to: 3)) \(image) \(location)")
            }
            if frames.count > maxFrames {
                lines.append("     … \(frames.count - maxFrames) more frames")
            }
        }
        return lines.joined(separator: "\n")
    }
}

enum CrashReportError: Error, CustomStringConvertible {
    case notIPS

    var description: String { "Not a crash report in .ips format." }
}

extension String {
    fileprivate func leftPadded(to width: Int) -> String {
        count >= width ? self : String(repeating: " ", count: width - count) + self
    }
}
