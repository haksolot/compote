# compote

The code of compote. To install and use it, see the [main README](../README.md) and the
[documentation](../docs/README.md).

| Crate | What it is |
|---|---|
| `compote` | The `compote` command: projects, builds, the SDK, login, signing. |
| `compote-device` | Everything said to an iPhone, over USB and Wi-Fi: a library that `compote` uses, and a small command for debugging and for `compote doctor`. |
| `compote-anisette` | Local Anisette: gets Apple's own code, and has `compote-adi` run it. |
| `compote-adi` | The program that runs it, in Unicorn. Under the GPL version 2, so it is separate: nothing else links it. |
| `compote-adi-protocol` | [What the two say to each other](crates/compote-adi-protocol/README.md). |
| `compote-sign` | Signing apps. |
| `compote-airdrop` | AirDrop, in progress: no command uses it yet. |
| `compote-mirror` | A window that shows and drives the device. Not in the releases yet. |

```bash
cargo build --locked
cargo test --locked
cargo run -p compote -- --help
```

`cargo build -p compote` builds a compote that works, but for what goes through your Apple account,
logging in and signing: that also takes
`cargo build -p compote-adi`, in the same profile, which puts `compote-adi` beside it. Without it,
compote and `compote doctor` say so, and compote's own tests pass. The tests of what runs Apple's code
are in `compote-adi`; they are skipped without Apple's files in the cache, as on CI.

Building needs CMake and a C++ compiler, and `compote-adi` needs libclang too; see
[From source](../docs/installation.md#from-source). The archives of a release are made by
[`../scripts/build-release.sh`](../scripts/build-release.sh).

The plan is tracked with ank in `../.ank/` (`ank graph`, `ank find --status open`).
