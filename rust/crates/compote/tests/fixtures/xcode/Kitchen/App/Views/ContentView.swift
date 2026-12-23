import SwiftUI

struct ContentView: View {
    @State private var taps = 0

    var body: some View {
        List {
            ForEach(report(), id: \.self) { Text($0) }
            Button("Tapped \(taps)") { taps += 1 }
        }
    }
}
