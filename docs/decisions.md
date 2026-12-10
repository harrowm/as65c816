# Design decisions

Decisions made while building, with the reasons, kept because behaviour in the tests depends on them.
The history of the project is in git; what is still to do is in `plan.md`.

## Decisions (M3 onward)

- **Expression operators:** `== != < > <= >= && ||` give 1 or 0. Precedence, loosest first: `||`,
  `&&`, comparisons, `|`, `^`, `&`, shifts, `+ -`, `* /`. Bit operations bind *tighter* than
  comparisons (as in Go, not C), so `x & 1 == 1` means `(x & 1) == 1`. `<`, `>` and `^` stay byte
  selectors in prefix position. There is no logical `!` (it is the force-absolute operand prefix);
  write `x == 0`.
- **Branches wrap within the bank**, as the CPU does: a `BRL` to a same-bank target more than 32 KB
  away is encoded with the wrapped displacement. A target in another bank is still E0015. (This
  came out of the random disassemble-reassemble round trip, which found real code the disassembler
  emits that the assembler refused.)
- **Formatter style** (`as65c816 fmt`): labels at column 0, code indented 4, lower-case mnemonics
  and directives, no spaces inside operands around `,()[]`, `, ` between directive arguments,
  comments at column 32. Lines with syntax errors are left as written. It must be idempotent and
  must not change what a program assembles to; both are tested on random disassembly and on a
  program using every feature.
- **Language server** (`as65c816 lsp`, feature `lsp`, on with `cli`): `lsp-server` for the
  transport and `lsp-types` for the messages (they are independent of each other in the versions
  used). The analysis is plain functions over text (`lsp::diagnostics/symbols/definition/
  completions/format_edits`), the protocol loop is a thin shell, and the loop is tested over an
  in-memory connection. Decisions:
  - Full-document sync; each open file is assembled as its own entry point, with open buffers
    overriding the disk for `.include`s. Diagnostics are published per file, and withdrawn when a
    file stops being included or is closed.
  - Layout errors (E0020/E0022) are not shown in the editor: it cannot know the project's
    `--config`. (A project file that names its entry and layout is the real fix; deferred.)
  - Errors inside a macro expansion are shown on the line of the call.
  - Malformed parameters get `InvalidParams` and the server carries on (found by the tests: it
    used to exit). Outline = labels, constants, macros, structs/enums; go to definition handles
    `@local` scoping, `Struct::member` and macros (either call form); completion offers
    instructions, directives and the document's names.
  - Not yet: hover, rename, references, workspace-wide symbols, semantic tokens, cross-file
    definition.
- **Differential testing against ca65** (`tests/differential.rs`, needs `ca65`/`ld65` from cc65;
  CI installs it on Linux and sets `REQUIRE_CA65=1` so it cannot silently skip): every opcode in all
  four M/X widths, 30 random programs with `rep`/`sep`, and 25 programs with labels, forward and
  backward references, branches, data and byte selectors must give identical bytes. It found a real
  bug on its first label run: when I renumbered the operator levels for the comparison operators, the
  unary operators fell below `+ - * /`, so `lda #>table+1` meant `>(table+1)`. Unary operators now bind
  tighter than every binary one, as in ca65, and there is a regression test.
  Known, deliberate dialect differences (also pinned by a test, so a change shows up):
  - direct page vs absolute follows the *digits written* here (`$0012` is absolute) and the *value* in ca65;
  - `brk` and `cop` carry a signature byte here (`brk` is 2 bytes, `brk #$12` / `cop #$12` take `#`);
    ca65's bare `brk` is 1 byte and its `cop`/`wdm` take no `#`;
  - `mvn`/`mvp` operands are bank numbers here (`mvn $01,$02`), `#bank` in ca65.
  Not yet differentially tested: macros, conditionals, structs (the syntaxes differ too much to share
  source), asar and WLA-DX (not installed here), Dormann/gilyon binaries (need their own assemblers'
  dialects).

### Real programs: Dormann's 6502 tests (`tests/corpus.rs`)

Klaus Dormann's 6502 functional test (6108 lines of ca65 source: 67 macros, 37 `.if`s, mutable
symbols, `.define`, segments placed by `.org`) and Bruce Clark's decimal test now assemble to
**exactly the bytes ca65/ld65 make** (65,536 bytes for the functional test), and both pass on the
`m65c816` emulator (the decimal test built with `cputype = 2`, because as written it checks NMOS
flag behaviour that a 65816 does not have). The sources are GPL and are not copied here: they come
from `$DORMANN_DIR` or the sibling `m65c816` checkout, and Linux CI clones them (`REQUIRE_CORPUS=1`).
Not attempted: the 65C02 extended-opcode test (it needs the Rockwell/WDC `smb`/`rmb`/`bbr`/`bbs`
instructions, which the 65816 does not have), and the interrupt test (needs a hardware feedback port).

Getting there needed these language additions, each a decision worth recording:

- **`=` also compares, `<>` is `!=`** in expressions (ca65 spellings). `name = expr` as a whole line is
  still an assignment.
- **Reassignable symbols:** `name .set expr` and `name := expr` (`.equ` is a constant, like `=`). The value must
  be known while reading. Each setting is its own internal symbol (`name#1`, `name#2`), and uses are
  renamed to the current one, so earlier code keeps the earlier value and a `.if` sees the value at that point.
  Setting a name that was defined as a constant is E0010.
- **`.define NAME =`** makes a word mean `=` (`carry equ 1`). That is the only `.define` form supported; anything
  else is E0003 rather than a guess. General token replacement was left out: it works below the parser.
- **`.res` (= `.ds`), `.error "text"` (E0023), `.endmacro`, `.zeropage/.code/.data/.bss`** (= `.segment "NAME"`),
  **`.p02` / `.pc02` / `.p816`** (the instruction set from there on: `.p02` refuses 65C02 opcodes, E0013),
  and **`.local a, b`** in a macro (the names become a different symbol on every call).
- **Segments without a layout** place themselves: each has its own address counter, starting at 0 and set by `.org`
  (as in ca65), and resumes where it left off when re-entered. Two that collide are refused (E0018). With a layout
  (`--config`), nothing changed: `.org` inside a segment is E0021 and a segment missing from the layout is E0020.
- **A bare `brk` is one byte on the 6502 and 65C02 levels, two on the 65816.** This reverses an earlier
  decision (always two). Every 6502 assembler, and Dormann's source, makes it one byte; on the 65816 the second
  (signature) byte is architectural, so the two-byte form stays there. `brk #n` is always two.
- **A leading `<` on an operand takes the low byte** (`ldx <(table-$fa),y`, as in ca65) instead of insisting the value
  fits. The `.b` suffix is still strict. (`>` at the start of an operand is still "force long"; ca65 uses `f:`.)
- **Parse errors are only reported for lines that are really read.** Text in a skipped `.if` branch is never looked at
  (ca65's `bne :+` anonymous labels in the unused branch of Dormann's source would otherwise be errors). A macro
  body is still reported where it is written, if that code is active, and again at each call.
- **Macros take as many arguments as they declare** (`tst_ax a, b, c`); a real instruction given three operands is E0003.
- **Conditions that depend on the current address** (`.if * & 1`, used to align). `*` is not known while reading, and
  the old code quietly used 0, which gave a wrong answer; now the program is read and laid out, the address at each
  such `.if` is noted (`Item::Probe`), and it is all done again with those addresses until they stop changing
  (at most 8 rounds, else E0017). Only the last round's diagnostics are shown. A constant defined from `*`
  (`here = *`) is an address, and using it in a `.if` is E0019.

`.align n[, fill]` pads to a multiple of `n` (1 to 65536), counted from the absolute address.

Still unsupported from ca65: anonymous labels (`:`, `:+`, `:-`), `.define` with parameters, `.setcpu`.



### Real 65816 programs: gilyon's `snes-tests` CPU test (`tests/snes_corpus.rs`)

The `cputest` ROM (68,000 lines of generated test code, a font, a header; 256 KiB over 8 LoROM banks) assembles
to the same 262,144 bytes as ca65 + ld65, in about 0.3 s including running ca65/ld65 and the Python generator
for the reference. The layout is the project's `lorom.cfg` written as a `Layout`. It needed:

- **Layouts like ld65's:** an area may be `fill`ed (padded to its size in a ROM image), and a segment may have a
  fixed `start` and an `align` (`[[segment]]` keys in `--config`; `Layout::placements`). Overlap with the segment
  before and overflow of the area are errors with the numbers in them. (An ld65 `.cfg` is not read; the test builds
  the equivalent `Layout`.)
- **`a:`, `f:`, `z:` operand prefixes** (ca65's force-absolute/long/direct page), any case, only in front of an operand.
- **`mvn #src,#dst`** (either operand may have the `#`), and **`brk`/`cop`/`wdm` with a plain signature byte**
  (`wdm $12`); the `#` form still works. This closes two of the differences listed in `tests/differential.rs`.
- **`.faraddr`** (3 bytes, = `.long`), and **`.export/.exportzp/.import/.importzp/.global/.globalzp`**, accepted
  and ignored (one file is one program; `: far` and the like are not looked at).
- **ca65's operand sizing, as options** (`Options::width_hints = false`, `Options::bank_relative_labels = true`; the
  CLI's `--ca65-sizing` sets both): ca65 sizes by value, ignoring leading zeros (`lda $0033` is direct page), and
  a label in a relocatable segment is an address within its bank: `jsr bank1_label` stays a `jsr` and the linker
  drops the bank byte. By default this assembler does the opposite on both counts (the digits written are a size;
  `jmp` to a label above $FFFF becomes `jml`), so the two are opt-in.
  `jsr` to an address above $FFFF is **never** turned into `jsl` (the routine's `rts` would pop two bytes where `jsl`
  pushed three): it is E0014 unless the bank is being dropped.
  The bank-relative rule applies only to labels defined inside a layout segment; constants, `.org` code and
  `f:`/`.l`/`jsl`/`jml` operands keep their full 24 bits.

The test runs in CI on Linux with the repository cloned (`SNES_TESTS_DIR`), and skips elsewhere. `SNES_DUMP=dir`
writes both ROMs and both symbol tables for comparing.

### Language server: references, rename, hover, project file

- **References / rename / hover** are plain functions over text in `src/lsp.rs` (`references`, `rename`,
  `prepare_rename`, `hover`), the same shape as `definition`. They find every use of a name this file defines:
  `@locals` belong to the last global label above them, macros match in any case and as `.name`, a register after a
  comma is not a use of a label called `x`, and a macro's parameters shadow symbols inside it. Rename refuses
  struct/enum members, instructions, names already defined, and a local turned global (or the reverse).
  Not done: names defined in other files (the index is per file).
- **`as65c816.toml`** (`src/project.rs`): `entry`, `cpu`, `include`, `ca65_sizing`, `[defines]` and the layout
  (`[[area]]`/`[[segment]]`), found by walking up from the source. The CLI applies it before the flags (`-D`
  replaces a project define; `-I` adds; `--cpu` overrides; `--no-project` ignores it). The server assembles the
  `entry` for any file the entry includes (falling back to the file alone), with the project's options; segment
  errors (E0020/E0022) are only hidden when there is no layout.

### M4b: separate compilation (object files and a linker)

Whole-program assembly stays the default and the safest path. M4b adds the other: assemble each file to an
object (`build --object`), link them with a layout (`link`). Decisions:

- **Sections are segments.** In object mode each segment is a section with its own counter from 0 (code before any
  `.segment` is in `CODE`, as in ca65), so a label is `(section, offset)`. `.org` is refused (E0021): the link
  layout says where a section goes. `.align n` records the section's alignment; the linker keeps it.
- **Operand size comes from the symbol's declared address size, not its value** (the value is not known): a label in
  a section, or an import, is `abs` (16 bit) by default; `.importzp`/`.exportzp` or a `: zp` suffix makes it direct
  page, `: far` 24-bit. A section named `ZEROPAGE` is direct page. `jsr far_label` is therefore refused (E0014), as
  in-assembly: use `jsl`. `a:`, `f:`, `z:` and `.l` still force.
- **A relocation is an offset, a size, a kind and an expression** (`Ex`: number, imported name, `(section, offset)`,
  and the usual unary/binary operators). Kinds: *value* (must fit the size, as written), *address* (a 16-bit
  operand: wraps, as ca65's linker drops the bank byte) and *branch* (signed, `target - next pc`, so a branch to
  another section or an import works). Everything that mentions no section label or import is resolved while
  assembling and leaves no relocation. A constant defined from a label keeps its expression.
- **The file** is a small versioned binary (magic `A65O`, version 1; varints; no external dependency). The reader
  never panics on bad input and names what is wrong.
- **The linker** lays the pieces out with the existing `Layout` (same `start`/`align`/`fill` rules, so
  `lorom.cfg`-style layouts work), concatenating same-named sections in command-line order, honouring each
  piece's alignment. It resolves exports, patches relocations with range checks that name the file and line, and
  produces an `Image` for the existing output formats. When the layout has `fill` areas the output is those areas
  one after another (ld65 style).
- **Testing:** a program split into files and linked must be byte-identical to the same program assembled whole
  (labels placed above $100 so both size the same way); plus the object reader against truncation at every length.
- **Not in this step:** object-level debug info, `.import`ed constants (an import is an address), libraries (`.a`).

### Speed

The Dormann functional test (6108 lines, thousands of macro calls) took 250 ms; it now takes about
30 ms, faster than ca65 + ld65 (56 ms measured together, on the same loaded machine). Found with
`scripts/profile.sh FILE.s` (samply, using `examples/bench.rs`):

- `SourceFile::line_col` counted newlines from the start of the file, and every macro call asked for
  it to label its expansion: quadratic, and over half the time. Line starts are now indexed once and
  searched (6.5x).
- Macro bodies are cut into pieces (text, argument, `.local` name) when defined, so a call stitches
  them together instead of lexing the body again, and macro definitions are shared, not copied, per call.
- Parsed text is cached by content, shared across the rounds of an address-dependent `.if`, so the
  second round parses nothing.

What is left is flat: parsing and building the tree, hashing, allocation. No further single cause.

### Apple IIgs OMF output (done)

`src/omf.rs`: `link_omf(objects, options)` joins objects into an OMF 2.0/2.1 load file, one segment per
section name. A relocation's expression is evaluated to a segment, an offset, a shift and a width (a sum of an
address and a number, a difference of two addresses in one segment, `<`, `>`, `^`, `&$FFFF`, shifts by constants);
anything else is an error naming the line. Written as `RELOC`/`INTERSEG`, `cRELOC`/`cINTERSEG` or `SUPER` records.
Tested by a separate loader in `tests/omf.rs` that reads the file back, places the segments where the normal linker
puts them and compares every byte, in all compression modes and both versions. Not done: object-file OMF
(`.o` for the Apple linker), library segments, `GLOBAL`/symbol records, multi-file `INTERSEG` (other load files),
and the 64 KB limit per segment (OMF allows more with no bank limit).

