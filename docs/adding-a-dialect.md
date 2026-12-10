# Adding a dialect

The assembler has one core and dialects as layers on it. Everything after lowering (passes in
`asm.rs`, `widths.rs`, layout, linking, listing, output) works on the same list of `Item`s whatever
language the text was written in. A dialect only decides how text becomes items, which directives
it reads, and a few behaviours of the back end.

```
text --[Frontend]--> Stmt / Item list --[Profile]--> asm passes, layout, link, output
```

The current dialects (`src/dialects/`):

| Dialect | What it is |
|---|---|
| `Native` | the default: ca65's language plus our additions (dotless directives, `.assume`, `.test`) |
| `Ca65` | strictly ca65's: dotted directives only, none of our additions |
| `Asar` | asar's language, patching a ROM |
| `Wla` | WLA-DX's language for the 65816: memory map, sections placed by a placement engine (`src/placement.rs`), SNES header, checksum; a front end that turns WLA text into native text plus section items (`src/lower/wla.rs`) |

## Steps

1. **Add a variant** to `Dialect` in `src/dialects/mod.rs` (and to `FromStr`, so `--dialect name` works).
   The compiler then points at every `match` that needs it.
2. **Say which directive families it reads** in `Dialect::directive_groups()`: `Base` (ca65's),
   `Ours`, `Rom` (patching a ROM). A directive of a family that is off is refused with a message.
   A new directive goes in `DIRECTIVES` in the same file; `tests/directive_groups.rs` fails if the
   lowerer's table and the list disagree.
3. **Give it a `Profile`** in `Dialect::profile()`: the back end's switches (patch a ROM, track M/X
   widths, size operands by how they are written, ...). A single switch can be changed for one run
   with `Options::language.profile`. A new behaviour of the back end is a new field of `Profile`, never a
   test of the dialect in `asm.rs`.
4. **Answer the feature questions** in `src/dialects/mod.rs` (`shares_native_semantics`, ...) and, in your `Frontend`, `rules()` (macro rules, float math, string widths, directive prefix) and the hooks the lowerer calls (`label`, `reference`, `pseudo_opcode`, ...) and fill in `parser_rules()` for how a line is read into a syntax
   tree (anonymous labels, bare directives, operator levels). Add a question rather than comparing
   with a variant: other dialects may want the same feature.
5. **Write the front end** in `src/lower/frontend.rs`: implement `Frontend::read` (text in, statements
   left in the lowerer) and return it from `for_dialect`. A dialect that is a spelling of the native
   syntax can reuse `NativeFrontend` (as `Ca65` does); one that rewrites text first should keep the
   line numbers of the original (pad with newlines) and make the text with `SourceFile::derived`, so
   messages point at the user's line (`lower::resolve_span`).
6. **Test it**: a golden hash of its examples in `tests/golden/examples.txt` (`GOLDEN_UPDATE=1`), a
   test per refused construct, and the equivalence of any example written in more than one dialect.

## Where the rules are

* `src/dialects/`: `mod.rs` (`Dialect`, `ParserRules`), `profile.rs` (`Profile`), `directives.rs` (`DirectiveGroup`, `DIRECTIVES`), `expr_rules.rs` (the operators).
* `src/lower/frontend.rs`: the front ends. `src/lower/asar.rs`: asar's text pass and its state
  (`AsarState`). `src/lower/ca65.rs`: ca65's text-level functions.
* `Item::Rom(RomItem)`: the items only a ROM-patching dialect makes, handled by `Pass::rom_item`.
