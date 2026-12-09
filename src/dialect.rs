//! The dotless spelling of the native syntax. ca65 writes its directives, functions and keyword
//! operators with a leading dot (`.if`, `.strlen(s)`, `.and`); with the dotless dialect on, the
//! dot may be left off (`if`, `strlen(s)`, `and`), and the dotted spelling keeps working.
//!
//! The way Rust treats its keywords is the model: a small set of words is reserved, and a reserved
//! word that is wanted as an ordinary name is written `r#name`. A word is only a keyword where a
//! keyword can be, so most names stay free:
//!
//! * a directive: the first word of a statement (after any `label:`), and not followed by `=`,
//!   `:=` or `:` (so `size = 4` and `data:` are still an assignment and a label);
//! * a member allocator after a name at the start of a line (`x word`, in a `struct`);
//! * a function: a function's name followed at once by `(`;
//! * a keyword operator: `and`, `or`, `not`, `mod`, `shl` ... anywhere but at the start of a
//!   statement (where `and` is the instruction).
//!
//! The pseudo-variables (`.cpu`, `.version`, `.time`, `.paramcount`, `.asize`, `.isize`) keep their
//! dot: `version` and `time` are too likely to be a program's own names.
//!
//! Both directions work on the text, one line at a time, so line numbers do not change.

use crate::lexer::{Token, lex};
use crate::lower::ca65::{FUNCTIONS, operator};
use crate::syntax::SyntaxKind as K;

/// The words reserved as directives (in the first position of a statement). Never an instruction.
pub const DIRECTIVES: &[&str] = &[
    "org",
    "base",
    "pad",
    "fill",
    "fillbyte",
    "fillword",
    "filllong",
    "filldword",
    "include",
    "incbin",
    "segment",
    "error",
    "warning",
    "fatal",
    "out",
    "assert",
    "assume",
    "test",
    "endtest",
    "expect",
    "byte",
    "db",
    "word",
    "dw",
    "long",
    "dl",
    "faraddr",
    "dd",
    "dword",
    "addr",
    "byt",
    "res",
    "ds",
    "space",
    "align",
    "asciiz",
    "dbyt",
    "lobytes",
    "hibytes",
    "bankbytes",
    "charmap",
    "pushcharmap",
    "popcharmap",
    "define",
    "undef",
    "undefine",
    "if",
    "ifdef",
    "ifndef",
    "ifblank",
    "ifnblank",
    "ifconst",
    "ifref",
    "ifnref",
    "ifp02",
    "ifp02x",
    "ifpc02",
    "ifpsc02",
    "ifp816",
    "else",
    "elseif",
    "endif",
    "macro",
    "endmacro",
    "endmac",
    "mac",
    "exitmacro",
    "exitmac",
    "delmacro",
    "delmac",
    "rept",
    "repeat",
    "endr",
    "endrep",
    "endrepeat",
    "struct",
    "endstruct",
    "enum",
    "endenum",
    "union",
    "endunion",
    "tag",
    "scope",
    "endscope",
    "proc",
    "endproc",
    "local",
    "setcpu",
    "smart",
    "p02",
    "pc02",
    "psc02",
    "p816",
    "a8",
    "a16",
    "i8",
    "i16",
    "code",
    "data",
    "rodata",
    "bss",
    "zeropage",
    "pushcpu",
    "popcpu",
    "pushseg",
    "popseg",
    "macpack",
    "end",
    "feature",
    "reloc",
    "export",
    "exportzp",
    "import",
    "importzp",
    "global",
    "globalzp",
    "namespace",
    "pushns",
    "pullns",
    "freespace",
    "freecode",
    "freedata",
    "autoclean",
    "prot",
    "padbyte",
    "padword",
    "padlong",
    "paddword",
    "freespacebyte",
    "pushpc",
    "pullpc",
    "pushbase",
    "pullbase",
    "skip",
    "list",
    "listbytes",
    "pagelen",
    "pagelength",
    "debuginfo",
    "autoimport",
    "fileopt",
    "fopt",
    "forceimport",
    "localchar",
    "condes",
    "constructor",
    "destructor",
    "interruptor",
    "referto",
    "refto",
    "case",
    "optimize",
    "warnings",
    "check",
    "print",
    "warn",
];

/// What may follow a name at the start of a line, as the storage it allocates (a struct member).
const MEMBERS: &[&str] = &[
    "byte", "db", "word", "dw", "long", "dl", "faraddr", "dd", "dword", "addr", "byt", "res", "ds",
    "space", "tag", "set",
];

/// What the dotless reading changes in one line, by token index.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    /// Put a dot before the word.
    Dot,
    /// Drop the `r#` before the word (it was an ordinary name).
    Raw,
}

fn is_ws(t: &Token<'_>) -> bool {
    t.kind == K::Whitespace
}

/// The index of the next token that is not whitespace, after `i`.
fn next_sig(tokens: &[Token<'_>], i: usize) -> Option<usize> {
    (i + 1..tokens.len()).find(|&j| !is_ws(&tokens[j]))
}

/// The tokens of one line (no newline in them), with `r#name` folded into one token marked raw.
struct Line<'a> {
    tokens: Vec<Token<'a>>,
    /// Which tokens were written `r#name` (the token holds the `r#` too, until it is dropped).
    raw: Vec<bool>,
}

fn fold_raw<'a>(line: &[Token<'a>]) -> Line<'a> {
    let mut tokens = Vec::new();
    let mut raw = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let t = line[i];
        let is_r = t.kind == K::Ident && t.text == "r";
        if is_r
            && line.get(i + 1).is_some_and(|h| h.kind == K::Hash)
            && line.get(i + 2).is_some_and(|n| n.kind == K::Ident)
        {
            // Three tokens, one name: keep the name, and remember that it was escaped.
            tokens.push(line[i + 2]);
            raw.push(true);
            i += 3;
        } else {
            tokens.push(t);
            raw.push(false);
            i += 1;
        }
    }
    Line { tokens, raw }
}

fn lower(text: &str) -> String {
    text.to_ascii_lowercase()
}

fn is_instruction(word: &str) -> bool {
    m65c816_isa::names::lookup(word).is_some()
}

/// Where the statement starts: after any leading whitespace and `label:`. `None` for a blank line
/// or a comment.
fn statement_start(line: &Line<'_>) -> Option<usize> {
    let t = &line.tokens;
    let mut i = (0..t.len()).find(|&j| !is_ws(&t[j]))?;
    if t[i].kind == K::Ident
        && let Some(c) = next_sig(t, i)
        && t[c].kind == K::Colon
    {
        i = next_sig(t, c)?;
    }
    (t[i].kind != K::Comment).then_some(i)
}

/// The words in this line that the dotless reading would take as keywords: the index of each, and
/// whether it is a directive-position word or not (any of them needs a dot).
fn keywords(line: &Line<'_>) -> Vec<usize> {
    let t = &line.tokens;
    let mut found = Vec::new();
    let start = statement_start(line);
    let first = (0..t.len()).find(|&j| !is_ws(&t[j]));
    if let Some(s) = start
        && t[s].kind == K::Ident
        && !line.raw[s]
    {
        let word = lower(t[s].text);
        let next = next_sig(t, s);
        let after = next.map(|n| t[n].kind);
        // `out .set 3` and `out set 3`: a variable that happens to be called `out`.
        let assigned = next
            .is_some_and(|n| matches!(lower(t[n].text).as_str(), "set" | ".set") && !line.raw[n]);
        let directive = DIRECTIVES.contains(&word.as_str());
        if directive && !assigned && !matches!(after, Some(K::Eq | K::ColonEq | K::Colon)) {
            found.push(s);
        } else if Some(s) == first
            && line.tokens[0].kind == K::Ident
            && !is_instruction(&word)
            && (assigned || !directive)
            && let Some(n) = next
            && t[n].kind == K::Ident
            && !line.raw[n]
            && MEMBERS.contains(&lower(t[n].text).as_str())
        {
            // `name word 2`: a member of a struct.
            found.push(n);
        }
    }
    for (i, tok) in t.iter().enumerate() {
        if tok.kind != K::Ident || line.raw[i] || found.contains(&i) {
            continue;
        }
        let word = lower(tok.text);
        let call = t.get(i + 1).is_some_and(|n| n.kind == K::LParen);
        let function = call && FUNCTIONS.contains(&word.as_str());
        let keyword_operator = Some(i) != start && operator(&word).is_some();
        if function || keyword_operator {
            found.push(i);
        }
    }
    found
}

/// The text with every dotless keyword given its dot, and every `r#name` made `name`.
#[must_use]
pub fn dotless_to_dotted(text: &str) -> String {
    rewrite(text, |line| {
        let mut changes = vec![None; line.tokens.len()];
        for i in keywords(line) {
            changes[i] = Some(Change::Dot);
        }
        for (i, raw) in line.raw.iter().enumerate() {
            if *raw {
                changes[i] = Some(Change::Raw);
            }
        }
        changes
    })
}

/// The text with the dots left off, and `r#` before each plain name that would otherwise be read
/// as a keyword.
#[must_use]
pub fn dotted_to_dotless(text: &str) -> String {
    // A name that the dotless reading would take as a keyword is escaped first; then each dotted
    // keyword loses its dot. (The two never touch the same token: one is a plain word, the other
    // has a dot.)
    rewrite_escape_then_strip(text)
}

/// The column (in characters) at which a line's comment starts, if it has one.
fn comment_column(line: &str) -> Option<usize> {
    let mut column = 0;
    for token in lex(line) {
        if token.kind == K::Comment {
            return Some(column);
        }
        column += token.text.chars().count();
    }
    None
}

/// As [`dotted_to_dotless`], for text that has just been formatted: a comment that the formatter
/// lined up at `column` is still there once the dots are gone (they took characters with them).
#[must_use]
pub fn dotted_to_dotless_aligned(text: &str, column: usize) -> String {
    let dotless = dotted_to_dotless(text);
    let mut out = String::with_capacity(dotless.len());
    for (before, after) in text
        .split_inclusive('\n')
        .zip(dotless.split_inclusive('\n'))
    {
        let (b, a) = (before.trim_end_matches('\n'), after.trim_end_matches('\n'));
        match (comment_column(b), comment_column(a)) {
            (Some(was), Some(now)) if was == column && now < column => {
                // The text up to the comment, the missing spaces, then the comment.
                let split = a.char_indices().nth(now).map_or(a.len(), |(i, _)| i);
                out.push_str(&a[..split]);
                out.push_str(&" ".repeat(column - now));
                out.push_str(&a[split..]);
                out.push_str(&after[a.len()..]);
            }
            _ => out.push_str(after),
        }
    }
    out
}

fn rewrite(text: &str, decide: impl Fn(&Line<'_>) -> Vec<Option<Change>>) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for piece in text.split_inclusive('\n') {
        let (body, newline) = match piece.strip_suffix('\n') {
            Some(b) => (b, "\n"),
            None => (piece, ""),
        };
        let tokens = lex(body);
        let line = fold_raw(&tokens);
        let changes = decide(&line);
        for (i, t) in line.tokens.iter().enumerate() {
            match changes[i] {
                Some(Change::Dot) => {
                    out.push('.');
                    out.push_str(t.text);
                }
                _ => out.push_str(t.text),
            }
        }
        out.push_str(newline);
    }
    out
}

fn rewrite_escape_then_strip(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for piece in text.split_inclusive('\n') {
        let (body, newline) = match piece.strip_suffix('\n') {
            Some(b) => (b, "\n"),
            None => (piece, ""),
        };
        let tokens = lex(body);
        let line = fold_raw(&tokens);
        // Plain names that would be taken as keywords.
        let clash = keywords(&line);
        // The dotted keywords, by their position (the same rules, read with the dot in front).
        let undotted: Vec<Token<'_>> = tokens
            .iter()
            .map(|t| {
                if t.kind == K::DotIdent && t.text.starts_with('.') && !t.text.starts_with("..") {
                    Token {
                        kind: K::Ident,
                        text: &t.text[1..],
                    }
                } else {
                    *t
                }
            })
            .collect();
        let probe = fold_raw(&undotted);
        let mut strip = Vec::new();
        for i in keywords(&probe) {
            if tokens[i].kind == K::DotIdent {
                strip.push(i);
            }
        }
        // `fold_raw` of the original may have merged tokens; the loop below works on the
        // original tokens, so a raw name in the input is simply kept as written.
        // (A name that is just `r`, a macro parameter say, is not a raw name: only `r#name` is.)
        let simple = !tokens.windows(3).any(|w| {
            w[0].kind == K::Ident
                && w[0].text == "r"
                && w[1].kind == K::Hash
                && w[2].kind == K::Ident
        });
        for (i, t) in tokens.iter().enumerate() {
            if simple && strip.contains(&i) {
                out.push_str(&t.text[1..]);
            } else if simple && clash.contains(&i) && t.kind == K::Ident {
                out.push_str("r#");
                out.push_str(t.text);
            } else {
                out.push_str(t.text);
            }
        }
        out.push_str(newline);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> String {
        dotless_to_dotted(text)
    }

    #[test]
    fn a_formatted_comment_keeps_its_column_when_the_dots_go() {
        let dotted =
            "    .byte 1                     ; at 32\n    lda #1                      ; at 32\n";
        let out = dotted_to_dotless_aligned(dotted, 32);
        let columns: Vec<usize> = out.lines().map(|l| l.find(';').unwrap()).collect();
        assert_eq!(columns, [32, 32], "{out}");
    }

    #[test]
    fn a_parameter_named_r_does_not_stop_a_line_being_converted() {
        assert_eq!(
            dotted_to_dotless(".define RGB(r, g, b) (((r) .shl 8) .bitor (b))\n"),
            "define RGB(r, g, b) (((r) shl 8) bitor (b))\n"
        );
    }

    #[test]
    fn directives_get_their_dot() {
        assert_eq!(d("if x\n"), ".if x\n");
        assert_eq!(d("  byte 1, 2\n"), "  .byte 1, 2\n");
        assert_eq!(d("lbl: word 5\n"), "lbl: .word 5\n");
        assert_eq!(d("enum Msg\n"), ".enum Msg\n");
        assert_eq!(d(".if x\n"), ".if x\n"); // the dotted spelling stays
    }

    #[test]
    fn names_that_are_not_in_a_keyword_position_stay() {
        assert_eq!(d("size = 4\n"), "size = 4\n");
        assert_eq!(d("data: nop\n"), "data: nop\n");
        assert_eq!(d("code := 1\n"), "code := 1\n");
        assert_eq!(d("  lda data\n"), "  lda data\n");
        assert_eq!(d("  lda #byte+1\n"), "  lda #byte+1\n");
        assert_eq!(d("x = word\n"), "x = word\n");
    }

    #[test]
    fn raw_names_are_plain() {
        assert_eq!(d("r#fill = 4\n"), "fill = 4\n");
        assert_eq!(d("  r#fill 1, 2\n"), "  fill 1, 2\n");
        assert_eq!(d("  lda r#data\n"), "  lda data\n");
    }

    #[test]
    fn members_follow_a_name_at_the_start_of_a_line() {
        assert_eq!(d("ma word\nmb byte 4\n"), "ma .word\nmb .byte 4\n");
        assert_eq!(d("  lda word\n"), "  lda word\n"); // an instruction first: no member
        assert_eq!(d("n set 5\n"), "n .set 5\n");
        // A variable with the name of a directive.
        assert_eq!(d("out .set 3\nout set 4\n"), "out .set 3\nout .set 4\n");
    }

    #[test]
    fn functions_and_operators() {
        assert_eq!(d("repeat strlen(s), i\n"), ".repeat .strlen(s), i\n");
        assert_eq!(d("  lda #max(1, 2)\n"), "  lda #.max(1, 2)\n");
        assert_eq!(d("if a and b or not c\n"), ".if a .and b .or .not c\n");
        assert_eq!(d("  and #1\n"), "  and #1\n"); // the instruction
        assert_eq!(d("  lda strlen\n"), "  lda strlen\n"); // no call: a name
    }

    #[test]
    fn strings_comments_and_line_counts_are_kept() {
        assert_eq!(
            d("  byte \"if and\" ; word\n"),
            "  .byte \"if and\" ; word\n"
        );
        assert_eq!(d("a\nif b\nc"), "a\n.if b\nc");
        assert_eq!(d("; if x\n"), "; if x\n");
        assert_eq!(d("\n\n"), "\n\n");
    }

    #[test]
    fn going_back_dotted_to_dotless() {
        let to = dotted_to_dotless;
        assert_eq!(to(".if x\n"), "if x\n");
        assert_eq!(to("  .byte 1\n"), "  byte 1\n");
        assert_eq!(to("ma .word\n"), "ma word\n");
        assert_eq!(to(".repeat .strlen(s), i\n"), "repeat strlen(s), i\n");
        assert_eq!(to(".if a .and b\n"), "if a and b\n");
        // A plain name that would now be read as a keyword gets the escape.
        assert_eq!(to("  fill 1, 2\n"), "  r#fill 1, 2\n");
        // ...and a name in a place that is not a keyword position does not.
        assert_eq!(to("  lda data\n"), "  lda data\n");
        assert_eq!(to("size = 4\n"), "size = 4\n");
        // Pseudo-variables keep their dot.
        assert_eq!(to("  .byte .cpu\n"), "  byte .cpu\n");
    }

    #[test]
    fn a_round_trip_changes_nothing() {
        let text = ".macro m a, b\n  .byte a\n.endmacro\nx = 1\n.if x .and 1\n.repeat .strlen(\"ab\"), i\n.endrepeat\n.endif\n";
        assert_eq!(dotless_to_dotted(&dotted_to_dotless(text)), text);
    }

    #[test]
    fn no_reserved_directive_is_an_instruction() {
        for word in DIRECTIVES.iter().chain(MEMBERS) {
            assert!(!is_instruction(word), "`{word}` is an instruction");
        }
    }
}
