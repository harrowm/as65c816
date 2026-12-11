# Quirks and possible bugs in the other assemblers

Things the real tools do that surprised us while we matched them. Each entry has what to report,
how to reproduce it, and what we do about it, so it can be turned into an issue later.

**How to read this.** *Confidence* says how sure we are:
- **confirmed**: we ran the real tool and saw it.
- **recalled**: found while porting the examples; the behaviour is certain, but the exact
  one-line repro below was written afterwards and should be re-run before filing.

*Kind* is our opinion: **bug** (wrong or crashing), **inconsistent** (two similar things behave
differently), **surprising** (documented or by design, but it caught us out).

Tools and versions used: WLA-DX `wla-65816` v10.8 and `wlalink`; asar 1.91 (built from source);
ca65/ld65 2.18 (Homebrew); merlin32 built from the checkout at commit `307bd5f`.
Our own handling of each is in `src/lower/` (WLA-DX: `wla*.rs`, asar: `asar*.rs`, Merlin: `merlin*.rs`).

---

## asar 1.91

### A-1 Parentheses in an `if` condition: "Mismatched parentheses"
- Kind: bug (probably). Confidence: confirmed.
- Source:
  ```
  lorom
  org $8000
  if (1 + 2) == 3
    db 1
  else
    db 2
  endif
  ```
- Actual: `error: (Emismatched_parentheses): Mismatched parentheses.`
- Expected: `db 1`. The same expression works in `!x = (1 + 2)` and in `if stringsequal(...) == 1`,
  so the condition parser splits on spaces before it looks at the parentheses.
- Ours: we cut a condition into words at spaces except inside quotes and brackets
  (`src/lower/asar/conditions.rs`, `words`), which accepts this. Decide before copying the error.

### A-2 A string compared with `==` is "Invalid number"
- Kind: inconsistent. Confidence: confirmed.
- Source: `if "a b" == "a b"` (also `"a)" == "a)"`, `"(" == "("`, `"[" == "["`), then `db 1`.
- Actual: `(Einvalid_number): Invalid number.` Comparing with `stringsequal("a b", "a b") == 1`
  works, including with `(`, `)`, `[`, `&&`, `||` and spaces inside the quotes.
- Note: the docs say strings are compared with `stringsequal()`, so this may be by design; the
  error text is the problem (it names the number, not the string).

### A-3 An escaped quote in a function argument: "Missing required function parameter"
- Kind: bug (probably). Confidence: confirmed.
- Source: `if stringsequal("\"", "\"") == 1`
- Actual: `(Erequire_parameter): Missing required function parameter.`
- Expected: a one-character string `"`, as in other places where `\"` is accepted. Check whether
  `"` followed by `,` in the argument splitter ends the string early.

### A-4 `&&` and `||` have one rank and stop early
- Kind: surprising. Confidence: confirmed (our `conditions.rs` has the rules and tests).
- `0 && 0 || 1` is false; `1 || 0 && 0` is true (not C's order). Carrying on past a term with
  the other operator, `1==1 && 1==0 || 1==1`, is an error. A comparison cannot be chained:
  `2 > 1 == 1` is an error.
- Worth an issue only as a documentation request.

### A-5 Immediate values wider than the register: some are errors, some warnings
- Kind: inconsistent. Confidence: recalled (the `mov a,#$100` case confirmed).
- `mov a,#$100` (SPC700) assembles as `E8 00` with a warning. Immediates that are too large for
  the 65816 width in use are range errors, and `cpx #200` needs `.w` unless the width is set
  (asar does not follow `rep`/`sep` by itself).
- Ours: we copy both.

### A-6 Macro parameters written `<u` or `#<<center>`
- Kind: surprising. Confidence: recalled.
- Using `<`-prefixed names as macro parameters, as in `macro m(<u)` or `#<<center>`, gives
  `Einvalid_number`. The `<` is read as the low-byte operator before the name is looked up.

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
