# compote, Rust implementation

Work in progress. It replaces the Swift proof of concept in `../swift/` subcommand by
subcommand; the default binary switches once it covers every Swift subcommand.

| Crate | Status |
|---|---|
| `compote-device` | Used by the Swift implementation: developer disk image, app install and launch with console, system log, installed apps, crash reports, Wi-Fi pairing and discovery, paired Apple Watches. |
| `compote` | Skeleton of the future CLI. |

```bash
cargo run -p compote-device -- --help
```

The plan is tracked with ank in `../.ank/` (`ank graph`, `ank find --status open`).
