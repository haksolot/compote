import AVFoundation
import VideoToolbox

struct Failure: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

/// Camera frames, 1280x720 at 30 a second, encoded in H.264 by the device's encoder and dated
/// with their capture. They are as the sensor gives them: lying down when the phone stands.
final class Camera: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, @unchecked Sendable {
    /// Frames are skipped before they are encoded while more than this waits to be sent: late
    /// frames are of no use, and an encoded one can't be left out without breaking the next.
    private static let largestBacklog = 200_000

    private let connection: Connection
    private let session = AVCaptureSession()
    private let queue = DispatchQueue(label: "companion.camera", qos: .userInteractive)
    private var observers: [NSObjectProtocol] = []
    // Used on `queue` only.
    private var encoder: VTCompressionSession?
    private var skipped = 0

    init(_ connection: Connection) {
        self.connection = connection
    }

    func start(front: Bool) throws {
        guard
            let device = AVCaptureDevice.default(
                .builtInWideAngleCamera, for: .video, position: front ? .front : .back)
        else { throw Failure("this device has no such camera") }
        let input = try AVCaptureDeviceInput(device: device)
        let output = AVCaptureVideoDataOutput()
        output.videoSettings = [
            kCVPixelBufferPixelFormatTypeKey as String:
                kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        ]
        output.alwaysDiscardsLateVideoFrames = true
        output.setSampleBufferDelegate(self, queue: queue)

        session.beginConfiguration()
        guard session.canSetSessionPreset(.hd1280x720), session.canAddInput(input) else {
            session.commitConfiguration()
            throw Failure("the camera doesn't give 1280x720")
        }
        session.sessionPreset = .hd1280x720
        session.addInput(input)
        guard session.canAddOutput(output) else {
            session.commitConfiguration()
            throw Failure("the camera's frames can't be read")
        }
        session.addOutput(output)
        session.commitConfiguration()
        try device.lockForConfiguration()
        let rate = CMTime(value: 1, timescale: 30)
        if device.activeFormat.videoSupportedFrameRateRanges.contains(where: {
            $0.minFrameRate <= 30 && $0.maxFrameRate >= 30
        }) {
            device.activeVideoMinFrameDuration = rate
            device.activeVideoMaxFrameDuration = rate
        }
        device.unlockForConfiguration()

        observe(AVCaptureSession.wasInterruptedNotification) { [connection] note in
            let reason = (note.userInfo?[AVCaptureSessionInterruptionReasonKey] as? Int)
                .flatMap(AVCaptureSession.InterruptionReason.init)
            let name: String =
                switch reason {
                case .videoDeviceNotAvailableInBackground: "in the background"
                case .videoDeviceInUseByAnotherClient: "used by another app"
                case .videoDeviceNotAvailableWithMultipleForegroundApps: "several apps shown"
                case .videoDeviceNotAvailableDueToSystemPressure: "too hot or too busy"
                case .audioDeviceInUseByAnotherClient: "sound used by another app"
                default: "reason \(reason?.rawValue ?? 0)"
                }
            connection.event("interrupted", ["stream": "camera", "reason": name])
            Status.update { $0.camera = false }
        }
        observe(AVCaptureSession.interruptionEndedNotification) { [connection] _ in
            connection.event("interruption-ended", ["stream": "camera"])
            Status.update { $0.camera = true }
        }
        observe(AVCaptureSession.runtimeErrorNotification) { [connection] note in
            let error = note.userInfo?[AVCaptureSessionErrorKey] as? Error
            connection.event("failed", ["what": "camera", "reason": "\(error as Any)"])
        }

        // Shown before the first frame is taken.
        Status.update {
            $0.camera = true
            $0.frames = 0
        }
        session.startRunning()
        connection.event("started", ["stream": "camera", "running": session.isRunning])
    }

    private func observe(_ name: Notification.Name, _ act: @escaping (Notification) -> Void) {
        observers.append(
            NotificationCenter.default.addObserver(
                forName: name, object: session, queue: nil, using: act))
    }

    func stop() {
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        session.stopRunning()
        queue.sync { dropEncoder() }
        Status.update { $0.camera = false }
    }

    func captureOutput(
        _ output: AVCaptureOutput, didOutput sample: CMSampleBuffer,
        from _: AVCaptureConnection
    ) {
        guard let image = sample.imageBuffer, !connection.ended else { return }
        if connection.backlog > Self.largestBacklog {
            skipped += 1
            return
        }
        if skipped > 0 {
            connection.event("skipped", ["stream": "camera", "frames": skipped])
            skipped = 0
        }
        // The session's clock is normally the host clock already.
        var time = sample.presentationTimeStamp
        if let clock = session.synchronizationClock {
            time = CMSyncConvertTime(time, from: clock, to: CMClockGetHostTimeClock())
        }
        do {
            try encode(image, at: time)
        } catch {
            // iOS takes the encoder away in the background: the next frame gets a new one.
            dropEncoder()
            connection.event("encoder-lost", ["reason": "\(error)"])
        }
    }

    // MARK: - Encoding

    private func dropEncoder() {
        guard let encoder else { return }
        // Its last frames come out before this returns.
        VTCompressionSessionCompleteFrames(encoder, untilPresentationTimeStamp: .invalid)
        VTCompressionSessionInvalidate(encoder)
        self.encoder = nil
    }

    private func encode(_ image: CVImageBuffer, at time: CMTime) throws {
        let encoder = try encoder ?? makeEncoder(for: image)
        self.encoder = encoder
        let status = VTCompressionSessionEncodeFrame(
            encoder, imageBuffer: image, presentationTimeStamp: time, duration: .invalid,
            frameProperties: nil, infoFlagsOut: nil
        ) { [connection] status, _, sample in
            guard status == noErr, let sample, let frame = annexB(sample) else { return }
            connection.send(
                .video, flags: frame.key ? 1 : 0,
                time: DeviceClock.nanoseconds(sample.presentationTimeStamp), frame.data)
            Status.update { $0.frames += 1 }
        }
        guard status == noErr else { throw Failure("VideoToolbox error \(status)") }
    }

    private func makeEncoder(for image: CVImageBuffer) throws -> VTCompressionSession {
        var made: VTCompressionSession?
        let status = VTCompressionSessionCreate(
            allocator: nil,
            width: Int32(CVPixelBufferGetWidth(image)),
            height: Int32(CVPixelBufferGetHeight(image)),
            codecType: kCMVideoCodecType_H264,
            encoderSpecification: [
                kVTVideoEncoderSpecification_EnableLowLatencyRateControl: true
            ] as CFDictionary,
            imageBufferAttributes: nil, compressedDataAllocator: nil,
            outputCallback: nil, refcon: nil, compressionSessionOut: &made)
        guard status == noErr, let made else { throw Failure("VideoToolbox error \(status)") }
        let properties: [CFString: Any] = [
            kVTCompressionPropertyKey_RealTime: true,
            // A frame that waits for the next one is a frame late.
            kVTCompressionPropertyKey_AllowFrameReordering: false,
            kVTCompressionPropertyKey_ProfileLevel: kVTProfileLevel_H264_High_AutoLevel,
            kVTCompressionPropertyKey_AverageBitRate: 6_000_000,
            kVTCompressionPropertyKey_ExpectedFrameRate: 30,
            kVTCompressionPropertyKey_MaxKeyFrameInterval: 60,
        ]
        for (key, value) in properties {
            let status = VTSessionSetProperty(made, key: key, value: value as CFTypeRef)
            if status != noErr {
                connection.event("encoder-setting", ["key": key as String, "status": status])
            }
        }
        return made
    }
}

/// The frame as H.264 files and streams have it: start codes instead of VideoToolbox's lengths,
/// and the parameter sets before a keyframe.
private func annexB(_ sample: CMSampleBuffer) -> (data: Data, key: Bool)? {
    guard let block = sample.dataBuffer, let format = sample.formatDescription,
        let units = try? block.dataBytes()
    else { return nil }
    let startCode = Data([0, 0, 0, 1])
    let attachments =
        CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
        as? [[CFString: Any]]
    let key = attachments?.first?[kCMSampleAttachmentKey_NotSync] as? Bool != true

    var data = Data()
    if key {
        var count = 0
        CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            format, parameterSetIndex: 0, parameterSetPointerOut: nil,
            parameterSetSizeOut: nil, parameterSetCountOut: &count, nalUnitHeaderLengthOut: nil)
        for index in 0..<count {
            var set: UnsafePointer<UInt8>?
            var size = 0
            let status = CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                format, parameterSetIndex: index, parameterSetPointerOut: &set,
                parameterSetSizeOut: &size, parameterSetCountOut: nil,
                nalUnitHeaderLengthOut: nil)
            guard status == noErr, let set else { return nil }
            data += startCode
            data.append(set, count: size)
        }
    }
    // VideoToolbox's lengths have 4 bytes.
    var offset = 0
    while offset + 4 <= units.count {
        let length = Int(units.bigEndian(UInt32.self, at: offset))
        offset += 4
        guard length <= units.count - offset else { return nil }
        data += startCode
        data += units[units.startIndex + offset..<units.startIndex + offset + length]
        offset += length
    }
    return (data, key)
}
