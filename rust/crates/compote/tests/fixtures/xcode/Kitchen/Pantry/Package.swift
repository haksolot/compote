// swift-tools-version: 6.0

import PackageDescription

let package = Package(
    name: "Pantry",
    platforms: [.iOS(.v17)],
    products: [.library(name: "Pantry", targets: ["Pantry", "CPantry"])],
    targets: [
        .target(name: "Pantry", dependencies: ["CPantry"], resources: [.process("shelf.txt"), .process("Pantry.xcassets")]),
        .target(name: "CPantry"),
    ]
)
