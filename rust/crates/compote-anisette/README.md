# compote-anisette

Local Anisette in Rust: Apple's ADI code (from the pinned macOS restore image) runs in
Unicorn and makes the `X-Apple-I-MD` / `X-Apple-I-MD-M` headers Apple requires on
authenticated requests. A port of the Unicorn backend of swift-anisette
(`../../../swift/Vendor/swift-anisette`).

- **Assets.** The same seven Apple files as swift-anisette, read from the same folder,
  `<compote cache>/anisette/apple-assets-macos-27-26B131-arm64-v1` (`~/.cache/compote`
  on Linux), and checked against the sizes and SHA-256 hashes pinned in
  `src/profile.json` before use. This crate does not download them: the Swift compote
  does on its first `compote auth`.
- **Unicorn** is compiled in through the `unicorn-engine` crate (no download at run
  time). It is GPL-2.0: see `NOTICE`.
- **Network.** Provisioning (`Identity::provision`) talks to Apple only
  (`gsa.apple.com` and the provisioning URLs its lookup returns).

```rust
let anisette = compote_anisette::Anisette::load()?;
let mut identity = compote_anisette::Identity::provision(&anisette)?; // once, then persist it
let headers = identity.headers(&anisette)?;                           // persist again after
```

## Checks

```bash
cargo test -p compote-anisette                        # asset verification; with cached assets,
                                                      # the prepared images and ADI itself
cargo run -p compote-anisette --example headers       # provisions an identity, prints headers
cargo run -p compote-anisette --example login -- --provision   # isideload provisions through
                                                               # a local anisette-v3 server
cargo run -p compote-anisette --example login [apple-id]       # a real Apple ID login
```

The `login` example serves the anisette-v3 protocol on 127.0.0.1 from this crate and
points isideload's GrandSlam login at it, so the Anisette headers Apple receives are
generated here. The password and the 2FA code are read from the terminal and go only
to Apple.
