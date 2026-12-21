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

## Release routine and lessons

Bump `Cargo.toml` and rename the CHANGELOG `## Unreleased` heading (check it exists first: a silent
no-op once mislabelled 0.9.1), PR, wait for six green checks (`until ! gh pr checks N | grep -q pending;
do sleep 20; done`; a cancelled macOS runner gets `gh run rerun --failed`), `gh pr merge --merge`,
annotated tag, `gh release create --notes-file` (notes from the CHANGELOG section), `cargo publish`.
Stale binary after `cargo build`: `cargo clean -p as65c816`. BSD `sed -i` needs a suffix; use python for
edits (a `sed -i` slip and a stale binary both cost time in 0.10.0). Never leave `*.bak` files in the tree.
A PR body that says `Closes #a, #b, ...` closes every issue listed on merge, so comment on them
afterwards rather than closing. Work through several issues on one branch, commit per issue. `ASAR_TESTS_DIR` is the checkout root, not `tests/`.

## How the owner likes to work

- Push, merge, tag, release and `cargo publish` only when asked, each time (usually "push and release
  X on github and crates"). Work and commit on a branch, report, then ask.
- "Do them all" means all: never park part of an approved plan on your own judgment; if something
  cannot be done, say so before starting. Show a plan before code changes for a batch of issues, and
  give a short progress note between issues.
- Prove behaviour end to end. For disk images and OMF loading, boot it in the sibling emulator
  `~/apple2gs-rs` (headless `disk_run` example, a copy of `disks/harddisk.po` in the scratchpad, never
  modified in place) with a corrupted negative control. Never change files in `apple2gs-rs`.
- Bug reports come from the external user (`harrowm`): reproduce with a synthetic program, write the
  failing test first, fix, and ask the reporter to confirm on their project.
- Comment on and close issues after the release (PR bodies must not say `Closes`).
- The owner's programs built with this assembler (listed in the README): `bomber-snes`, `bomber` and
  `firebird` on their GitHub; real-world sources to test against.
- A scratch dir other than the repo for repro files (`t.s`/`t.bin` in the root are old tracked files).

## State at 0.10.1 (2026-12-21)

0.10.1 fixed #45 (`.test` ending on a `jsr` to a routine right after `.endtest`: `testrun.rs` ignores
the end address after a call) and #46 (SPC700 `!label` forces the 16-bit form). No open issues.

## State at 0.10.0 (2026-12-20)

Released 0.8.0 to 0.10.0; no open GitHub issues. The external user (`harrowm`) files issues from real
projects (an Apple IIgs game, a SNES emulator, a BBC Micro disassembly); 0.9.4 to 0.10.0 closed all of them.

0.10.0 (#36 to #43), where the code is:
- `src/widths.rs` (M/X width analysis): `opaque` routines (no `rts`, end in an unfollowable `jmp`) leave
  widths *unknown* after their `jsr`; `.a8`... just before a label are folded into that block's
  `declared`; `wide_at` (per statement) holds `.require wide`/`--wide`: callerless entries start at 16
  bits and `forbidden()` yields E0041 for `sep` of M/X, `.a8`, `.i8`. `Item::TestStart(name, wide)`
  resets the widths to a fresh CPU's (8 bits, or 16 if wide).
- `Checks::wide` (project `width = 16`, `--wide`); `Item::Require(bool)`; `.test "n", wide` (comma).
- `src/snes.rs`: `SnesRom` has `chipset`, `ram_kib`, `map_byte`, `expansion_ram`; `snes::chipset` names.
- `src/disasm.rs`: one pipeline for all runs: decode into `found` (entries first, then a linear pass
  over code ranges), then emit; `Guide { symbols, map, entries }`, `Symbols`, `Map`, `Kind`. 6502/65C02
  use `DisasmOptions::cpu`. A label that only other code reaches gets `.a8`/`.i8` after it.

Open: `plan.md` (audit `if`/`macro` keywords per dialect, SPC700/Super FX gaps, asar 2.0 mode, file
upstream issues, WLA-DX first). Known limits: `pea L-1` + direct `jmp Sub` is not followed as a call
(only indirect jumps); `--entry` cannot follow indirect jumps (list their targets as entries or map
them as code); the default LDA/JMP icon from `disk` has not been seen in a real Finder; `--omf
--symbols` lists labels per section; the #25 fix was reproduced synthetically, not on the reporter's
game; tree files are untested on real hardware or Cadius (not installed); the 0.10.0 disasm map/entry
and `--wide` features were only tested on synthetic programs. The asar/WLA corpora were not built in
the scratchpad since 0.9.4, so those tests are skipped locally (CI runs them).

## Commands

cargo may not be on PATH: `export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"`.

```sh
cargo fmt --all && cargo clippy --all-targets --all-features -- -D warnings
WLA_TESTS_DIR=... ASAR_TESTS_DIR=... cargo test --all-features
cargo llvm-cov --all-features --no-report && ./scripts/check_coverage.sh --raise
```

`#![forbid(unsafe_code)]`; coverage floors (`coverage-floors.txt`) only go up; equivalent mutants are
excluded by name in `.cargo/mutants.toml` with a reason.
