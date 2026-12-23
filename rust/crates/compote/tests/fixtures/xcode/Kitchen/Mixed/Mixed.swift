import UIKit

public enum MixedGreeting {
    /// Goes through the framework's own Objective-C class.
    public static var text: String { "counter at \(MIXCounter().next())" }

    /// From the framework's own asset catalog.
    public static var bowl: UIColor { UIColor(resource: .bowl) }
}

@objc public class MixedStep: NSObject {
    @objc public static func step() -> Int { 1 }
}
