//! Names that nothing uses: a label that no instruction, table or expression refers to (W0043), and
//! a variable that is stored to but never read (W0044).
//!
//! A reference is any mention of the name in an expression: `lda Buf+4`, `lda #<Buf`, `.word Table`,
//! `assert cycles(Start)` and so on. Taking an address (`#Buf`, `pea Buf`, `Buf+2`, `Buf,x`) counts as
//! a use, because the pointer may be read or written from anywhere. Only a bare `sta Buf` (or `stz`,
//! `stx`, `sty`) is a write, so a variable is called write-only only when every mention of it is one.

use crate::expr::Expr;
use crate::lower::{DataItem, Item, LinkKind, MessagePiece, Operand, RomItem, SectionItem, Stmt};
use crate::placement::Kind;
use m65c816_isa::opcodes::Mnemonic;
use std::collections::{HashMap, HashSet};

/// How a name is mentioned.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    /// The operand of a store that is nothing but the name.
    Write,
    /// Anything else.
    Other,
}

/// The expressions an item reads.
fn exprs(item: &Item) -> Vec<&Expr> {
    match item {
        Item::Assign(_, e)
        | Item::Org(e)
        | Item::Rom(RomItem::Base(e))
        | Item::Rom(RomItem::AutoClean(_, e))
        | Item::Rom(RomItem::Skip(e))
        | Item::Rom(RomItem::FreeAt(e))
        | Item::Rom(RomItem::Pad(e, _))
        | Item::Assert(e, _, _) => vec![e],
        Item::Rom(RomItem::Prot(list)) => list.iter().collect(),
        Item::Assume(_, e) => e.iter().collect(),
        Item::Expect(_, a, b) => a.iter().chain(std::iter::once(b)).collect(),
        Item::Message { pieces, .. } => pieces
            .iter()
            .filter_map(|p| match p {
                MessagePiece::Number(e, ..) => Some(e),
                _ => None,
            })
            .collect(),
        Item::Data { items, .. } => items
            .iter()
            .filter_map(|d| match d {
                DataItem::Value(e) => Some(e),
                DataItem::Bytes(_) => None,
            })
            .collect(),
        Item::Align { boundary, fill } => std::iter::once(boundary).chain(fill.iter()).collect(),
        Item::Space { count, fill } => std::iter::once(count).chain(fill.iter()).collect(),
        Item::Fields(candidates) => candidates
            .iter()
            .flat_map(|c| c.fields.iter().map(|f| &f.expr))
            .collect(),
        Item::Instr(instr) => match &instr.operand {
            Operand::None => Vec::new(),
            Operand::Immediate(e)
            | Operand::Plain { expr: e, .. }
            | Operand::Indirect { expr: e, .. }
            | Operand::IndirectLong { expr: e, .. } => vec![e],
            Operand::BlockMove(a, b) => vec![a, b],
        },
        _ => Vec::new(),
    }
}

/// A name as the label was written: the hidden symbols `cycles()` reads (`\u{4}cyc:name`) are
/// mentions of `name`.
fn plain(name: &str) -> &str {
    match name.strip_prefix('\u{4}') {
        Some(rest) => rest.split_once(':').map_or(rest, |(_, n)| n),
        None => name,
    }
}

/// `wlalink -d`: leave out the sections that nothing refers to. A `FORCE` or `OVERWRITE` section,
/// and anything outside a section, is always kept, and so is every section holding a name that a
/// kept one mentions (so on, to the end).
pub(crate) fn discard_unreferenced(stmts: &mut Vec<Stmt>) {
    // The statement ranges `[begin, end]` of the sections that may go, and the names each one holds.
    let mut groups: Vec<(usize, usize, bool, HashSet<String>)> = Vec::new();
    let mut open: Option<usize> = None;
    for (i, stmt) in stmts.iter().enumerate() {
        match &stmt.item {
            Item::Section(SectionItem::Begin(decl)) => {
                let may_go = !matches!(decl.kind, Kind::Force | Kind::Overwrite);
                groups.push((i, i, may_go, HashSet::new()));
                open = Some(groups.len() - 1);
            }
            Item::Section(SectionItem::End) => {
                if let Some(g) = open.take() {
                    groups[g].1 = i;
                }
            }
            Item::Label(name) | Item::Assign(name, _) => {
                if let Some(g) = open {
                    groups[g].3.insert(name.clone());
                }
            }
            _ => {}
        }
    }
    let mentions = |range: std::ops::Range<usize>| -> HashSet<String> {
        let mut out = HashSet::new();
        for stmt in &stmts[range] {
            for e in exprs(&stmt.item) {
                let mut names = Vec::new();
                e.names(&mut names);
                for n in names {
                    out.extend(n.split('\u{2}').map(|c| plain(c).to_string()));
                }
            }
        }
        out
    };
    let mut kept = vec![false; groups.len()];
    let mut wanted: HashSet<String> = HashSet::new();
    let mut inside = vec![false; stmts.len()];
    for g in &groups {
        for flag in &mut inside[g.0..=g.1] {
            *flag = true;
        }
    }
    // Everything outside a section is a root.
    let mut start = 0;
    for (i, flag) in inside.iter().enumerate() {
        if *flag {
            wanted.extend(mentions(start..i));
            start = i + 1;
        }
    }
    wanted.extend(mentions(start..stmts.len()));
    loop {
        let mut grew = false;
        for (k, g) in groups.iter().enumerate() {
            if kept[k] || (g.2 && g.3.is_disjoint(&wanted)) {
                continue;
            }
            kept[k] = true;
            grew = true;
            wanted.extend(mentions(g.0..g.1 + 1));
        }
        if !grew {
            break;
        }
    }
    let mut drop = vec![false; stmts.len()];
    for (k, g) in groups.iter().enumerate() {
        if !kept[k] {
            for flag in &mut drop[g.0..=g.1] {
                *flag = true;
            }
        }
    }
    let mut index = 0;
    stmts.retain(|_| {
        index += 1;
        !drop[index - 1]
    });
}

/// Record `Name + n` (or `n + Name`) in `reach`.
fn offsets<'e>(e: &'e Expr, reach: &mut HashMap<&'e str, i64>) {
    use crate::expr::BinOp;
    match e {
        Expr::Binary(BinOp::Add, a, b) => {
            match (&**a, &**b) {
                (Expr::Name(n), Expr::Num { value, .. })
                | (Expr::Num { value, .. }, Expr::Name(n)) => {
                    let far = reach.entry(n.as_str()).or_insert(0);
                    *far = (*far).max(*value);
                }
                _ => {}
            }
            offsets(a, reach);
            offsets(b, reach);
        }
        Expr::Binary(_, a, b) => {
            offsets(a, reach);
            offsets(b, reach);
        }
        Expr::Unary(_, a) => offsets(a, reach),
        Expr::Func(_, args) => args.iter().for_each(|a| offsets(a, reach)),
        _ => {}
    }
}

/// What to say about names that nothing uses: `(statement index, code, message)`. With `all` off,
/// only the `@local` labels are looked at, which are never an entry point from outside; with it on,
/// every label but the first of a segment, and the write-only variables.
pub(crate) fn check(
    stmts: &[Stmt],
    all: bool,
    addresses: &HashMap<String, i64>,
) -> Vec<(usize, &'static str, String)> {
    let mut mentions: HashMap<&str, Vec<Use>> = HashMap::new();
    // How far past a label something is read: `lda Dyn + 2` reads the byte two on, which belongs to
    // the label that starts there (`Name` -> the largest such offset).
    let mut reach: HashMap<&str, i64> = HashMap::new();
    let mut exported: HashSet<&str> = HashSet::new();
    for stmt in stmts {
        if let Item::Link {
            kind: LinkKind::Export | LinkKind::Global,
            names,
        } = &stmt.item
        {
            exported.extend(names.iter().map(|(n, _)| n.as_str()));
        }
        // A bare store: `sta Name`, `sta Name,x`.
        let store = match &stmt.item {
            Item::Instr(i)
                if matches!(
                    i.mnemonic,
                    Mnemonic::STA | Mnemonic::STZ | Mnemonic::STX | Mnemonic::STY
                ) =>
            {
                match &i.operand {
                    Operand::Plain {
                        expr: Expr::Name(n),
                        ..
                    } => Some(n.as_str()),
                    _ => None,
                }
            }
            _ => None,
        };
        let stores = matches!(&stmt.item, Item::Instr(i) if matches!(
            i.mnemonic,
            Mnemonic::STA | Mnemonic::STZ | Mnemonic::STX | Mnemonic::STY
        ));
        for e in exprs(&stmt.item) {
            if !stores {
                offsets(e, &mut reach);
            }
            let mut names = Vec::new();
            e.names(&mut names);
            for n in names {
                let how = if store == Some(n) {
                    Use::Write
                } else {
                    Use::Other
                };
                for candidate in n.split('\u{2}') {
                    mentions.entry(plain(candidate)).or_default().push(how);
                }
            }
        }
    }
    // The first label of each segment, or of the file, is where the code is entered from outside.
    let mut entries = HashSet::new();
    let mut fresh = true;
    for (i, stmt) in stmts.iter().enumerate() {
        match &stmt.item {
            Item::Segment(_) => fresh = true,
            Item::Label(_) if fresh => {
                entries.insert(i);
                fresh = false;
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (i, stmt) in stmts.iter().enumerate() {
        let Item::Label(name) = &stmt.item else {
            continue;
        };
        let local = name.contains('@');
        if (!local && !all) || entries.contains(&i) || exported.contains(name.as_str()) {
            continue;
        }
        // The same text read again (a macro body, a repeat) is said once.
        if !seen.insert((stmt.loc.file, stmt.loc.range)) {
            continue;
        }
        let shown = match name.rsplit_once('@') {
            Some((_, bare)) => format!("@{bare}"),
            None => name.clone(),
        };
        // A variable that is read as `Earlier + n`, with `n` reaching it, is used.
        if let Some(&at) = addresses.get(name.as_str())
            && reach.iter().any(|(other, far)| {
                addresses
                    .get(*other)
                    .is_some_and(|&a| a < at && at <= a + far)
            })
        {
            continue;
        }
        match mentions.get(name.as_str()) {
            None => out.push((i, "W0043", format!("`{shown}` is never used"))),
            Some(uses) if all && uses.iter().all(|u| *u == Use::Write) => out.push((
                i,
                "W0044",
                format!("`{shown}` is written to but never read"),
            )),
            _ => {}
        }
    }
    out
}
