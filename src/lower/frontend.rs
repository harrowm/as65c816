//! The front ends: how each dialect turns the text of a file into statements for the lowerer.
//!
//! A front end gets a file's text and leaves the statements it makes in the lowerer (and the file
//! in `Lowerer::files`, for spans). Everything after that, the passes, layout, linking and output,
//! is shared. Adding a dialect is adding an implementation here and a variant of
//! [`Dialect`](crate::dialects::Dialect), and then answering the `Dialect` and `Profile` questions
//! for it.

use super::*;

/// How the common lowering behaves for a front end: the questions it answers about its language.
/// (The lowerer reads these from the front end it was given; it never looks at the dialect.)
#[derive(Clone, Copy, Debug)]
pub(super) struct LowerRules {
    /// ca65's macros: a call may leave out its last arguments, `@local` in an argument is the
    /// caller's, `.paramcount`, and `.define`d names and ca65's functions expand inside bodies.
    pub native_macro_rules: bool,
    /// Native rules for floating point in an expression (`sin`, `pi`; results cut toward zero
    /// unless a whole number give or take rounding), in place of asar's.
    pub native_float_math: bool,
    /// A string in data takes the width of the data, and goes through a `table` (`'a' = $01`).
    pub string_widths_and_tables: bool,
    /// The text put in front of a directive when one is written out in source (`.db`): ca65 has a
    /// dot, asar none.
    pub directive_prefix: &'static str,
    /// The `dotless` spelling of directives (`Options::dotless`) can be on: native syntax only.
    pub dotless_spelling: bool,
    /// A language with a fixed list of functions: any other name is an error (unless the program
    /// defined a function of that name). `None`: the evaluator's own, which is the superset.
    pub builtin_functions: Option<&'static [&'static str]>,
    /// The language's fixed list of directives (with the dot, lower case), if it has one.
    pub directives: Option<&'static [&'static str]>,
    /// The alias spellings of instructions the language reads (`ina`, `blt`).
    pub aliases: &'static [&'static str],
    /// `lda.l`, `lda.w`, `lda.b` are the language's.
    pub size_suffixes: bool,
    /// `brk 1`, `cop 1`, `wdm 1`: the signature byte may be written without a `#`.
    pub bare_signature: bool,
    /// A size suffix on a branch (`bne.w`) is read and ignored (asar).
    pub branch_suffix_ignored: bool,
    /// Forms of instruction the language refuses (see `Dialect::refused_forms`).
    pub refused_forms: &'static [&'static str],
}

/// The rules of the native syntax (ca65's), which WLA-DX's front end shares.
const NATIVE_RULES: LowerRules = LowerRules {
    native_macro_rules: true,
    native_float_math: true,
    string_widths_and_tables: false,
    directive_prefix: ".",
    dotless_spelling: false,
    builtin_functions: None,
    directives: None,
    aliases: &[
        "blt", "bge", "ina", "dea", "tad", "tda", "tas", "tsa", "swa", "cpa", "jmpl", "jsrl",
    ],
    size_suffixes: true,
    bare_signature: true,
    branch_suffix_ignored: false,
    refused_forms: &[],
};

/// What a dialect makes of an instruction it has its own meaning for.
pub(super) enum Pseudo {
    Plain(Operand),
    Done(Option<Item>),
}

/// Reads a file of one dialect.
pub(super) trait Frontend {
    /// The answers to the lowerer's questions about this language.
    fn rules(&self) -> LowerRules {
        NATIVE_RULES
    }

    /// Read `text` (the file `name`, with id `id`) and lower it.
    fn read(&self, lowerer: &mut Lowerer, id: FileId, text: String, name: &str);

    // What follows are the places where the common lowerer asks the dialect, rather than knowing
    // which one it is. Each default is the native syntax's behaviour.

    /// Before the first file is read.
    fn begin(&self, _lowerer: &mut Lowerer) {}

    /// Before each of the files is read (the entry and then the others), by its name.
    fn file_start(&self, _lowerer: &mut Lowerer, _name: &str) {}

    /// After the last file is read: what must have been closed by now.
    fn finish(&self, _lowerer: &mut Lowerer) {}

    /// The item for a label definition.
    fn label(&self, lowerer: &mut Lowerer, node: &SyntaxNode) -> Option<Item> {
        lowerer.native_label(node)
    }

    /// The name an assignment (`name = value`) defines.
    fn assigned_name(&self, lowerer: &mut Lowerer, text: &str) -> String {
        lowerer.native_assigned_name(text)
    }

    /// The name a reference in an expression stands for, if this dialect says (else the native
    /// scoping applies).
    fn reference(&self, _lowerer: &mut Lowerer, _text: &str) -> Option<String> {
        None
    }

    /// A function the program defined, as the text to put in its place.
    fn function_text(&self, _lowerer: &Lowerer, _name: &str, _args: &[String]) -> Option<String> {
        None
    }

    /// Is `name` a text define of this language (asar's `!name`)?
    fn is_text_defined(&self, _lowerer: &Lowerer, _name: &str) -> bool {
        false
    }

    /// The functions that read files and the ROM (`filesize()`, `readfile1()` ...) exist.
    fn reads_files(&self) -> bool {
        false
    }

    /// An instruction this dialect gives a meaning of its own: `Done` is the whole result,
    /// `Plain` hands the operand back to be encoded as usual.
    fn pseudo_opcode(
        &self,
        _lowerer: &mut Lowerer,
        _mnemonic: Mnemonic,
        _mode: Option<Mode>,
        _suffix: Option<Force>,
        operand: Operand,
        _loc: Loc,
    ) -> Pseudo {
        Pseudo::Plain(operand)
    }

    /// `(size, size with extensions)` of the struct `key`.
    fn struct_sizes(&self, _lowerer: &Lowerer, _key: &str) -> Option<(i64, i64)> {
        None
    }
}

/// The front end for a dialect.
pub(super) fn for_dialect(dialect: Dialect) -> &'static dyn Frontend {
    match dialect {
        Dialect::Native => &NativeFrontend { dotless: true },
        Dialect::Ca65 => &NativeFrontend { dotless: false },
        Dialect::Wla => &WlaFrontend,
        Dialect::Asar => &AsarFrontend,
        Dialect::Merlin => &MerlinFrontend,
    }
}

/// Native (ca65-style) syntax: the dotless spelling and C comments are put right as text, and the
/// file is parsed whole.
struct NativeFrontend {
    /// Native syntax proper, not strict ca65: the dotless spelling is on offer.
    dotless: bool,
}

impl Frontend for NativeFrontend {
    fn rules(&self) -> LowerRules {
        LowerRules {
            dotless_spelling: self.dotless,
            builtin_functions: None,
            directives: if self.dotless {
                None
            } else {
                Dialect::Ca65.directive_list()
            },
            aliases: if self.dotless {
                NATIVE_RULES.aliases
            } else {
                Dialect::Ca65.instruction_aliases()
            },
            size_suffixes: self.dotless,
            refused_forms: if self.dotless {
                &[]
            } else {
                Dialect::Ca65.refused_forms()
            },
            ..NATIVE_RULES
        }
    }

    fn read(&self, lowerer: &mut Lowerer, id: FileId, mut text: String, name: &str) {
        if lowerer.dotless() {
            text = crate::dialect::dotless_to_dotted(&text);
        }
        if text.contains("/*") {
            // (ca65 needs `.feature c_comments` for this; without it `/*` is never valid anyway,
            // and the feature is switched on in the middle of a file, after its first comment.)
            text = ca65::strip_c_comments(&text);
        }
        lowerer
            .files
            .push(SourceFile::new(name.to_string(), text.clone()));
        let parsed = lowerer.cache.parse(&text);
        lowerer.run(id, parsed.syntax(), parsed.errors, name);
    }
}

/// asar's syntax: the text is worked on a line at a time (defines, macros, `if`/`while`/`for`,
/// `:` between statements), and what is left is parsed and lowered as usual.
struct AsarFrontend;

impl Frontend for AsarFrontend {
    fn rules(&self) -> LowerRules {
        LowerRules {
            native_macro_rules: false,
            native_float_math: false,
            string_widths_and_tables: true,
            directive_prefix: "",
            dotless_spelling: false,
            builtin_functions: Some(crate::dialects::ASAR_FUNCTIONS),
            directives: None,
            aliases: Dialect::Asar.instruction_aliases(),
            size_suffixes: true,
            bare_signature: false,
            branch_suffix_ignored: true,
            refused_forms: Dialect::Asar.refused_forms(),
        }
    }

    fn read(&self, lowerer: &mut Lowerer, id: FileId, text: String, name: &str) {
        lowerer.files.push(SourceFile::new(name.to_string(), text));
        lowerer.asar_file(id, name);
    }

    fn begin(&self, lowerer: &mut Lowerer) {
        lowerer.asar_begin();
    }

    fn is_text_defined(&self, lowerer: &Lowerer, name: &str) -> bool {
        lowerer.asar_text_defined(name)
    }

    fn reads_files(&self) -> bool {
        true
    }

    fn pseudo_opcode(
        &self,
        lowerer: &mut Lowerer,
        mnemonic: Mnemonic,
        mode: Option<Mode>,
        suffix: Option<Force>,
        operand: Operand,
        loc: Loc,
    ) -> Pseudo {
        lowerer.asar_pseudo_opcode(mnemonic, mode, suffix, operand, loc)
    }

    fn finish(&self, lowerer: &mut Lowerer) {
        lowerer.asar_finish();
    }

    fn label(&self, lowerer: &mut Lowerer, node: &SyntaxNode) -> Option<Item> {
        lowerer.asar_label(node)
    }

    fn assigned_name(&self, lowerer: &mut Lowerer, text: &str) -> String {
        lowerer.asar_define_label(text, false, false)
    }

    fn reference(&self, lowerer: &mut Lowerer, text: &str) -> Option<String> {
        Some(lowerer.asar_ref(text))
    }

    fn function_text(&self, lowerer: &Lowerer, name: &str, args: &[String]) -> Option<String> {
        lowerer.asar_function_text(name, args)
    }

    fn struct_sizes(&self, lowerer: &Lowerer, key: &str) -> Option<(i64, i64)> {
        lowerer.asar_struct_sizes(key)
    }
}

/// Merlin 32's syntax: each line is turned into native text (same line numbers), then read as usual.
struct MerlinFrontend;

impl Frontend for MerlinFrontend {
    fn rules(&self) -> LowerRules {
        LowerRules {
            dotless_spelling: false,
            builtin_functions: None,
            aliases: Dialect::Merlin.instruction_aliases(),
            ..NATIVE_RULES
        }
    }

    fn read(&self, lowerer: &mut Lowerer, id: FileId, text: String, name: &str) {
        lowerer
            .files
            .push(SourceFile::new(name.to_string(), text.clone()));
        let loader = lowerer.loader;
        let files = &mut lowerer.files;
        let mut load = |request: &str| {
            let loaded = loader.load(request, Some(name)).ok()?;
            let text = String::from_utf8_lossy(&loaded.bytes).into_owned();
            let file = FileId(u32::try_from(files.len()).ok()?);
            files.push(SourceFile::new(loaded.name, text.clone()));
            Some((file, text))
        };
        let converted = super::merlin::convert(&text, id, &mut load);
        let derived = FileId(u32::try_from(lowerer.files.len()).unwrap_or(u32::MAX));
        lowerer.files.push(SourceFile::mapped(
            name.to_string(),
            converted.text.clone(),
            converted.lines,
        ));
        let parsed = lowerer.cache.parse(&converted.text);
        lowerer.run(derived, parsed.syntax(), parsed.errors, name);
    }
}

/// WLA-DX's syntax: read a statement at a time; its memory directives become section items and the
/// rest is passed on as native text.
struct WlaFrontend;

impl Frontend for WlaFrontend {
    fn rules(&self) -> LowerRules {
        LowerRules {
            directives: Dialect::Wla.directive_list(),
            aliases: Dialect::Wla.instruction_aliases(),
            refused_forms: Dialect::Wla.refused_forms(),
            branch_suffix_ignored: true,
            ..NATIVE_RULES
        }
    }

    fn read(&self, lowerer: &mut Lowerer, id: FileId, text: String, name: &str) {
        lowerer.files.push(SourceFile::new(name.to_string(), text));
        lowerer.wla_file(id, name);
    }

    /// WLA-DX: `jsr.l` is `jsl`, and a `.w` or `.l` suffix makes a parenthesised operand a
    /// parenthesised expression (`lda.w (1)` is `lda $0001`, `lda.w (1),y` is `lda $0001,y`).
    fn pseudo_opcode(
        &self,
        _lowerer: &mut Lowerer,
        mnemonic: Mnemonic,
        mode: Option<Mode>,
        suffix: Option<Force>,
        operand: Operand,
        _loc: Loc,
    ) -> Pseudo {
        let operand = match (operand, suffix) {
            (
                Operand::Indirect {
                    expr,
                    kind: IndirectKind::Plain,
                },
                Some(force @ (Force::Absolute | Force::Long)),
            ) => Operand::Plain {
                force: Some(force),
                expr,
                index: None,
            },
            (
                Operand::Indirect {
                    expr,
                    kind: IndirectKind::Y,
                },
                Some(force @ Force::Absolute),
            ) => Operand::Plain {
                force: Some(force),
                expr,
                index: Some(Index::Y),
            },
            (other, _) => other,
        };
        match (mnemonic, suffix) {
            (Mnemonic::JSR, Some(Force::Long)) => Pseudo::Done(Some(Item::Instr(Instr {
                mnemonic: Mnemonic::JSL,
                mode,
                suffix,
                operand,
            }))),
            _ => Pseudo::Plain(operand),
        }
    }

    fn file_start(&self, lowerer: &mut Lowerer, name: &str) {
        lowerer.library_place(name);
    }

    fn finish(&self, lowerer: &mut Lowerer) {
        lowerer.discard_unused_sections();
    }
}

/// Where a place in text a front end built line by line (`line_map`) came from: the whole original
/// line. `None` when the file has no line map.
pub(super) fn mapped_span(files: &[SourceFile], file: &SourceFile, span: Span) -> Option<Span> {
    let line = file.line_col(span.start).0.checked_sub(1)?;
    let &(from, number) = file.line_map.get(line)?;
    let original = files.get(from.0 as usize)?;
    let start = original.line_start(number as usize);
    let next = original.line_start(number as usize + 1);
    let text = original.text[start..next].trim_end_matches(['\n', '\r']);
    Some(Span {
        file: from,
        start: u32::try_from(start).unwrap_or(u32::MAX),
        end: u32::try_from(start + text.len()).unwrap_or(u32::MAX),
    })
}
