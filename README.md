# as65c816

A fully featured assembler for the WDC 65C816, written in Rust. **Early scaffold: not usable yet.**
The goal and the design are in [`plan.md`](plan.md): never silently emit the wrong bytes, with
visible M/X width tracking, rustc-quality diagnostics, an LSP, and a test suite built on the
[`m65c816`](https://crates.io/crates/m65c816) emulator.

What exists today:

* `as65c816::encode`: `(mnemonic, mode, operand) -> bytes` for all 256 opcodes, built from the
  [`m65c816-isa`](https://crates.io/crates/m65c816-isa) table, tested by round trip, by mutation
  testing, and by running the encoded bytes on the emulator.
* `source`, `diag`, `output`: the three trait boundaries (file loading, diagnostics, output
  formats) with their first implementations.
* the `as65c816` command line (`build` is a stub). Library users: `default-features = false`.

```sh
cargo test --all-features
cargo mutants --all-features -j 4 -- --release
```

MIT OR Apache-2.0.
