# Merlin 32

`--dialect merlin` reads the source of Merlin 32 (Brutal Deluxe's cross assembler, v1.1.10), the
usual assembler for Apple IIgs 65816 work. Each line is turned into native text first (the line
numbers stay the same, so a message points at your line), then assembled like any other source.
Output is a flat binary: `as65c816 build prog.s --dialect merlin -o prog.bin`.

Every rule below was checked against the real `merlin32`, and `tests/merlin_dialect.rs` holds the
bytes it made. Merlin's own sample program (`Test/main.s` in its repository) assembles to the same
bytes.

## What is read

* **Fields by column:** a label starts in column 0; opcode, operand and comment follow, separated
  by spaces. `*` or `;` at the start of a line is a comment, and so is anything after the operand.
* **Labels:** `Name`, `:local` (belongs to the last label above it) and `]variable` (a number that
  can be set again with `]V = 5`; `]LABEL` on a line of its own is the address there, which a
  later `]LABEL` replaces).
* **Expressions have no precedence:** `2+3*4` is 20, everything works left to right. The operators
  are `+ - * / &`, `.` (or), `!` (exclusive or) and the comparisons `< > =`. `*` is the current
  address. `"A"` is the character with its high bit set, `'A'` is the plain character.
* **Prefixes:** in data and addresses `<`, `>`, `^` give the low byte, the second byte and the bank
  byte, and apply to the first term (`DB <$1234+1` is `$35`). In an immediate they apply to the
  whole expression (`lda #>$fff0+24` is `$00`). In front of a plain address they pick the size:
  `<` direct page, `|` absolute, `>` long, `^` direct page holding the bank byte. With none, a
  number below 256 is direct page and anything else absolute, cut to 16 bits (`lda $123456` is
  `AD 56 34`); only `LDX` and `STX` have a direct page form with `,Y`.
* **Widths:** the registers start 8 bits wide; `MX %mx`, `REP` and `SEP` change what an immediate
  takes, in the order written. A value too big for its field is cut to it without a message.
* **Data:** `DB DFB DW DA DDB ADR ADRL HEX DS` (`DS \` pads to a page), `ASC DCI REV STR STRL INV FLS`.
* **Structure:** `ORG`, `EQU`/`=`, `DO ELSE FIN`, `LUP n` ... `--^`, `DUM` ... `DEND` (the labels are
  the running address, and `DS` and data move it), `MAC` ... `<<<` with `]1`..`]8` and `]0` (the
  number of arguments), called by `NAME a;b`, `PMC NAME,a;b` or `>>> NAME.a;b`, `PUT`/`USE` (adds
  `.s` as Merlin does). Macros are expanded as text, as Merlin does: a macro that runs on into the
  next (`A MAC` then `B MAC`), `#` arguments (`#]1` given `#5` is `#5`), labels inside a macro
  that are private to each call, nested macros and `LUP` inside macros. `USE` of a macro library
  keeps only its macros and equates and reads each file once; `PUT` includes everything.
  `IF` is Merlin's: an `MX` condition, or a character test (true when the first and third
  characters are equal, as in `IF #=]1`); `DO` takes any expression.
* **Several `ORG`s:** the bytes go one after another whatever the addresses, as Merlin writes them.
* **Link scripts** (`TYP $06` and the like, with `ASM file` lines): the files are assembled one
  after another. Labels are private to their file except those named in `ENT`, which another file
  sees through `EXT`.
* **Accepted and ignored:** `XC LST EXP PAG SKP TR AST CYC DAT USR LNK SAV DSK REL OBJ EXD ERR
  END AUX XPL`, and `KND ALI LNA SNA DS` outside an OMF link script.

Every macro of the 46 toolbox libraries that ships with Merlin was called with several argument
shapes in both tools: 47,214 calls give the same bytes, and the 7,038 the real tool refuses are
not compared.

## OMF load files from a link script

A link script whose `TYP` is an OMF type (`$B3`, `$B5`...) makes each `ASM` file one segment, named
by the `SNA` line after it (ten characters are padded; a longer name gets a length byte; with no
`SNA` the name is blank). `KND` (the whole kind word), `ALI` (`NONE`, `PAGE`, `BANK`) and `LNA` (the
load name) set the segment's header; `DS` is read and ignored, as Merlin does. `ORG` and `REL` mean nothing there, since the loader places the segment.
`ENT` and `EXT` become the references between segments that the loader fixes up.

Build it with the OMF options, adding `--omf-merlin` so the file is written as Merlin writes it
(names ten characters wide, the attribute `$1000`, `SUPER` relocation records):

```
as65c816 build link --dialect merlin --omf --omf-merlin -o prog.s16
```

Checked byte for byte against the real tool: a `JSR`, `JSL`, `JMP`, `LDA label,X`, `DW`, `ADRL`,
`DB <label`, `LDA #label`, and `PEA` with no prefix or `<`, `>`, `^` that go into another segment; two or three
files; same-named and unnamed segments; long names.

## Not done

* **Where the real tool differs from what it should do**, and here we do the right thing: in a
  `DW` list, the items after one that refers to another segment are marked as references to that
  segment too (`DW FAR,START`), and `LDA #FAR+2` loses the `+2` in the relocation record. A branch
  into another segment (`BRA FAR`) is written as `80 FE` there and is an error here.
* `LUP` nested in `LUP` (the real tool refuses it too).

Five showcase programs are in `examples/*/*-merlin.s` (see the README); the real `merlin32` builds them to the same bytes.
