# as65c816: what is left

The assembler is feature-complete against its original plan. This file lists only what is open.
How it is built is in `README.md` ("How it is built") and `docs/adding-a-dialect.md`; the decisions
behind behaviour that tests pin down are in `docs/decisions.md`; everything that was done is in
`CHANGELOG.md` and git.

## Status

Five input languages (native, ca65, asar, WLA-DX, Merlin 32) lower to one set of items and share one back end;
`tests/architecture.rs` keeps the layers apart. Each language is held against its real tool (ca65 by
differential tests, asar and WLA-DX by their own test suites). Disassembler, formatter and language
server cover the 65816; SPC700 and Super FX are assembled as well.

## Open

1. **Merlin 32, the rest** (the reader exists: `docs/merlin.md`). Open: several `ORG`s in one file
   (Merlin packs the bytes, we leave a gap), macros that run on into the next (the toolbox
   libraries), macro-defined opcodes with `#` arguments, labels in a macro used twice, `ENT`/`EXT`
   and OMF output. The macro points need a real macro expander in the converter and a line map.
2. ~~Small asar items~~ done: `print pc`, strict `table` file checks (`freespaceuse` and `table` already existed).
3. **Mutation sweep** on GitHub Actions only (never locally: it overloads the machine). The first
   partial sweep missed 556 mutants; the later code (front-end hooks, asar conditions, fixpoint,
   fuzz) has not been swept.
4. **Native syntax:** `.warn` and `.print` are accepted and ignored.
5. **WLA-DX:** object and library files written to disk, `.LIBRARY`, linker scripts beyond what the
   corpus uses.

## Parked (wanted, not started)

Branch relaxation; width scopes (`with a16`); `.pstr` and fixed-point data; macro default and named
arguments; target symbols (`__SNES__`); PNG to tile conversion and compression hooks; emulator
symbol files and language-server inlay hints; usage reports and dependency files; an ORCA/M reader.

## Rules

Every change has tests that fail without it. Coverage stays at or above `coverage-floors.txt`. The
asar corpus stays at 94 of 94 and the WLA-DX corpus at its listed state. Values that come from a
real tool are taken from running it, not from its manual (asar's math order and rounding were
wrong in our first version for that reason). A language rule goes in a front end (`LowerRules` or a
`Frontend` hook), never in the back end.
