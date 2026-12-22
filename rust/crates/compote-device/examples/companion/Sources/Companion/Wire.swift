import CoreMedia
import CryptoKit
import Foundation

/// The messages of `compote_device::companion::wire`, which describes them.
enum Kind: UInt8 {
    case hello = 1
    case proof = 2
    case start = 3
    case ping = 4
    case play = 5
    case video = 0x81
    case audio = 0x82
    case pong = 0x83
    case played = 0x84
    case event = 0x85
}

struct Message {
    var kind: Kind
    var flags: UInt8 = 0
    var time: UInt64 = 0
    var payload = Data()

    var json: [String: Any] {
        (try? JSONSerialization.jsonObject(with: payload)) as? [String: Any] ?? [:]
    }
}

let protocolVersion = 1

/// The clock that AVFoundation dates frames and sound with, in nanoseconds.
enum DeviceClock {
    static func now() -> UInt64 {
        nanoseconds(CMClockGetTime(CMClockGetHostTimeClock()))
    }

    static func nanoseconds(_ time: CMTime) -> UInt64 {
        let scaled = CMTimeConvertScale(
            time, timescale: 1_000_000_000, method: .roundHalfAwayFromZero)
        return UInt64(max(0, scaled.value))
    }

    static func nanoseconds(hostTime: UInt64) -> UInt64 {
        nanoseconds(CMClockMakeHostTimeFromSystemUnits(hostTime))
    }
}

/// Both sides prove that they hold the token without sending it.
enum Proof {
    private static func text(_ side: String, _ computer: String, _ app: String) -> Data {
        Data("\(side):\(computer):\(app)".utf8)
    }

    static func ofApp(token: String, computer: String, app: String) -> String {
        HMAC<SHA256>.authenticationCode(
            for: text("app", computer, app), using: SymmetricKey(data: Data(token.utf8))
        )
        .map { String(format: "%02x", $0) }
        .joined()
    }

    static func isOfComputer(_ proof: String, token: String, computer: String, app: String) -> Bool {
        var bytes = Data()
        var rest = Substring(proof)
        while rest.count >= 2 {
            guard let byte = UInt8(rest.prefix(2), radix: 16) else { return false }
            bytes.append(byte)
            rest = rest.dropFirst(2)
        }
        return HMAC<SHA256>.isValidAuthenticationCode(
            bytes, authenticating: text("computer", computer, app),
            using: SymmetricKey(data: Data(token.utf8)))
    }
}

extension FixedWidthInteger {
    var bigEndianData: Data { withUnsafeBytes(of: bigEndian) { Data($0) } }
}

extension Data {
    func bigEndian<T: FixedWidthInteger>(_ type: T.Type, at offset: Int) -> T {
        var value = T.zero
        for byte in self[startIndex + offset..<startIndex + offset + MemoryLayout<T>.size] {
            value = value << 8 | T(truncatingIfNeeded: byte)
        }
        return value
    }
}

/// A connected socket. Reads block the thread that asks; writes are queued.
final class Connection: @unchecked Sendable {
    private let socket: Int32
    private let writer = DispatchQueue(label: "companion.writer", qos: .userInteractive)
    private let lock = NSLock()
    private var queued = 0
    private var over = false

    init(socket: Int32) {
        self.socket = socket
        var one: Int32 = 1
        let size = socklen_t(MemoryLayout<Int32>.size)
        setsockopt(socket, SOL_SOCKET, SO_NOSIGPIPE, &one, size)
        setsockopt(socket, IPPROTO_TCP, TCP_NODELAY, &one, size)
        setTimeout(seconds: 3)
    }

    /// How long a read may wait before it fails.
    func setTimeout(seconds: Int) {
        var time = timeval(tv_sec: seconds, tv_usec: 0)
        setsockopt(socket, SOL_SOCKET, SO_RCVTIMEO, &time, socklen_t(MemoryLayout<timeval>.size))
    }

    /// Bytes given to `send` that the network has not taken yet.
    var backlog: Int { lock.withLock { queued } }
    var ended: Bool { lock.withLock { over } }

    func send(_ kind: Kind, flags: UInt8 = 0, time: UInt64 = DeviceClock.now(), _ payload: Data) {
        var bytes = Data([kind.rawValue, flags, 0, 0])
        bytes += UInt32(payload.count).bigEndianData + time.bigEndianData + payload
        lock.withLock { queued += bytes.count }
        writer.async { [self] in
            if !ended && !write(bytes) { end() }
            lock.withLock { queued -= bytes.count }
        }
    }

    func send(_ kind: Kind, json: [String: Any]) {
        guard let payload = try? JSONSerialization.data(withJSONObject: json) else { return }
        send(kind, payload)
    }

    func event(_ name: String, _ details: [String: Any] = [:]) {
        send(.event, json: details.merging(["event": name]) { $1 })
    }

    private func write(_ bytes: Data) -> Bool {
        bytes.withUnsafeBytes { buffer in
            var sent = 0
            while sent < buffer.count {
                let count = Darwin.send(socket, buffer.baseAddress! + sent, buffer.count - sent, 0)
                if count < 0 && errno == EINTR { continue }
                guard count > 0 else { return false }
                sent += count
            }
            return true
        }
    }

    private func read(_ count: Int) -> Data? {
        var bytes = Data(count: count)
        let whole = bytes.withUnsafeMutableBytes { buffer in
            var got = 0
            while got < count {
                let read = recv(socket, buffer.baseAddress! + got, count - got, 0)
                if read < 0 && errno == EINTR { continue }
                guard read > 0 else { return false }
                got += read
            }
            return true
        }
        return whole ? bytes : nil
    }

    /// The next message, or nil at the end, after the timeout, or when it is no message.
    func receive() -> Message? {
        guard let header = read(16), let kind = Kind(rawValue: header[0]) else { return nil }
        let length = Int(header.bigEndian(UInt32.self, at: 4))
        // The computer sends 20 ms of sound at most.
        guard length <= 1 << 16, let payload = length == 0 ? Data() : read(length) else {
            return nil
        }
        return Message(
            kind: kind, flags: header[1], time: header.bigEndian(UInt64.self, at: 8),
            payload: payload)
    }

    /// Makes the read and the writes under way fail.
    func end() {
        lock.withLock { over = true }
        shutdown(socket, SHUT_RDWR)
    }

    /// Ends and waits for the writes; nothing may be sent afterwards.
    func close() {
        end()
        writer.sync {}
        Darwin.close(socket)
    }
}
