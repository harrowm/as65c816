# as65c816: notes for Claude

A 65C816 assembler in Rust. `plan.md` is what is left to do; `README.md` ("How it is built") and
`docs/adding-a-dialect.md` explain the design; `docs/decisions.md` has the decisions behind
behaviour that tests pin down. Current version is in `Cargo.toml`; releases are on GitHub and
crates.io. Releasing (tag, GitHub release, `cargo publish`) happens when the user asks for it.

## The rule that shapes everything

Every input language (native, ca65, asar, WLA-DX, Merlin 32) is read by a **front end** into one common list of
`Item`s, and **one back end** does layout, sizing, linking and output. Language differences are data
or hooks: `Profile` (the back end's switches), `LowerRules` and `Frontend` hooks (what the lowerer
asks the language), `ExprRules`/`ParserRules` (tables in `src/dialects/`). Never write
`if dialect == X` in the back end, and never name asar/WLA state in the common lowerer.
`tests/architecture.rs` enforces this (and file-size and field-count ratchets): when it fails, the
fix is almost always a new hook or `LowerRules` field, not an exception.

## Layout

One crate: library plus a thin binary (`cli` feature). Pipeline: `lexer` -> `parser` (lossless rowan
CST) -> `lower` (+ `lower/`: `frontend.rs` hooks; `directives`, `instructions`, `expressions`,
`blocks`, `conditions`, `state` for the common part; `asar*`, `wla*`, `ca65*`, `merlin` (text to native text, line for line), `rom` per language)
-> `asm` (+ `asm/`: multi-pass layout to a fixed point, `fixpoint::settle`) -> `output`/`snes`/`ihex`/
`omf`/`object`. Also `encode`, `layout`, `listing`, `report`, `disasm`, `format`, `lsp`, `numeric`
(how fractions become whole numbers), `expr` (the one `Expr` evaluator plus asar's text math).
Other CPUs (SPC700, Super FX) are `arch/` modules. Sibling repo `~/m65c816` is the emulator and
`m65c816-isa` (opcode table, CPU levels).

## Working rules

- Code, test, commit, push at each stage. Commit trailer: `Co-Authored-By: Claude Sonnet 5.5
  <noreply@anthropic.com>`; PR bodies end with the Claude Code line.
- **Check behaviour against the real tool, not its manual.** ca65 is at `/opt/homebrew/bin`; asar and
  the WLA-DX/asar test corpora are built under the scratchpad (rebuild from the upstream repos if
  gone; use `--no-title-check` and a 32768-byte ROM for asar). Env: `ASAR_TESTS_DIR`,
  `WLA_TESTS_DIR`; `REQUIRE_CA65=1` makes a missing ca65 a failure.
- Merlin 32 is built at the scratchpad `merlin/Source/merlin32` (clone apple2accumulator/merlin32, `make`);
  `tests/merlin_dialect.rs` is generated from its real output.
- **Never run mutation testing locally** (it overloads the machine): GitHub Actions only.
- Never put placeholder or junk lines in tests. `cargo fmt` reflows code, so re-read a file before a
  scripted replacement. Unary operators must bind tighter than binary ones (`PREFIX_BP`).

## Commands

cargo may not be on PATH: `export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"`.

```sh
cargo fmt --all && cargo clippy --all-targets --all-features -- -D warnings
WLA_TESTS_DIR=... ASAR_TESTS_DIR=... cargo test --all-features
cargo llvm-cov --all-features --no-report && ./scripts/check_coverage.sh --raise
```

`#![forbid(unsafe_code)]`; coverage floors (`coverage-floors.txt`) only go up; equivalent mutants are
excluded by name in `.cargo/mutants.toml` with a reason.
