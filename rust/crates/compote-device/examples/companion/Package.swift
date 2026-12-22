// swift-tools-version: 6.0

import PackageDescription

let package = Package(
    name: "Companion",
    platforms: [
        .iOS(.v17),
        .macOS(.v14),
    ],
    products: [
        .library(name: "Companion", targets: ["Companion"]),
    ],
    targets: [
        // Swift 5 mode: in 6, a closure that AVFoundation calls on a thread of its own stops the
        // app when it was written in a type of the main actor.
        .target(name: "Companion", swiftSettings: [.swiftLanguageMode(.v5)]),
    ]
)
