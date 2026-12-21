# as65c816

A fast, strict assembler for the 65C816, the CPU of the Super Nintendo and the Apple IIgs (and the
65C02 and 6502 it descends from). One tool builds your ROM or load file, formats and disassembles
your code, runs unit tests on it, and talks to your editor.

## Why use it

**If you write SNES code**

* **It stops the bugs that burn a weekend.** Whether `lda #1` is an 8- or 16-bit load depends on the
  M and X flags, and getting it wrong assembles happily and crashes later. This assembler follows the
  flags through every path of your program and makes it an error (E0040) when it cannot tell, instead
  of guessing. A value that does not fit, a branch out of range, an instruction the CPU lacks: all
  errors, never silently wrong bytes.
* **Your existing code moves over.** It reads ca65, asar, WLA-DX and Merlin 32 source (`--dialect ca65|asar|wla|merlin`).
  libSFX's template builds to a ROM byte-identical to `ca65` + `ld65`; asar's own test suite passes;
  28 programs from WLA-DX's suite build byte for byte like `wla-65816` + `wlalink`.
* **A complete SNES build in one command.** `--format snes --map lorom` writes the header and
  checksum and pads the ROM; `--symbols` writes a bsnes symbol file; `.macpack snes` names the PPU,
  CPU and DMA registers and gives you DMA, VRAM and screen helpers. For a cartridge with a
  coprocessor, `--chipset sa1-ram --map-byte 0x23 --ram-kib 8` (or `super-fx-ram`, `dsp`...) fills
  the header's chipset, map and RAM size bytes; `SnesRom` has the same fields.
* **The rest of the console's CPUs.** SPC700 (the audio chip) and Super FX code assemble too, in
  the same file as your 65816 code.
* **Unit-test your routines.** `.test` / `.expect` blocks run on a built-in CPU model
  (`as65c816 test`), so a routine can be checked without a ROM, an emulator or a screenshot.

**If you write Apple IIgs code**

* **GS/OS load files straight out.** `--omf` writes an OMF load file (`.s16`) with relocations,
  segments, compression and a stack segment: no separate linker or memory layout needed.
* **The toolbox, ready to call.** `.macpack iigs` names the soft switches and Super Hi-Res memory and
  gives `tool _TLStartUp`, `gsos GS_Open, params`, `push_word` and `push_long`.
* **Worked examples.** `examples/` has Super Hi-Res programs (a rotating 3D cube, a rotozoomer, all 256
  colours on screen) and a script that puts them on a ProDOS disk image for an emulator.

**Either way**

* **Errors you can read.** Messages look like rustc's, with the line underlined.
* **Trusted because it is checked against the real tools.** Every opcode in every M/X width, random
  programs, Klaus Dormann's 6502 functional test and gilyon's 256 KiB SNES CPU test ROM are compared
  byte for byte with `ca65`/`ld65`, and the encoded programs are run on the
  [`m65c816`](https://crates.io/crates/m65c816) emulator.
* **Editor and tooling included:** a language server (`as65c816 lsp`), a formatter, a disassembler
  whose output re-assembles to the same bytes, cycle counts, and unused-name warnings.
* **A library as well as a program.** Use it from Rust to assemble in memory, patch a ROM, or build
  your own tool (see *As a library*).

## Written with it

Real programs built with as65c816:

* [bomber-snes](https://github.com/harrowm/bomber-snes): a Scramble-style shooter for the SNES, in
  65C816 and SPC700 assembler.
* [bomber](https://github.com/harrowm/bomber): a native 16-bit 65C816 Scramble-style shooter for the
  Apple IIgs.
* [firebird](https://github.com/harrowm/firebird): a native 65C816 shooter for the Apple IIgs.

## Quick start

```sh
cargo install as65c816

as65c816 build game.s                       # -> game.bin
as65c816 build game.s --format snes --map lorom --title "MY GAME" --symbols game.sym
as65c816 build prog.s --omf                 # Apple IIgs: prog.s16
as65c816 disasm game.bin --origin '$8000' --annotate
as65c816 disasm bbc.bin --arch 6502 --origin 0x1900 --symbols bbc.sym   # `ADDRESS NAME` per line
as65c816 disasm game.bin --origin '$8000' --entry '$8000' --entry '$FFEA' --map game.map
#   --entry: decode only what is reached from there (branches, jumps, calls); the rest is data
#   --map: `START-END code|bytes|words|string` per line (hex, both ends included)
as65c816 fmt --write src/*.s
as65c816 test game.s                        # run the .test blocks
as65c816 lsp                                # the language server, on stdin/stdout
```

A first program (`hello.s`):

```asm
.p816
.org $8000
reset:
    clc
    xce                 ; native mode
    rep #$30            ; 16-bit A, X and Y
    lda #$1234          ; assembled as a 16-bit load: the assembler knows A is 16 bits here
    sta $7E0000
loop:
    bra loop
```

It assembles to `18 FB C2 30 A9 34 12 8F 00 00 7E 80 FE`: note `A9 34 12`, the 16-bit immediate.

Coming from another assembler? `as65c816 build prog.asm --dialect asar` (or `ca65`, `wla`) reads
your source as it is; see *Running ca65, asar and WLA-DX source*.

## Installation

* **From crates.io** (needs Rust 1.96 or later): `cargo install as65c816`.
* **From source:** `git clone https://github.com/harrowm/as65c816 && cd as65c816 && cargo install --path .`
* **As a Rust dependency:** `cargo add as65c816` (with `default-features = false` to drop the
  command line).
* **Editor support:** point your editor's language-server setting at `as65c816 lsp`.

Check it worked with `as65c816 --version`.

## How it is built

Several input languages, one back end. Each language (the native syntax, ca65, asar, WLA-DX) has a
front end that reads its text and turns it into the same list of statements; everything after that is
shared.

```
source text --[front end per dialect]--> common statements --[one back end]--> bytes
 native / ca65 / asar / WLA-DX            (lower.rs, Item)    layout, sizing,     bin / snes / ihex /
                                                              linking, output     OMF / object files
```

* **Front ends** (`src/lower/`) read a dialect's quirks (macros, defines, sections, name rules) and
  hand on plain statements. They never decide how bytes are laid out.
* **The back end** (`asm.rs`, `widths.rs`, `output.rs`, ...) never asks which dialect it is. A dialect
  gives it a `Profile` of switches (how operands are sized, whether it patches a ROM, how labels
  split banks), grouped into `Sizing`, `Operands` and `Placement`.
* **Checked by tests.** `tests/architecture.rs` fails the build if the back end starts testing the
  dialect, and each dialect is held against its real tool (the corpora above).

That is why a fix to instruction sizing or range checking helps every dialect at once, and why adding
a language is a new front end rather than a new assembler: see
[`docs/adding-a-dialect.md`](docs/adding-a-dialect.md). WLA-DX specifics are in
[`docs/wla.md`](docs/wla.md).

## Reference

Contents: [the source language](#the-source-language) · [project file](#the-project-file) ·
[language server](#the-language-server) · [separate compilation](#separate-compilation) ·
[Apple IIgs load files](#apple-iigs-load-files-omf) ·
[running ca65, asar and WLA-DX source](#running-ca65-asar-and-wla-dx-source) ·
[output](#output) · [asar and WLA-DX in detail](#asar-and-wla-dx-in-detail) ·
[SPC700 and Super FX](#other-cpus-spc700-and-super-fx) · [math](#math-in-expressions) ·
[hardware packages](#hardware-packages) · [assumed registers](#assumed-registers) ·
[unit tests](#unit-tests) · [formatter](#the-formatter) · [cycle counts](#cycle-counts) ·
[unused names](#unused-names) · [dotless directives](#dotless-directives) ·
[examples](#examples) · [differences](#differences-from-other-assemblers) ·
[as a library](#as-a-library) · [developing](#developing)

## The source language

Case does not matter for instructions, directives and registers; names are case-sensitive.

```asm
; A label starts in column 0 (the colon is optional there), or is followed by a colon.
        .org $8000
reset:  sei
        clc
        xce                     ; native mode
        rep #$30                ; the assembler now knows M=16, X=16
        lda #$1234              ; so this is a 3-byte instruction
        sta $7e0000             ; six digits: long addressing
        lda $12                 ; two digits: direct page
        lda $0012               ; four digits: absolute
        lda <$0012              ; force direct page      (also  lda.b)
        lda !$12                ; force absolute         (also  lda.w)
        lda >$12                ; force long             (also  lda.l)
        sep #$30                ; back to 8-bit
@loop:  bra @loop               ; @names belong to the last ordinary label
        jmp reset               ; jmp becomes jml when the target needs it; jsr to another bank is an error
```

**Operand forms.** `#imm`, `dp`, `dp,x`, `dp,y`, `(dp)`, `(dp,x)`, `(dp),y`, `[dp]`, `[dp],y`,
`abs`, `abs,x`, `abs,y`, `long`, `long,x`, `sr,s`, `(sr,s),y`, `(abs)`, `(abs,x)`, `[abs]`,
`src,dst` for `mvn`/`mvp` (bank numbers). A leading `(` always means indirect, so write
`lda 2*(1+x)` as `lda (1+x)*2`.

**Register widths.** `lda #1` is 2 or 3 bytes depending on M, so the assembler works out M and X
at every instruction before it lays anything out. It follows `rep`, `sep`, `.a8`/`.a16`/`.i8`/`.i16`,
`php`/`plp` pairs and `sec`/`clc` + `xce` through every branch, jump and call, to a fixed point, so
loops and backward branches count, a routine starts with what its callers have, and its caller carries
on with what it returns with (a call to code outside the program is assumed to leave them alone).
Where the paths into a label disagree, or nothing is known (a label nothing branches to, `plp` with
no `php`, `xce` from an unknown mode, a `rep` operand that is not a constant), an immediate that
depends on the width is **error E0040**, saying which paths disagree. Settle it by naming the width:
`.a8`, `.a16`, `.i8` or `.i16` at the top of a block states what arrives there, and every branch that
arrives the other way is an error. Code with no label after a `jmp`, `bra` or `rts` is unreachable and
carries on from the code above. A routine that ends in an indirect `jmp` leaves what it returns with
unknown (E0040 names it; `.a16` and the like settle it), and `.a8`... written just before a label
count as written at it. `--ca65-sizing` (and `ca65_sizing = true`) instead follows `rep` and
`sep` in source order, as ca65's smart mode does, and checks nothing; asar's dialect sizes by the
digits written.

**16-bit-only programs.** `--wide` (or `width = 16` in the project file) makes every routine start
at 16 bits, so no `a16`/`i16` is needed at an interrupt handler or any entry nothing calls, and makes
`sep` of M or X, `.a8` and `.i8` **error E0041**. `.require wide` does the same from that line on,
and `.require any` ... `.require wide` opens an exception (a routine that needs 8-bit accesses).
A `.test` in a wide program starts with 16-bit registers, as `.test "name", wide` does.

**Sizes.** Direct page, absolute or long is chosen from the *digits written* when the value is a
plain number (`$12`, `$0012`, `$000012`), otherwise from the value, and never smaller than
what an earlier pass needed, so layouts settle. `bra` becomes `brl` when it must; a conditional
branch out of range is an error. A long branch to a target in the same bank wraps within the bank,
as the CPU does.

**Expressions.** Numbers `123`, `$FF`, `%1010`, `0x1F`, `0b101`, `'c'`; `*` is the current address;
`+ - * /`, `<< >>`, `& | ^`, comparisons `== != < > <= >=` and `&& ||` (1 or 0); unary `- + ~`, and
the byte selectors `<x` (low), `>x` (high), `^x` (bank), which bind tighter than any binary
operator: `lda #>table+1` is `(>table)+1`. Loosest to tightest: `||`, `&&`, comparisons, `|`, `^`, `&`,
shifts, `+ -`, `* /`, unary.

**Directives.**

| | |
|---|---|
| `.org addr` | set the address |
| `.a8 .a16 .i8 .i16` | say what M and X are |
| `.db .byte`, `.dw .word`, `.dl .long` | data (strings allowed in `.db`) |
| `.ds n[, fill]` | reserve `n` bytes |
| `.align n[, fill]` | pad up to a multiple of `n` |
| `.include "f"`, `.incbin "f"[, offset[, length]]` | files |
| `name = expr` | a constant |
| `.if .elseif .else .endif`, `.ifdef .ifndef` | conditionals (values known while reading: numbers, constants, `-D`) |
| `.macro name a, b` … `.endm` | textual macros: `name 1, 2` or `.name 1, 2`; `@labels` inside are private to each call |
| `.rept n` … `.endr` | repeat |
| `.struct S` … `.endstruct` | `x: .word`, `y: .byte`, `.ds 4`; defines `S::x` and `S::size` |
| `.enum E` … `.endenum` | `a`, `b = 5`, one to a line, indented or not; defines `E::a` and `E::count` |
| `.scope NAME` … `.endscope`, `.proc NAME` … `.endproc` | ca65's scopes: names defined inside are `NAME::x` from outside, and an inner name is found from within, then the scope around it, out to the top (`::x` is the top one). A scope may nest, may have no name, and cannot be opened twice. A `.proc` is a scope whose name is also a label at its start |
| `.segment "NAME"`, `.code`, `.data`, `.rodata`, `.zeropage`, `.bss` | switch segment: placed by `--config`, or without one by its own `.org` |
| `name .set expr`, `name := expr` | a symbol that can be set again (its value must be known while reading) |
| `.define NAME text`, `.define NAME(a, b) text`, `.undef NAME` | ca65's token macros: the name is replaced by the text (arguments in parentheses, or separated by commas to the end of the line); `.define NAME =` makes a word mean `=` (`carry equ 1`). It is text, so an argument that is an expression needs its own parentheses: with `.define HALF(x) x / 2`, `HALF(4 + 2)` is `4 + 2 / 2` (5, not 3); write `(x) / 2` in the body |
| `.ident`, `.concat`, `.string`, `.sprintf`, `.strlen`, `.strat`, `.left`, `.right`, `.mid`, `.tcount`, `.blank`, `.xmatch`, `.match`, `.defined`, `.const`, `.lobyte`..`.hiword` | ca65's pseudo-functions, done on the tokens of a line before it is read (`{...}` keeps a list together); `.and .or .not .bitand .bitor .bitxor .bitnot .mod .shl .shr` are the keyword operators |
| `.ifblank`, `.ifnblank`, `.ifconst`, `.exitmacro`, `.repeat n, i` | as in ca65; a macro call may leave out its last arguments |
| `:` and `:+`, `:-`, `:++`... | ca65's unnamed labels |
| `.res n[, fill]`, `.error "text"`, `.local a, b` | as in ca65 (`.local` names are private to each macro call) |
| `.p02`, `.pc02`, `.p816`, `.setcpu "65816"` | the instruction set from here on |
| `.smart` | accepted: `rep` and `sep` always set the register widths here, as in ca65's smart mode |

**Memory layout.** With a TOML file, segments go where the layout says, one after another in an
area, and everything (symbols, operand sizes, segment bases) is settled together:

```toml
[[area]]
name = "ROM"
start = 0x8000
size = 0x8000

[[segment]]
name = "CODE"
area = "ROM"
[[segment]]
name = "DATA"
area = "ROM"
```

`as65c816 build game.s --config layout.toml`. Code before any `.segment` stays at its `.org`.
A segment can also have `start = 0xFFC0` (a fixed address) and `align = 0x100`, and an area `fill = true`
(padded to its full size in a ROM image). As in ld65: a segment with `run = "RAM"` is stored in its own area but its labels are addresses in RAM; `define = true` (on a segment or an area) makes the linker define `__NAME_LOAD__`, `__NAME_RUN__`, `__NAME_SIZE__` (areas: `__NAME_START__`, `__NAME_SIZE__`); and `bss = true` keeps a segment's bytes out of the image (it has addresses, but the file ends before it). `-U` / `--auto-import` makes a name used but never defined an import, as with ca65's `-U`, so libSFX's Template links to the same ROM as ca65 and ld65.

## The project file

`as65c816.toml`, in the source's directory or any above it, holds what belongs to the program rather than to
one run, so the command line and the editor assemble it the same way:

```toml
entry = "src/main.s"      # the file that includes the others
cpu = "65c816"            # 6502, 65c02 or 65c816
include = ["inc", "lib"]  # for .include and .incbin, relative to this file
width = 16                # 16-bit-only program: see "16-bit-only programs"
ca65_sizing = false       # size operands as ca65 does (by value; labels are bank-relative)

[defines]                 # like -D
DEBUG = 1

[[area]]                  # the layout, as for --config
name = "ROM"
start = 0x8000
size = 0x8000
[[segment]]
name = "CODE"
area = "ROM"
```

Flags override it (`--cpu`, `-D`), add to it (`-I`), or switch it off (`--no-project`). In the editor, a file
that the `entry` includes is assembled from the entry, so its symbols resolve and its errors are real.

## The language server

`as65c816 lsp`: diagnostics as you type, formatting, outline, go to definition, **find references**,
**rename** (labels, `@locals`, constants, macros; refuses instructions and names already taken), **hover**
(a symbol's definition; an instruction's forms with opcodes and sizes; what a directive does) and completion.
Names are resolved within the open file (not across files). Formatting follows the file's dialect:
a file with dotted directives (`.proc`) is formatted like `fmt`, any other is native and formatted like
`fmt --dotless`. To try it without an editor: `python3 scripts/lsp_format.py FILE [--diff]` starts the
server, asks it to format `FILE` and prints the result.

## Separate compilation

Large programs can be built a file at a time and joined later:

```sh
as65c816 build main.s --object     # main.o
as65c816 build lib.s  --object     # lib.o
as65c816 link main.o lib.o --config layout.toml -o game.bin
```

Names are shared with `.export name` / `.import name` (also `.global`, and `.exportzp` /
`.importzp` for direct-page names). An import is sized by how it was declared: `.import name` is
an absolute address, `.importzp` is direct page, `.import name: far` is a 24-bit address. Write
`.export name: far` to say the same of an export. Each `.segment` becomes a section counted from
0 (`ZEROPAGE` is direct page); the linker places them with the same layout file that `build
--config` uses, joins sections of the same name in the order the objects are given, and works out
branches, `<label`/`>label` and sums such as `end - start`. Anything that does not fit (a branch
too far, a value too wide for its field) is an error that names the source line. A linked image
is the same bytes as the whole program assembled at once. Not available in an object: `.org`
(the layout decides), and block-move banks that are addresses. With `fill = true` areas in the
layout, `link` writes a full ROM like ld65 does. `jsr` to a `far` import is refused (E0014), as
`jsr` to a far label is.

## Apple IIgs load files (OMF)

```sh
as65c816 build prog.s --omf                          # prog.s16, one step
as65c816 link main.o lib.o --omf --omf-entry start -o prog.s16
```

A GS/OS loader decides where each segment goes, so addresses are written as relocations, not
fixed values, and no memory layout is needed. Each `.segment` name (and `CODE` for code before
any) becomes one OMF segment, in the order the names first appear, up to 64 KB each. `jsr`/`jsl`
to a label, `lda label`, `.word`/`.dl label`, `<label`, `>label`, `^label` and `label + 3` are
relocated; the difference of two labels in one segment is just a number. A sum of two addresses,
an address times two, or a branch to another segment cannot be relocated and is an error naming
the line. The writer's output is checked by reading it back with a separate loader and comparing
the bytes with what `link` puts at the same addresses.

`.org` is an error here (E0021), since the loader places the segment. Code that must sit at a fixed
offset in its segment, so that labels match a flat build, is padded up to it instead: `ds ADDR - *`
reserves the bytes up to offset `ADDR` and means the same in both builds. With `align=bank` on the
segment, the offset is the low 16 bits of the loaded address.

Options: `--omf-segment NAME=kind,attributes,...` (kinds `code`, `data`, `jump-table`, `pathname`,
`init`, `dp-stack`; attributes `dynamic`, `private`, `position-independent`, `reloadable`,
`absolute-bank`, `no-special-memory`, `bank-relative`, `skip`; also `align=none|page|bank`,
`org=ADDR`, `load-name=NAME`); `--omf-stack SIZE` (adds a direct page and stack segment);
`--omf-entry NAME` (where the program starts; the name has to be exported, `.export NAME`); `--omf-merlin` (write the file as Merlin 32 does, for its link scripts: `docs/merlin.md`); `--omf-load-name`; `--omf-version 2.0|2.1`
(2.1 adds `TEMPORG` and the bank-relative and skip attributes); and `--omf-compress
none|compact|super` for `RELOC`/`INTERSEG` (every loader), `cRELOC`/`cINTERSEG`, or `SUPER`
records (GS/OS 5 and later; the smallest). Sections named `DATA`, `BSS` and `RODATA` are data
segments, the rest code. The file is plain OMF: the ProDOS file type (`$B3` for an S16
application) is set when you copy it to a disk image, which `as65c816 disk` does (below). `build --omf --symbols file` writes the labels
as `SEGMENT:OFFSET name` (hex offset), since the loader decides the address; `link --omf` cannot
write one. Not written: symbol records or library files.

### A disk image with the program and its icon

```
as65c816 build game.s --omf -o dist/GAME.s16
as65c816 disk new dist/GAME.po --name GAME
as65c816 disk add dist/GAME.po GAME:dist/GAME.s16
as65c816 disk ls  dist/GAME.po
```

`disk new` makes an empty ProDOS volume (`--blocks N`, 1600 by default; `--from SYSTEM.po` starts from
a copy of a bootable disk instead). `disk add` takes `NAME:FILE[:TYPE[:AUX]]` (`DIR/NAME` puts the
file in a folder); TYPE and AUX are `$B3`, `0xB3`, `B3` (a letter a to f makes it hexadecimal) or
decimal. A file that ends in `.s16` is type `$B3` unless you say; anything else is `$06` with the
address `$2000`. `disk mkdir PATH` makes a folder and `disk ls IMAGE [PATH]` lists one. Names are
written in upper case (GS/OS cannot open a folder stored in lower case) and a name that is not a
ProDOS name is refused. A new disk has no boot code; a folder holds 12 files at most.

A program of type `$B3` also gets a Finder icon: `disk add` makes the folder `ICONS` if need be and
puts an icon file (type `$CA`) there, matched to the program's name and type. The built-in picture
is a white page with "LDA" and "JMP" on it. `--no-icon` leaves it out and `--icon FILE.icn` uses your
own; `examples/icon.py` draws one from text, with the 640-mode colours explained.

## Running ca65, asar and WLA-DX source

`--dialect native|ca65|asar|wla|merlin` chooses the language of the source (native is the default and
`--asar` is `--dialect asar`); each one builds with a single command, and *asar and WLA-DX in detail*
says what is supported.

```sh
# ca65: strictly ca65's language (dotted directives, no additions of ours)
as65c816 build game.s --dialect ca65 --format snes --map lorom -o game.sfc   # .org places the code
as65c816 build game.s --dialect ca65 --config layout.toml -o game.bin        # .segment, TOML layout

# asar: directives without a dot; `lorom`/`hirom`... choose the map. (--asar is --dialect asar.)
as65c816 build patch.asm --asar -o game.sfc
#   to patch an existing ROM, use the library: Options::inputs.rom is the ROM, Assembly::rom the result

# Merlin 32 (Apple IIgs): columns, :local labels, ]variables; see docs/merlin.md
as65c816 build prog.s --dialect merlin -o prog.bin

# WLA-DX: .MEMORYMAP, sections, .SNESHEADER; the linked ROM, as wla-65816 + wlalink make it
as65c816 build main.s --dialect wla -o game.sfc
as65c816 build main.s other.s --dialect wla -D NAME=value -o game.sfc   # several object files
```

For a WLA-DX project that uses a `linkfile`, give every source of its `[objects]` in order and
each `[definitions]` entry as `-D NAME=value`. Add `--no-project` to ignore an `as65c816.toml`
in the directory. `as65c816 build --help` lists everything.

## Output

`--format bin` (default; gaps filled with `--fill`), `snes` (LoROM or HiROM, header and checksum
filled in, padded to a power of two; the vectors are yours: `.org $FFFC` / `.dw reset`), `ihex`.
`--symbols file` (`--symbol-format bsnes|plain`) writes the labels; `--listing file` writes
address, bytes and source.

`--cpu 6502|65c02|65c816` refuses instructions the CPU does not have. `-D NAME[=value]` defines a
constant, `-I dir` adds an include directory, `--error-format short` prints one line per error.
`skip n` moves on without writing (the ROM keeps what it had there).

## asar and WLA-DX in detail

The ROM-patching directives (`.freespace`, `.pushpc`, `.lorom`, ...) belong to asar: native and ca65
refuse them unless `--rom-directives` is given (native only). `ca65` is strictly ca65's language
(dotted directives, none of this assembler's additions).

`--dialect wla` reads WLA-DX's 65816 language and writes the linked ROM, as `wla-65816` plus `wlalink` do:
`.MEMORYMAP`/`.ROMBANKMAP`, `.BANK/.SLOT/.ORG`, sections of every kind (FREE, SEMIFREE, FORCE, ...,
`AFTER`, `APPENDTO`), `.RAMSECTION`, `.SNESHEADER` with its checksum and vectors, `.STRUCT/.ENUM/.DSTRUCT`,
textual macros, `.DEFINE/.FUNCTION`, `.ASCIITABLE`, the state functions (`accu()`, `slot()`, `base()`...)
and several object files in one build (`build --dialect wla main.s other.s -D NAME=value`, the
linkfile's `[definitions]` being the `-D`s). Checked against the real tools on the WLA-DX test programs
(all 28 that the real tools accept build byte for byte; `tests/wla_corpus.rs` lists none as failing). See
`docs/wla.md` and `examples/wla-snes/main.s`.

`--asar` reads asar's language and patches a ROM the way asar does (`Options::inputs.rom` is the ROM to
patch; `Assembly::rom` is the result, and `build` writes it). Supported: directives without a dot,
`!defines` (text, `#=` math, `?=`, `+=`), `if`/`elseif`/`else`, `while`, `for`, `macro` (including
`...` arguments, `?labels` and `<...[n]>`), `function`s, `namespace`, `.sub` labels, `global`, `+`/`-`
labels, `struct`/`extends`/`sizeof`, character tables (`'a' = $01`), the memory maps (`lorom`,
`hirom`, `exlorom`, `exhirom`, `sfxrom`, `sa1rom`, `norom`) with `base`, `pushpc`, `pad`/`fill`, bank
crossing checks, the optimizer settings (`optimize dp`/`address`, `dpbase`, `bank`), `read1()` and
the other ROM functions, and free space (`freecode`, `freedata`, `autoclean`, `prot`, RATS tags,
`incbin file -> label`), `arch spc700`/`superfx`/`65816`, `spcblock` and `arch spc700-inline`,
`warn` and `print` (with `dec`, `hex` and `bin`), `warnings push`/`pull`/`disable`/`enable`,
`table "file"[,ltr|rtl]` (a character the file does not mention keeps its ASCII value) and the
floating point functions (`sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `log`, `log2`, `log10`, `sqrt`;
a result that comes from a function is cut off to a whole number like a C cast; see below for decimals). (`spcblock ... custom` is checked and refused as asar does, which has not
built it yet.)

**Which math you get.** As in asar itself, a patch with no version line gets the legacy math: operators
go left to right with no priority (`1+2*3` is 9), and `math round` is on (each step is cut to a whole
number). asar warns that both are deprecated. A patch moves to the modern rules in either of two ways:

```
asar 1.90          ; priorities (* / % before + -), and no rounding of intermediate results
math pri on        ; or switch just the priorities on (and `math round off` for the rounding)
```

Put `asar 1.90` at the top of a new patch, or use parentheses and it does not matter. Even with
priorities on, `&`, `|` and `^` are one level, left to right (`6|1&3` is 3), as in asar. A decimal that is not whole is always cut toward zero (`db 4.5` is 4), as in asar; under `asar 1.90`
an `if`, `while` or `select` still sees the fraction (`if 0.1` is true).

asar's own test suite is the check (`tests/asar_corpus.rs`, run with `ASAR_TESTS_DIR` pointing at a
checkout of asar): every test passes (94 of 94). Twenty-two of them are tests that expect an error
and get one, and the run says so. It compares the whole ROM, bytes and errors, but not warnings or printed text.

## Other CPUs: SPC700 and Super FX

The SNES sound CPU and the Super FX coprocessor are assembled with the same labels, expressions,
macros, sections, objects and linker as the 65816. Say which one the code is for with `.arch` (or
asar's `arch`) in the source, `--arch` on the command line, or `arch = "spc700"` in the project file:

```asm
        .arch spc700
start:  mov a,#$12          ; E8 12
        mov $33,#$44        ; 8F 44 33   (the source operand is written first in the bytes)
        mov a,$1234+x       ; F5 34 12
        mov a,($12)+y       ; F7 12
        set1 $12.3          ; 62 12
        bbs $12.3,start     ; 63 12 rel
        or1 c,!$1234.5      ; 2A 34 B2
        bne start

        .arch superfx
        ibt r1,#$12         ; A1 12
        move r2,r1          ; 21 12   (with r1, to r2)
        lm r5,($1234)       ; 3D F5 34 12
        bra start
```

The syntax is asar's. A direct page operand is chosen by value (known and under $100) unless the code
is read as asar, which goes by how the number is written (`$12` is short, `$0012` is long, a name is
long); `.b` and `.w` after the mnemonic force either. A Super FX `move` picks `ibt` or `iwt`, `lms` or
`lm` the same way. In an asar patch, `spcblock` writes the SPC upload blocks (a length and an address, then
code that runs at that address). `disasm --arch spc700|superfx|6502|65c02` disassembles those CPUs (a 6502 has no `REP`/`SEP`; opcodes it lacks become `.db`) (and `--annotate` works); the formatter and the language server follow the `.arch` directive in the source.

## Math in expressions

Native expressions have floating point functions, worked out while assembling: `sin`, `cos`, `tan`,
`asin`, `acos`, `atan`, `log`, `log2`, `log10`, `sqrt`, `pow(x, y)`, `round`, `floor` and `ceil`,
and decimal numbers (`1.5`), and the constants `pi`, `tau` (2π), `e` and `sqrt2` (unless the program defines a name of its own). A name
that is a constant by then (a `.repeat` counter, an equate) has its value, and an equate that holds
a decimal (`TAU = 6.283185307179586`) keeps its fraction for the math that uses it; an integer field
(`byte TAU`) takes the whole number. A result that is a whole number give or take rounding is that number; any other is cut
off toward zero, so use `round()` when you want it rounded:
`.repeat 64, i` `.word round(sin(i * 2 * pi / 64) * 256)` `.endrepeat`.

## Hardware packages

`.macpack snes` names the PPU, CPU and DMA registers (`INIDISP`, `VMAIN`, `MDMAEN`, ...) and gives
`snes_init`, `snes_screen_on`/`_off`, `snes_wait_vblank`, `snes_vram_address` and
`snes_dma_to_vram`/`_to_cgram`. `.macpack iigs` names the soft switches and super hi-res memory, and
gives `tool call` (`tool _TLStartUp`), `tool_space`, `push_word`, `push_long` and
`gsos GS_Open, params` for the Tool Locator and GS/OS. They are macros over the plain language, so
they are a starting point to read and copy.

## Assumed registers

`.assume dp, $4300` says the direct page register holds `$4300`: `lda $4310` is then the two-byte
`lda $10`, and an address outside the page (even `$10`) is absolute. `.assume dbr, $80` says the
data bank is `$80`: `lda $802100` is the three-byte absolute `lda $2100`, other banks stay long.
Jumps and `pea` are not changed. `.assume off` forgets both. (Assume what the code really sets up,
with `phd`/`tcd` and `phb`/`plb`.) The assembler follows a constant you load and then set in a straight
line (`lda #$4200` `tcd`, or `lda #$80` `pha` `plb`) and warns, `W0045`, when it is not the value the
`.assume` says. It cannot check a value it does not know, and a label forgets what it was following.

## Unit tests

Test code in the same file, on the CPU model: `.test "name"` starts one, `.endtest` ends it, and
`.expect` checks what the code left (`a x y s d p dbr pbr pc carry zero`, or `.expect mem, addr,
value` / `mem16`). The test runs from the `.test` until the CPU reaches `.endtest`, in native mode
with 8-bit registers (`.test "name", wide` starts with 16-bit A, X and Y, and the assembler sizes
the test's immediates to match); `as65c816 test FILE` runs them all and exits 1 if one fails. The test code
is part of the image, so keep it in a `.if`, or its own file, when it should not be shipped.

## The formatter

`as65c816 fmt` puts a source file in one style. It only changes layout (spaces, indent, blank lines),
never what the program means, and formatting a formatted file changes nothing.

```sh
as65c816 fmt FILE                    # print the formatted text
as65c816 fmt --diff FILE             # show what would change; write nothing (exit 1 if anything would)
as65c816 fmt --check FILE...         # for CI: exit 1 if a file would change, and say how much
as65c816 fmt --write FILE...         # rewrite the files in place
as65c816 fmt --dotless FILE          # a native (dotless) file: format it and keep it dotless
```

**The layout:**

* Statements are indented 4 spaces, and a label starts in column 0. A label in front of a block
  (`Table: repeat 8, i`) goes on its own line.
* The inside of `repeat`, `if`, `while` is indented one more level for each block (`else` is level
  with its `if`), and so are assignments (`name = value`, `name .set value`) inside them.
* `macro`, `struct`, `union`, `enum` and their ends are in column 0 with the body 4 in. The members of
  a struct line up by the longest name.
* `segment`, `code`, `data`, `rodata`, `bss`, `zeropage`, `define`, `macpack`, `setcpu`, `include`
  and `assert` are in column 0 (inside a macro they keep the macro's indent).
* A comment after a statement starts in column 32, however deep the statement is, with at least two
  spaces before it. Spacing around commas in operands and data is made the same everywhere.
* A line the formatter cannot read (a call to your own `define`d function, say) keeps its text and
  gets the indent of the code around it.

To keep a hand-laid table as it is, put it between two comment lines, which can be anywhere in the
file:

```
; fmt: off
Table:  .byte  1,  2,  3
        .byte 10, 20, 30
; fmt: on
```

**Using it safely.** `fmt` never runs by itself (not when you assemble), and keeps no backup copy:
keep your files in version control. `fmt --write` refuses a file of 20 lines or more when more than
30% of its lines would change, which is what the first format of an old file does: look at `--diff`,
then use `--force` (or `--max-change PERCENT`). `--check` says what share of the lines would
change, so a CI step `fmt --dotless --check examples/*.s` keeps files formatted.

**Spelling.** `--to-dotless` and `--to-dotted` also convert between the native spelling (`if`,
`strlen(s)`) and ca65's (`.if`, `.strlen(s)`), and with `--spelling-only` change nothing else; see
[Dotless directives](#dotless-directives).

**In an editor,** the language server formats the open file (format on save, or "Format
Document"), as `fmt` does: a file with dotted directives as ca65 text, any other as native. To try
that without an editor, `python3 scripts/lsp_format.py FILE [--diff]` starts the server, asks it to
format `FILE` and prints the result.

## Cycle counts

`cycles(from, to)` is the fewest cycles the code between two labels takes, and `cycles_max(from, to)`
the most, in the order the code is written (branches are not followed: bracket the path you mean
with labels). Each instruction is timed by running it on the CPU model with the register widths the
flow analysis found; its best and worst case differ for a branch (taken or not), an indexed access
that crosses a page, and a direct page register that is not page aligned. Use it for budgets:
`.assert cycles(Start, Done) <= 2000, error, "over the VBlank budget"`. `--listing FILE --cycles`
adds `[2]` or `[3-4]` after the bytes of each instruction. Timing is that of the 65C816; a 6502 or
65C02 program is timed in emulation mode, so its extra-cycle cases are approximate.

With one label, `cycles(Routine)` and `cycles_max(Routine)` run from the label to the first `rts`,
`rtl` or `rti` after it (the return is counted), so a routine needs no end label.

## Unused names

`W0046` says a 16-bit store (`sta`, or `stx`/`sty` with 16-bit X) goes to a label whose next label starts one
byte on, so the second byte lands on that variable. It is quiet when the same run of code stores to
that next name afterwards, and `stz` is left out, since one two-byte `stz` often clears two variables.

`W0043` says a label is never used, and `W0044` that a variable is stored to (`sta Flag`) but never read.
Any mention of a name counts as a use: `lda Buf+4`, `lda Table,x`, `ldx #Buf`, `pea Buf`, `.word Ptr`,
`cycles(Routine)`. Taking an address counts too, since the pointer may be read from anywhere, so
pointers and address maths do not cause false reports. Only a plain `sta`, `stz`, `stx` or `sty` of the
name is a write. A variable that sits `n` bytes after an earlier label that is read as `Label + n`
(`lda Dyn + 2` reads the third byte of `Dyn`) counts as read. Labels you export, and the first label of each segment (the entry), are never
reported, and neither are constants (`name = value`, `define`).

An unused `@local` label is always reported. `--warn-unused` (or `warn_unused = true` in the project
file) checks every label and the write-only variables as well. A label reached only through its
neighbour's offset (`lda First+2`) looks unused, so use it as a pair or leave the check off for that
file.

## Dotless directives

ca65 writes directives with a dot (`.if`, `.proc`, `.strlen(s)`, `.and`). In the native syntax the
dot is optional, and both spellings work (the examples are written without it; `--no-dotless`, or
`dotless = false` in `as65c816.toml`, allows only the dotted spelling):

```
proc Show
    if msg and not quiet
        byte strlen("hi")
    endif
endproc
```

A word is only a keyword where a keyword can be: first on a statement (after any `label:`), a
function name followed by `(`, an operator inside an expression. So `size = 4`, `data:` and
`lda data` are still ordinary names (as is `out .set 3`). If a reserved word is wanted as a name in a keyword position,
write `r#name` (`r#fill 4` calls a macro called `fill`). The pseudo-variables (`.cpu`, `.version`,
`.time`, `.paramcount`, `.asize`, `.isize`) keep their dot. `as65c816 fmt --to-dotless FILE` and
`--to-dotted` convert a file, adding `r#` where it is needed; the list of reserved words is
`DIRECTIVES` in `src/dialect.rs`.

## Examples

`examples/` has programs for the Apple IIgs's Super Hi-Res screen, each written in the three
languages this assembler reads (the real `ca65`/`ld65` and `asar` build the same programs to the same
bytes, and `tests/examples.rs` keeps ours equal and runs them on a CPU model):

* `3dcube/`: a rotating 3D wireframe cube. The native version has a `.struct` for the direct page,
  macros for a rotation, the perspective and the wait for the screen, and tables made by `.repeat`;
  the asar version uses a `struct`, macros, `function`s, `for` loops, a `namespace`, `assert` and
  `print`, and builds its sine table from `sin()`.
* `3dsolid/`: the same with filled, back-face-culled faces, written the same ways.
* `rotozoom/`: a rotating, zooming texture with colour cycling, with the sine table, the rainbow and
  the font worked out while assembling. The test checks every pixel against a model.
* `rainbow/` (native only): all 256 colours Super Hi-Res can show at once. The screen is 16 columns
  of colours 0 to 15, and each band of 13 scanlines is drawn with a different palette (the scanline
  control bytes pick it): colour c of palette p is hue c at brightness p, so the grid is the whole
  16 x 16 range, and the hues slide sideways a step every two frames. The test checks the pixels,
  the palette of every line, the brightness of each palette and that the hues move.
* `banner/`: a text-mode program that prints three messages. Native and ca65 use `.scope`, `.proc`,
  `.enum`, `.concat`, `.sprintf` and `.strat`; asar uses a `table` file (so a string is plain text
  with the Apple II's high bit set), a `namespace`, a `struct` and defines inside strings.

The same programs are also written in asar's, ca65's, WLA-DX's and Merlin 32's syntax (`*-asar.asm`,
`*-ca65.s`, `*-wla.s`, `*-merlin.s`; not `toolbox`), as showcases of each. They build with `--dialect wla` or `--dialect merlin` (no layout
file: the WLA-DX ones carry a `.MEMORYMAP`, the Merlin ones an `ORG`), to the same bytes as the
native versions: the real `wla-65816` with `wlalink` and the real `merlin32` give those bytes from the
same files too, and `tests/examples_dialects.rs` keeps ours equal. The WLA-DX versions use `.ENUM`,
`.MACRO`, `.FUNCTION`, `.REPEAT ... INDEX`, `sin()` and `.ASCIITABLE`; the Merlin ones use `DUM`,
`MAC`, `LUP` and `]` variables, with the tables that need functions worked out beforehand.

`examples/build-disk.sh` builds every program and puts them on a ProDOS disk image for an emulator
as system files (`NAME.N.SYSTEM` native, `.A.` asar, `.C.` ca65); `as65c816 disk` writes the
volume, and `-i disk.po` adds them to a copy of a bootable disk.

## Differences from other assemblers

Pinned by tests so they cannot change by accident: direct page versus absolute follows the digits
written (ca65 follows the value); on the 65816 `brk` and `cop` carry a signature byte (`brk` is two
bytes, `cop #$12` takes `#`; on the 6502 and 65C02 a bare `brk` is one byte, as everywhere); `mvn $01,$02`
takes bank numbers. A leading `<` takes the low byte (`ldx <(table-$fa),y`), as in ca65. See [`docs/decisions.md`](docs/decisions.md)
for these and the design decisions.

## As a library

```rust
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::{assemble, Options, diag::Diagnostics, source::MemoryLoader};

let mut files = MemoryLoader::new();
files.insert("main.s", &b".org $8000\n lda #1\n rts\n"[..]);
let mut diagnostics = Diagnostics::new();
let assembly = assemble("main.s", &files, &mut diagnostics, &Options::default());
assert!(assembly.succeeded());

let mut bytes = Vec::new();
RawBinary::default().write(&assembly.image, &mut bytes).unwrap();
assert_eq!(bytes, [0xA9, 0x01, 0x60]);
```

Loading files, reporting diagnostics, writing output and writing symbols are traits
(`SourceLoader`, `DiagnosticSink`, `OutputFormat`, `SymbolFormat`), so an editor, a build system
or a WASM page can supply its own. `default-features = false` leaves out the command line.

## Developing

```sh
cargo test --all-features                       # needs ca65 (cc65) for the differential tests
cargo clippy --all-targets --all-features -- -D warnings
cargo llvm-cov --all-features --no-report && ./scripts/check_coverage.sh
cargo mutants --all-features -j 4 -- --release  # slow
```

MIT OR Apache-2.0.
