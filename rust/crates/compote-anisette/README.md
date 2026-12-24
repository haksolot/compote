# compote-anisette

Local Anisette in Rust: Apple's ADI code (from the pinned macOS restore image) makes the
`X-Apple-I-MD` / `X-Apple-I-MD-M` headers Apple requires on authenticated requests. A port of
[swift-anisette](https://github.com/haksolot/compote/tree/v0.1.0/swift/Vendor/swift-anisette).

- **Assets.** Seven Apple files in `<compote cache>/anisette/apple-assets-macos-27-26B131-arm64-v1`
  (`~/.cache/compote` on Linux), downloaded from Apple's restore image and checked against the
  sizes and SHA-256 hashes pinned in `src/profile.json` before each use. This crate prepares them
  to run.
- **Running them** is the work of [`compote-adi`](../compote-adi), a separate program under the GNU
  GPL version 2, for Unicorn. This crate finds it beside the program that uses this crate, or where
  `COMPOTE_ADI` says, starts it for each identity, and talks to it over its standard input and
  output: see [the protocol](../compote-adi-protocol/README.md). It links nothing of it.
- **Network.** Provisioning (`Identity::provision`) talks to Apple only
  (`gsa.apple.com` and the provisioning URLs its lookup returns).

```rust
let anisette = compote_anisette::Anisette::load()?;
let mut identity = compote_anisette::Identity::provision(&anisette)?; // once, then persist it
let headers = identity.headers(&anisette)?;                           // persist again after
```

## Checks

```bash
cargo test -p compote-anisette     # not with --lib: some tests start an example
cargo test -p compote-adi          # Apple's code itself, when its files are in the cache
cargo build -p compote-adi         # then, for the examples below:
export COMPOTE_ADI=$PWD/target/debug/compote-adi
cargo run -p compote-anisette --example headers       # provisions an identity, prints headers
cargo run -p compote-anisette --example login -- --provision   # isideload provisions through
                                                               # a local anisette-v3 server
cargo run -p compote-anisette --example login [apple-id]       # a real Apple ID login
```

The `login` example serves the anisette-v3 protocol on 127.0.0.1 from this crate and
points isideload's GrandSlam login at it, so the Anisette headers Apple receives are
generated here. The password and the 2FA code are read from the terminal and go only
to Apple.
