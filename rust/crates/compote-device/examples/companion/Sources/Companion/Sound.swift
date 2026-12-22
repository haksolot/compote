import AVFoundation

/// The microphone, as 16-bit mono PCM at the hardware's rate, and the speaker. They share an
/// engine, apart from the camera's session: iOS interrupts that one whole in the background.
final class Sound: @unchecked Sendable {
    private let connection: Connection
    private let microphone: Bool
    private let speaker: AVAudioFormat?
    /// Where everything here runs, except what the engine calls.
    private let queue: DispatchQueue
    private let sender = DispatchQueue(label: "companion.microphone", qos: .userInteractive)
    private var engine: AVAudioEngine?
    private var player: AVAudioPlayerNode?
    private var observers: [NSObjectProtocol] = []
    /// Changes with each engine: what an old one still says is ignored.
    private var generation = 0

    init(
        _ connection: Connection, microphone: Bool, speaker: AVAudioFormat?,
        on queue: DispatchQueue
    ) {
        self.connection = connection
        self.microphone = microphone
        self.speaker = speaker
        self.queue = queue
    }

    func start() throws {
        observe()
        try run()
    }

    private func run() throws {
        let session = AVAudioSession.sharedInstance()
        if microphone {
            // Without defaultToSpeaker, playing while recording goes to the earpiece.
            try session.setCategory(
                speaker == nil ? .record : .playAndRecord, mode: .default,
                options: speaker == nil ? [] : [.defaultToSpeaker])
        } else {
            try session.setCategory(.playback)
        }
        try session.setPreferredSampleRate(48_000)
        try session.setPreferredIOBufferDuration(0.005)
        try session.setActive(true)

        let engine = AVAudioEngine()
        self.engine = engine
        var started: [[String: Any]] = []
        if microphone {
            let format = engine.inputNode.inputFormat(forBus: 0)
            guard format.sampleRate > 0 else { throw Failure("the microphone has no format") }
            let sink = AVAudioSinkNode { [connection, sender] stamp, count, buffers in
                // Copying here is more than a real-time thread should do; it is enough to
                // measure. A tap would be simpler, but gives sound by 100 ms at least.
                let time = DeviceClock.nanoseconds(hostTime: stamp.pointee.mHostTime)
                guard let samples = buffers.pointee.mBuffers.mData else { return noErr }
                let floats = UnsafeBufferPointer(
                    start: samples.assumingMemoryBound(to: Float.self), count: Int(count))
                var data = Data(capacity: floats.count * 2)
                for float in floats {
                    let value = Int16(max(-1, min(1, float)) * 32767)
                    withUnsafeBytes(of: value.littleEndian) { data.append(contentsOf: $0) }
                }
                sender.async {
                    connection.send(.audio, time: time, data)
                    let size = data.count
                    Status.update { $0.soundBytes += size }
                }
                return noErr
            }
            engine.attach(sink)
            engine.connect(engine.inputNode, to: sink, format: format)
            started.append([
                "stream": "microphone", "rate": Int(format.sampleRate), "channels": 1,
                "latency_ms": session.inputLatency * 1000,
            ])
        }
        var player: AVAudioPlayerNode?
        if let speaker {
            let node = AVAudioPlayerNode()
            engine.attach(node)
            engine.connect(node, to: engine.mainMixerNode, format: speaker)
            player = node
            started.append(["stream": "speaker", "latency_ms": session.outputLatency * 1000])
        }
        self.player = player
        engine.prepare()

        // Shown before the first sound is taken.
        Status.update { [microphone] in
            $0.microphone = microphone
            $0.speaker = player != nil
        }
        // Before the engine starts, so that the format arrives ahead of the sound.
        for var event in started {
            event["buffer_ms"] = session.ioBufferDuration * 1000
            connection.event("started", event)
        }
        try engine.start()
        player?.play()
    }

    /// Plays a piece of the computer's sound after those before it, and says when it was heard.
    func play(_ message: Message) {
        guard let player, let speaker, engine?.isRunning == true else { return }
        let channels = Int(speaker.channelCount)
        let frames = message.payload.count / 2 / channels
        guard frames > 0,
            let buffer = AVAudioPCMBuffer(
                pcmFormat: speaker, frameCapacity: AVAudioFrameCount(frames)),
            let to = buffer.floatChannelData
        else { return }
        buffer.frameLength = AVAudioFrameCount(frames)
        message.payload.withUnsafeBytes { bytes in
            for frame in 0..<frames {
                for channel in 0..<channels {
                    let value = bytes.loadUnaligned(
                        fromByteOffset: (frame * channels + channel) * 2, as: Int16.self)
                    to[channel][frame] = Float(Int16(littleEndian: value)) / 32768
                }
            }
        }
        let duration = UInt64(Double(frames) / speaker.sampleRate * 1e9)
        let current = generation
        // dataPlayedBack counts the way to the loudspeaker, by iOS's own estimate.
        player.scheduleBuffer(buffer, completionCallbackType: .dataPlayedBack) { [self] _ in
            let end = DeviceClock.now()
            queue.async { [self] in
                // Also called for what a stopped player never played.
                guard current == generation else { return }
                connection.send(.played, time: end - duration, message.time.bigEndianData)
            }
        }
    }

    private func halt() {
        generation += 1
        player?.stop()
        engine?.stop()
        player = nil
        engine = nil
        Status.update {
            $0.microphone = false
            $0.speaker = false
        }
    }

    func stop() {
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        halt()
        try? AVAudioSession.sharedInstance().setActive(
            false, options: .notifyOthersOnDeactivation)
    }

    private func restart() {
        // Stopped in the meantime.
        guard !observers.isEmpty else { return }
        halt()
        do {
            try run()
        } catch {
            connection.event("failed", ["what": "sound", "reason": "\(error)"])
        }
    }

    private func observe() {
        let center = NotificationCenter.default
        func observe(_ name: Notification.Name, _ act: @escaping (Notification) -> Void) {
            observers.append(center.addObserver(forName: name, object: nil, queue: nil, using: act))
        }
        observe(AVAudioSession.interruptionNotification) { [self] note in
            let type = (note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt)
                .flatMap(AVAudioSession.InterruptionType.init)
            if type == .began {
                connection.event("interrupted", ["stream": "sound"])
                Status.update {
                    $0.microphone = false
                    $0.speaker = false
                }
            } else {
                connection.event("interruption-ended", ["stream": "sound"])
                queue.async { self.restart() }
            }
        }
        observe(AVAudioSession.routeChangeNotification) { [connection] _ in
            let route = AVAudioSession.sharedInstance().currentRoute
            connection.event(
                "route",
                [
                    "inputs": route.inputs.map(\.portType.rawValue),
                    "outputs": route.outputs.map(\.portType.rawValue),
                ])
        }
        // Headphones plugged in, for instance: the engine stops and has to be built again.
        observe(.AVAudioEngineConfigurationChange) { [self] _ in
            queue.async {
                guard let engine = self.engine, !engine.isRunning else { return }
                self.connection.event("engine-changed")
                self.restart()
            }
        }
    }
}
