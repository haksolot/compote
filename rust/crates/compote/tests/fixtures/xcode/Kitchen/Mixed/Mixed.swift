import Foundation

public enum MixedGreeting {
    /// Goes through the framework's own Objective-C class.
    public static var text: String { "counter at \(MIXCounter().next())" }
}

@objc public class MixedStep: NSObject {
    @objc public static func step() -> Int { 1 }
}
