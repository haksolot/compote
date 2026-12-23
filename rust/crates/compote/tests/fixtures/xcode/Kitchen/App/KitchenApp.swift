import CPantry
import Mixed
import Pantry
import SwiftUI
import UIKit

@main
struct KitchenApp: App {
    var body: some Scene {
        WindowGroup { ContentView() }
    }
}

func found(_ asset: Any?) -> String { asset == nil ? "missing" : "found" }

/// One line per part of the project, so that a missing one shows.
@MainActor func report() -> [String] {
    [
        "Mixed: \(MixedGreeting.text) / \(MIXCounter().next())",
        "Static: \(LegacyAnswer.answer())",
        "C++: \(kitchen_cpp_sum(20, 22))",
        "Pantry: \(Pantry.shelf) / \(cpantry_count())",
        "Condition: \(condition)",
        "Setting: \(Bundle.main.object(forInfoDictionaryKey: "KitchenSetting") as? String ?? "missing")",
        "Catalogs: \(found(UIImage(resource: .pan))) / \(found(UIColor.tile)) / \(found(MixedGreeting.bowl)) / \(found(Pantry.jar))",
        "Localized: \(NSLocalizedString("greeting", comment: ""))",
        "Script: \((try? String(contentsOf: Bundle.main.bundleURL.appending(path: "script.txt"), encoding: .utf8)) ?? "not run")",
    ]
}

#if KITCHEN_SINK
let condition = "KITCHEN_SINK"
#else
let condition = "missing"
#endif
