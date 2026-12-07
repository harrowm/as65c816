# as65c816: notes for Claude

A 65C816 assembler in Rust. Read `plan.md` first: it has the goals, the market survey, the
decisions (crate and binary `as65c816`; shared ISA crate `m65c816-isa`; crate choices in section 14)
and the milestones. Currently at M0/M1: scaffold plus the encoder.

## Layout

- `crates/as65c816-core`: the library. `encode.rs` is the inverse of the opcode table in
  `m65c816-isa` (the table is data owned by `~/m65c816/isa`, published on crates.io).
- `crates/as65c816`: the CLI binary (`build` is a stub).
- Sibling repos: `~/m65c816` (emulator + `m65c816-isa`, harrowm/m65c816). Use `m65c816` as a
  dev-dependency to run assembled code. Mnemonic naming/alias work belongs in `m65c816-isa` 0.2.

## Commands

cargo is not on PATH: `export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"`.

```sh
cargo fmt --all && cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo mutants --workspace --test-workspace=true -j 4 -- --release   # keep at 0 missed
cargo llvm-cov --workspace --all-features --no-report && ./scripts/check_coverage.sh --raise
```

Conventions copied from m65c816: `#![forbid(unsafe_code)]` (workspace lint), coverage floors only
go up, equivalent mutants are excluded in `.cargo/mutants.toml` with a reason and line/column.
Crates are `publish = false` until the first useful release.
