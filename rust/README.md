# compote

The code of compote. To install and use it, see the [main README](../README.md) and the
[documentation](../docs/README.md).

| Crate | What it is |
|---|---|
| `compote` | The `compote` command: projects, builds, the SDK, login, signing. |
| `compote-device` | Everything said to an iPhone, over USB and Wi-Fi: a library that `compote` uses, and a small command for debugging and for `compote doctor`. |
| `compote-anisette` | Local Anisette: Apple's own code, run in Unicorn. |
| `compote-sign` | Signing apps. |
| `compote-airdrop` | AirDrop, in progress: no command uses it yet. |
| `compote-mirror` | A window that shows and drives the device. Not in the releases yet. |

```bash
cargo build --locked
cargo test --locked
cargo run -p compote -- --help
```

Building needs CMake, a C++ compiler and libclang; see
[From source](../docs/installation.md#from-source). The archives of a release are made by
[`../scripts/build-release.sh`](../scripts/build-release.sh).

The plan is tracked with ank in `../.ank/` (`ank graph`, `ank find --status open`).
