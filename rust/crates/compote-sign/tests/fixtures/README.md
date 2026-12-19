Public, generated test material, never used for real signing.

- `certificate.der`: a self-signed RSA code-signing certificate
  (`CN=compote-sign test, OU=TESTTEAM01`); `key.pem` is its PKCS#8 key.
- `unrelated-key.pem`: another RSA key, to test that a mismatched pair is refused.
- `profile.mobileprovision`: a plist dictionary with `Name` and `Entitlements`,
  wrapped in CMS SignedData by the test certificate, shaped like a real profile:
  `openssl cms -sign -nodetach -binary -outform DER -signer cert.pem -inkey key.pem`.
- `executable`: an arm64 iOS Mach-O executable built from `executable.c` with
  clang (`-target arm64-apple-ios15.0`) and ld64.lld from the Darwin SDK.
  Tests only parse and sign it, never run it, so they work on any host.
