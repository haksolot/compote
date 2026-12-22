import SwiftUI

@main
struct CompanionApp: App {
    @State private var status = Status.shared

    init() {
        // compote gives a new token at each launch. Without one (the app was opened from the
        // home screen) nothing listens, so nothing can ask for the camera.
        let arguments = ProcessInfo.processInfo.arguments
        func value(_ name: String) -> String? {
            guard let index = arguments.firstIndex(of: name), index + 1 < arguments.count else {
                return nil
            }
            return arguments[index + 1]
        }
        if let token = value("--compote-token"), token.count >= 32,
            let port = value("--compote-port").flatMap(UInt16.init)
        {
            Server.shared.start(token: token, port: port)
        }
    }

    var body: some Scene {
        WindowGroup {
            ContentView(status: status)
        }
    }
}
