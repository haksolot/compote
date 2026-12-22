import AVFoundation
import UIKit

/// Listens on the device's loopback address, which compote reaches over USB and the network
/// doesn't, and serves one computer at a time.
final class Server: @unchecked Sendable {
    static let shared = Server()

    private let lock = NSLock()
    private var session: Session?
    private var renew = false

    func start(token: String, port: UInt16) {
        watchApp()
        let thread = Thread { [self] in
            while true {
                guard let listener = listen(port: port) else {
                    Status.update { $0.message = "Port \(port) can't be opened; trying again." }
                    sleep(1)
                    continue
                }
                Status.update { $0.message = "Waiting for the computer on 127.0.0.1:\(port)" }
                accept(from: listener, token: token)
                Darwin.close(listener)
            }
        }
        thread.qualityOfService = .userInteractive
        thread.start()
    }

    private func listen(port: UInt16) -> Int32? {
        let listener = socket(AF_INET, SOCK_STREAM, 0)
        guard listener >= 0 else { return nil }
        var one: Int32 = 1
        setsockopt(
            listener, SOL_SOCKET, SO_REUSEADDR, &one, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = port.bigEndian
        // Not INADDR_ANY: nothing on the network can connect.
        address.sin_addr.s_addr = INADDR_LOOPBACK.bigEndian
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(listener, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bound == 0, Darwin.listen(listener, 1) == 0 else {
            Darwin.close(listener)
            return nil
        }
        return listener
    }

    /// Serves who connects, one after the other, until the listener has to be made again.
    private func accept(from listener: Int32, token: String) {
        while true {
            var ready = pollfd(fd: listener, events: Int16(POLLIN), revents: 0)
            let count = poll(&ready, 1, 500)
            if count < 0 && errno == EINTR { continue }
            if count == 0 {
                // iOS takes the sockets of a suspended app away, so a new one is made after. Not
                // while a connection waits: closing the listener would drop it. If the listener
                // is dead, accept fails below and a new one is made too.
                if lock.withLock({ let was = renew; renew = false; return was }) { return }
                continue
            }
            var peer = sockaddr_in()
            var size = socklen_t(MemoryLayout<sockaddr_in>.size)
            let socket = withUnsafeMutablePointer(to: &peer) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    Darwin.accept(listener, $0, &size)
                }
            }
            guard socket >= 0 else { return }
            let from = String(cString: inet_ntoa(peer.sin_addr))
            serve(Connection(socket: socket), from: from, token: token)
        }
    }

    private func serve(_ connection: Connection, from: String, token: String) {
        defer { connection.close() }
        guard greet(connection, from: from, token: token) else { return }
        // The computer pings every 500 ms: a longer silence means that it is gone, even when
        // nothing closed the connection.
        connection.setTimeout(seconds: 5)
        let session = Session(connection)
        lock.withLock { self.session = session }
        Status.update {
            $0.connected = true
            $0.problem = nil
            $0.message = "Connected to the computer, from \(from)"
        }
        while let message = connection.receive() {
            let now = DeviceClock.now()
            switch message.kind {
            case .ping:
                connection.send(.pong, message.time.bigEndianData + now.bigEndianData)
            case .start:
                session.start(message.json)
            case .play:
                session.play(message)
            default:
                break
            }
        }
        lock.withLock { self.session = nil }
        // Before anything else can connect.
        session.stop()
        Status.update {
            $0.connected = false
            $0.message = "The computer left. Waiting for it."
        }
    }

    /// Whoever connects has to prove that it launched the app: any app of the device can
    /// reach this port.
    private func greet(_ connection: Connection, from: String, token: String) -> Bool {
        guard let hello = connection.receive(), hello.kind == .hello,
            let computer = hello.json["nonce"] as? String
        else { return false }
        let nonce = UUID().uuidString
        connection.send(
            .hello,
            json: [
                "protocol": protocolVersion,
                "nonce": nonce,
                "proof": Proof.ofApp(token: token, computer: computer, app: nonce),
                "from": from,
                "system": UIDevice.current.systemVersion,
                "environment": (Bundle.main.object(forInfoDictionaryKey: "CompoteEnvironment")
                    as? [String: Any])?["Name"] as? String ?? "none",
            ])
        guard let answer = connection.receive(), answer.kind == .proof,
            let proof = answer.json["proof"] as? String
        else { return false }
        return Proof.isOfComputer(proof, token: token, computer: computer, app: nonce)
    }

    /// Tells the computer when the app leaves the screen and when the phone locks.
    private func watchApp() {
        let phases: [(Notification.Name, String)] = [
            (UIApplication.didBecomeActiveNotification, "active"),
            (UIApplication.willResignActiveNotification, "inactive"),
            (UIApplication.didEnterBackgroundNotification, "background"),
            (UIApplication.willEnterForegroundNotification, "foreground"),
            // Only on a phone with a passcode.
            (UIApplication.protectedDataWillBecomeUnavailableNotification, "locked"),
            (UIApplication.protectedDataDidBecomeAvailableNotification, "unlocked"),
        ]
        for (name, phase) in phases {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) {
                [self] _ in
                lock.withLock {
                    session?.connection.event("phase", ["phase": phase])
                    if phase == "foreground" { renew = true }
                }
            }
        }
    }
}

/// What one computer asked for.
final class Session: @unchecked Sendable {
    let connection: Connection
    /// Starting and stopping happen here, one at a time.
    private let queue = DispatchQueue(label: "companion.session", qos: .userInteractive)
    private var camera: Camera?
    private var sound: Sound?
    private var stopped = false

    init(_ connection: Connection) {
        self.connection = connection
    }

    func start(_ request: [String: Any]) {
        if let side = request["camera"] as? String {
            AVCaptureDevice.requestAccess(for: .video) { [self] granted in
                connection.event("permission", ["of": "camera", "granted": granted])
                guard granted else {
                    return Status.update { $0.problem = "The camera is refused in Settings." }
                }
                // The computer may have left while the question was on the screen.
                queue.async { [self] in
                    guard !stopped, camera == nil else { return }
                    let camera = Camera(connection)
                    self.camera = camera
                    attempt("camera") { try camera.start(front: side == "front") }
                }
            }
        }

        let speaker = (request["speaker"] as? [String: Any]).flatMap { speaker -> AVAudioFormat? in
            guard let rate = speaker["rate"] as? Double,
                let channels = speaker["channels"] as? Int
            else { return nil }
            return AVAudioFormat(
                standardFormatWithSampleRate: rate, channels: AVAudioChannelCount(channels))
        }
        guard request["microphone"] as? Bool == true else {
            if let speaker { startSound(microphone: false, speaker: speaker) }
            return
        }
        AVAudioApplication.requestRecordPermission { [self] granted in
            connection.event("permission", ["of": "microphone", "granted": granted])
            if !granted {
                Status.update { $0.problem = "The microphone is refused in Settings." }
            }
            if granted || speaker != nil {
                startSound(microphone: granted, speaker: speaker)
            }
        }
    }

    private func startSound(microphone: Bool, speaker: AVAudioFormat?) {
        queue.async { [self] in
            guard !stopped, sound == nil else { return }
            let sound = Sound(connection, microphone: microphone, speaker: speaker, on: queue)
            self.sound = sound
            attempt("sound") { try sound.start() }
        }
    }

    private func attempt(_ what: String, _ start: () throws -> Void) {
        do {
            try start()
        } catch {
            connection.event("failed", ["what": what, "reason": "\(error)"])
            Status.update { $0.problem = "The \(what) can't start: \(error.localizedDescription)" }
        }
    }

    func play(_ message: Message) {
        queue.async { [self] in sound?.play(message) }
    }

    /// Returns once nothing is captured any more.
    func stop() {
        queue.sync {
            stopped = true
            camera?.stop()
            sound?.stop()
            camera = nil
            sound = nil
        }
    }
}
