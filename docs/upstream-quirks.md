# Quirks and possible bugs in the other assemblers

Things the real tools do that surprised us while we matched them. Each entry has what to report,
how to reproduce it, and what we do about it, so it can be turned into an issue later.

**How to read this.** *Confidence* says how sure we are:
- **confirmed**: we ran the real tool and saw it.
- **recalled**: found while porting the examples; the behaviour is certain, but the exact
  one-line repro below was written afterwards and should be re-run before filing.

*Kind* is our opinion: **bug** (wrong or crashing), **inconsistent** (two similar things behave
differently), **surprising** (documented or by design, but it caught us out).

Tools and versions used: WLA-DX `wla-65816` v10.8 and `wlalink`; asar 1.91 (built from source) and the 2.0 beta;
ca65/ld65 2.18 (Homebrew); merlin32 built from the checkout at commit `307bd5f`.
Our own handling of each is in `src/lower/` (WLA-DX: `wla*.rs`, asar: `asar*.rs`, Merlin: `merlin*.rs`).

---

## asar

Checked on 1.91 (latest release) and on the `asar_2_beta` branch (`2.0.0pre`, commit `baee8a4`,
built locally), against the open and closed issues of https://github.com/RPGHacker/asar (302 of
them read by title; the ones below read in full). Result: nothing here is new. Every real bug is
already reported and already fixed in 2.0, so there is nothing to file; our `asar` dialect follows
1.91, which is the release people use.

| # | What 1.91 does | Raised upstream? | 2.0 beta |
|---|---|---|---|
| A-1 | `if (1 + 2) == 3` and `if (1+2)==3`: "Mismatched parentheses" / "Unknown operator"; `assert (1 \|\| 1)`: "Broken assert command" | Yes: [#329](https://github.com/RPGHacker/asar/issues/329) (closed 2025-02-21, `assert (1 \|\| 1)`); [#62](https://github.com/RPGHacker/asar/issues/62) (closed) is the general "if is not an expression"; #291 says `if` is meant to become a normal expression in 2.0 | Fixed: all three give `01` |
| A-2 | `if "a b" == "a b"` is "Invalid number" | Same cause as #62 (string compare in `if`) | Fixed: `01` |
| A-3 | `stringsequal("""", """")` (a quote written as `""`) is "Missing required function parameter" | Not found by search (`Erequire_parameter` only matches #358, a different matter); nearest are [#128](https://github.com/RPGHacker/asar/issues/128) and [#361](https://github.com/RPGHacker/asar/issues/361), both closed | Fixed: `01` |
| A-4 | `&&` and `\|\|` share one rank and stop at the first term that decides; `0 && 0 \|\| 1` is false; `2 > 1 == 1` is "Broken if command" | Part of #62 / the 2.0 expression rewrite | Changed: C's order (`0 && 0 \|\| 1` is true, `1 \|\| 0 && 0` is true, chained comparison allowed) |
| A-5 | Macro text with `<` and `>` inside a string, as in `assert 0 <= 1, "Well, 1 > 0, but..."`, is read as a parameter: "Invalid macro parameter name" | Yes: [#327](https://github.com/RPGHacker/asar/issues/327) (open; the fix is commit `66d9fbe`, in the 2.0 branch) | Fixed: assembles |

Found while giving `rainbow` an asar version (our own bugs, not asar's; 1.91 and the 2.0 beta both
behave this way). Our `abs()` bleeding in from the native syntax is fixed (see "Dialect bleed" below):
- asar has **no `abs()`** (`Function 'abs' wasn't found`; it is only an example in the 2.0 manual
  built from `select`/`less`). Use `max(x,-x)`.
- 1.91 allows **no spaces in math** (`db 1 + 2 * 3` is `Eunknown_command`; also inside a `function`
  body or a `for` body). We accept them, so a file that builds with us can fail on 1.91.
- An immediate that comes from a macro argument or a define is **8-bit if the value fits in a
  byte**, whatever the register width (`adc #<centre>` with 160 is `69 A0`, not `69 A0 00`): write
  `adc.w`. A value from a function call (`cpx #sizeof(Msg)`) is the other way, 16-bit: write `cpx.b`.
- We lexed `5%14` as `5`, binary `%1`, `4`; fixed (a `%` right after an operand is modulo).

Not bugs; retracted from the first version of this list:
- `\"` is not an escape in asar (a quote is written `""`), so the "escaped quote" case was our mistake.
  Request for more escapes (`\n`, `\t`, `\<`) is [#191](https://github.com/RPGHacker/asar/issues/191) (open).
- `cpx #200` assembles as the 8-bit `E0 C8` by default; wanting 16 bits needs `cpx.w`. Asar warns
  about guessing only with `warnings enable W1013` ([#239](https://github.com/RPGHacker/asar/issues/239), closed).
- `#<<name>` (our macro-parameter port) is invalid in both: asar has no `<` low-byte operator.

Left alone: `mov a,#$100` (SPC700) is a warning and assembles as `E8 00`, where a too-large
immediate on the 65816 is an error. Not searched for upstream; low value.

What this means for us: our `asar` dialect keeps the 1.91 rules (one-rank `&&`/`\|\|`, no
parentheses in `if`, the `<` scan). When we add asar 2.0 as a mode, the five rows above are the
list of differences to switch on. If you want the 2.0 behaviour sooner, `conditions.rs` is the
only file that changes for A-1, A-2 and A-4.

---

### Asar 2.0: what it changes for our `asar` dialect (to come back to)

Status checked 2026-12-12. There is **no 2.0 release on GitHub**: the latest release and tag is
v1.91 (2024-03-13), the default branch is `asar_19`, and `docs/src/changelog.md` on `asar_2_beta`
says `Release: ???`. The beta (`2.0.0pre`, commit `baee8a4`, last pushed 2026-10-27) was built at
`scratchpad/asar2build` and each row below was run on it. Re-check for a tagged release before
starting; the beta's rules may still move.

Our `asar` dialect follows 1.91 and still works. The plan is a separate 2.0 mode next to it, not a
change to it, because some results differ.

**Features we do not support yet**

| 2.0 feature | Beta | Ours |
|---|---|---|
| `;[[ ... ]]` multi-line comments | works | error (`unexpected text at the end of the line`) |
| Nested macro definitions (a macro defined inside a macro) | in the changelog; my one test failed on the beta too, so the syntax needs checking | `unknown macro` |
| `freespace_settings` (default options for later freespaces) | works | unknown instruction |
| `lda a` (a label called `a`) | `Ebad_addr_mode`: it is the A addressing mode | "undefined symbol `a`" (different message) |
| `--error-limit`, `--full-error-stack` | new options | not implemented |
| Freespace options: no RATS tag, search in a bank or part of the ROM; the 125-block limit is gone | new | not checked, probably missing |
| Clearer "invalid instruction" errors (tells you which addressing mode does not exist) | new | not matched |
| `autoclean` with more instructions (`autoclean cmp label,x`) | new | not checked |
| Better branch handling: wrap-around at bank borders accepted, some bad branches now rejected | new | not checked |
| UTF-8 source files, in tables and math | new | not checked |

**Where 2.0 gives a different result**

- `if` is a normal expression: parentheses, string `==`, C precedence for `&&`/`||`, chained
  comparisons (table above, A-1 to A-4).
- Math: `db 1+2*3` is 9 on 1.91 (left to right, with a deprecation warning) and **7** on 2.0.
  Spaces in math (`db 1 + 2 * 3`) are an error on 1.91 (`Eunknown_command`) and fine on 2.0. We
  give 9 and also accept the spaces, so on 1.91 we are too lenient.
- Asar no longer strips white space from defines, so define text can differ.
- `org $xxxxxx : db $00` used to grow the ROM now lets the freespace finder use the new space.
- In `norom`, `base` no longer gives bank-cross errors.
- Removed (deprecated in 1.90 or earlier): `rep`, `table` (assign characters directly),
  `spc700-inline`/`spc700-raw`, `warnpc` (use `assert pc() <= ...`), `if !cond` (`not()`),
  single-line `if` without `: endif`, `fastrom`, `header`, xkas compatibility mode, numeric warning
  and error IDs, `JMP.l`, `#` before numbers in `db`/`dw`, `;@command`, `freespace fixed`,
  `freecode $ff` (use `freespacebyte`), `incbin file:0-F` and `incbin ... -> target`, `if a = b`,
  quoted names in `sizeof("s")`, redefining a function, `math round`/`math pri`, Windows `\` paths,
  non-UTF-8 files, `<math>` variadics (use `<...[math]>`), `startpos`.

**Already supported (added in 1.90):** `for` loops, `endwhile`, `pushns`/`pullns`, `pc()` and
`realbase()`, `freespacebyte`, `spcblock`, `<...[math]>`, `not()`, a struct used as a label.

**Suggested order when we come back:** (1) multi-line comments, `freespace_settings`, the `lda a`
error, and the condition and math rules; (2) nested macros and the freespace options; (3) the
removed features become errors in the 2.0 mode. The condition rules are all in
`src/lower/asar/conditions.rs`.

---

## WLA-DX v10.8 (`wla-65816`, `wlalink`)

### W-1 `_local` labels belong to the section, not to the label before them
- Kind: surprising (the manual says the label before). Confidence: confirmed.
- Source (two parents, one `_x` each, same section):
  ```
  .SECTION "a" FORCE
  A1:
    nop
  _x:
    bne _x
  A2:
    nop
  _x:
    bne _x
  .ENDS
  ```
- Actual: the second `_x` is "already defined".
- Expected by the manual: `_x` is local to `A1` and to `A2`.
- Ours: scope is per section (`wla_labels.rs`, test
  `locals_are_local_to_their_scope_not_to_the_global_label_before_them`).

### W-2 Forward label with an index needs a size suffix
- Kind: surprising. Confidence: recalled.
- `lda MsgLo,x` where `MsgLo` is defined later is rejected; `lda.w MsgLo,x` is accepted.
  Backward references and plain `lda MsgLo` are fine. The forward label's size is not known
  when the instruction is read, and the error does not say that.

### W-3 `#` is dropped from macro arguments
- Kind: surprising. Confidence: recalled.
- `.MACRO m` with `lda \1` called as `m #5` gives `lda 5` (absolute), not `lda #5`. Write the
  `#` inside the macro (`lda #\1`) and pass the bare value.

### W-4 Division keeps the fraction
- Kind: surprising. Confidence: recalled.
- Fractions are kept through an expression (the intermediate `7/2` is 3.5), so it differs from
  the native assemblers, which truncate each step. Use `floor()` for integer division. (Re-run to
  get an exact example before filing.)

### W-5 `.ASSERT` with labels needs absolute labels
- Kind: surprising. Confidence: recalled.
- `.ASSERT (End - Start) < $100` is rejected when the labels are in a `FREE` or `SUPERFREE`
  section (their addresses are not known until `wlalink`). In a `FORCE` section with an `.ORG` it
  works. The message does not say why.

### W-6 `b` cannot be a `.STRUCT` member name
- Kind: bug (probably). Confidence: recalled.
- `.STRUCT s` / `b db` / `.ENDST` is rejected, while other single letters work. Looks like
  `b` is taken as the `.b` size suffix before the member list is read.

### W-7 `{expr}` and `{%.1d{expr}}` only work attached to a name
- Kind: surprising. Confidence: recalled.
- `V{N}`, `1+V{N}` and `.DEFINE V{N} 9` work; a bare `{N}` does not. `%.Nd` precision formats are
  supported, `%02d` is not.

### W-8 `.DSB` and `.DSW` require a value
- Kind: surprising. Confidence: recalled.
- `.DSB 4` with no value is an error; `.DSB 4, 0` is needed.

### W-9 A `.STRUCT` bigger than its `SIZE` stops the parse
- Kind: inconsistent. Confidence: confirmed.
- Source: `.STRUCT P SIZE 2` / `a db` / `mm dw` / `.ENDST`.
- Actual: `DIRECTIVE_ERROR: .STRUCT "P"'s calculated size is 3, but explicitly given SIZE is 2
  -> make SIZE larger!`, then a second `ERROR: Couldn't parse ".ENDST".` at the same line.
  The first message is right; the second one is a knock-on and hides the line number of the
  `.STRUCT` itself.
- Ours: we report only the first, with the `.ENDST` line.

### W-10 Link-file objects: no `.LIBRARY` directive
- Kind: documentation. Confidence: confirmed.
- Link files list `[libraries]` but there is no `.LIBRARY` source directive; the `.o`/`.lib` split
  is only in how the object was built. Easy to expect otherwise from the manual's wording.

---

## Merlin 32 (checkout `307bd5f`)

### M-1 `]LUP` is not accepted
- Kind: surprising. Confidence: recalled.
- A repeat count that is a `]` variable set by `LUP` itself, or `]LUP` as a variable name, is
  rejected. Use `]1` (a macro parameter) or a number.

### M-2 `:local` labels are refused inside a `MAC`
- Kind: surprising. Confidence: recalled.
- `:POSITIVE` in a macro body is an error. Use `*+N` for a forward branch or `]LABEL` for a
  backward one. A macro `]1` used as a label is not global either.

### M-3 A comment line must start in column 0 with `*`
- Kind: surprising. Confidence: recalled.
- An indented `; text` line is read as an opcode line and fails. Only an `*` in column 0 (or `;`
  after an operand) is a comment.

### M-4 `ERR` cannot be a label
- Kind: surprising. Confidence: recalled.
- `ERR` is an opcode, so a variable called `err` (we had one in the 3D programs) is read as the
  directive. The examples call it `errv`.

### M-5 No operator precedence
- Kind: surprising (documented). Confidence: confirmed.
- Expressions are worked left to right: `2+3*4` is 20.

---

## ca65 / ld65 2.18

### C-1 Negative `.word` data is a range error
- Kind: surprising. Confidence: recalled.
- `.word -45` in a generated sine table fails with a range error; `.word (-45) & $FFFF` assembles.
  The byte output is then identical to asar's `dw -45`, which wraps.

---

## Our own bugs found while checking these (fixed, here for the record)

- WLA: an anonymous `+`/`-` label made itself the parent of the `_local` labels after it. Real
  WLA does not (`eaf001eae8d0f900` is `nop; beq +; nop; +: inx; bne _r`).
- WLA: `_local` labels were scoped to the label above them instead of the section (see W-1).
- WLA: a `.STRUCT` bigger than its `SIZE` was silently accepted (see W-9).
- Merlin: a macro-local forward branch had to be written `*+N`; `abs16` style macros with a
  forward label were converted with the wrong direction (`+` for `-`).

## Filing checklist

Re-run the repro on the newest release of the tool first (they were found on the versions above),
cut it to the smallest source, and give the version and OS (macOS, arm64).

## Dialect bleed: things one assembler has that another must refuse

A dialect must read what its real assembler reads, and refuse the rest: a program that builds here
has to build there. We had let the native syntax's extras and the other dialects' spellings leak
into each language. Found by feeding every function, directive and instruction spelling of the four
real tools (asar 1.91, wla-65816 10.8, ca65 2.18, merlin32) to each dialect and to the real tool,
and comparing accept/reject. Fixed, with `tests/dialect_boundaries.rs` (each case run on the real
tool first):

| Dialect | What it wrongly took | Now |
|---|---|---|
| asar | `abs pow sign sinh cosh tanh atan2` (not in asar's function table); `<x >x ^x :x !x` operators (asar has only `- + ~`); `ina dea tad tda tas tsa swa cpa blt bge jmpl jsrl`; `jmp.l`; `pea #n`; `mvn #a,#b`; `brk 1` without `#` | refused |
| ca65 | any `sin(`, `max(`, `pow(`... (ca65's functions are the dotted `.max`, `.sizeof`...); `lda.l`/`.w`/`.b` suffixes; `blt bge jmpl jsrl`; `pea #n`; directives `.db .dw .dl .dd .ds .long .incsrc .rept`... (anything not in ca65's own list) | refused |
| WLA-DX | `arccos arcsin arctan log2`; `blt bge cpa jmpl jsrl`; bare `inc`/`dec` (WLA wants `inc a`); `jmp [x]`; `pea #n`; `mvn #a,#b`; ca65 directives such as `.asciiz .proc .scope .macpack .setcpu .zeropage` | refused |
| Merlin | every function (`SIN(`, `MAX(`... : merlin32 says "can't be translated as a numeric expression"); `INA DEA TAD TDA TAS TSA SWA CPA JSRL` | refused |

And Merlin was too strict in three places: `INC A`/`ASL A`... (the accumulator spelt `A`), `BRK 1`/`COP 1`/
`WDM 1` (a signature byte without `#`), and `LDA !L` (`!` is a second spelling of `|`, absolute).

The lists are data: `src/dialects/functions.rs` and `spelling.rs`.

### Known leftovers (do the same real-tool comparison before changing)

- **WLA-DX directives written for itself.** The front end lowers some lines to ca65-style directives
  (`.byte`, `.res`, `.dword`, `.segment`, `.rombank`, `.set`, `.a8`...), so the gate has to let those
  through, and a user can write them too. Real `wla-65816` accepts `.byte .word .long .faraddr`
  and refuses `.res .dword .segment .rombank .set`. Fixed: we refuse those five in the user's
  text (`WLA_INTERNAL_ONLY`); the front end's own lines never pass through that check.
- **Conformance gaps, fixed** (each was checked against the real tool and has a case in
  `tests/dialect_boundaries.rs`): asar's `bra.b`, `bne.w`, `brl.w` and `lda $1000000` (a suffix on a
  branch is ignored; an address keeps its low 24 bits); WLA-DX's `jsr.l` (is `jsl`), `bra.b`,
  `brl.w`, `lda.w (1)` and `lda $1000000`; merlin32 refuses `lda $1000000`. ca65's `lda #L`,
  `ldy #L` and `lda L,s` with a 16-bit label were already refused.
- **Not audited:** the native syntax's own list (it is the superset on purpose); `if`/`macro`
  keywords of each dialect; asar's SPC700 and Super FX instruction sets; operand forms beyond the
  ones in the probe (about 120 spellings per dialect).
