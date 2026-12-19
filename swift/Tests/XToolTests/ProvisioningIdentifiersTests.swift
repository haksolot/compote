import Testing
@testable import XKit

struct ProvisioningIdentifiersTests {
    // identityID as stored by the auth token: the prefix is its first dash-separated group, uppercased.
    let identityID = "3f3s2cjarv-1234-5678"

    @Test func prefixesAPlainBundleID() {
        #expect(
            ProvisioningIdentifiers.registeredIdentifier(for: "dev.you.Hello", identityID: identityID)
                == "XTL-3F3S2CJARV.dev.you.Hello"
        )
    }

    @Test func keepsTheBundleIDOfAnAppAlreadySignedByCompote() {
        // An .ipa from `compote dev build --sign` already carries the prefixed ID.
        #expect(
            ProvisioningIdentifiers.registeredIdentifier(for: "XTL-3F3S2CJARV.dev.you.Hello", identityID: identityID)
                == "XTL-3F3S2CJARV.dev.you.Hello"
        )
    }

    @Test func replacesThePrefixOfAnotherIdentity() {
        #expect(
            ProvisioningIdentifiers.registeredIdentifier(for: "XTL-OTHER.dev.you.Hello", identityID: identityID)
                == "XTL-3F3S2CJARV.dev.you.Hello"
        )
    }

    @Test func extensionsKeepTheirSuffix() {
        #expect(
            ProvisioningIdentifiers.registeredIdentifier(for: "XTL-3F3S2CJARV.dev.you.Hello.Widget", identityID: identityID)
                == "XTL-3F3S2CJARV.dev.you.Hello.Widget"
        )
    }
}
