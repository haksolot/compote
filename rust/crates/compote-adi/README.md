# compote-adi

Runs Apple's ADI code in [Unicorn](https://www.unicorn-engine.org), for compote. A program of its
own, under the **GNU General Public License, version 2** ([COPYING](COPYING), [NOTICE](NOTICE)),
because Unicorn is: compote starts it as a separate process and links nothing of it.

It opens no file and no connection. compote gives it Apple's images, checked and prepared, and the
identity to use, over [this protocol](../compote-adi-protocol/README.md), and it ends when compote
does.

What is linked here must go with the GPL version 2: `python3 -I scripts/licences.py check` looks at
every library. That leaves out those under the Apache licence alone, and those with OpenSSL's terms.

```bash
cargo build -p compote-adi     # needs CMake, a C++ compiler and libclang
cargo test -p compote-adi      # what runs Apple's code is skipped without its files in the cache
```

`tests/recorded.txt` is what Apple's code did when Unicorn was still part of compote. It must not
change: the identities people have saved depend on it.
