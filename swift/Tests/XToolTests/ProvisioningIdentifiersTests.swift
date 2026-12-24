import Testing
@testable import XKit

struct ProvisioningIdentifiersTests {
    // identityID as stored by the auth token: the prefix is its first dash-separated group, uppercased.
    let identityID = "teamid1234-1234-5678"

    @Test func prefixesAPlainBundleID() {
        #expect(
            ProvisioningIdentifiers.registeredIdentifier(for: "dev.you.Hello", identityID: identityID)
                == "XTL-TEAMID1234.dev.you.Hello"
        )
    }

    @Test func keepsTheBundleIDOfAnAppAlreadySignedByCompote() {
        // An .ipa from `compote dev build --sign` already carries the prefixed ID.
        #expect(
            ProvisioningIdentifiers.registeredIdentifier(for: "XTL-TEAMID1234.dev.you.Hello", identityID: identityID)
                == "XTL-TEAMID1234.dev.you.Hello"
        )
    }

    @Test func replacesThePrefixOfAnotherIdentity() {
        #expect(
            ProvisioningIdentifiers.registeredIdentifier(for: "XTL-OTHER.dev.you.Hello", identityID: identityID)
                == "XTL-TEAMID1234.dev.you.Hello"
        )
    }

    @Test func extensionsKeepTheirSuffix() {
        #expect(
            ProvisioningIdentifiers.registeredIdentifier(for: "XTL-TEAMID1234.dev.you.Hello.Widget", identityID: identityID)
                == "XTL-TEAMID1234.dev.you.Hello.Widget"
        )
    }
}
