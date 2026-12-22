import Observation
import SwiftUI

/// What the screen shows. Changed on the main thread only.
@Observable
final class Status: @unchecked Sendable {
    static let shared = Status()

    var message = "Start it from the computer:\ncompote companion"
    var connected = false
    var camera = false
    var microphone = false
    var speaker = false
    var frames = 0
    var soundBytes = 0
    var problem: String?

    static func update(_ change: @escaping (Status) -> Void) {
        DispatchQueue.main.async { change(shared) }
    }
}

struct ContentView: View {
    let status: Status

    private var capturing: Bool { status.camera || status.microphone }

    var body: some View {
        VStack(alignment: .leading, spacing: 28) {
            Label(
                capturing ? "Sending to the computer" : "Nothing is captured",
                systemImage: capturing ? "record.circle.fill" : "circle"
            )
            .font(.title2.bold())
            .foregroundStyle(capturing ? .red : .secondary)

            row("Camera", "video.fill", status.camera, "\(status.frames) frames sent")
            row("Microphone", "mic.fill", status.microphone, "\(status.soundBytes / 1024) KB sent")
            row("Speaker", "speaker.wave.2.fill", status.speaker, "plays the computer's sound")

            Text(status.message)
                .font(.callout.monospaced())
            if let problem = status.problem {
                Text(problem)
                    .foregroundStyle(.orange)
            }
        }
        .padding(32)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .onChange(of: status.connected) { _, connected in
            // Otherwise the phone locks itself in the middle of a session.
            UIApplication.shared.isIdleTimerDisabled = connected
        }
    }

    private func row(_ name: String, _ image: String, _ on: Bool, _ detail: String) -> some View {
        HStack(spacing: 16) {
            Image(systemName: image)
                .frame(width: 32)
                .foregroundStyle(on ? .red : .secondary)
            VStack(alignment: .leading) {
                Text(name).font(.headline)
                Text(on ? detail : "off")
                    .font(.subheadline.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
        }
    }
}
