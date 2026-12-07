# as65c816: notes for Claude

A 65C816 assembler in Rust. Read `plan.md` first: it has the goals, the market survey, the
decisions (crate and binary `as65c816`; shared ISA crate `m65c816-isa`; crate choices in section 14)
and the milestones. Currently at M0/M1: scaffold plus the encoder.

## Layout

One crate, `as65c816`: library plus a thin binary (`cli` feature, default on; `clap` is optional).
Rule: the pipeline is plain functions over typed data; traits only at the boundaries where
something outside plugs in (plan.md section 10.1).

- `src/encode.rs`: `(Mnemonic, Mode, operand) -> bytes`, on top of the table in `m65c816-isa`
  (owned by `~/m65c816/isa`, published on crates.io).
- `src/source.rs`: `SourceLoader` (`FsLoader`, `MemoryLoader`). `src/diag.rs`: `Diagnostic`,
  `DiagnosticSink`, `Diagnostics`. `src/output.rs`: `Image`, `OutputFormat`, `RawBinary`.
- `src/main.rs`: the CLI (`build` is a stub).
- Sibling repo `~/m65c816` (emulator + `m65c816-isa`). `m65c816` is a dev-dependency, to run
  assembled code. Mnemonic/alias/CPU-level data lives in `m65c816-isa` (0.2+).

## Commands

cargo is not on PATH: `export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"`.

```sh
cargo fmt --all && cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
cargo mutants --all-features -j 4 -- --release   # keep at 0 missed
cargo llvm-cov --all-features --no-report && ./scripts/check_coverage.sh --raise
```

Conventions copied from m65c816: `#![forbid(unsafe_code)]` (workspace lint), coverage floors only
go up, equivalent mutants are excluded in `.cargo/mutants.toml` with a reason and line/column.
Not yet published beyond a 0.0.1 name reservation.
