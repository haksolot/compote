import Crypto
import Dependencies
import Foundation
import HTTPTypes
import XCLIUtils
import XKit
import XUtils

/// The personalized developer disk image that iOS 17+ needs to launch apps.
///
/// Xcode downloads it separately from Xcode.xip, so compote fetches Apple's files from
/// the DeveloperDiskImage repository (MIT) at a pinned commit and checks their SHA-256.
/// The device only mounts the image with a signature Apple's server issues for that
/// device, which covers the image's digest: a modified image would be refused.
enum DeveloperDiskImage {
    struct File: Sendable {
        var name: String
        var sha256: String
    }

    static let build = "27B52"
    static let commit = "a9ae4c1c47105d195d860badf04c0e2a835b99d8"
    static let files = [
        File(name: "BuildManifest.plist", sha256: "3c4eee2be4a0a853044dc32dbbd62699302b1dfd317aaf4f1cf36368b7639bb0"),
        File(name: "Image.dmg", sha256: "0de55b0ccde9d5790c9c9f4e1a413225443fce7ea75acb503aca11e7d8156646"),
        File(name: "Image.dmg.trustcache", sha256: "f0fb56da2829f69b8aae113584349635738e68d77c82a726ed72040890f16bf4"),
    ]

    static var directory: URL {
        XToolCache.directory.appendingPathComponent("ddi/iOS-\(build)")
    }

    static func url(for file: File) -> URL {
        URL(string: """
        https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/\(commit)/\
        PersonalizedImages/Xcode_iOS_DDI_Personalized/\(file.name)
        """)!
    }

    static var isDownloaded: Bool {
        files.allSatisfy { FileManager.default.fileExists(atPath: directory.appendingPathComponent($0.name).path) }
    }

    /// Returns the folder holding the image, downloading it first if needed (about 17 MB).
    static func ensure() async throws -> URL {
        let directory = self.directory
        if isDownloaded { return directory }

        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        d.out.print("Downloading the developer disk image (17 MB, once)...", stream: .stderr)
        @Dependency(\.httpClient) var httpClient
        for file in files {
            let destination = directory.appendingPathComponent(file.name)
            if FileManager.default.fileExists(atPath: destination.path) { continue }
            let (response, body) = try await httpClient.send(HTTPRequest(url: url(for: file)))
            guard response.status == .ok, let body else {
                throw Console.Error("Could not download \(file.name) of the developer disk image (HTTP \(response.status.code)).")
            }
            var data = Data()
            for try await chunk in body { data.append(contentsOf: chunk) }
            let digest = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
            guard digest == file.sha256 else {
                throw Console.Error("The downloaded \(file.name) doesn't match its expected checksum.")
            }
            // Write atomically so an interrupted download is never mistaken for a complete file.
            try data.write(to: destination, options: .atomic)
        }
        return directory
    }
}
