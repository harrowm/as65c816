# as65c816: plan

A fully featured, class-leading assembler for the 65C816, written in Rust.

**Positioning:** *the assembler that never silently emits the wrong bytes.* Correctness,
diagnostics and tooling are the edge; feature breadth is table stakes.

Sibling project: `../m65c816` (cycle-accurate 65C816 core, owned by the same author, 96% line
coverage, 5M SingleStepTests, full mutation testing). This plan reuses it heavily (section 9).

## 0. Corrections to the original notes

- **The 65C816 has no illegal opcodes.** All 256 opcodes are defined. The only quirks are `WDM`
  ($42, reserved, 2 bytes) and the signature byte of `COP`/`BRK`. "Illegal opcodes" is an NMOS 6502
  concept (LAX, SAX, DCP...). Treat it as an optional later target (`--cpu 6502-nmos`), not as
  65816 scope. What we do need is the full 6502 / 65C02 / 65816 instruction-set ladder, selectable
  per file or per region.
- "Extensive 65c816 CPU emulation testing" is already built: it is `m65c816`. We use it, we do not
  rewrite it.

## 1. Market comparison

| Tool | Strengths | Weaknesses |
|---|---|---|
| **ca65/ld65** (cc65) | Real linker, segments, relocatable objects, strong macros, mature | Verbose linker config; M/X tracking awkward (`.a8`/`.i16`, `.smart`); poor diagnostics |
| **asar** | De facto SNES patcher: patch-in-place, good macros, `autoclean` freespace | Patch-oriented, not a general toolchain; weak diagnostics; no linker |
| **WLA-DX** | Multi-CPU, linker, many SNES features | Idiosyncratic syntax, cryptic errors |
| **64tass** | Excellent expression language, macros, listings, conditionals | Weak outside C64; no linking |
| **bass / xkas** | Simple, hackable | Minimal; no real error recovery |
| **Merlin32 / ORCA/M** | Apple IIgs native; OMF output (ORCA) | Dated, platform-bound |
| **Macro Assembler AS / vasm** | Many CPUs | 65816 is second-class |

Gaps nobody fills well:
1. Reliable, *visible* M/X width tracking (most 816 bugs are a wrong immediate width).
2. Good diagnostics (spans, suggestions, fix-its).
3. Modern tooling: LSP, formatter, structured debug symbols, library API.
4. Verified correctness: machine-checked encoding of every opcode and mode.
5. One tool for SNES, Apple IIgs and bare metal (today: three tools).

Caveat: this table is from memory; verify against current releases before publishing any claim.

## 2. Core language

- **CPU:** all 256 opcodes, every addressing mode, all mnemonic aliases (`BLT`/`BGE`,
  `TAD`/`TCD`, `CPA`, `INA`/`INC A`, `SWA`/`XBA`, `TXA`...). 6502 and 65C02 subsets via `.cpu`.
- **Operand size control:** `<` (direct page), `!` (absolute), `>` (long), plus `.b`/`.w`/`.l`
  suffixes. Auto-optimised by default; `--no-optimise` to pin sizes.
- **Width tracking (headline feature):**
  - `REP`/`SEP` immediates tracked statically through straight-line code.
  - Explicit `.a8 .a16 .i8 .i16` and `.assume` at hand-off points.
  - Conflicting widths at branch merges give a **warning**, never a silent guess.
  - Optional label annotations (`label: ; @a16 @i8`).
  - Listing shows the inferred M/X on every line.
- Native/emulation-mode awareness (`XCE` idiom).
- `MVN`/`MVP` with configurable operand order; warn on the common swapped-bank mistake.
- Direct-page and bank tracking (`.dp $xxxx`, `.db`) so `lda $12` vs `lda $0012` resolves correctly.
- Branch relaxation: `BRA` to `BRL` to `JMP`, with out-of-range errors that suggest the fix.
- `WDM`, `COP`, `BRK` with explicit signature byte (and an assembler-wide default).

## 3. Expressions, symbols, macros

- Integer expressions (64-bit internal), bitwise ops, `bank()`, `hi()`/`lo()`, `sizeof`, string
  and char functions.
- Local labels (`@x`), anonymous labels (`+`/`-`), scoped namespaces/procs, cheap locals.
- Macros with typed and default parameters; `.if/.else/.elseif`; `.rept`/`.for`; `.include`;
  `.incbin` with offset and length. Recursion limits; macro-expansion traces in errors.
- `struct`/`enum`/`union` with offsets.
- Compile-time tables (`.table`), character maps.

## 4. Linking and memory

- Two modes: **flat** (single file in, binary out: the asar/64tass workflow) and **relocatable**
  (object files plus linker). Flat first; the object format is designed in from day one.
- Declarative memory map (TOML) with presets: `lorom`, `hirom`, `exhirom`, `sa1`, `iigs-omf`, `flat`.
- Segment/bank placement, overflow detection, freespace allocation, bank-crossing warnings.
- Far-mode helpers for cross-bank `JSL`/`JML` and `PHK`/`PLB`.

## 5. Outputs

- Raw binary, Intel HEX, S-record.
- SNES ROM with header and checksum computed.
- Apple IIgs OMF and ProDOS system files.
- IPS/BPS patch output (covers asar's niche).
- Symbol files: MLB (Mesen), `.sym` (bsnes), WLA-compatible, JSON.
- Listing (address, bytes, source, inferred M/X), map file, `-MD` dependency file.
- Byte-for-byte reproducible builds.

## 6. Diagnostics (the differentiator)

- Rust-style errors with spans, multi-line labels and suggested fixes, e.g.
  > `lda #$1234` assembles as 1 byte because A is 8-bit here (set by `sep #$20` at line 12).
  > Use `rep #$20` first, or `lda.w #$1234`.
- `--message-format=json` and SARIF.
- Error recovery: report many errors per run.
- Lints (allow/warn/deny): unreachable code, unused labels, suspicious bank crossings, redundant
  `REP`/`SEP`, "immediate truncated".

## 7. Tooling and CLI

- `as65c816 build | check | fmt | dis | lsp`.
- LSP: go-to-definition, hover (encoding and cycle counts), rename, semantic highlighting of M/X state.
- Formatter; disassembler with round-trip support; cycle counter and size reports.
- Library crate with stable API; WASM build for a web playground.
- Optional compatibility mode accepting a subset of asar and ca65 syntax (migration path).
- CLI: `-o`, `--target`, `--map`, `-D NAME=VAL`, `-I`, `--sym`, `--listing`, `build.toml`,
  sensible exit codes, `NO_COLOR`.

```
as65c816 build main.s -o game.sfc --map lorom --sym mesen --listing
```

## 8. Testing strategy

Most of this is inherited from `m65c816` (section 9); the assembler adds the layers above it.

1. **Exhaustive encoding tests:** all 256 opcodes x every mode x both M/X states. Generated from
   the shared opcode table, checked against an *independent* oracle (see risk in section 9).
2. **Round-trip property tests** (`proptest`): assemble, disassemble, reassemble, bytes identical.
3. **Execution tests:** assemble programs, run them on `m65c816` (dev-dependency), assert on
   registers/memory. Reuse the existing SNES test harness (`tests/common/snes.rs`), Dormann's
   functional/interrupt tests, krom and gilyon ROMs.
4. **Binary-identical corpus tests:** assemble the *sources* of the test ROMs that `m65c816`
   already runs (Dormann `.a65`/ca65 sources, gilyon `snes-tests`, ca65 decimal test) and compare
   to the known-good binaries. This is a free, real-world conformance corpus.
5. **Differential testing** against ca65, asar and WLA-DX on a shared corpus; triage every divergence.
6. **Fuzzing** (`cargo-fuzz`) on lexer, parser, expression evaluator: no panics, ever.
7. **Mutation testing** (`cargo-mutants`): reuse the sharded `mutants.yml` and the
   `.cargo/mutants.toml` exclusion discipline from `m65c816`. Run on PRs against changed files plus
   a full manual/nightly run. Publish the score as a badge; target 100% caught or documented
   equivalent, as in `m65c816`.
8. Snapshot tests for diagnostics (`insta`); golden ROM tests.
9. Coverage floors (`coverage-floors.txt` + `scripts/check_coverage.sh`, ratcheting up only),
   `clippy -D warnings`, `#![forbid(unsafe_code)]`, cross-platform CI matrix, `miri` where applicable.

## 9. Reuse from `../m65c816`

I surveyed the crate (5.2k lines; `no_std` + alloc; MIT OR Apache-2.0; edition 2024; owned by us).

### 9.1 Code worth sharing

| Item | Where | Use here |
|---|---|---|
| `Mnemonic`, `Mode`, `OPCODES: [(Mnemonic, Mode); 256]`, `length(opcode, m8, x8)` | `src/opcodes.rs` | The encoder is the inverse of this table: (mnemonic, mode) to opcode, plus operand size |
| `disassemble(read, addr, m8, x8)` | `src/disasm.rs` | Seed of `as65c816 dis`, listing generation, round-trip tests. Needs extending for aliases, labels, relative targets across banks |
| `Model` (WDC 65C816, 65C802, Ricoh 5A22) | `src/model.rs`, `variant.rs` | Assembler `--cpu` selection (65C802 = 16-bit address mask; 5A22 = SNES) |
| `Cpu`, `Bus`, `RamBus` | `src/lib.rs`, `bus.rs` | Execution-based tests (dev-dependency only) |
| `registers::flags` | `src/registers.rs` | Names for `REP`/`SEP` mask constants and the M/X tracker |
| `tests/common/snes.rs` (tiny SNES harness) | tests | Run assembled SNES ROMs in tests |
| `scripts/fetch_tests.sh`, `make_badge.sh`, `check_coverage.sh`, `coverage-floors.txt` | scripts | Copy as-is, adapt paths |
| `.github/workflows/{ci,mutants}.yml`, `.cargo/mutants.toml` | CI | Copy and adapt (sharded round-robin, prepare job, progress ticker, `REQUIRE_TEST_DATA`) |
| `rustfmt.toml`, clippy settings, `CLAUDE.md` conventions | repo | Keep both repos consistent |
| `testdata/` sources (Dormann, amb5l ca65, krom, gilyon) | fetch script | Corpus for binary-identical tests (item 4 above) |

Not reusable: `dispatch.rs`, `instructions.rs`, `control.rs`, `addressing.rs` (cycle-level
execution; irrelevant to assembly).

### 9.2 Decision: shared ISA crate, option 1 (DECIDED)

`m65c816-isa` is a new crate, published separately, kept as a **workspace member of the
`m65c816` repo** (`m65c816/isa/`) so one CI and one mutation run cover both and a table change
is atomic with the emulator change that needs it. (A separate repo would add a second CI for no
gain; it can still be split later because the crate is published on its own.)

```
m65c816/                      repo harrowm/m65c816 (workspace)
  isa/   m65c816-isa 0.1.0    no_std + alloc, zero dependencies
         opcodes.rs  Mnemonic, Mode, OPCODES[256], length()
         disasm.rs   disassemble()
         flags.rs    processor status masks
  src/   m65c816 0.2.3        depends on m65c816-isa; re-exports opcodes, disasm, flags,
                              so every existing public path still works (apple2gs-rs unaffected)
as65c816/                     this repo: depends on m65c816-isa; m65c816 only as a dev-dependency
```

`Model` (WDC 65C816 / 65C802 / Ricoh 5A22) deliberately stays in `m65c816`: it is
`#[non_exhaustive]`, which only works within one crate, and the assembler needs a different
target enum anyway (it also targets 6502 and 65C02).

Status: refactor done on branch `isa-crate` of `m65c816`; all tests pass; not yet published.

Why the extraction pays off: the emulator's 5M SingleStepTests validate the table's
mnemonic/mode/length for every opcode, so the assembler inherits a *proven* table.

**Risk to manage:** the assembler and the emulator share one table, so a table error is invisible
to emulator-vs-assembler tests. Mitigation: the SingleStepTests validate behaviour, and we add an
independent *syntax* oracle (differential tests against ca65/asar/WLA-DX, and the WDC datasheet
mnemonics) for names and aliases, which the emulator does not check.

**Planned `m65c816-isa` 0.2 additions for the assembler** (all zero-dependency):
alias spellings (`BLT`, `BGE`, `INA`, `TAD`...), `Mnemonic`/`Mode` text parse and display,
a `CpuLevel` (6502 / 65C02 / 65C816) saying which opcodes exist on which, and the
`(Mnemonic, Mode) -> opcode` reverse table (generated, as `m65c816` generates its dispatch).

## 10. Architecture

Pipeline: lexer to lossless CST parser (needed by formatter and LSP) to macro expansion to
semantic analysis with M/X dataflow to multi-pass layout (iterate to a fixed point for branch
relaxation) to encode to link.

- Opcode table is data (shared ISA crate), never hand-written match arms.
- `#![forbid(unsafe_code)]`; hand-written recursive-descent parser for better errors.
- Edition 2024, MSRV 1.96 (match `apple2gs-rs`; was 1.85), MIT OR Apache-2.0.

### 10.1 One crate, clean boundaries (DECIDED)

A single crate, `as65c816`: a library (`src/lib.rs`) plus a thin binary (`src/main.rs`) behind a
default-on `cli` feature, so library users write `default-features = false` and do not pull in
`clap`. The LSP and WASM front ends are further modules/features of the same crate, not separate
crates, until there is a reason to split.

The rule for interfaces: **the pipeline is plain functions over typed data; traits appear only
where something outside the assembler plugs in.** A trait per pipeline stage would add
indirection and no flexibility.

| Boundary | Trait | Implementations | Status |
|---|---|---|---|
| Source and `.incbin` data | `SourceLoader` | `FsLoader`, `MemoryLoader` (tests, LSP buffers, WASM) | done |
| Diagnostics | `DiagnosticSink` | `Diagnostics` (collects); later terminal renderer, JSON, SARIF, LSP | done |
| Output files | `OutputFormat` over an `Image` | `RawBinary`; later Intel HEX, S-record, SNES ROM, OMF, IPS/BPS | done (raw) |
| Target machine | `Target` (CPU level, memory map, header/checksum, default output) | `Flat`, `LoRom`, `HiRom`, `ExHiRom`, `Sa1`, `Iigs` | planned (M3) |
| Symbol files | `SymbolFormat` | MLB (Mesen), bsnes `.sym`, WLA, JSON | planned (M3) |

Planned entry point (M1): `assemble(entry: &str, loader: &dyn SourceLoader, sink: &mut dyn
DiagnosticSink, options: &Options) -> Option<Assembly>`, where `Assembly` carries the `Image`,
symbols and listing data. Everything the CLI does is calling that and then an `OutputFormat`.

Keep the public surface small: modules are `pub` only for the boundaries above; internals are
`pub(crate)`; public structs are `#[non_exhaustive]` where they may grow; no public type from a
dependency except `m65c816-isa`.

## 11. Non-goals for v1

Other CPUs beyond the SPC700 and Super FX (added after v1), a built-in emulator/debugger (we *use* `m65c816`), C-like high-level constructs.

## 12. Milestones

1. **M0 (done):** repo scaffold, CI (fmt, clippy, tests, coverage floors, sharded mutation workflow
   copied from `m65c816`), shared-ISA decision (section 9.2), encoder, `SourceLoader` /
   `DiagnosticSink` / `OutputFormat` boundaries (section 10.1).
2. **M1 (done, except the last two items):** flat assembler: labels, expressions, all 256 opcodes;
   exhaustive encoding tests; round-trip tests (every opcode x every M/X). Still to do:
   Dormann/gilyon binary-identical corpus tests; mutation testing green (deliberately left to the end).
3. **M2 (done, same caveat on mutation testing):** conditionals (`.if/.elseif/.else/.endif/.ifdef/.ifndef`),
   macros (`.macro/.endm`, instruction or `.name` call form), `.rept`, `@local` labels, `.struct` /
   `.enum` (`Name::member`), `-D` defines, includes, M/X width analysis (E0040), rustc-style
   snippet diagnostics (`--error-format human|short`). Known limits: M/X tracking is straight-line
   (the lint only compares a branch with the label's widths when both are known); `.if`/`.rept`/struct
   values must be known while reading (no labels); macro-call args in the instruction form are split at
   top-level commas, and the `.name` form takes expressions and `#imm` only.
4. **M3 (done, same mutation-testing caveat):** SNES output, Intel HEX, symbol files, listings.
   Decisions made while building it (all revisitable):
   - *Header fields live on the command line, not in the source.* `--format snes --map lorom|hirom
     --title --fast --region --rom-version`. The assembler owns the header bytes at `$FFC0..$FFDF`
     (title, map mode, ROM size, checksum) and overwrites them; the program owns the vectors
     (`.org $FFE4`/`$FFFC`, `.dw`). Source directives (`.snes`) can come later without breaking this.
   - *ROM is padded to a power of two*, minimum 32 KB (LoROM) / 64 KB (HiROM), so the checksum
     needs no mirroring rules. Non-power-of-two sizes and SRAM/cartridge-type fields are not
     modelled yet (cartridge type 0, SRAM 0, developer id `$33`).
   - *Never silently wrong:* an address that is not ROM in the chosen map (RAM banks, LoROM lower
     halves) or a segment that is not contiguous in ROM is an error, not a skipped byte.
   - *Symbols:* labels only (constants and macro-internal names left out), `@local` labels appear
     as `scope@name`. Formats behind a `SymbolFormat` trait: `bsnes` (`BB:AAAA name`, read by
     bsnes/Mesen/no$sns) and `plain` (`name = $ADDR`, re-includable).
   - *Listing:* one row per statement from the final pass (`ADDR BYTES source`), a label sharing a
     line with code is shown once, data continues on bare rows 8 bytes at a time.
   - Not yet: a memory-map description in the source (`.memory`/segments) and per-segment
     placement; that arrives with the linker in M4, where it is needed for real.
5. **M4a (done):** segments and memory layouts. `.segment "NAME"` switches segment; a layout
   (`Options::layout`, or `--config layout.toml` with `[[area]] name/start/size` and `[[segment]]
   name/area`) says where each goes. Decisions:
   - *Layout is resolved inside the assembler's existing fixed-point loop*, not by a separate linker:
     a segment's base is its area's start plus the sizes of the segments before it, and sizes and
     bases are iterated together with symbols and operand-size floors until nothing changes. So
     `lda data` is sized correctly even when the code before `data` decides which side of `$100` it is on.
   - Code before any `.segment` stays absolute (`.org`), so existing programs are unchanged. `.org`
     inside a segment is an error (E0021): the layout owns placement. A segment not in the layout is
     E0020; an area overflow or inconsistent layout is E0022, with the amount over.
   - The layout file is TOML behind the `config` feature (on with `cli`), so library users can avoid
     serde/toml.
   - *Relocatable object files and a real linker are still open* (M4b). They are only worth it for
     separate compilation of large projects; the whole-program path above covers the common cases
     (SNES, IIgs-style single binaries) and is much safer (no relocation-width bugs). Apple IIgs
     OMF output is deferred to M4b for the same reason.
6. **M5:** disassembler CLI, formatter, LSP, asar/ca65 compatibility mode.
7. **M6:** differential testing vs ca65/asar/WLA-DX; docs; 1.0.

## 13. Open decisions

1. **Primary audience:** SNES homebrew, Apple IIgs (shared with `apple2gs-rs`), or general embedded?
   Drives memory-map and output priority.
2. ~~Shared ISA crate~~ DECIDED: option 1 (section 9.2).
3. **Linker in v1?** Flat first, object format designed in; linker at M4.
4. **Syntax:** own clean syntax, or a superset of asar's or ca65's? A compatibility mode is
   planned either way (section 7).
5. ~~Names~~ DECIDED: crate and binary `as65c816` (free on crates.io as of 2026-12-07); directory renamed to match. `m65c816-isa` is also free/now owned by us.

## 14. Crate survey: what to reuse (checked against crates.io on 2026-12-07)

Downloads are all-time / last 90 days; "upd" is the last release. Versions and activity were read
from the crates.io API. API details (especially for `annotate-snippets`) should be confirmed in a
one-day spike before we commit.

### Recommended stack

| Need | Choice | Why |
|---|---|---|
| **Lexer** | `logos` 0.16 (116M / 41M, upd 2026-12-06) | Derive-based, very fast, actively released. Assembler quirks (`<` `!` `>` prefixes, `.b/.w/.l` suffixes, `@local`, `+`/`-` anonymous labels, `*` as PC) are handled by token kinds plus a column-1 flag; the parser disambiguates. Fuzz-friendly. |
| **Parser** | **Hand-written recursive descent + Pratt for expressions** | Best error recovery and messages; assembler grammar is small and line-oriented; macros and column-sensitive labels fight generator tools. |
| **Syntax tree** | `rowan` 0.17 (28M / 8.5M, upd 2026-11) + `text-size` 1.1 | Lossless green/red CST, the rust-analyzer design. Gives the formatter and LSP trivia (comments, whitespace) for free. Spans are `TextRange`. |
| **Diagnostics rendering** | `annotate-snippets` 0.12 (87M / 40M, upd 2026-11) | The renderer rustc itself uses, so output looks like `rustc`, and it is the most actively maintained. Rendering only: we define our own `Diagnostic` type (code, severity, labels, notes, fix-its) so it also serialises to JSON, SARIF and LSP. |
| **Error enums** | `thiserror` 2.0 | Standard, tiny. |
| **CLI** | `clap` 4.6 (derive) | De facto standard; completions and man pages; colour via `anstream`/`anstyle`, which honour `NO_COLOR`. |
| **Config** | `toml` 1.2 + `serde` | `build.toml` and memory-map files. |
| **JSON** | `serde_json` | `--message-format=json`, symbol JSON, SARIF. |
| **Maps and ordering** | `indexmap` 2.14 + `rustc-hash` 2.1 | **Deterministic iteration order** (needed for reproducible output and stable listings) and fast hashing. |
| **Interning** | `string-interner` 0.20 (upd 2026-04) | Symbol names. (`lasso` is fine but last released 2024-08.) |
| **Typed arenas / ids** | `la-arena` 0.3 (optional) | Index-based symbol and macro tables; skip `bumpalo` unless profiling asks. |
| **Bit flags** | `bitflags` 2.13 | Only in the assembler crate; the ISA crate stays dependency-free. |
| **Paths** | `camino` 1.2 | UTF-8 paths: simpler include resolution and deterministic output. |
| **Checksums** | `crc32fast` 1.5 | IPS/BPS (BPS carries CRC32s). SNES header checksum is a plain sum: no crate needed. |
| **LSP** | `lsp-server` 0.10 (rust-analyzer's, sync, upd 2026-10) + `lsp-types` 0.97 | No async runtime needed for an assembler-sized workload. NB `lsp-types` last released 2024-06: check the maintained forks before the LSP milestone. Avoid `tower-lsp` (last release 2023-08); `tower-lsp-server` 0.23 is its maintained continuation if we ever want async. |
| **WASM** | `wasm-bindgen` 0.2 | Web playground, M5+. |

### Testing and quality tools

| Purpose | Choice |
|---|---|
| Snapshot tests (diagnostics, listings, symbol files) | `insta` 1.49 (`expect-test` 1.5 is the lighter inline alternative) |
| Property tests | `proptest` 1.12 |
| Fuzzing | `cargo-fuzz` with `libfuzzer-sys` 0.4 and `arbitrary` 1.5 |
| CLI tests | `assert_cmd` 2.2 and `trycmd` 1.2 |
| Benchmarks | `criterion` 0.8 (or `divan` 0.1) |
| Mutation testing | `cargo-mutants` 27.1 (already used in `m65c816`) |
| Coverage | `cargo-llvm-cov` 0.9 (already used) |
| Faster local test runs | `cargo-nextest` |
| Execution oracle | `m65c816` (dev-dependency) |

### Considered and rejected

| Crate | Why not |
|---|---|
| `chumsky` 0.14 | Excellent recovery, but a combinator parser that builds its own AST, not a lossless CST; heavy compile times; harder to give column-sensitive, macro-aware assembler syntax custom messages. |
| `winnow` 1.0 / `nom` 8 | Fine toolkits, but they would still leave us writing the recovery and the CST. (`nom`'s last release is 2025-01.) |
| `lalrpop`, `pest` | Grammar-file generators: poor error recovery, awkward for macros and context-sensitive lexing. |
| `ariadne` 0.6, `codespan-reporting` 0.13 | Good renderers, but `annotate-snippets` matches rustc and is the most actively developed. Fallback if the spike disappoints. |
| `miette` 7.6 | App-level error reporting with a large dependency tree; last release 2025-04. |
| `cstree` 0.14 | Rowan variant with interning, but only 82k downloads; `rowan` has the ecosystem. |
| `salsa` 0.28 | Incremental computation framework. Overkill: whole-file reanalysis of assembler sources takes milliseconds. Revisit only if LSP latency demands it. |
| `object` 0.41 | ELF/COFF writer. No standard 65816 relocation types, so no tooling interop win; we define a small versioned object format (modelled on ca65's and WLA's). |
| `ihex` 3.0, `srec` 0.2 | Last released 2020; the formats are ~60 lines each, we write and test them ourselves. |
| `pretty` 0.12 | Pretty-printing algebra; a line-oriented assembler formatter does not need it. |
| `phf`, `strum` | Mnemonic lookup is a generated `match` on lowercase bytes in `m65c816-isa`; keeping that crate dependency-free is worth more than the convenience. |

### Code generation

Encoding is table lookup, so there is no code-generation crate to choose. We follow the
`m65c816` precedent: **generated source checked in**, produced by a script from the table
(`scripts/gen_dispatch.py` there), so builds need no `build.rs` and diffs are reviewable. The
reverse table `(Mnemonic, Mode) -> opcode` and the mnemonic parser are generated into
`m65c816-isa` the same way, with a test that regenerates and diffs in CI.

### Dependency policy

`m65c816-isa`: zero dependencies, `no_std`. `as65c816-core`: the minimum (logos, rowan,
text-size, indexmap, rustc-hash, string-interner, thiserror, serde where needed). The CLI crate
adds clap, annotate-snippets, toml. Run `cargo deny` and `cargo audit` in CI.

## 15. Decisions made during autonomous work (M3 onward)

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

## To do (parked)

- Nothing from the earlier list is open. Smaller things noticed along the way: asar's `table` files;
  `print pc` and `print freespaceuse`; `.warn`/`.print` in the native dialect (accepted and ignored);
  the mutation survivors listed in the CI run for the first sweep of `src/` (see the workflow summary).

## Other CPUs: SPC700 and Super FX (done; the design as built)

`--asar` does not read `arch spc700`, `arch superfx`, `spcblock` or SPC700 inline code. Eight tests in
asar's own suite need them (`arch-spc700`, `arch-superfx`, `spcblock`, `spc-inline`, `spcsynonyms`,
`db-spc`, `archswitch`, `opcodesize`).

### What the survey found

Neither CPU is a 6502 relative, so the 65816 tables cannot be reused. SPC700 has about 256 opcodes with
its own modes (`dp+X`, `[dp+X]`, `[dp]+Y`, `dp.bit`, `mem.bit,C`, `YA`, `(X)+`, `!abs`) and some
three-byte forms with a branch offset last (`bbs dp.bit,rel`). Super FX has about 100 instructions on 16
registers, with prefix bytes (`alt1`/`alt2`/`alt3`, `to`/`from`/`with`) in front of the opcode.

The 65816 is wired in at four places; the rest is already CPU-neutral.

| Where | What is 65816-specific | Size |
|---|---|---|
| `m65c816-isa` crate | `Mnemonic`, `Mode`, `CpuLevel`, the opcode table | used in `asm.rs` (87 places), `snes.rs` (24), `lower.rs` (22), `disasm.rs` (18), `encode.rs` (15) |
| `parser.rs` `operand()` | the operand grammar: `#`, `( )`, `[ ]`, `,x ,y ,s`, block move | about 120 lines, five `Operand*` node kinds |
| `lower.rs` `instruction()` / `operand()` | `Item::Instr(Instr { Mnemonic, Mode, .. })`, asar pseudo-ops, `brk` signature byte | about 200 lines |
| `asm.rs` `select()` / `branch()` / width state | choosing dp, abs or long from the value, `.a8`/`.i16` tracking, branch range | about 400 lines (1404-1800) |

Shared as they are: lexer, expressions, the rowan tree, macros, `.if`, `.include`, labels and scopes,
sections, the layout fixed point, relocations (a 1-byte relative branch is the same `Branch` kind for all
three CPUs), the object format, the linker, ROM mappers, free space, listings and the asar driver. The
disassembler, formatter and language server stay 65816-only and pass other-CPU lines through.

### Design: arch modules that produce encoding candidates, not a trait over the whole pipeline

A `Cpu` trait with the 65816 behind it would make that path generic for one real user, and it has many
special cases (width tracking, `mvn`, asar pseudo-ops) that do not generalise. Instead:

1. **`Arch` enum** (`W65816`, `Spc700`, `SuperFx`) in the lowerer, set by a new `Item::Arch`. Sources:
   asar `arch spc700|superfx|65816`, a native `.arch` directive, and `--arch` on the CLI and project file.
   The default stays the 65816, so existing code is unchanged.
2. **Raw operand node.** When the arch is not the 65816 the parser takes the operand as one `OperandRaw`
   node (the tokens to the end of the line). The 65816 grammar is untouched.
3. **`src/arch/{mod,spc700,superfx}.rs`.** Each exposes `encode(mnemonic, operand_text)` returning
   candidates: the opcode bytes plus fields `Field { expr, width: 1|2, kind: Value | Rel8 | DpBit }`.
   Operand sub-expressions go through the existing expression parser. Tables are `const` data (about 256
   and 100 rows) with one small shared pattern matcher, so a new mnemonic is a table row.
4. **One new item in `asm.rs`: `Item::Fields { candidates }`.** It evaluates the fields, picks the
   smallest candidate that fits (dp before abs, with the same per-instruction floor the 65816 path uses
   so layout converges), emits the bytes, and records relocations through the existing path. About 100
   lines, and the only change to `asm.rs`.
5. **asar driver** (`src/lower/asar.rs`): `arch`, `spcblock`/`endspcblock` (a block with its length and
   address in front and its own `base`), and `spc700-inline`, which switches arch for a region of a 65816
   file. These are text rewrites, the way `autoclean` is done.

### Steps (each ends with the suite and CI green)

1. **Seam.** `Arch`, `Item::Arch`, `OperandRaw`, `Item::Fields`, with a one-instruction test arch. 65816
   output must stay byte-identical; the existing suite is the check.
2. **SPC700.** Tables, pattern matcher, relative branches, `dp.bit`, `.b/.w` suffixes (`opcodesize`),
   `spcsynonyms`; then `spcblock` and inline.
3. **Super FX.** Tables, prefix handling, `lms`/`sms` scaled offsets, `ibt`/`iwt`.
4. **asar `arch` switching** across macros and `incsrc` (`archswitch`); un-skip the eight tests.

### Open questions

- Whether a prefix byte is its own line in listings or part of its instruction's line.
- Tables as `const` arrays first; generate them from a data file only if they prove error-prone.
- Estimate: 1,200 to 1,800 lines with tests, of which the seam is about 250. The risk is in step 1: if
  `lower.rs` and `asm.rs` assume `Item::Instr` more than this survey shows, that step grows. Steps 2 to 4
  are table work.

### Decisions made while building (for review)

Made without asking, while the work was unattended. Each is easy to change.

1. **Seam, not a trait.** As designed above. `Item::Fields` is the only new item in `asm.rs`;
   `src/arch.rs` holds `Arch`, `Template`/`Field` and the shared pattern matcher; each CPU is a
   module. Phase 1 went straight to the full SPC700 table rather than a toy CPU, so the seam is
   tested by something real.
2. **Raw operands.** In non-65816 mode the parser keeps the operand as an `OperandRaw` node (the
   rest of the line). The parser follows a `.arch` directive itself, because a native file is parsed
   whole before it is lowered; the lowerer also tells the parse cache (`raw`) so that macro bodies
   and asar's chunks are read as the CPU in force when they run. The cache keeps separate maps.
3. **Operand syntax is asar's** (`mov a,($12)+y`, `(x+)` for `(X)+`, `set1 $12.3`, `bbs $12.3,label`,
   `or1 c,!$12.3`), and `(x)+` is an error that says to write `(x+)`. Native files use the same
   syntax; there is no second one.
4. **Short or long.** In native mode the value decides (known and 0..255 is a direct page address; a
   value not known yet is taken as short and grows if it must, the same floor mechanism the 65816
   uses). In asar mode asar's rule: a number written with up to two digits is short, anything with a
   name in it is long. `.b` / `.w` force either. In an object, an imported or section-relative
   address is as wide as it was declared.
5. **Out-of-range bytes.** A byte operand that does not fit is an error in native mode; asar only
   warns and keeps the low byte, so asar mode does the same (and says nothing, since warnings are
   not reported for it yet). A bit instruction's address must fit 13 bits (error in both).
6. **Relative branches.** Native: the target minus the end of the instruction, -128..127, else
   E0015. asar: a branch operand written as a number of up to two digits is the displacement itself
   (asar's rule for these, but not for `bbs`/`bbc`, which always compute it). In an object, a branch
   to another section or an import is left to the linker as a `Branch` relocation.
7. **`tcall n` and bit numbers must be written out** (a number, not a name), because the number
   chooses the opcode and is read before expressions are evaluated.
8. **`arch spc700-raw`** (deprecated in asar) means `arch spc700` plus `norom`.
9. **Found on the way: `adc.b #1` / `adc.w #1`** in asar mode fix the width of an immediate
   (8 or 16 bits), which the 65816 path ignored. `opcodesize.asm` found it, and passes now.
10. **`spcblock` is `base` plus two labels.** `spcblock addr` writes a length word, the address word,
    and then the code runs at that address (`base addr`); the length is `end - start` of two labels
    made for the block (named with a `\u{4}` prefix so they cannot clash). `endspcblock execute
    label` adds a zero word and the label. The CPU that was in force comes back afterwards. Not
    done: `spcblock ... custom macro`, the namespace asar gives the labels inside a block (here they
    are ordinary labels), and the deprecated `startpos` after `spcblock`.
11. **`arch spc700-inline`** (deprecated) is the same machinery: `org` closes the open block and
    opens the next, `startpos` sets the word written when the mode is left (or the file ends).
    `skip` and `base` are errors, as in asar.
12. **Initial CPU.** `Options::arch`, `--arch 65816|spc700|superfx`, and `arch = "spc700"` in the
    project file all set the CPU a program starts as; `.arch` changes it as the file goes. (A file
    that is only SPC700 code needs no `.arch` line.)
13. **Super FX.** Written as asar has it, including two things that look odd and were copied so
    the bytes match: `moveb (rA),rB` is `from rA` then `stb (rB)` (the register in the parentheses is
    the one that is `from`), and the `0` cases (`moveb (r0),rB`, `movew (r0),rB`) leave out the
    prefix. One thing was *not* copied: asar writes `move r1,($10)` as `3D A1 10` (the address, not
    half of it) but `lms r1,($10)` as `3D A1 08` (half). The GSU's `lms` takes half the address, so
    `move` here gives `3D A1 08` as well. That is a difference from asar on `move rN,(addr)` and
    `move (addr),rN` with an even address under $200 (asar's tests only use $00).
    `ibt r1,#n` takes -128..255 in native mode and cuts the value in asar mode.
14. **New field kinds** (`SignedByte`, `HalfAddress`) carry the Super FX's two value-dependent forms;
    candidate selection (`field_fits` in `asm.rs`) treats a value not known yet as fitting, so it
    grows in a later round, as the 65816's operand sizes do.
15. **asar mode cuts values silently** for fields of these CPUs (asar warns; warnings from the asar
    dialect are not reported yet). Native mode reports them as errors.

### Tooling for the other CPUs (done)

16. **Disassembler** (`disasm --arch spc700|superfx`, `DisasmOptions::arch`). The SPC700 decode table
    is built from the encoder's own tables (`ROWS`, `ALU`, `IMPLIED`), so the two cannot drift
    apart; the bit instructions, `tcall` and the branches that hold a bit number are decoded by
    hand. The long form of an instruction that also has a short one is written with `.w`
    (`mov.w a,$0012`), because the native assembler would pick the short form for a small value.
    The Super FX has no state but the `ALT` prefix, which is joined to the opcode after it
    (`3D 51` is `adc r1`); `to`, `with` and `from` stay separate lines (`move r1,r2` comes back as
    `with r2` / `to r1`, which assembles to the same bytes). An opcode that is not an instruction
    comes out as `.db`. The output starts with `.arch name` so that it assembles as it is, and
    `tests/arch_disasm.rs` checks that every opcode (with several operand pairs, and after each
    `ALT` prefix) assembles back to the bytes it came from.
17. **Formatter** follows `.arch` as the parser does. For these CPUs the mnemonic is lower-cased if
    it is one of that CPU's (a macro keeps its case), registers are lower-cased (`a`, `ya`, `sp`,
    `(x+)`, `r12`, `(r3)`, and `+x`/`+y` as an index), operands are separated by a bare comma, and
    symbols keep their case.
18. **Language server:** completion offers the instructions of the CPU in force at the end of the
    file, and hover shows the forms of an instruction of the CPU in force at the cursor (the last
    `.arch name` or `arch name` line before it). Diagnostics already came from the assembler.

### asar warnings and messages (done)

19. **`warn` and `print`** are shown (they were accepted and ignored). `warn "text"` is a warning
    (`W0100`) and `print` is a note (`N0100`), both given once, on the last pass, with the line of the
    directive. Arguments are strings, and numbers as `dec(x)`, `hex(x)`, `hex(x,4)` (minimum digits),
    `bin(x)`, or a bare expression (decimal). Not done: asar's other print functions (`double`,
    `round`, `sqrt` for printing), and `\` escapes other than `\"`.
20. **A value that does not fit** in a field of an SPC700 or Super FX instruction, in asar's dialect, is
    now a warning (`W0101`, name `Wvalue_cut`) saying which bytes are used, where decision 15 cut it
    silently. Native mode is unchanged (an error). Data directives (`db $123`) are still an error in
    both dialects.
21. **`warnings push|pull|disable|enable`** work by name: `Wwarn_command` is `warn`, `Wvalue_cut` is
    ours (asar has no name for this one because it handles these CPUs differently), and the codes
    (`W0100`, `W0101`) are accepted too. Other names are accepted and have no effect. `warnings pull`
    without a `push` is an error, as before.

### `spcblock ... custom` (done: as far as asar goes)

22. **asar does not implement `custom` spcblocks itself.** Its source validates the arguments (a macro
    that exists, is variadic, and has three fixed arguments) and then raises "Custom spcblock types are
    not yet supported. One day." So there is nothing to copy beyond the checks: `spcblock addr
    custom macro` gives the same sequence of errors (missing macro name, unknown type, fourth
    argument on a non-custom block, macro missing, not variadic, not three arguments) and then
    refuses it the same way. `spcblock addr nspc` is accepted (it is the default). If asar ever builds
    custom blocks, the place for it is `asar_spcblock` in `src/lower/asar.rs`.

### The namespace inside an `spcblock` (done)

23. **Labels in an `spcblock` are in a namespace of their own**, as asar puts them (`:SPCBLOCK:_`
    before whatever namespace was in force). The effects, which match asar's: a name defined in the block
    does not clash with the same name outside; the program cannot see the block's labels (so the block
    cannot be jumped into from 65816 code by name); a name the block does not define is looked for outside,
    as in any namespace; `endspcblock execute label` reads its label inside the block; and two blocks
    share the one namespace, so the same label in both is a redefinition. `org`, `freespace`/`freecode`/
    `freedata`, `namespace`, `pushns`/`pullns` and the memory-map words are errors inside a block, as in
    asar. The old namespace comes back at `endspcblock`.
24. **`print` shows `?`** for a number it cannot work out here (a function this assembler lacks) rather than
    giving an error: the message is information, and a program asar assembles must not stop because
    of it. `double(x[,places])` is supported (five places by default); `pc` and `freespaceuse` are not.

### Windows paths in the language server (done, to be confirmed on Windows CI)

25. **`path_of_uri` and `uri_of_path` understand Windows.** `file:///c%3A/dir/a.s` (the form editors send:
    drive letter in lower case, colon encoded) is the path `C:/dir/a.s`, `file://server/share/a.s` is
    `//server/share/a.s`, and the reverse turns `C:\dir\a.s` or `C:/dir/a.s` into `file:///C:/dir/a.s`.
    Paths keep forward slashes (Windows takes them, and the assembler's own paths use them). The code
    is the same on every system and unit-tested everywhere (`windows_paths_and_uris`); the project-file
    test `an_included_file_is_assembled_from_the_projects_entry` now runs on Windows too, building its
    URIs with `uri_of_path`. I could not run Windows here: if that test fails on the Windows CI job, the
    place to look is how `FsLoader` joins an included path onto a drive path.

## Mutation testing: first partial sweep (Dec 2026)

The first 20-shard run was cancelled about a third of the way through (556 missed, 1,362 caught,
21 timeouts, 95 unviable; it covered `asm.rs`, `lower.rs`, `freespace.rs`, `expr.rs` and the start of
the others, and ran on a commit before `tests/asar_sizing.rs`). Decisions:

26. **No more mutation runs, local or remote, until the known misses are fixed** (the user's rule).
    Tests were written from reading the code, checked with plain `cargo test`, and a few arms were
    deleted by hand to see that a test fails; nothing was run in bulk.
27. **`freespace.rs`**: a seeded sweep over every memory map, pinned to one hash (a characterisation
    test: the port follows libsmw's arithmetic, so any change of an operator changes some answer),
    plus a boundary test for RATS tags. The sweep keeps the last 8 bytes of every 64 KiB window free,
    because an aligned search that finds them in use starts at the same place for ever (as libsmw
    appears to; not checked against asar).
28. **Equivalent mutants** are excluded by name, not line, in `.cargo/mutants.toml`, each with its
    reason: uniqueness counters, arms that return what the catch-all returns, linkage words that
    mean the same as `.global`, ROM-map words with no ROM to see them, and free-space planning with
    no events.
29. `promote` (asm.rs) lost its `JSR` arm: `sized` always filtered `JSL` out again, so the arm was
    dead code.
30. Windows: file names in the language server are kept with `/` (`Overlay::load`), so an included
    file found by a joined path matches the open document that is keyed by its URI path.

## Next main phase: what a 65816 programmer would use (Dec 2026)

A list was made from the features modern assemblers (ca65, asar, WLA-DX, 64tass, Merlin 32,
ORCA/M) have, and from what forum threads ask for. The starred items were chosen as the phase. Each
is done as: code, tests, a commit, then the next. (The unstarred ones are parked below.)

Order and what each means (all eight are done and committed, as of Dec 2026; the notes record what
was built where it differs from the first idea — `.assume` takes `dp, X` not `dp = X`, `.test` blocks
run until `.endtest`, and `.expect` checks them; `.assume` warns, W0045, when a `tcd` or `plb` of a known
constant disagrees with it; other accesses that cannot work are not checked):

1. **Math in native syntax** (`sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `sqrt`, `log`, `log2`,
   `log10`, `pow`; a result is cut to a whole number as asar's are): sine and perspective tables
   without an approximation formula. Written `sin(x)` only (ca65 has no `.sin`); names that are
   constants by then (`.repeat` counters, `=` equates) have their values; `pow(x, y)` is new.
2. **`jsr` / `rtl` mismatch**: a routine that ends in `rtl` called with `jsr` (or `rts` called with
   `jsl`) is a warning, found by the flow analysis in `widths.rs`.
3. **Stack balance**: a path through a routine with more `pha`/`phx`/`phy`/`php`... than pulls
   before its return (or the reverse) is a warning.
4. **Cycle counts**: a column in listings, and the functions `cycles(from, to)` and
   `cycles_to_rts`-style assertions for frame budgets. Needs the register widths (they are known).
5. **Assembly unit tests**: `test "name"` ... `endtest` blocks run on the CPU model by
   `as65c816 test`: set registers and memory, call a routine, assert on what comes out.
6. **Direct page and data bank tracking**: `assume dp = $4300`, `assume dbr = $80` pick the
   addressing mode and warn where an access cannot work.
7. **SNES package** (`macpack snes`): register names, DMA and VRAM helpers.
8. **IIgs package** (`macpack iigs`): toolbox and GS/OS call macros and equates, hardware map.

Parked for later (not starred): branch relaxation, width scopes (`with a16`), `.pstr` and
fixed-point data, PNG to tile conversion, compression hooks, macro default and named arguments,
target symbols (`__SNES__`), emulator symbol files and language-server inlay hints, usage
reports, dependency files, Merlin 32 / ORCA/M / WLA-DX source readers.

Rules for the phase: every item has tests that fail without it, coverage stays at or above its
floor, the asar corpus stays at 94 of 94, and each item is committed on its own (not pushed
unless asked; the mutation run on GitHub runs against whatever is pushed).
