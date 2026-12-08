# as65c816: notes for Claude

A 65C816 assembler in Rust. Read `plan.md` first: goals, market survey, decisions (section 15 has
the ones made while building M3+), crate choices (section 14), milestones. Milestones M0 to M5 are
done; **mutation testing has not been run on anything since M1** (deliberately left to the end),
M4b (relocatable objects, a real linker, IIgs OMF) and the rest of M6 (asar/WLA-DX comparison,
Dormann/gilyon corpora, 1.0) are open.

## Layout

One crate, `as65c816`: library plus a thin binary (`cli` feature, default on). Rule: the pipeline is
plain functions over typed data; traits only where something outside plugs in (plan.md 10.1):
`SourceLoader`, `DiagnosticSink`, `OutputFormat`, `SymbolFormat`.

Pipeline: `lexer` (logos) -> `parser` (hand-written, lossless rowan CST, Pratt expressions) ->
`lower` (CST to a statement list; macros, `.if`, `.rept`, `.struct`/`.enum`, `@local` scoping,
`.include`) -> `asm` (multi-pass layout to a fixed point: symbols, operand-size "floors",
segment sizes/bases; then a final pass that emits and reports) -> `output`/`snes`/`ihex`.
Other CPUs (SPC700, Super FX) are `arch` modules: text of an instruction in, encodings out; the parser keeps
operands as text (`OperandRaw`) while the CPU is not the 65816, and `asm.rs` has one item for them
(`Item::Fields`). See plan.md "Other CPUs".
Also `encode`, `layout`+`config` (memory layout, TOML), `listing` (listings, symbol files),
`report` (diagnostic rendering), `disasm`, `format`, `lsp` (feature `lsp`), `main` (CLI).

Sibling repo `~/m65c816` (emulator + `m65c816-isa`, both on crates.io); `m65c816` is a
dev-dependency to run assembled code, `m65c816-isa` supplies the opcode table, mnemonics, CPU levels.

## Things that bit before

- Unary operators must bind tighter than every binary one: `PREFIX_BP` in `parser.rs` has to stay
  above the largest binary binding power (renumbering the operator levels once broke this; the ca65
  differential test caught it).
- Never put placeholder or junk lines in tests.
- `cargo fmt` reflows code, so scripted text replacements must re-read the file first.
- A word at column 0 is a label, not an instruction; enum members and struct members rely on it.
- `tests/differential.rs` compares against `ca65`/`ld65` (cc65). `REQUIRE_CA65=1` makes a missing
  tool a failure (CI sets it on Linux).

## Commands

cargo is not on PATH: `export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"`.

```sh
cargo fmt --all && cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
cargo mutants --all-features -j 4 -- --release   # keep at 0 missed (not run recently!)
cargo llvm-cov --all-features --no-report && ./scripts/check_coverage.sh --raise
```

Conventions copied from m65c816: `#![forbid(unsafe_code)]`, coverage floors only go up, equivalent
mutants are excluded in `.cargo/mutants.toml` with a reason and line/column. Published so far:
`as65c816` 0.0.1 (name reservation, M1/M2 code); nothing since. Ask before publishing.
