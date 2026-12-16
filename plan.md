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

1. ~~Merlin 32~~ done, including link scripts and OMF (`docs/merlin.md`).
2. ~~Small asar items~~ done: `print pc`, strict `table` file checks (`freespaceuse` and `table` already existed).
3. **Mutation sweep** on GitHub Actions only (never locally: it overloads the machine). The first
   partial sweep missed 556 mutants; the later code (front-end hooks, asar conditions, fixpoint,
   fuzz) has not been swept.
4. ~~Native `.warn` and `.print`~~ done.
5. ~~WLA-DX link files~~ done (`--linkfile`, libraries, sections, `-d`). Binary `.o`/`.lib` files are
   not done; `.LIBRARY` is not a real directive.

6. **Dialect bleed leftovers** (details and the real-tool results in `docs/upstream-quirks.md`, "Dialect
   bleed"). Each is fixed by comparing with the real tool first, then a case in
   `tests/dialect_boundaries.rs`:
   - Not audited yet: `if`/`macro` keywords per dialect; asar SPC700 and Super FX instruction sets;
     operand forms beyond the ~120 probed.
7. **Asar 2.0 mode** (waits for a tagged release): multi-line comments, `freespace_settings`, nested
   macros, C-order `if` conditions, the removed features. See the end of the asar section of
   `docs/upstream-quirks.md`.
8. **File upstream issues** from `docs/upstream-quirks.md` (WLA-DX first: W-1, W-6, W-9) after
   re-running each repro on the newest release.

9. **`as65c816 disk`** (issue #17), in one go:
   1. `src/prodos.rs` (library, std only): a ProDOS volume in memory: new, open, `mkdir`, `add` (path,
      upper-cased and checked names, type, aux), `ls`; subdirectories (key block, header with parent
      pointer and entry length, entry in the parent); port of `examples/prodos.py`.
   2. `src/icon.rs`: the Finder icon file (type `$CA`) written as the Firebird port's `icon_art.py`
      does (layout from that script), with a generic default: black "LDA" and "JMP" on white.
   3. `disk new|add|mkdir|ls` in the command line; `add` of a `.s16` or type `$B3` defaults the type
      to `$B3` and puts the default icon in `/ICONS` (`--icon FILE.icn` replaces it, `--no-icon`
      leaves it out); `new --from SYSTEM.po` copies a disk to add to.
   4. Tests that read the written image back as GS/OS does (name case, header counts, parent pointer,
      icon type and match record); `examples/icon.py` (replace the icon); `build-disk.sh` uses `disk`
      and `prodos.py` goes; README and docs.
   Not done: boot blocks, files over 128 KB, a subdirectory over 12 files (it errors).

10. **From the Firebird port's notes** (the rest of them were fixed or are answered): a warning for a
    `sta` in 16-bit M to a label that overlaps the next label (a two-byte store into a one-byte
    variable); `--warn-unused` calls a variable written-never-read when it is read only as
    `Other + n` from a label before it (treat a label as read when an earlier label in the same
    section, at most n bytes before it, is read at `+ n`); a `proc` that left an 8-bit accumulator
    after `jsr` (E0012) could not be reproduced: a `php`/`sep`/`plp` callee gives the caller its own
    width, and one that ends in `sep` gives the caller 8 bits by design: ask for the code.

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
