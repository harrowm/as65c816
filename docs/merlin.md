# Merlin 32

`--dialect merlin` reads the source of Merlin 32 (Brutal Deluxe's cross assembler, v1.1.10), the
usual assembler for Apple IIgs 65816 work. Each line is turned into native text first (the line
numbers stay the same, so a message points at your line), then assembled like any other source.
Output is a flat binary: `as65c816 build prog.s --dialect merlin -o prog.bin`.

Every rule below was checked against the real `merlin32`, and `tests/merlin_dialect.rs` holds the
bytes it made. Merlin's own sample program (`Test/main.s` in its repository) assembles to the same
bytes, except for the mid-file `ORG` case listed under *Not done*.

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
  `.s` as Merlin does).
* **Accepted and ignored:** `XC LST EXP PAG SKP TR AST CYC DAT USR LNK SAV DSK TYP REL OBJ EXT ENT
  EXD ERR END`.

## Not done

* **Several `ORG`s in one file.** Merlin writes the bytes one after another whatever the address;
  here a later `ORG` leaves a gap (filled with the `--fill` byte) and a lower one is an overlap.
  One `ORG` at the top, the usual case, is exact.
* **Macros that run on into the next one** (the toolbox libraries do this), macro-defined opcodes
  whose arguments carry a `#`, labels inside a macro that is used twice, and names that start
  with `~`. Arguments are substituted as tokens, not as text.
* **`LUP`** with `@` in a label; **`ENT`/`EXT`** linking and Merlin's OMF output; the link-script files (`asm`, `sna`...).
