import Foundation
#if canImport(UIKit)
import UIKit
#endif
#if canImport(SwiftUI)
import SwiftUI
#endif
#if canImport(DeveloperToolsSupport)
import DeveloperToolsSupport
#endif

#if SWIFT_PACKAGE
private let resourceBundle = Foundation.Bundle.module
#else
private class ResourceBundleClass {}
private let resourceBundle = Foundation.Bundle(for: ResourceBundleClass.self)
#endif

// MARK: - Color Symbols -

@available(iOS 17.0, macOS 14.0, tvOS 17.0, watchOS 10.0, *)
extension DeveloperToolsSupport.ColorResource {

    /// The "1stColor" asset catalog color resource.
    static let _1St = DeveloperToolsSupport.ColorResource(name: "1stColor", bundle: resourceBundle)

    /// The "Accent Color" asset catalog color resource.
    static let accent = DeveloperToolsSupport.ColorResource(name: "Accent Color", bundle: resourceBundle)

    /// The "Brand" asset catalog resource namespace.
    enum Brand {

        /// The "Brand/Dark" asset catalog resource namespace.
        enum Dark {

            /// The "Brand/Dark/Shadow" asset catalog color resource.
            static let shadow = DeveloperToolsSupport.ColorResource(name: "Brand/Dark/Shadow", bundle: resourceBundle)

        }

        /// The "Brand/Inner" asset catalog color resource.
        static let inner = DeveloperToolsSupport.ColorResource(name: "Brand/Inner", bundle: resourceBundle)

        /// The "Brand/Primary" asset catalog color resource.
        static let primary = DeveloperToolsSupport.ColorResource(name: "Brand/Primary", bundle: resourceBundle)

    }

    /// The "Gray" asset catalog color resource.
    static let gray = DeveloperToolsSupport.ColorResource(name: "Gray", bundle: resourceBundle)

    /// The "Red Color" asset catalog color resource.
    static let red = DeveloperToolsSupport.ColorResource(name: "Red Color", bundle: resourceBundle)

    /// The "Sys" asset catalog color resource.
    static let sys = DeveloperToolsSupport.ColorResource(name: "Sys", bundle: resourceBundle)

    /// The "default" asset catalog color resource.
    static let `default` = DeveloperToolsSupport.ColorResource(name: "default", bundle: resourceBundle)

    /// The "label" asset catalog color resource.
    static let label = DeveloperToolsSupport.ColorResource(name: "label", bundle: resourceBundle)

    /// The "my_color" asset catalog color resource.
    static let my = DeveloperToolsSupport.ColorResource(name: "my_color", bundle: resourceBundle)

}

// MARK: - Image Symbols -

@available(iOS 17.0, macOS 14.0, tvOS 17.0, watchOS 10.0, *)
extension DeveloperToolsSupport.ImageResource {

    /// The "HTTPServer Image" asset catalog image resource.
    static let httpServer = DeveloperToolsSupport.ImageResource(name: "HTTPServer Image", bundle: resourceBundle)

    /// The "Icons" asset catalog resource namespace.
    enum Icons {

        /// The "Icons/Star" asset catalog image resource.
        static let star = DeveloperToolsSupport.ImageResource(name: "Icons/Star", bundle: resourceBundle)

    }

    /// The "Logo" asset catalog image resource.
    static let logo = DeveloperToolsSupport.ImageResource(name: "Logo", bundle: resourceBundle)

    /// The "checkmark" asset catalog image resource.
    static let checkmark = DeveloperToolsSupport.ImageResource(name: "checkmark", bundle: resourceBundle)

}

// MARK: - Color Symbol Extensions -

#if canImport(UIKit)
@available(iOS 17.0, tvOS 17.0, *)
@available(watchOS, unavailable)
extension UIKit.UIColor {

    /// The "1stColor" asset catalog color.
    static var _1St: UIKit.UIColor {
#if !os(watchOS)
        .init(resource: ._1St)
#else
        .init()
#endif
    }

    /// The "Accent Color" asset catalog color.
    static var accent: UIKit.UIColor {
#if !os(watchOS)
        .init(resource: .accent)
#else
        .init()
#endif
    }

    /// The "Brand" asset catalog resource namespace.
    enum Brand {

        /// The "Brand/Dark" asset catalog resource namespace.
        enum Dark {

            /// The "Brand/Dark/Shadow" asset catalog color.
            static var shadow: UIKit.UIColor {
#if !os(watchOS)
                .init(resource: .Brand.Dark.shadow)
#else
                .init()
#endif
            }

        }

        /// The "Brand/Inner" asset catalog color.
        static var inner: UIKit.UIColor {
#if !os(watchOS)
            .init(resource: .Brand.inner)
#else
            .init()
#endif
        }

        /// The "Brand/Primary" asset catalog color.
        static var primary: UIKit.UIColor {
#if !os(watchOS)
            .init(resource: .Brand.primary)
#else
            .init()
#endif
        }

    }

    /// The "Sys" asset catalog color.
    static var sys: UIKit.UIColor {
#if !os(watchOS)
        .init(resource: .sys)
#else
        .init()
#endif
    }

    /// The "default" asset catalog color.
    static var `default`: UIKit.UIColor {
#if !os(watchOS)
        .init(resource: .`default`)
#else
        .init()
#endif
    }

    /// The "my_color" asset catalog color.
    static var my: UIKit.UIColor {
#if !os(watchOS)
        .init(resource: .my)
#else
        .init()
#endif
    }

}
#endif

#if canImport(SwiftUI)
@available(iOS 17.0, macOS 14.0, tvOS 17.0, watchOS 10.0, *)
extension SwiftUI.Color {

    /// The "1stColor" asset catalog color.
    static var _1St: SwiftUI.Color { .init(._1St) }

    /// The "Accent Color" asset catalog color.
    static var accent: SwiftUI.Color { .init(.accent) }

    /// The "Brand" asset catalog resource namespace.
    enum Brand {

        /// The "Brand/Dark" asset catalog resource namespace.
        enum Dark {

            /// The "Brand/Dark/Shadow" asset catalog color.
            static var shadow: SwiftUI.Color { .init(.Brand.Dark.shadow) }

        }

        /// The "Brand/Inner" asset catalog color.
        static var inner: SwiftUI.Color { .init(.Brand.inner) }

        /// The "Brand/Primary" asset catalog color.
        static var primary: SwiftUI.Color { .init(.Brand.primary) }

    }

    /// The "Sys" asset catalog color.
    static var sys: SwiftUI.Color { .init(.sys) }

    /// The "default" asset catalog color.
    static var `default`: SwiftUI.Color { .init(.`default`) }

    /// The "label" asset catalog color.
    static var label: SwiftUI.Color { .init(.label) }

    /// The "my_color" asset catalog color.
    static var my: SwiftUI.Color { .init(.my) }

}

@available(iOS 17.0, macOS 14.0, tvOS 17.0, watchOS 10.0, *)
extension SwiftUI.ShapeStyle where Self == SwiftUI.Color {

    /// The "1stColor" asset catalog color.
    static var _1St: SwiftUI.Color { .init(._1St) }

    /// The "Accent Color" asset catalog color.
    static var accent: SwiftUI.Color { .init(.accent) }

    /// The "Sys" asset catalog color.
    static var sys: SwiftUI.Color { .init(.sys) }

    /// The "default" asset catalog color.
    static var `default`: SwiftUI.Color { .init(.`default`) }

    /// The "label" asset catalog color.
    static var label: SwiftUI.Color { .init(.label) }

    /// The "my_color" asset catalog color.
    static var my: SwiftUI.Color { .init(.my) }

}
#endif

// MARK: - Image Symbol Extensions -

#if canImport(UIKit)
@available(iOS 17.0, tvOS 17.0, *)
@available(watchOS, unavailable)
extension UIKit.UIImage {

    /// The "HTTPServer Image" asset catalog image.
    static var httpServer: UIKit.UIImage {
#if !os(watchOS)
        .init(resource: .httpServer)
#else
        .init()
#endif
    }

    /// The "Icons" asset catalog resource namespace.
    enum Icons {

        /// The "Icons/Star" asset catalog image.
        static var star: UIKit.UIImage {
#if !os(watchOS)
            .init(resource: .Icons.star)
#else
            .init()
#endif
        }

    }

    /// The "Logo" asset catalog image.
    static var logo: UIKit.UIImage {
#if !os(watchOS)
        .init(resource: .logo)
#else
        .init()
#endif
    }

}
#endif

