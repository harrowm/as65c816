# Plan: adding WLA-DX (65816) as a dialect

Status: survey and plan only. Nothing here is built yet. It follows `plan_refactor.md` (one core,
dialects as layers); read that and `docs/adding-a-dialect.md` first.

Sources for the survey: WLA-DX's own manual (`doc/asmsyntax.rst`, `asmdiv.rst`, `arithmetics.rst`,
`linking.rst`, `symbols.rst`, `functions.rst`, from github.com/vhelin/wla-dx, master) and its test
programs (`tests/65816`, 31 directories). No `wla-65816` binary is installed on this machine, so
nothing below was checked against the real tool; every claim marked **verify** needs that.

## 1. What WLA-DX is, in one paragraph

A two-stage toolchain like ca65/ld65: `wla-65816` assembles to object files and `wlalink` links them
with a text *link file*. The assembler is organised around a **memory model**: `.MEMORYMAP` (slots),
`.ROMBANKMAP` / `.ROMBANKS` / `.ROMBANKSIZE` (banks), `.BANK n SLOT m`, `.ORG`/`.ORGA`, and
`.SECTION "name" <type> ... .ENDS` blocks whose *type* (`FORCE`, `FREE`, `SEMIFREE`, `SUPERFREE`,
`SEMISUBFREE`, `SEMISUPERFREE`, `OVERWRITE`) tells the linker how to place them. The language is
line-oriented with colon-optional labels, procedure-like macros (`\1`, `\@`, `ARGS`, `NARGS`),
`.DEFINE`s, structs/enums, a rich set of data directives, and SNES header directives. Case:
directives are case-insensitive, names are not.

## 2. Survey: the 193 directives, against what we have

(Counts are headings in the manual's directive reference; "other systems" are Game Boy, SMS, Neo
Geo, Genesis and so on, which are out of scope for a 65816 assembler.)

| Group | WLA-DX directives | We have | Gap |
|---|---|---|---|
| **Data** | `.DB .BYT .BYTE .DW .WORD .ADDR .DL .LONG .DD .FARADDR` | all, as `Base` directives | none (check number forms and `.DB` with strings and define-lists) |
| | `.DS .DSB .DSW .DSL .DSD` | `.ds/.space/.res` fill | sized fills (`.DSW 128, 20`) |
| | `.HEX .ASC .ASCSTR .ASCTABLE/.ASCIITABLE` | `.charmap`, asar `table` | `.HEX`; `.ASC` with a table; `.ASCSTR` |
| | `.BITS … .ENDBITS .ROW .DATA .TABLE` | none | bit-packed and tabular data |
| | `.DBM .DWM .DLM .DDM .FILTER` | macros | filtered data through a macro |
| | `.DBSIN .DBCOS .DWSIN .DWCOS .DBRND .DWRND .SEED …` | native `sin()` in expressions | table generators (small) |
| | `.ARRAY*` (9) | none | arrays (low priority) |
| **Names** | `.DEFINE/.DEF/.EQU .REDEFINE/.REDEF .UNDEF .EXPORT .SYM/.SYMBOL` | `.define`, `=`, `.export` | WLA's *data-string* defines (`.DEFINE BYTES 1,2,3`) and define-before-use rule; `EXPORT` suffix |
| | labels: colon optional, `_local`, `@child`, `@@`, `__label__`, `+`/`-` runs, `__`/`_f`/`_b`, `:label` (bank), `_sizeof_x`, namespaces | asar has most of this under its own names | a WLA name-scoping rule set |
| **Control** | `.IF .IFDEF .IFNDEF .IFEQ .IFNEQ .IFGR .IFGREQ .IFLE .IFLEEQ .ELIF .ELSE .ENDIF .IFEXISTS .IFDEFM .IFNDEFM` | `.if` family (ca65 spellings) | the numeric-compare forms, `.ELIF`, `.IFEXISTS`, `.IFDEFM` |
| | `.REPT/.REPEAT .ENDR .WHILE .ENDR .BREAK .CONTINUE` | `.rept`, asar `while` | `.WHILE`, `.BREAK`, `.CONTINUE` |
| | `.MACRO … .ENDM .SHIFT .INVOKE`, `.FUNCTION .DELFUNCTION` | ca65 macros; asar macros/functions | a third macro syntax (see 3B) |
| | `.ASSERT .FAIL .PRINT .PRINTT .PRINTV .INPUT .BREAKPOINT` | `.assert`, `.error`, asar `print` | spellings; `.PRINT` formats |
| **Memory** | `.MEMORYMAP … .ENDME`, `.ROMBANKMAP … .ENDRO`, `.ROMBANKS .ROMBANKSIZE`, `.SLOT`, `.BANK n SLOT m` | none (asar has a `Mapper`, ca65 has `MEMORY` in the config) | **the memory model** (3C) |
| | `.ORG .ORGA` | `.org` (one meaning) | `.ORG` is bank-relative, `.ORGA` is slot-address |
| | `.BASE` | asar's `.base` means something else | bank-byte base for 24-bit addresses |
| | `.SECTION … .ENDS` (+ ~20 parameters), `.RAMSECTION`, `.BACKGROUND/.UNBACKGROUND`, `.EMPTYFILL`, `.ALIGN`, `.OUTNAME` | segments (`.segment`), asar `freespace` | **placement engine and section model** (3C) |
| **Types** | `.STRUCT/.ENDST .ENUM/.ENDE .ENUMID .UNION/.NEXTU/.ENDU .DSTRUCT` | ca65 `.struct`, `.enum`, `.tag` | enum with addresses, unions, `.DSTRUCT … INSTANCEOF … VALUES` |
| **CPU state** | `.ACCU .INDEX .8BIT .16BIT .24BIT .WDC .NOWDC` | `.a8/.a16/.i8/.i16`, M/X flow analysis (`widths.rs`) | `.8BIT/.16BIT/.24BIT` force address *sizes* (not widths); `.WDC` extensions |
| **Files** | `.INCLUDE/.INC .INCDIR .INCBIN` (SKIP, READ, FSIZE, SWAP, FILTER), `.FOPEN .FCLOSE .FREAD .FSEEK .FSIZE .FTELL` | `.include`, `.incbin` | `.INCDIR`, extra `.INCBIN` options; file I/O directives (low priority) |
| **SNES output** | `.SNESHEADER … .ENDSNES`, `.SNESNATIVEVECTOR`/`.SNESEMUVECTOR`, `.SNESEXPANDEDHEADER`, `.LOROM .HIROM .EXHIROM .SLOWROM .FASTROM`, `.NAME .COMPUTESNESCHECKSUM .SMC .VERSION .COUNTRYCODE .LICENSEECODE* .CARTRIDGETYPE .ROMSIZE .RAMSIZE .DESTINATIONCODE` | `snes.rs` writes a header from config; asar map words | header and vector blocks as source |
| **Other systems** | `.GBHEADER .SMSHEADER .NGHEADER … ` (~30) | out of scope | — |

Expression language (differs from native in ways that matter):

| | WLA-DX | native (ca65-style) |
|---|---|---|
| `^` | **power** | xor |
| `~` | binary **xor**, unary not | bitwise not |
| `#` | **modulo** | immediate prefix (instruction) |
| `<` `>` | low/high byte (unary) outside `.IF`; compare inside `.IF` | low/high byte; compare in expressions |
| `:` | bank byte of an address (unary) | not an operator |
| `+` `-` on a label | result is bytes, never scaled | same |
| precedence | its own table (multiplicative group is `/ * # ^`, then `+ -`, then shifts) | ca65's levels |
| numbers | `$` hex, `%` binary, decimal, floats (`10/2.5`), char `'a'` | similar; **verify** `0x`, `h` suffix |

Assembly sizing (65816): WLA tracks `SEP`/`REP` like we do and `.ACCU`/`.INDEX` override it;
immediates are sized by that. Addresses are sized by *value* unless `.16BIT`/`.24BIT` is on, and
`label+1` is bytes. **Verify** operand-size choice for forward-referenced labels and for
`lda label` where `label` is a define (the manual warns "declare before use ... wrong opcodes").

Test corpus found: WLA-DX ships **31 programs for the 65816** (`tests/65816`: all instructions,
bases, banks, checksums for four map modes, calculation, functions, macros, structs, `sizeof`,
`wdc`, include, linker test, ...). Each has its expected bytes written into the source as
`; @BT hex bytes` comments for its own `byte_tester`. That is the oracle: no binary needed to
start (same role as the asar corpus). The programs are GPL-2, so they are fetched at test time
(`WLA_TESTS_DIR`, like `ASAR_TESTS_DIR`), never committed.

## 3. Where the current architecture falls short for WLA-DX

The dialect refactor made the *text* side ready. These are the parts that are not, and the
adjustments I plan before (or while) adding the dialect. Each is justified by WLA-DX needing it;
asar and native benefit too.

**3A. Expression rules are two booleans, not data.** `ParserRules::ca65_precedence` picks one of
two precedence tables, and the meaning of `^`, `~`, `#`, `<`, `>`, `:` is fixed in `expr.rs`.
WLA-DX needs a third table and different operator meanings. *Adjustment:* an `ExprRules` value on
the dialect: a precedence table (`token -> (binding power, BinOp)`), the unary operators, number
syntax, and function set. The parser asks it; `expr.rs` evaluates `BinOp`s as before. Native and
asar become two instances of it, with golden tests to prove they did not change.

**3B. Three macro systems would be three copies.** Native has `MacroDef` (ca65 text macros with
named parameters), asar has `AsarMacro` (`<param>`, `%call`), and WLA-DX would add `\1`/`\@`/`ARGS`/
`NARGS`/`.SHIFT`/`.REPT`/`.WHILE`. Their cores are the same (record the body, substitute, track
unique ids, nested calls, `.REPT`), and asar's line-oriented text pass (join lines, split
statements, if/while/for, defines, macros) is what WLA-DX also needs. *Adjustment:* extract a
shared **text pre-processor** from `lower/asar.rs` (its `asar_file`/`exec` machinery) behind a
`TextSyntax` spec: comment forms, statement separator, line continuation, the parameter-reference
syntax, the unique-label token, which control directives exist and how they are spelled. asar
becomes the first client (proving no behaviour change through the 94-program corpus), WLA-DX the
second. Native's ca65 macros stay on their own path (the whole-file parser), which is correct:
they are parsed structurally, not line by line.

**3C. There is no memory model.** Our `Layout` is areas at fixed addresses with named segments
joined and placed in order; `.org` sets the program counter; asar's ROM mode has a `Mapper` and a
free-space allocator, but they are tied to patching an existing ROM. WLA-DX needs slots, banks of
given sizes, and section *types* that choose a place at link time (FREE/SEMIFREE/SUPERFREE fit by
size, priority, alignment, `OFFSET`, `AFTER`/`APPENDTO`, `KEEP`, `BANKS`/`SPAN`), plus RAM sections
and `OVERWRITE` over a `.BACKGROUND` image. *Adjustment:* a new `memory.rs` (the model: `Slot`,
`RomBank`, `MemoryMap`, with SNES bank/address conversion built on `snes::MapMode`) and
`placement.rs` (a packer that takes sections with sizes, a type and constraints, and a `MemoryMap`,
and returns addresses). `link.rs` calls it; the current `Layout` becomes the special case "every
section is FORCE in a flat area", so existing projects and examples keep working unchanged.
asar's free-space finder (`freespace.rs`) is a different algorithm (it reads RATS tags in a real
ROM) and stays separate; only the *idea* of a block whose address is decided after its size is
known is shared, and that already lives in the assembler's multi-pass loop.

**3D. Items need a section/bank vocabulary.** `Item` has `Segment(String)` and `Org`. WLA-DX
needs begin/end of a section with its parameters, bank and slot selection, `ORGA`, a bank-byte
`BASE`, and an address-size mode. *Adjustment:* a second item group beside `Item::Rom(RomItem)`:
`Item::Section(SectionItem)` (`Begin{name, kind, params}`, `End`, `Bank`, `Slot`, `OrgA`,
`BaseBank`, `AddrMode`). Named by concept, not by dialect, so other front ends can use it.

**3E. Directives are a global name -> family map.** WLA-DX reuses names with other meanings
(`.BASE`, `.ORG`, `.DEFINE`, `.MACRO`, `.STRUCT`, `.ENUM`, `.ASSERT`), so one table cannot serve
both. asar already side-steps this by having its front end translate to internal dotted
directives. *Adjustment:* formalise it: a front end that owns its directives handles them itself
(emitting `Item`s directly through a small `Emit` API on the lowerer) and the shared table keeps
only the ca65 `Base`/`Ours`/`Rom` families. Family checking applies to the shared path only. The
WLA-DX front end therefore adds no entries to `DIRECTIVES` and cannot clash.

**3F. The output stage assumes the header comes from config.** `snes.rs` fills the header from
project settings. WLA-DX puts it in source (`.SNESHEADER`, `.NAME`, `.SNESNATIVEVECTOR`, ...) and
computes the checksum (`.COMPUTESNESCHECKSUM`). *Adjustment:* a `RomHeader` value the assembler
collects from `Item::Header(...)` and hands to `snes.rs`; the config path fills the same value, so
both agree.

None of 3A-3F changes what existing programs assemble to. Each is verified by the golden hashes
(`tests/golden`), the asar corpus (94/94), and the full suite.

## 4. Scope

In: the **65816 only** (`wla-65816`), assembling one program (an entry file plus `.INCLUDE`s) to a
ROM image or flat binary, with sections, slots, banks and the SNES header. Multi-object builds
through our own project/object path (`.EXPORT`, imports) rather than WLA-DX's link file.

Out for now (listed so that it is a decision, not an omission): other CPUs and systems; library
files (`.lib`) and WLA-DX link files (`[objects]`, `[sections]`, ...); `.FOPEN`/`.FREAD` file I/O;
`.ARRAY*`; `.STRINGMAP`; `.DBRND`/`.SEED`; symbol-file formats (separate item in `plan.md`).

## 5. Phases

Each phase ends with: full suite green (`ASAR_TESTS_DIR=… cargo test`), `cargo fmt`, clippy
`-D warnings`, golden hashes unchanged unless stated, commit. Mutation runs stay on GitHub only,
one at a time.

**W0. Oracle and survey tests (small).** Add `tests/wla_corpus.rs`: fetch-at-test-time runner for
`WLA_TESTS_DIR/65816/*` that extracts the `@BT` annotations, and (later, as features land) assembles
and compares. It starts by *listing* every program with the directives it uses, so the plan's
coverage table is measured, not estimated. Exit: a report of how many of the 31 programs use only
directives we already have; an expected-failure list that shrinks phase by phase.

**W1. `ExprRules` (3A) (medium).** Move precedence, operator meanings, unary set and number syntax
behind `ExprRules`; native and asar instances; no behaviour change. Add the WLA-DX instance and
unit tests of its operators against the manual's table (`^` power, `#` modulo, `~` xor, `:` bank,
`<`/`>`, precedence), which fail without it. Exit: golden and corpus unchanged; WLA expression
tests pass.

**W2. Memory model and placement engine (3C) (large).** `memory.rs` (slots, banks, map to SNES
addresses), `placement.rs` (FORCE, FREE, SEMIFREE, SEMISUBFREE, SUPERFREE, SEMISUPERFREE with
`BANKS`, OVERWRITE; priority, size, alignment, `OFFSET`, `AFTER`/`APPENDTO`, `KEEP`, `SPAN`).
Unit-tested directly (no syntax): sections in, addresses out, including the manual's examples and
failure cases (does not fit; overlap). `link.rs` gains a path that uses it; existing `Layout`
becomes the "flat FORCE" case. Exit: placement tests; existing link tests and examples unchanged.

**W3. Section items and the assembler passes (3D) (medium).** `Item::Section(SectionItem)`; the
passes size each section, ask the placer for addresses, and re-run (the multi-pass loop already
re-runs for growing instructions). RAM sections (no bytes, addresses only). Whole-program (non
object) assembly goes through the same placer. Exit: a hand-built `Item` list with FORCE and FREE
sections assembles to the expected ROM; no change to other dialects.

**W4. The text pre-processor (3B) (large).** Extract the line-oriented machinery from `asar.rs`
into `lower/text/` with a `TextSyntax` spec; asar re-implemented on it with the corpus (94/94),
golden hashes and the asar test files unchanged. This is the riskiest refactor: done as small
moves (comments, joining, separators, control flow, defines, macros) with the corpus run after
each. Exit: `asar.rs` holds only asar's own rules; the shared part is documented.

**W5. WLA-DX front end, core language (medium).** `Dialect::Wla`, `WlaFrontend`, `ParserRules`,
`Profile` (**verify** sizing against the corpus), name scoping (colon-optional labels, `_local`,
`@child`, `__label__`, anonymous labels, `:label`, namespaces), `.DEFINE` family including
data-string defines, the control directives (`.IF*`, `.REPT`, `.WHILE`, `.BREAK`), macros with
`\1 \@ ARGS NARGS .SHIFT`, `.FUNCTION`, `.ASSERT/.FAIL/.PRINT*`, the data directives. Exit: corpus
programs that need no memory model (calculation, function, macro tests, opcode tests) match their
`@BT` bytes.

**W6. WLA-DX memory directives (medium).** `.MEMORYMAP`, `.ROMBANKMAP`/`.ROMBANKS`/`.ROMBANKSIZE`,
`.SLOT`, `.BANK`, `.ORG/.ORGA/.BASE`, `.SECTION/.ENDS` with all parameters, `.RAMSECTION`,
`.BACKGROUND`/`.OVERWRITE`, `.EMPTYFILL`, `.ALIGN`, `.8BIT/.16BIT/.24BIT`, `.ACCU/.INDEX`.
Exit: the corpus programs for bases, banks, `sizeof`, linker, macro-in-section pass.

**W7. Types and data extras (medium).** `.STRUCT/.ENUM/.UNION/.DSTRUCT`, `.BITS/.ROW/.DATA/.TABLE`,
`.DS*` sized fills, `.HEX/.ASC*`, `.ASCTABLE`, `.DBM`-family filters, sin/cos tables. Exit:
struct, asciitable, dlm tests.

**W8. SNES header and checksums (3F) (small-medium).** `RomHeader` value; `.SNESHEADER`, vectors,
map-mode words, `.COMPUTESNESCHECKSUM`; the four checksum corpus programs (8/12/24 Mbit LoROM,
HiROM). Exit: those programs match; the config path and the source path produce the same header.

**W9. Examples, docs, hardening (small).** A WLA-DX port of one existing example (golden hash and
bytes equal to the other dialects where the layout is the same); README section; CHANGELOG;
`docs/adding-a-dialect.md` updated for what changed (ExprRules, text pre-processor, memory model);
`--dialect wla`; the language server and formatter behaviour for WLA files stated (diagnostics
via `resolve_span`; formatting stays native-only). Re-check the mutation ignore list.

Order and size: W0 s, W1 m, W2 l, W3 m, W4 l, W5 m, W6 m, W7 m, W8 s-m, W9 s. W1, W2 and W4 are the
architecture work and are useful with or without WLA-DX; W5-W8 are the dialect. W2 and W4 are
independent and can be done in either order.

## 6. Risks and open questions

* **No oracle binary.** The `@BT` corpus covers bytes but not diagnostics. Installing `wla-dx`
  (`brew install wla-dx`) would let us compare the object and the listing too. Needs the owner's
  go-ahead.
* **WLA-DX is idiosyncratic and under-specified in places** (the manual says to declare a define
  before use "otherwise ... wrong opcodes"). Where the manual is silent we match the corpus first,
  and write down what we assumed.
* **W4 can destabilise asar.** Mitigation: the 94-program asar corpus, golden hashes, small moves.
* **W2 is the largest design risk** (the packer). Mitigation: it is tested without any syntax,
  from the manual's examples, before anything depends on it.
* **GPL corpus**: fetched at test time, never committed; CI runs it only when the variable is set
  (or fetches in the workflow), as with asar.

## 7. Decisions needed

1. Install `wla-dx` locally (Homebrew) as a second oracle, or rely on the `@BT` corpus alone?
2. Accept the scope in section 4 (65816 only, no `.lib`/link files)?
3. Do W4 (shared text pre-processor) now, or build WLA-DX's text handling directly and unify
   later? Recommendation: now. Doing it later costs a rewrite of two front ends instead of one.
4. Is `Dialect::Wla` the right name? (`--dialect wla`, WLA-DX being the tool family.)

---

## Progress log (decisions made while executing)

* **Decisions on section 7 (owner said go ahead):** `wla-dx` v10.8 is installed
  (`/opt/homebrew/bin/wla-65816`, `wlalink`), so it is the oracle; the other three decisions are
  accepted as recommended (scope as in section 4; W4 done now; `Dialect::Wla`, `--dialect wla`).
* **W0 done.** `tests/wla_corpus.rs` (needs `WLA_TESTS_DIR` = a checkout's `tests/65816`, and the
  tools on the `PATH`; does nothing otherwise). Because the real tools are installed it does *not*
  rely on the `@BT` comments: it builds each program with `wla-65816` + `wlalink` and compares the
  whole ROM with ours, byte for byte, which is stricter and covers the header and checksum.
  28 of the 31 programs build with the real tools (the other three are written to be refused);
  `EXPECTED_FAILURES` lists all 28 now and must only shrink (the test also fails if a listed
  program starts to match). Four of them use several object files (`base_test_4`,
  `calculation_test`, `function_test`, `sizeof_test`): **decision:** they stay out of scope for
  the single-program build and are listed with that reason; revisit in W9 if the project
  path makes it cheap. `wla_dx_programs_directive_survey` counts directives in the corpus; the
  measured top of the list: `.DB` 984, `.DEFINE` 493, `.BANK` 66, `.ORG` 61, `.ENDS`/`.SECTION`
  57/49, `.FUNCTION` 46, `.DW` 71, `.MACRO` 70, `.ROMBANKS` 31, `.MEMORYMAP` 32, `.LOROM` 16,
  `.ORGA` 16, `.BASE` 17, `.ASSERT` 15, `.STRUCT` 15, `.RAMSECTION` 8. Confirms that sections,
  memory maps, functions and macros are the bulk of the work; arrays, filters and file I/O are
  not used by this corpus.
* **W1 done.** `dialects::ExprRules` (binary operator table `token -> (BinOp, level)` and prefix table
  `token -> Prefix`), three static instances (ca65, asar, WLA-DX); `ParserRules::expr` replaces the
  `ca65_precedence` and `bank_prefix` flags; the parser reads precedence and the prefix set from
  the table, and the lowerer maps tokens to `BinOp`/`UnOp` from the same table. Existing
  behaviour is unchanged (golden hashes, asar corpus, suite). **Decision:** `Dialect::Wla` is
  added now as a provisional variant (native front end, native parser rules, only the WLA
  `ExprRules` real) so the table is testable; its other answers are filled in by W5/W6.
  `tests/wla_expr.rs` checks 20+ operator and precedence cases against values taken from the real
  `wla-65816` (they agree with the manual's table). **Findings from probing the real tool:**
  (1) WLA evaluates with real numbers and truncates at the end: `(5/2)*2` is 5, `7/2` is 3,
  `10/2.5` is 4, `255.5` is 255. Our `Expr` is integer, so this is deferred to W5 (done as
  constant folding in the lowerer for name-free expressions, as asar's float path does).
  (2) `:value` is the *bank number*: the value divided by the ROM bank size (`:$021234` is 4 with
  `$8000`-byte banks), not the high byte of the address. It needs the memory map (W6).
  (3) `0x1F` and `1Fh` are accepted hex forms, `'a'` is a character.
* **W2 done (with two deviations).** `src/placement.rs`: `MemoryMap` (slots, ROM bank sizes,
  bank/file-offset conversion) and `place()`, a packer for `Force`, `Free`, `SemiFree`,
  `SemiSubFree`, `SuperFree`, `SemiSuperFree(banks)` and `Overwrite` with priority, alignment +
  offset (by CPU address), per-section errors (`NoRoom`, `Overlap`, `NoSuchBank`, `NoSuchSlot`,
  `TooBig`). Seven unit tests, no syntax involved; the numbers (FREE at the lowest room, forced
  sections avoided, SUPERFREE into the first bank with room, bank lists, bigger-first order) were
  taken from probe programs run through the real `wla-65816`/`wlalink`. **Deviation 1:** one
  module (`placement.rs`), not `memory.rs` + `placement.rs`: the map is 40 lines and only the
  placer uses it. **Deviation 2:** `link.rs` was *not* changed to call the placer. Section
  placement for WLA-DX happens inside the assembler's passes (W3), because multi-object linking
  is out of scope, so a second consumer in `link.rs` would be unused code. `Layout` stays as it
  is. **Decisions on unverified details:** sections are processed by priority, then size
  (biggest first), then source order, whatever their kind (matches the manual and every probe);
  `SEMISUBFREE` means "ends by the org". `ALIGN`/`OFFSET` are measured on the offset in the
  bank (first guessed the CPU address; corrected in W5 from the `name_test` program, where a
  FREE section with `ALIGN $12` lands at offset 18 of a `$8000` slot).
* **W3 done.** `Item::Section(SectionItem)` (`Map`, `Bank`, `Slot`, `Base`, `Org{is_address}`,
  `Begin(SectionDecl)`, `End`); pass side in `src/asm/sections.rs` (`SectionState`). A pass lays
  out at the places the *previous* pass's `placement::place` gave (a guess the first time) and
  measures each section; `lay_out` loops until the places stop changing (`Config::placed`), like
  growing instructions. **Decisions:** (1) bytes go to a ROM vector in `Assembly::rom` (padded to
  the map's size), not the sparse `Image`; the existing `emit` gets one new branch
  (`sec.active()`), other dialects untouched. (2) Code after `.BANK`/`.ORG` outside any section is
  a nameless FORCE section, so free sections keep clear of it; code with no `.ORG` or section is
  an error (E0023). (3) A label's value is `((base + bank) << 16) | slot_start + org` (verified on
  the real tool, `.BASE` included); `:label` (bank number) is the front end's, W5. (4) RAM sections
  are placed by the same packer in banks of their own as big as the biggest slot, and emit no
  bytes. (5) `RETURNORG` returns to a loose section at the place code was before. (6) Nesting,
  `.ENDS` alone, `.BANK`/`.ORG` inside a section, a missing map, overlap, no room, bank overflow
  are errors. (7) `assemble_once` split into `lower` + `lay_out` so a hand-built `Item` list can be
  assembled (8 tests in `sections.rs`). `SectionItem`/`Item::Section` carry `allow(dead_code)`
  until W6 constructs them.
* **W4 done (narrowed; deviation).** `src/lower/text.rs`: `TextSyntax` (block comments, ` : `
  separator, backslash join, comma continuation, `;@xkas` commands) and `logical_lines()`, with
  `code_of`/`statements_of` moved out of `asar.rs`; asar reads its lines through it with its own
  `SYNTAX` (asar corpus 94/94, golden hashes and the suite unchanged; 4 new unit tests, incl.
  block comments, which only WLA-DX uses). **Decision:** the plan's full extraction of
  control flow, defines and macros into shared code is *not* done. Those parts of `asar.rs` are
  ~1,500 lines whose every rule differs from WLA-DX's (`\1`/`\@`/`ARGS`/`.SHIFT` vs `<p>`/`%call`,
  `.IF` forms, `.DEFINE` data strings vs `!name`), so sharing them means a flag per difference and
  a real risk to a working 94/94 dialect for no gain in WLA's behaviour. The WLA front end (W5)
  gets its own small `exec` on the shared line reader; anything found to be common after that is
  lifted then, with the corpus as the guard.
* **W5/W6/W8 done in one go (the front end is one file, so the phases were built together;
  W7 is partly done).** `src/lower/wla.rs` (`WlaFrontend`, `WlaState`): reads a statement at a
  time through `text::logical_lines` (comments `;` `//` `/* */`), handles WLA's own directives and
  passes the rest on as *native text* (instructions, labels, data, `.if`), the way the asar front
  end does. **What it does:** `.MEMORYMAP` block, `.ROMBANKSIZE/.ROMBANKS` (map sent to the passes
  as soon as complete, or at the end of the file), `.BANK [SLOT]`, `.SLOT`, `.ORG/.ORGA`, `.BASE`
  (also before the map is complete), `.SECTION/.RAMSECTION/.ENDS` with FORCE FREE SEMIFREE
  SEMISUBFREE SUPERFREE SEMISUPERFREE OVERWRITE, BANK SLOT ORG ORGA BASE ALIGN OFFSET PRIORITY
  RETURNORG BANKS AFTER APPENDTO (`KEEP SIZE NAMESPACE SPAN` accepted, not acted on), RAM
  data (`db dw dl dd dsb dsw` with or without a dot reserve space), `.DEFINE/.DEF/.EQU/.REDEF`
  (numbers become native constants, quoted text is substituted), `.FUNCTION` (expanded at the call),
  `.MACRO ... .ENDM` (parameters from `ARGS` or the `\1..\9` used; names mangled to `wla_name`),
  `CADDR`, anonymous labels `+ - ++`, `_local` labels, `.8BIT/.16BIT/.24BIT` (a new
  `Item::OperandFloor`), `.ACCU/.INDEX`, `.PRINT*` (ignored), `.LOROM/.HIROM/.EXHIROM/.SLOWROM/
  .FASTROM/.NAME/.COMPUTESNESCHECKSUM`, blocks `.SNESHEADER`, `.SNESEXPANDEDHEADER`,
  `.SNESNATIVEVECTOR`, `.SNESEMUVECTOR` (as `SectionItem::Patch{offset, bytes}` applied to the
  finished ROM) and the checksum (`SectionItem::Checksum`, power-of-two mirroring checked against
  the 8/12/24 Mbit corpus programs). **Findings from the real tool that shaped the code (all in
  `tests/wla_rom.rs`, taken from `wla-65816`/`wlalink` v10.8):** (1) a bare number as a branch
  operand is the *displacement* (`bra 5` = `80 05`, `brl 2`, `per 1`), names are targets
  (`Profile::literal_branch_is_displacement`); (2) `.b/.w/.l` on the operand or the mnemonic force
  the operand size, and on an immediate set its width whatever M/X say
  (`Profile::suffix_sets_immediate`); (3) `.16BIT/.24BIT` make an unsized operand at least absolute
  or long, `.8BIT` goes back to by-value; (4) `mvn $3536` is one 16-bit operand (source = high
  byte); (5) widths follow `rep/sep/.ACCU/.INDEX` in the order written (linear widths; an `xce`
  is not an error); (6) `.BANK` does not reset the offset: the next byte goes at the offset the
  previous bank reached; (7) labels are `((base + bank) << 16) | slot + org`; (8) `ALIGN` is on the
  offset in the bank; (9) `AFTER`/`APPENDTO` put a section right after another, in *that* section's
  bank, whatever BANK it names; (10) SNES header: the name is zero-padded (21 bytes), `ID` sits in
  the expanded header's game code slot (`$7FB2`), `.SNESHEADER` computes the checksum on its own,
  `.LOROM` alone writes only the map-mode byte, `.FASTROM` adds `$10`. **Deviations:** (a) header
  and vectors are patches by file offset assuming a 32 KB (LoROM) or 64 KB (HiROM) bank-0 layout,
  not a general `RomHeader` value (the plan's 3F): the config-file path (`snes.rs`) is unchanged and
  not shared, because the two disagree on details (padding, vectors from labels); (b) the macro
  `\@` unique id, `.REDEF` inside macros and `.dbm/.dwm/.dlm` are not done. **Corpus:** 13 of the 31
  programs match the real ROM byte for byte (opcode, all_instructions, div_16bit, base 1-3, wdc,
  name, nocash symbol file, snes_expanded_header, the four checksums) and 4 are out of scope.
  Remaining: see W7.
* **W7 done in part.** `src/lower/wla_types.rs`: `.STRUCT`/`.ENDST` (members, `SIZE`, `INSTANCEOF`
  with and without a name, `COUNT`), `.ENUM` (`ASC`/`DESC`), instances in `.RAMSECTION`, `.DSTRUCT
  ... VALUES`, `_sizeof_name`; `a.b` is read as `a__b` for the native parser. WLA macros are now
  *text*, expanded in the front end (`\1..\9`, `ARGS` names, `\@` = how many times that macro has been
  called, any number of arguments, nested calls up to 32 deep), because the native macro table
  cannot see a macro defined in an included file, and `.INCLUDE` is now read on the spot (so what a
  file defines is known to what follows). Also done: `.ROMBANKMAP`, `SLOT n START x SIZE y`,
  `.REPT/.ENDR`, `bank()`/`bankbyte()`, space-separated data (`.db $00 $01`), a trailing comma, data
  with a name in it is cut to its width (a bare number that does not fit is an error, as in the real
  tool), a FORCE section with no ORG starts where the code outside sections had got to, and the code
  after a RAM section goes on after the bytes it reserved (found from `struct_test`). 16 of 31
  corpus programs now match the real ROM. **Not done, with the reason in `EXPECTED_FAILURES`:**
  `.ASCIITABLE`/`asc()`, `.DBM/.DWM/.DLM` and `.REDEF` in macros, the state functions
  `accu()/index()/align()` with `.assert`, a struct size from a label difference and `org()`, and
  the bank rule for label arithmetic (WLA's labels are 16-bit slot addresses in arithmetic; the bank
  is separate and only joins in a 24-bit use: our labels carry it, which `bank_number` shows).
  These are each a self-contained addition and are listed in the final section as follow-ups.
* **W9 done.** `examples/wla-snes/main.s` (builds byte-identical to the real `wla-65816` + `wlalink`, and is
  tested), CLI test for `--dialect wla` (and the clash with `--asar`), `docs/adding-a-dialect.md` table row,
  README section. Decision: no golden-hash entry, since the example is checked against a computed
  checksum in `tests/wla_rom.rs` instead. All phases W0-W9 are complete; the unimplemented items are
  those listed in the W7 entry.
  (Correction: the golden list walks every `examples/*/*.s` in native dialect, so the WLA example is recorded there as `does-not-build`, which pins that native refuses it; the WLA build is pinned by `tests/wla_rom.rs`.)
* **Follow-up round (the first six of the remaining eight).** Corpus: 19 of 31 match (was 16).
  - `asciitable_test`: `.ASCIITABLE`/`MAP`, `.ASC`, `asc()`. New module `src/lower/wla_ascii.rs`
    (pure, unit-tested). Decision: only `.ASC` and `asc()` use the table; strings in `.db` do not
    (checked against the real tool).
  - `dlm_test`: `.DBM/.DWM/.DLM` (a string is one item per character; `\2` is the item number) and
    `.REDEF/.REDEFINE` (native `name := value`, which can be set again).
  - `bank_number`: the labels model. A new profile flag `labels_split_bank` (WLA): a label's value is
    its 16-bit slot address; its bank, slot start and slot size are kept as three extra symbols (names
    no program can write, as the cycle counts already are) in `src/asm/label_banks.rs`. `:expr` is
    rewritten before evaluation to bank + one per slot's worth past the slot start (found by probing
    the real tool: `:(t+$18000)` for `t` in bank 2 is 5, not 4); a 24-bit field or long operand that
    holds a label gets the bank added; a `.DEFINE` made from a label, and `name = * + n` (RAM
    section members), keep the bank. The program counter in expressions and branch distances is
    16-bit under the flag. Native, ca65 and asar are untouched.
  - Smaller: `struct.member` offsets, `(expr).w,X` as an expression (not indirect), a dotted name with a
    size suffix, margin labels without a colon, `.INCBIN SKIP/READ/SWAP/FSIZE`, `.UNDEFINE`,
    `RETURNORG` on a RAM section stops it advancing the loose org.
  - **Not done, and why my earlier "small" estimate was wrong:** `operand_hint_test` also needs
    `.DBSIN` (floating point), `.TABLE/.DATA/.ROW`, `.DSL`, `.EXPORT` of members; `macro_test_1`
    (500 lines) needs computed label names, `str.length`, `.REDEF` with CADDR; `macro_test_2` needs
    `.REPEAT .. INDEX`, `\?1` argument types, `.KEEP`; `state_functions_test` needs `.IF` on the
    assembler state, `max()`, `get("section.alignment")`, `.FAIL`, `.ASSERT`, `.ALIGN` state. Each is
    a family of features, not one.

## Round 2: the remaining corpus programs (X0-X6)

Goal: every WLA-DX corpus program builds to the real ROM. Left: `operand_hint_test`, `macro_test_1`,
`macro_test_2`, `state_functions_test`, `struct_test`, and the four multi-object programs
(`base_test_4`, `calculation_test`, `function_test`, `sizeof_test`). (31 directories, 19 match and
9 are listed: X0 accounts for the other 3.)

### Rules that keep the architecture (checked at the end of every phase)

1. **The front end only turns text into native text and `Item`s.** Anything that depends on what
   the passes know (M/X width, the program counter, label addresses, the section's alignment) is
   an `Item` or a host function evaluated in the passes (`Env::funcs`, as `datasize` and
   `realbase` are), never simulated in the lowerer. If the lowerer has to know it, it is a bug in
   the design.
2. **A dialect difference is a `Profile` flag or an `ExprRules` table entry**, never an
   `if dialect == Wla` in `asm.rs` or `expr.rs`.
3. **Pure helpers are their own module with their own unit tests** (as `wla_ascii.rs`,
   `label_banks.rs`): text expansion, number generation, table layout.
4. **`wla.rs` stops growing** (it is 1400 lines): X0 splits it first, with no change in behaviour.
5. Per phase: probe the real tool first and write the finding into a test; tests that fail without
   the change; the corpus program leaves `EXPECTED_FAILURES`; fmt, clippy, both corpora
   (asar stays 94/94); log the decisions here; commit. No mutation runs locally.

### Order, with the reason for it

* **X0 - Housekeeping (small, no behaviour change).** Split `wla.rs` into `wla_macro.rs` (macro
  and function text expansion), `wla_define.rs` (defines, `.REDEF`, text substitution) and
  `wla_data.rs` (data directives, incbin, ascii), leaving `wla.rs` as the dispatcher. Name the 3
  directories not accounted for and say why. *First, because X1-X3 add to exactly these parts.*
* **X1 - Data directives (`operand_hint_test`).** Pure, front end only. `.DBSIN/.DBCOS/.DWSIN/...`
  (probe the real arguments and rounding; a pure `wla_math.rs`), `.TABLE/.DATA/.ROW` (a pure
  layout of a column spec into bytes), `.DSL/.DSD`, `.EXPORT` of struct members (a no-op for one
  object). *Next, because it has no pass-level part and the program is already close.*
* **X2 - Macro engine (`macro_test_1`, `macro_test_2`).** In `wla_macro.rs`: `{\@+1}` computed
  names (a number worked out at expansion time, as `.DEFINE` values are), `\?1` argument kinds,
  `.REPEAT n INDEX name`, `.KEEP`, `.UNDEFINE a, b`, `str.length` (a string define has a
  length), `.REDEF` with `CADDR`, `.IF/.ELSE` on defines inside a macro. All of it is expansion
  time, so it stays in the front end. *Third: the largest by line count, but with no pass-level
  part, so it cannot touch the passes.*
* **X3 - Symbolic struct sizes and `org()` (`struct_test`).** Today a struct member's size and
  offset are numbers read while lowering, so `ds labelY-labelX` cannot work: the labels are not
  known then. Change `Member` to carry offset and size as *expressions* (native assignments such
  as `a__m = a__prev + (size)`, which the passes already settle), and reserve with `.res expr`.
  `org()` is a host function (the offset in the section). *Fourth: it changes how types are
  stored, and X1/X2 should land first so the change is on a smaller base.*
* **X4 - Assembler state (`state_functions_test`).** `accu()`, `index()`, `align()`,
  `get("section.alignment")` are host functions over the pass state (M/X widths, the section
  state), so `.function read_accu() accu()` (a text function) still reaches the passes
  unevaluated. `.ASSERT` already maps to `Item::Assert`; `.FAIL` is an error item. `.ALIGN n`
  becomes section-state. **The one real decision:** `.if accu() == n` would need a conditional
  that the passes decide, and conditionals are decided while lowering. First step is to read the
  rest of the program: if every `.IF` on state only guards a `.FAIL` (as `check_widths` does), it
  is the same as `Item::Assert` with the condition negated and needs nothing new. If a pass-level
  conditional is needed, it becomes one new `Item` (begin/else/end with the condition kept as an
  `Expr`), skipped by the passes, not a second evaluator in the lowerer. *Fifth: it is the only
  phase that adds to `asm.rs`, so it comes after the front-end work is stable.*
* **X5 - Several objects (`base_test_4`, `calculation_test`, `function_test`, `sizeof_test`).**
  Last, because it is the only one that changes what a "program" is. Design, to confirm by
  probing the real tools first (are labels visible across objects without `.EXPORT`? does a
  `.DEFINE` cross objects? what does `[definitions]` shadow?): a WLA *project* is a link file that
  names source files and definitions. Each file is lowered by its own `WlaState` (defines,
  macros, `_` local labels are per file), the statement lists are joined, and the one placement
  engine places every section of every file, so there is no second linker. `[definitions]`
  become `-D`. Not the `object.rs`/`link.rs` path: that is ca65's segment model and WLA's free
  section placement is not expressible in it. The entry point is `build` given a link file (or
  `Options::wla_link`), behind the same `--dialect wla`.
* **X6 - Close-out.** Empty `EXPECTED_FAILURES` (or each remaining line justified), README and
  `docs/adding-a-dialect.md` claims updated to the real count, a short `docs/wla.md` of what is
  and is not supported, a hardening pass (malformed input to every new directive gives an error,
  not a panic; add the cases to the existing fuzz/property tests if there are any), then the
  re-review.

### Risks, said now

* X2 and X4 may turn up more directives than the survey shows (as `operand_hint_test` did). Each
  phase starts with a one-line survey of the program's directives against what is implemented, so
  the size is known before the work starts.
* X5 may show the single-file `Item` list has per-file state I have not seen (local labels, `.INCLUDE` scope).
  If so, the fix is a file scope in the lowerer, not changes in the passes.

* **X0 done.** `wla.rs` (1400 lines) split mechanically: `wla_macro.rs` (macro and function
  expansion), `wla_define.rs` (defines and text substitution), `wla_data.rs` (`.INCBIN`, data lists,
  RAM reservations); `wla.rs` is now the dispatcher (970 lines). No behaviour change: same 733 tests,
  same 19 matching programs. The "3 missing" directories: `include` has no linkfile, and
  `global_size_hints` and `linker_test` are refused by the real tools (written to fail), so 28
  programs are comparable, 19 match, 9 listed.

* **X1 done (`operand_hint_test` matches; 20 of 28).** New pure modules `wla_math.rs` (`.DBSIN/.DBCOS/
  .DWSIN/.DWCOS`: `trunc(f(start + i*add) * amplitude + constant)` in degrees for `steps + 1` values;
  all five arguments are required; probed) and `wla_table.rs` (`.TABLE/.DATA/.ROW`: the column
  carries over between `.DATA` lines, a new `.TABLE` starts again, `dsb n` takes n values, a string is
  a number with its first character on top). Also `.DSW/.DSL/.DSD`, `.EXPORT` (a no-op with one
  program). Found on the way, all by probing: (1) a forced or overwrite section with no `ORG` starts
  at the loose `.ORG`, and the code after its `.ENDS` (with no `RETURNORG`) goes on where it ended;
  (2) a `_label` is local to its *section* (the lowerer's cheap-local scope is reset at each
  `.SECTION`, as it is at each global label); (3) `:\1` is the bank of the whole macro argument.

* **X2 done (`macro_test_1` and `macro_test_2` match; 22 of 28).** The macro engine was rebuilt on
  pure text modules: `wla_macro_text.rs` (argument kinds, `\1`..`\9`, `\@`, `\.`, `\!`, `\?k`, `?k`,
  `NARGS`, `ARGS` names with `.length`, `{expr}`, header parsing with `ISOLATED/ISOLATELOCAL/
  ISOLATEUNNAMED`), `wla_labels.rs` (global / `@child` / `@@grandchild` / `Parent@Child` / `_local`
  / `__` `_b` `_f` names as plain native names, with scope save and restore for isolation) and
  `wla_call.rs` (the part that needs the lowerer: classify arguments, `.INVOKE`, isolation, `ARG_*`).
  Decisions, each probed against the real tools:
  * A text define keeps its *text*: a number known now is a native `:=` constant (so `\1` is a number
    and a later `.if` sees it); anything else (`CADDR - 2`, an address) is the text, worked out where
    it is used. (First attempt, a fresh symbol per `.REDEF`, was wrong: real `.REDEF x CADDR - 2`
    is evaluated at the *use*.)
  * `.REPEAT n INDEX name` is read as text up to `.ENDR` and played n times with `name := k`, so
    section names and labels made from the counter are distinct; nested repeats are counted.
  * A label in front of a statement (including `__` at the margin) is defined *before* the rest of the
    line is read (`__ .dw _b` refers to itself).
  * `.IF` on an address (`.IF bankbyte(proc) >= 3` in a macro) is a pass-level conditional: one new
    `Item::Late(LateIf::{If,ElseIf,Else,End})` (`asm/late_if.rs`), chosen by `Profile::late_conditionals`;
    conditions known while reading are still decided in the lowerer. Plus no-argument `bankbyte()`
    (`:*`), `slot()` and `base()` as host functions (`wla_slot`, `wla_base`).
  * Code outside any section is, in the real tool, a running counter: before any `.BANK` it is at the
    start of the default slot, and after a free section's `.ENDS` it continues at where it had got to
    **plus the section's bytes** (so free sections fill gaps around it, `B A loose` not `B loose A`).
    `Profile::loose_code_is_free`. Zero-size stretches take no room in the placer.
  * `.BASE` after `.ORG` takes effect on the code being written; `slot()` inside a section is the
    section's slot and is restored after `.ENDS` while the position continues.
  Tests: 11 in `tests/wla_rom.rs` (bytes taken from the real tool), 11 unit tests in the new modules.
  `macro_test_1/2` off `EXPECTED_FAILURES`; 767 tests pass, asar corpus 94/94.

* **X3 done (`struct_test` matches; 23 of 28).** `wla_size.rs` (pure, unit-tested): a struct member's
  size or offset is `Size::Num` or `Size::Sym(text)`, so `someData ds labelY-labelX` (labels with no
  address at read time) is kept as an expression the assembler works out; `.res`, `name.member = ...`
  and `_sizeof_name` take the text. Nothing is simulated in the lowerer: numbers fold, anything else is
  passed through. Members with a symbolic offset sort after the numeric ones, in the order written.
  `org()` (no arguments) is a host function (`wla_org`): the offset in the slot, what `.ORG n`
  takes (probed: `.DW org()` after 20 bytes in a slot at `$8000` gives `$0014`).
  Also probed: a `.DSTRUCT` with no `VALUES` is not valid in the real tool (it reads the next line as a
  label), so it is not supported either. Test in `tests/wla_rom.rs`; `struct_test` off `EXPECTED_FAILURES`.

* **X4 done (`state_functions_test` matches; 24 of 28).** The state functions are host functions
  answered by the pass, never simulated by the lowerer: `accu()` / `index()` read the width analysis
  at the statement being assembled (`Pass::stmt_index`), `align()` is the boundary of the last
  `.ALIGN` (1 before any; it is a plain state, not restored by `.ENDS`), `get("section.alignment")`
  is the open section's `ALIGN` (the real tool refuses it outside a section). The text rewrite is
  `wla_macro::state_call` (any case, spaces inside the parentheses, never inside a string; unit tests).
  `.IF accu() == n` is decided late (X2's `Item::Late`; an unknown *function* now makes a condition
  late as an undefined name does). `.FAIL` and `.ASSERT expr[, warning|error|ldwarning|lderror]` are
  native `.assert` text, so they fire only in a branch the assembler takes (probed: the second
  argument is the action; `LDERROR` is the action, not a message). `.DEFINE name accu()` binds the
  value *where the define is* (a fresh `Item::Assign`), while `.REDEF x CADDR - 2` stays text: the
  real tool treats the two differently (both probed). `min(`/`max(` are calls in the native parser
  (the evaluator already had them). Tests: 2 in `tests/wla_rom.rs`, 2 unit tests; `[definitions]`
  (`LATE 1`) is passed as `-D` by the corpus runner. `state_functions_test` off `EXPECTED_FAILURES`.

* **X5 done (27 of 28 match: `calculation_test`, `sizeof_test` and `base_test_4` now match; `.BASE` inside a section ends with it).** Several
  object files are one build: `as65c816 build --dialect wla main.s other.s -D NAME=v`, or
  `Options.objects` through the API. Each file is lowered with a fresh `WlaState` (`wla_object.rs`)
  that keeps only the counters that make names unique, the exports and the link-time `-D` defines;
  labels stay global; each object starts with 8-bit registers; a new `.MEMORYMAP` closes the section
  and resets bank/org/base. Decisions:
  * What the linker works out is worked out before the files that use it: files that place nothing
    (no `.section`/`.db`...) are lowered first; an `.EXPORT` of a define that names something
    defined later in its file is resolved when the file ends (`pending_exports`); a fraction
    (`.DEFINE X = 5.51`, exported) is shared as text with every file (`exported_fractions`).
  * A `.DEFINE` of a number with a fraction is text, never an integer constant; a define of a
    name that was already a symbol is a global symbol made once (`wla_global`).
  * `Profile::negative_addresses_wrap` (Wla): a negative operand is two's complement in the width
    of the operand, as the real tool does. `ParserRules::size_prefixes` is off for Wla (`<`/`>` are
    low/high byte operators there). `has_native_float_math` is true for Wla (usual priority).
  * New text-level helpers: statements with open parentheses continue on the next line (a
    directive ending in an operator too); `{expr}` and `{%.2d{expr}}` are worked out anywhere;
    `substring("lit",a,b)`, `lobyte/hibyte`, `exists()`, `orga()`; `abs min max sign clamp atan2
    sinh cosh tanh` in float math.
  * Left in `EXPECTED_FAILURES`: `function_test` builds and is off in about 25 bytes (macro
    arguments in floating point such as `2.51*a`, labels plus 1; the linker's float evaluation
    differs from our compile-time one) (`base_test_4` was the `.BASE`-restore at `.ENDS`).

* **X6 done.** `EXPECTED_FAILURES` holds only `function_test` (reason in the file); README and
  `docs/wla.md` say what is and is not supported. Corpus: 27 programs match, `function_test` is listed, the rest
  are refused by the real tools. 784 tests pass; clippy and fmt clean; mutation runs are left
  to GitHub Actions.

* **Rounding (follow-up, `function_test` matches; 28 of 28).** Probed each case against the real
  tools: a fraction is cut toward zero everywhere (`1.9` is 1, `-1.9` is -1, `255.9` is 255,
  `lobyte($2118+1.2)` is `$19`), never rounded away from zero. Causes fixed: a bare decimal literal
  was rounded away (now cut where `has_native_float_math`); a `:=` constant under an alias was not found
  by the float evaluator; a macro argument with a fraction was turned into an integer before being
  put into the line (it stays text now, so `\1*2.51` is worked out in floating point). `EXPECTED_FAILURES` is empty.
