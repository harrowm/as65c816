# Changelog

## 0.10.1 - 2026-12-21

Closes issues #45 and #46.

| Issue | Kind | What changed |
|---|---|---|
| #46 | Fix | SPC700: `!label` (and `!label+x`) forces the 16-bit form with the label's address; it assembled as `$0000`. |
| #45 | Fix | A `.test` that calls (`jsr`, `jsl`) a routine placed right after its `.endtest` no longer ends on the call. |
| - | Docs | The README lists the programs written with the assembler: bomber-snes, bomber and firebird. |

## 0.10.0 - 2026-12-20

Closes issues #36 to #43.

| Issue | Kind | What changed |
|---|---|---|
| #40 | Fix | A `jsr` to a routine ending in an indirect `jmp` no longer hides what follows: the widths there are unknown (E0040 names the routine) instead of silently 8-bit. `.a16`/`.i16` settle them. |
| #43 | Fix | `.a8`/`.a16`/`.i8`/`.i16` written just before a label apply at that label, so an interrupt handler needs no `sep`. |
| #36 | Docs | The README no longer says the disassembler, formatter and language server know only the 65816. |
| #42 | Feature | `SnesRom` and `--format snes` set the chipset, RAM size, map byte and Super FX expansion RAM (`--chipset`, `--ram-kib`, `--map-byte`, `--expansion-ram`). |
| #39 | Feature | `.test "name", wide` starts a test with 16-bit A, X and Y. Every `.test` now sets the assembler's widths to what its CPU starts with. |
| #41 | Feature | `--wide`, `width = 16` in `as65c816.toml` and `Checks::wide` start every routine at 16 bits. |
| #37 | Feature | In wide mode `sep` of M or X, `.a8` and `.i8` are errors (E0041); `.require wide` / `.require any` set the mode for a stretch of source. |
| #38 | Feature | `disasm` takes `--arch 6502\|65c02`, `--symbols FILE`, `--map FILE` and `--entry ADDR`. |

Library API: `DisasmOptions` has a new `cpu` field, and `disassemble_with`, `Guide`, `Symbols` and
`Map` are new in `disasm`; `SnesRom` has new public fields; `Checks` has `wide`.

### Details

* **`disasm --arch 6502|65c02`** decodes a 6502 or 65C02 program (no `REP`/`SEP`, so `$C2` and `$E2`
  are not read as width changes; opcodes the CPU lacks become `.db`; the text starts with `.p02` or
  `.pc02`), and **`disasm --symbols FILE`** (`ADDRESS NAME` per line, or `BB:AAAA`) writes labels at
  those addresses and the names in `jsr`/`jmp`/`jsl`/`jml`/branch operands, with `NAME = $ADDR` for
  a name outside the code (#38). `DisasmOptions` has a new `cpu` field; `disassemble_with` and
  `Symbols` are new. **`--map FILE`** (`START-END code|bytes|words|string`, hex) writes data as `.db "text", $00` or
  `.dw` instead of instructions, and **`--entry ADDR`** (repeatable) decodes only what is reached
  from the entry points by following branches, jumps and calls (each path with its own `REP`/`SEP`
  widths), leaving the rest as data. `Guide` bundles `Symbols`, `Map` and the entries for
  `disassemble_with`. A label that code only reaches from elsewhere gets `.a8`/`.a16` after it.
* **16-bit-only programs** (#41, #37): `--wide`, `width = 16` in the project file and
  `Checks::wide` start every routine at 16 bits (a callerless handler needs no `a16`/`i16`) and
  make `sep` of M or X, `.a8` and `.i8` an error, E0041. `.require wide` / `.require any` do it
  for a stretch of the source, which is the way to allow an exception. A `.test` is wide in a wide
  program.
* **`.test "name", wide`** starts a test with 16-bit A, X and Y, and sizes its immediates to match
  (#39). Every `.test` now also sets the assembler's widths to what the test's CPU starts with
  (8 bits, or 16 with `wide`) instead of inheriting them from the code above.
* **`SnesRom` and `--format snes` set the chipset, RAM size and map byte** (#42): `chipset`
  (with `snes::chipset` constants and names such as `sa1-ram`), `ram_kib`, `map_byte` (`0x23` for
  the SA-1) and `expansion_ram` (Super FX, `$FFBD`); `--chipset`, `--ram-kib`, `--map-byte`,
  `--expansion-ram`. The checksum already covered the header.
* **README: the disassembler, formatter and language server follow the CPU**, not the 65816 only (#36).
* **A routine that ends in an indirect `jmp` no longer hides what follows its call** (#40). The
  code after `jsr Dispatch` was treated as unreachable and its widths defaulted to 8 bits with no
  diagnostic. The widths are now unknown there (E0040 names the routine), and `.a16`/`.i16`
  settle them.
* **`.a8`, `.a16`, `.i8`, `.i16` written just before a label apply at that label** (#43), so an
  interrupt handler needs no `sep`.

## 0.9.7 - 2026-12-17

* **`.org` in an object file points at the fix.** E0021 now says to write `ds ADDR - *` to put
  something at a fixed offset in the section, and the README's OMF section explains it: the
  padding gives the same offsets in a flat and a relocatable build (#30).

## 0.9.6 - 2026-12-17

* **`disk add` takes files over 128 KB.** A file of more than 256 blocks is written as a ProDOS
  tree file (storage type 3: a master index block of index blocks), as GS/OS and ProDOS 8 write
  them, up to 16 MB less a byte. The 143 KB program of #31 no longer needs compact relocations to
  fit. The tests read the files back with a separate reader that follows the format description, and
  GS/OS 6.0.2 in the apple2gs-rs emulator loaded and ran a 180 KB S16 written this way.

## 0.9.5 - 2026-12-17

* **A struct field defined later no longer loses its offset in a relocated address inside a
  `proc` or `scope`.** In an object or `--omf` build, `lda.l Base+S::b` with `struct S` after the
  use gave the address of `Base` (offset 0, no error) when written inside a `proc` or a named
  `scope`: the name stood for its scope candidates, and only the evaluator looked those up. The
  object code now picks the defined one too.

## 0.9.4 - 2026-12-17

* **A short forward `bra` is no longer left as `BRL`.** In a large program a `bra` could look out
  of range in an early layout pass (the symbols it reads were older than the code before it) and
  keep its long form for good, since sizes only grew. Once the layout settles, each promoted `bra`
  is now tried short again, and only those that do not fit grow back. The flat and object builds
  of one source now agree.
* **`--symbols` with `--omf`.** `build --omf --symbols file` writes each label as
  `SEGMENT:OFFSET name`, so a debugger or test harness can find labels in a relocatable build.
  `--symbol-format segment` names it; with `--omf` it is the only format, and `link --omf --symbols`
  is now an error instead of being ignored.
* **`mvn`/`mvp` with `^label` banks in an object file.** A bank the linker or loader decides is now
  a one-byte relocation (`mvp ^Src,^Dst`), as `lda #^Label` already was, instead of E0003. This
  keeps relocatable code free of start-up patching.

## 0.9.3 - 2026-12-16

* **E0040 names the routine that nothing calls.** When a routine's width is unknown only because
  one of its callers is code that nothing branches or calls (a routine that is there to be tested),
  the error now says `it is reached by `jsr Shared`, in `Orphan`, which nothing in this program
  branches or calls`, instead of saying nothing branches or calls the routine that does have callers.
* The README says that `define` is text, so an argument that is an expression needs parentheses.

## 0.9.2 - 2026-12-16

* **Fixed: W0042 on a balanced `pea`/pull** in a routine called from a loop (new in 0.9.1: the pull
  was counted and the `pea` was not). A `pea` is two bytes pushed; the `pea`/`rts` jump is still quiet.
* **A return address pushed by hand** (`pea Back-1` then `jmp (Vec)`) is a call that returns to
  `Back`, so the register widths are followed there instead of being unknown.

## 0.9.1 - 2026-12-16

* **Fixed: an unconditional `bra` or `jmp` inside a `proc` hid the register widths after a call to it**
  (the caller saw an 8-bit accumulator, and `lda #$1234` after `jsr` was E0012). The width analysis
  looked a branch target up by the name as written and not under the proc's name.
* **W0046**: a 16-bit `sta`, `stx` or `sty` to a label whose next label is one byte on warns that the
  second byte lands on it (quiet when the same run of code stores to that next name; `stz` is left out).
  **`--warn-unused`** no longer calls a variable unused when it is read as `Earlier + n` from the label
  before it.
* The `RDVBLBAR` comment in `macpack iigs` is corrected (bit 7 is 1 in the blank), and `--omf-entry`
  says to `.export` a name that is only a label.

## 0.9.0 - 2026-12-16

* **`as65c816 disk`** (issue #17): `new`, `add`, `mkdir` and `ls` make a ProDOS disk image and put
  programs on it, with folders, upper-case names, the file type (`$B3` for a `.s16`) and a Finder icon
  in `/ICONS` (a built-in picture; `--icon FILE.icn` or `--no-icon`). `new --from SYSTEM.po` copies a
  bootable disk to add to. `examples/prodos.py` is gone: `build-disk.sh` uses the subcommand.
  `examples/icon.py` draws an icon of your own.

## 0.8.1 - 2026-12-16

* **`pi` works in a whole-number equate** (`TAU = 2 * pi`, `P = pi` were "undefined symbol"), and the
  native syntax has `tau`, `e` and `sqrt2` as well. A program's own name of the same spelling wins.

## 0.8.0 - 2026-12-16

* **Closer to the real assemblers** (each checked by running the tool): asar and WLA-DX ignore a size
  suffix on a branch (`bne.w`, `bra.b`), keep the low 24 bits of a bigger address, and WLA-DX reads
  `jsr.l` as `jsl` and `lda.w (1)` as `lda $0001`; asar keeps its two-token `<:label` bank shorthand;
  Merlin refuses an address past 24 bits. WLA-DX refuses `.res`, `.dword`, `.set`, `.segment` and
  `.rombank` in a program, as the real tool does.
* **A decimal equate keeps its fraction** (issue #15): `TAU = 6.283185307179586` then
  `round(TAU * 100)` is 628, not 600, and so for `.set` and for equates made from other decimal
  equates. An integer field (`byte TAU`) still takes the whole number. The native syntax also has
  `pi`.
* **Dialects refuse what is not theirs.** asar no longer takes `abs()`, `pow()`, `sign()`, the `<`, `>`
  and `^` operators, `ina`/`blt`-style aliases, `jmp.l`, `pea #` or `mvn #`; ca65 takes none of the
  asar/WLA functions, size suffixes (`lda.l`) or `.db`/`.dw`; WLA-DX no longer takes `arccos`, `log2`,
  `blt`, bare `inc`, `jmp [x]` or ca65's directives; Merlin takes no functions and none of the
  other assemblers' aliases. Each was checked against the real tool (`tests/dialect_boundaries.rs`).
  Merlin now reads `INC A`, `BRK 1` and `LDA !L`, as merlin32 does.
* `5%14` in asar is a modulo, not a binary number followed by `4`.
* **WLA-DX and Merlin 32 versions of the examples** (`banner`, `rainbow`, `rotozoom`, `3dcube`,
  `3dsolid`): each builds with its own dialect to the bytes of the native program, and with the real
  `wla-65816`/`wlalink` or `merlin32` to the same bytes.
* **WLA-DX fixes found by those:** a `+` or `-` label no longer starts a new parent for the `_local`
  labels after it, and a `_local` belongs to its section, as in the real tool (the same `_name` twice
  in a section is now an error, as `wla-65816` says).
* **Native `.print` and `.warn`** (with `--rom-directives`) give a note or a warning: strings and
  numbers, shown once. They were accepted and ignored before.
* **WLA-DX link files:** `build --dialect wla --linkfile FILE` reads `[objects]`, `[libraries]` (with
  bank, slot and base), `[definitions]`, `[header]`, `[footer]`, `[sections]` and `[ramsections]`;
  `--discard-unused` is `wlalink -d`. Checked against the real linker. `AFTER ... OFFSET n` now
  leaves the gap.

## 0.7.0 - 2026-12-10

* **Merlin 32 dialect** (`--dialect merlin`): columns, `:local` labels, `]variables`, expressions
  without precedence, Merlin's size prefixes and register widths, the data and string
  directives, `DO`/`LUP`/`DUM`/`MAC`. Checked against the real `merlin32`, including its own sample
  program and all 46 of its toolbox macro libraries (47,214 calls, same bytes). Macros are
  expanded as text (run-on macros, `#` arguments, private labels), several `ORG`s pack the bytes
  as Merlin does, and link scripts with `ASM`, `ENT` and `EXT` work, for flat files and for OMF
  (`--omf --omf-merlin`, byte for byte as the real tool writes it); see `docs/merlin.md` for what
  is not done.
* **OMF:** `--omf-merlin` writes the file the way Merlin 32 does (fixed 10-character names, `SUPER`
  relocations, attribute `$1000`).
* **asar:** data too big for its field (`db $100`, `dw $123456`) is cut to the field without an
  error, as the real asar does (it was an error here).
* **asar:** `print pc`; table files (`table "file"`) are checked as asar checks them, with its
  error text and line numbers.
* `plan.md` now lists only what is left; the decisions moved to `docs/decisions.md`.

## 0.6.0 - 2026-12-10

- **Library API change:** `Options` is grouped by concern: `options.language` (`dialect`, `arch`, `cpu`, `dotless`, `rom_directives`, `profile`), `options.inputs` (`defines`, `text_defines`, `objects`, `rom`), `options.linking` (`layout`, `object`, `auto_import`, `bank_relative_labels`) and `options.checks` (`width_hints`, `linear_widths`, `warn_unused`). The command line is unchanged.
- Disassembler: an instruction across the end of a bank (`mvp` at `$00FFFE`) read its operand from the wrong place; and with width tracking off (`--no-track`), a `rep`/`sep` in the code made the text assemble to different bytes (the widths are now said again after it).
- WLA-DX: a negative or absurd `BANKS` count is an error (it tried to allocate without limit); a non-ASCII character before `),x` no longer panics (both found by the new front-end fuzz tests).
- Library: `Dialect::is_asar`, `has_dotless_spelling` and `shares_native_semantics` are gone (compare with `Dialect::Asar`; the front end answers the rest).
- asar: a decimal that is not whole is cut toward zero (`db 4.5` is 4; it was 5), and `math round` is on by default, as in asar (`db 7/2*2` is 6 without an `asar 1.90` line). Under `asar 1.90`, `if`, `while` and `select` see the fraction (`if 0.1` is true). All checked against asar.
- asar: with `math pri on`, `&`, `|` and `^` are one level, left to right, as in asar (`6|1&3` is 3; it was 7). Fractions under `math pri on` are worked out from the syntax tree.
- WLA-DX: numbers with a fraction are worked out with WLA-DX's own operators (`.DB 2.0^3` is 8: `^` is a power there; it was read as an exclusive or).
- asar: conditions (`if`, `elseif`, `while`) follow asar's own rules: `&&` and `||` are one rank and stop at the deciding term (`0 && 0 || 1` is false), mixing them or chaining a comparison is an error.
- Internals: the common lowerer asks the front end (`Frontend` hooks) instead of naming asar; `numeric.rs` owns how fractions become whole numbers; `lower/expansion.rs` shares argument splitting and the macro nesting limit (WLA-DX's "calls itself too deeply" is now "is nested more than 32 deep"); `dialects.rs` is a module directory. The lowerer's state is split (`Lowerer` has 26 fields, down from 48); asar, ca65 and the ROM-patching family have files and state of their own; one `fixpoint::settle` loop serves the address probes and the WLA-DX link phase; the macro engines share argument-count and nesting errors. `tests/architecture.rs` now guards all of it, and `docs/adding-a-dialect.md` is up to date.
- Tests: end-to-end fuzzing of the asar and WLA-DX front ends (`tests/fuzz_frontends.rs`) and a macro contract across the three syntaxes (`tests/macro_contract.rs`).

## 0.5.0

- ca65 dialect: a `.proc` or `.scope` that is never closed is an error, as in ca65. asar dialect: a `struct` never closed with `endstruct`, and a bare `namespace`, are errors, as in asar.
- WLA-DX multi-file builds: a link phase finds what every file exports before the files are read for real, so a file sees what the ones after it export whatever the order. (Replaces the "files that only define go first" ordering.)
- Super FX: `iwt r0,#` and `ibt r0,#` with no number are errors, as in asar.
- OMF: a link with no objects is an error.
- Internals: `Profile` is grouped (`Sizing`, `Operands`, `Placement`); asar-only directives and state left the common lowerer; `emit` dispatches over `Target`; `tests/architecture.rs` guards the layering; `tests/malformed.rs` and `tests/malformed_link.rs` cover malformed asar, ca65, SPC700, Super FX, object-file and linker input; one conditional stack serves the native and asar front ends.
- WLA-DX dialect: `.DSB`/`.DSW`/`.DSL`/`.DSD` without a value are refused, as `wla-65816` does; a `{...}` that is not part of a name (`.db {1+1}`) is refused too (`var{%.1d{n}}` and `{n}x` still work).

## 0.4.0

- **`--dialect wla`**: WLA-DX's 65816 language, built to the same ROM as `wla-65816` + `wlalink`: memory maps, every kind of section, `.RAMSECTION`, `.SNESHEADER`, structs/enums, macros, `.DEFINE`/`.FUNCTION`, `.ASCIITABLE`, the state functions (`slot()`, `base()`, `accu()`...), `.ASSERT`/`.FAIL`, and several object files in one build (`build main.s other.s -D NAME=v`, `Options::objects`). All 28 programs of WLA-DX's own test suite that the real tools accept build byte for byte (`tests/wla_corpus.rs`). See `docs/wla.md`.

- `--dialect native|ca65|asar` and `Dialect::Ca65`: a strict ca65 mode (dotted directives only; `.arch`, `.assume`, `.test`, `.expect` and the dotless spelling are refused). `--asar` still works.
- Messages about asar text that was rewritten (a `!define` substituted, a macro expanded) point at the line as written.
- Internal: `Dialect`, `Profile`, `ParserRules`, directive families, a `Frontend` trait and `Item::Rom`; see `docs/adding-a-dialect.md`.
- **Changed:** native syntax no longer reads asar's ROM-patching directives (`.freespace`, `.pushpc`, `.base`, `.pad`, `.lorom` and the rest of that family); they were accepted by accident. They are an error with a message, and `--rom-directives` (`Options::rom_directives`) allows them. asar mode is unchanged.
- New example `examples/rainbow`: all 256 colours of Super Hi-Res on screen at once (16 palettes by scanline band, 16 hues each), sliding.

- `fmt --diff` shows what would change (and exits 1 if anything would); `--check` and `--write` say what
  share of the lines change; `--write` refuses a file of 20 lines or more when more than 30% would
  change (`--max-change PERCENT`, or `--force`), since the first format of an old file may touch most
  of it. The native examples are now formatted, with a test and a CI check that they stay so.

- `fmt`: a `name = value` or `name .set value` inside a block or a macro is indented with the code
  around it, not left at the left edge.

- Language server: formatting a native (dotless) file now formats it as `fmt --dotless` does; before, it
  was formatted as if it were ca65 text, which left it half done. `scripts/lsp_format.py` drives the
  server from the command line to try it.

- New warning W0045: a `tcd` (after `lda #constant`) or a `pha` / `plb` that sets the direct page or data
  bank to something other than what `.assume dp` or `.assume dbr` says.

- New warnings W0043 (a label nothing uses) and W0044 (a variable that is stored to but never read). An
  `@local` label that nothing uses is always reported; `--warn-unused` (or `warn_unused = true` in the
  project file) checks every label except the first of each segment, and exports are never reported.
  Any mention counts as a use, including `#Label`, `Label+2` and `Label,x`, so pointers and address
  maths are safe; only a bare `sta`/`stz`/`stx`/`sty Label` is a write.

- CI: mutation testing runs in batches of at most 500 mutants over 20 runners (`-f batch=N`; the weekly
  run takes the week's batch), so a run takes under an hour and a lost runner costs minutes.

- `cycles(Routine)` and `cycles_max(Routine)`: one label, counted to the first `rts`, `rtl` or `rti`
  after it, so a routine needs no end label for its cycle budget.

- `fmt`: a trailing comment stays at its column however deep the line is indented (inside blocks, struct
  members, macro definitions), instead of moving right with the indent.

- Fix: converting to dotless skipped any line that had a name `r` on it (a macro parameter, say), so
  `.define RGB(r, g, b) ...` kept its dots. Only `r#name` is a raw name.

- `fmt` writes `segment`, `code`, `data`, `rodata`, `bss`, `zeropage`, `define`, `macpack`, `setcpu`,
  `include` and `assert` at the left edge (inside a macro body they keep their indent), and indents a
  line it cannot parse (one that calls a `define`d function) like its neighbours instead of piling the
  block indent onto its old one.

- `fmt` lines up the members of each `struct`, `union` or `enum` by the longest member name.

- `fmt` writes `struct`, `union` and `enum` at the left edge too, with their members one indent in.

- `fmt` writes a macro definition at the left edge with its body one indent in, and a dotless file's
  comments stay lined up at the comment column when the dots come off.

- `fmt` indents the members of a `struct`, `union` or `enum` (they are labels, which stay in column 0 elsewhere).

- `fmt` puts a label that is followed by a block opener (`Table: repeat 8, i`) on a line of its own.

- `fmt` writes dotless directives with `, ` between arguments (`repeat 4, i`), as it does dotted ones.

- `fmt` indents the inside of blocks (`repeat`, `if`, `macro`, `struct`, ...), and leaves alone the lines
  between `; fmt: off` and `; fmt: on`. The native examples are indented that way.

- `.macpack iigs`: the soft switches and hardware registers (`KBD`, `RDVBLBAR`, `NEWVIDEO`, `SHADOW`,
  `SPKR`, the sound and clock registers...) and the super hi-res memory (`SHR_BASE`/`SHR_PIXELS`,
  `SHR_SCB`, `SHR_PAL`/`SHR_PALETTE`). The native examples use them instead of their own copies.

- `W0042` works routine by routine: what a routine does to the stack (its return's net bytes) is applied
  at each call, so a caller that pushes an argument its routine pulls is balanced.

- `W0042` counts stack bytes, using the register widths: a pull of the caller's own bytes (a routine that
  takes its parameters off the stack, or a toolbox stand-in) is not a push left behind.

- Example `toolbox`: the skeleton of an Apple IIgs application (MMStartUp, SysBeep, MMShutDown, GS/OS
  Quit) with a unit test that runs against a stand-in toolbox. Not run on a real IIgs yet.

- `.macpack iigs`: BootInit/StartUp/ShutDown/Version/Reset/Status call numbers for 24 tool sets.
  Also the commonly used calls of the Tool Locator, Memory, Misc, QuickDraw II, Event, Text, Integer
  Math, Window, Menu, Control and Dialog managers, and the GS/OS calls, checked against two lists
  (ORCA/C's headers and the ORCA disassembler data file).

- `.macpack snes` and `.macpack iigs`: register names and DMA/VRAM, toolbox and GS/OS call macros.

- `.assume dp, X` / `.assume dbr, X` / `.assume off`: addresses are sized and encoded for the
  direct page and data bank registers the code sets up.

- Unit tests in assembly: `.test`/`.endtest`/`.expect`, run on the CPU model by `as65c816 test`.

- Cycle counts: `cycles(from, to)` and `cycles_max(from, to)` between two labels, and
  `--listing FILE --cycles` for a column of them, timed by the CPU model (`m65c816` is now a
  regular dependency, not only for tests).

- Warning `W0042`: a return with something still pushed on some path (`pha`, `phx`, `phy`, `php`,
  `phd`, `phb`, `phk` without a pull), and a place reached with different numbers of pushes. The
  `pea`/`rts` jump, and the `lda #` `pha` `pha` `rts` jump, are not warned about.

- Warning `W0041`: a `jsr` of a routine that only returns with `rtl` (or a `jsl` of one that only
  returns with `rts`), found by the flow analysis.

- Native syntax: floating point math in expressions (`sin`, `cos`, `tan`, `asin`, `acos`, `atan`,
  `log`, `log2`, `log10`, `sqrt`, `pow`, `round`, `floor`, `ceil`, decimal numbers), for tables.

- Native syntax: the dotless dialect, on by default (`--no-dotless`, or `dotless = false` in
  `as65c816.toml`, allows only the dotted spelling). Directives, functions and keyword operators may be written without their dot (`if`, `proc`,
  `strlen(s)`, `and`), and the dotted spelling keeps working. The way Rust reserves its keywords is
  the model: a small set of words is reserved, only where a keyword can stand (the first word of a
  statement, a function followed by `(`, an operator inside an expression), so `size = 4`,
  `data:` and `lda data` are still names; a reserved word wanted as a name is written `r#name`.
  `fmt --to-dotless` and `fmt --to-dotted` convert a file (adding `r#` where it is needed; with
  `--spelling-only` the layout is left alone), and `fmt --dotless` formats a dotless file. With the
  dialect off, a directive written without its dot says how to fix it. The native examples are
  now written without dots.

- asar dialect: `table "file"[,ltr|rtl]` character tables, and the floating point functions `sin`,
  `cos`, `tan`, `asin`/`arcsin`, `acos`/`arccos`, `atan`/`arctan`, `log`, `log2`, `log10`, `sqrt`
  (a result is cut off to a whole number, as a C cast does).
- asar dialect: the last six directives. `math pri on|off` and `math round on|off` (left-to-right
  math is the default, as asar has it; `asar 1.90` or later turns on conventional priority and no
  rounding in between), `warnpc`, `reset bytes|freespaceuse` with `print bytes` and
  `print freespaceuse`, `autoclear`, `header` and `includefrom`. The asar examples now say
  `asar 1.90`.
- ca65 language: more of the directives. `.addr`, `.byt`, `.dword`, `.asciiz`, `.dbyt`,
  `.lobytes`/`.hibytes`/`.bankbytes`, `.charmap` with `.pushcharmap`/`.popcharmap`, `.out`,
  `.warning`, `.fatal`, `.pushcpu`/`.popcpu`, `.pushseg`/`.popseg`, the `.ifp...` CPU tests,
  `.tag` and `.union`, `.delmacro`, `.mac`, `.end`, `.macpack`; the functions `.max`, `.min`,
  `.sizeof`, `.bank`, `.addrsize`, `.ismnemonic`, `.definedmacro`, `.ref`/`.referenced` with
  `.ifref`/`.ifnref`; the pseudo-variables `.cpu`,
  `.version`, `.time`, `.paramcount`, `.asize`, `.isize`. Listing and linker directives are accepted and ignored.
- ca65 language: `.scope`/`.endscope` and `.proc`/`.endproc` (nested, unnamed, `::name` for the top
  level), `.strat`, and `.enum` members that are indented or not.
- asar dialect: the registers `a`, `x`, `y` and `s` are never read as labels inside a `namespace`.
- Examples: the cubes are rewritten to use each language's own features (same bytes as before), and
  a new `banner` shows scopes, procs and a `table` file, in all three languages.
- The crate description is no longer "early development".

## 0.3.0 (2026-12-08)

- **ca65's text-level language:** `.define` (with parameters), pseudo-functions (`.sprintf`, `.mid`,
  `.tcount`, `.xmatch`, ...), keyword operators, unnamed labels, `.repeat n, i`, `.exitmacro`, `{...}`
  macro arguments. libSFX's Template builds to a ROM byte-identical to ca65 + ld65.
- **Linker and layout:** `run` (load and run addresses), `define` (`__SEG_LOAD__`, `__SEG_RUN__`,
  `__SEG_SIZE__`), `bss` (a segment kept out of the image); `-U` / `--auto-import`; an unused import is
  no longer an error. A macro's `@local` arguments resolve in the caller's scope.
- **Register widths** follow basic blocks: a label reached by a branch takes the width the branch
  had, and E0040 says when it cannot be known.
- **Examples:** a wireframe cube, a solid cube and a rotozoomer in native, ca65 and asar syntax;
  `examples/build-disk.sh` makes a ProDOS disk of launchable system files.
- `Area` and `Layout` gained public fields (`define`, `runs`, `defines`, `uninitialised`); construct
  them with `..Default::default()`.

## 0.2.0 (2026-12-08)

- Apple IIgs OMF load files (`link_omf`, `--omf-*`, SUPER and compact relocations).
- Separate compilation: object files, a linker, `build --object`, `link`.
- asar dialect: defines, `if`/`while`/`for`, macros, functions, namespaces, structs, free space, the
  ROM functions, `warn` and `print`; every test in asar's suite passes (94 of 94).
- SPC700 and Super FX (`arch`, `spcblock`, `spc700-inline`), with a disassembler, formatter and
  language server for them.
- Klaus Dormann's 6502 test and gilyon's SNES CPU test ROM assemble byte-identically to ca65.

## 0.1.0 and earlier

- The 65C816, 65C02 and 6502 instruction sets, register-width tracking, the disassembler, formatter
  and language server, SNES output.
