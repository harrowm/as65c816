//! Which width, 8 or 16 bits, the accumulator (M) and the index registers (X) have at each
//! instruction, worked out for the whole program before it is laid out.
//!
//! The program is cut into basic blocks: runs of statements that are entered only at the top and
//! left only at the bottom. A block starts at a label, and after any branch, jump, call or
//! return. Each block has an *entry* state and an *exit* state; a block's entry is the join of
//! the exit states of all its predecessors (the block above when it falls through, every branch,
//! jump or call that names its label, the program start), and a block's exit is its entry
//! changed by the `rep`, `sep`, `.a8`... in it. The states are found by going round the blocks
//! until nothing changes, so loops work, and a routine's exit widths flow back to its callers.
//!
//! Where the predecessors disagree, or a width cannot be known at all (after `xce`, a `plp`
//! with nothing saved by `php`, a routine nothing in the program calls), nothing is guessed:
//! an instruction whose size depends on that width is an error that says why. A `.a8`, `.a16`,
//! `.i8` or `.i16` at the top of a block is a statement of what arrives there: it settles an
//! unknown or disagreeing entry, and every predecessor that arrives with the other width is an
//! error.

use std::collections::HashMap;

use m65c816_isa::opcodes::Mnemonic;

use crate::expr::{BinOp, Env, Expr};
use crate::lower::{Instr, Item, Operand, Stmt, WidthChange};

/// The width of one register at some point.
#[derive(Clone, Debug, PartialEq)]
enum Flag {
    /// No path has got here (yet).
    Unseen,
    /// 8 bits (`true`) or 16.
    Is(bool),
    /// Two paths arrive with different widths: what each is.
    Conflict(String, String),
    /// Cannot be known, and why.
    Unknown(String),
}

const EXTERNAL: &str = "nothing in this program branches or calls here";
const AFTER_XCE: &str = "`xce` changes the processor mode";
const BAD_PLP: &str = "`plp` restores flags that no `php` in this routine saved";
const BAD_REP: &str = "this `rep` or `sep` has an operand that is not a constant";

impl Flag {
    fn width(&self) -> Option<bool> {
        match self {
            Flag::Is(w) => Some(*w),
            _ => None,
        }
    }
}

/// M and X, and the widths that `php` has saved.
#[derive(Clone, Debug, PartialEq)]
struct State {
    reached: bool,
    m: Flag,
    x: Flag,
    /// `None` once it cannot be followed.
    stack: Option<Vec<(Flag, Flag)>>,
    /// Is the processor in emulation mode (`true`), or native mode? Known from the program start
    /// and from `sec`/`clc` followed by `xce`.
    emulation: Option<bool>,
}

impl State {
    fn unseen() -> State {
        State {
            reached: false,
            m: Flag::Unseen,
            x: Flag::Unseen,
            stack: Some(Vec::new()),
            emulation: None,
        }
    }

    fn new(m: Flag, x: Flag) -> State {
        State {
            reached: true,
            m,
            x,
            stack: Some(Vec::new()),
            emulation: None,
        }
    }
}

/// How a block ends.
#[derive(Clone, Copy, PartialEq, Debug)]
enum End {
    /// Runs into the next block.
    Fall,
    /// A conditional branch: to the target, or on to the next block.
    Branch,
    /// `bra`, `brl`, `jmp`, `jml`.
    Jump,
    /// `jsr`, `jsl`: the target, and then the next block, with what the routine leaves.
    Call,
    /// `rts`, `rtl`, `rti`.
    Return,
}

struct Block {
    start: usize,
    end: usize,
    kind: End,
    /// The block a branch, jump or call goes to, when it is a label of this program.
    target: Option<usize>,
    /// What the `.a8`, `.a16`, `.i8`, `.i16` at the top say.
    declared: (Option<bool>, Option<bool>),
    /// The first label, for messages.
    label: Option<String>,
}

/// How deep a stack is, in bytes, for comparing two ways into a place.
trait Depth {
    fn depth(&self) -> i32;
}

/// How control gets to a block.
#[derive(Clone, Copy, Debug)]
enum Pred {
    Start,
    /// A label that nothing goes to: it is entered from outside.
    External,
    /// Code with no label after a jump or return: nothing can reach it, so it is taken to
    /// continue with whatever the code above left, as assemblers do.
    Stale(usize),
    /// Runs on from block `p` (or a conditional branch of it is not taken).
    Fall(usize),
    /// Block `p` ends with a branch or jump to it.
    Branch(usize),
    /// Block `p` ends with a call of it.
    Call(usize),
    /// Block `p` ends with a call, and this is where the routine returns to.
    Return(usize),
}

/// What the analysis found.
pub(crate) struct Widths {
    /// For each statement: (M is 8 bits, X is 8 bits) where it begins. A width that is not known
    /// is given as 8 bits; an error has been reported for it, if anything depended on it.
    pub before: Vec<(bool, bool)>,
    /// Errors: the statement and what is wrong.
    pub errors: Vec<(usize, String)>,
    /// Things that are probably wrong but are not an error: the statement and what.
    pub warnings: Vec<(usize, &'static str, String)>,
    /// 8-bit registers asked for where `.require wide` forbids them: the statement and what.
    pub forbidden: Vec<(usize, String)>,
}

/// Does this instruction's size depend on M (`Some(true)`) or X (`Some(false)`) when it takes an
/// immediate operand?
fn size_register(mnemonic: Mnemonic) -> Option<bool> {
    use Mnemonic::*;
    match mnemonic {
        ADC | AND | BIT | CMP | EOR | LDA | ORA | SBC => Some(true),
        CPX | CPY | LDX | LDY => Some(false),
        _ => None,
    }
}

fn end_of(mnemonic: Mnemonic) -> End {
    use Mnemonic::*;
    match mnemonic {
        BEQ | BNE | BCC | BCS | BMI | BPL | BVC | BVS => End::Branch,
        BRA | BRL | JMP | JML => End::Jump,
        JSR | JSL => End::Call,
        RTS | RTL | RTI => End::Return,
        _ => End::Fall,
    }
}

fn bits(eight: bool) -> &'static str {
    if eight { "8" } else { "16" }
}

struct Analysis<'a> {
    stmts: &'a [Stmt],
    symbols: &'a HashMap<String, i64>,
    blocks: Vec<Block>,
    preds: Vec<Vec<Pred>>,
    /// For each routine called: the blocks that return from it.
    returns: HashMap<usize, Vec<usize>>,
    /// Routines with no `rts` that end in a jump this program cannot follow (`jmp (Table,x)`):
    /// they do return, but not where the analysis can see.
    opaque: std::collections::HashSet<usize>,
    /// For each statement: is the CPU a 65816? (A 6502 or 65C02 has no widths.)
    is816: Vec<bool>,
    /// For each statement: is `.require wide` in force?
    wide_at: Vec<bool>,
}

/// Work out the widths at every statement of a 65816 program.
///
/// With `strict` off the widths just follow `rep`, `sep` and the directives in source order (as
/// ca65 does) and nothing is an error.
pub(crate) fn analyse(
    stmts: &[Stmt],
    symbols: &HashMap<String, i64>,
    strict: bool,
    cpu: m65c816_isa::level::CpuLevel,
    wide: bool,
) -> Widths {
    let mut analysis = Analysis {
        stmts,
        symbols,
        blocks: Vec::new(),
        preds: Vec::new(),
        returns: HashMap::new(),
        opaque: std::collections::HashSet::new(),
        is816: Vec::new(),
        wide_at: Vec::new(),
    };
    if stmts.is_empty() {
        return Widths {
            before: Vec::new(),
            errors: Vec::new(),
            warnings: Vec::new(),
            forbidden: Vec::new(),
        };
    }
    let mut current = cpu == m65c816_isa::level::CpuLevel::W65C816;
    analysis.is816 = stmts
        .iter()
        .map(|s| {
            if let Item::Cpu(level) = &s.item {
                current = *level == m65c816_isa::level::CpuLevel::W65C816;
            }
            current
        })
        .collect();
    let mut required = wide;
    analysis.wide_at = stmts
        .iter()
        .map(|s| {
            if let Item::Require(on) = &s.item {
                required = *on;
            }
            required
        })
        .collect();
    let mut found = if strict {
        analysis.split();
        analysis.link();
        analysis.solve()
    } else {
        analysis.linear()
    };
    found.forbidden = analysis.forbidden();
    found
}

impl Analysis<'_> {
    fn instr(&self, index: usize) -> Option<&Instr> {
        match &self.stmts[index].item {
            Item::Instr(i) => Some(i),
            _ => None,
        }
    }

    /// Where `.require wide` is in force and 8-bit registers are asked for: a `sep` of M or X,
    /// `.a8`, `.i8`.
    fn forbidden(&self) -> Vec<(usize, String)> {
        let mut found = Vec::new();
        for (i, stmt) in self.stmts.iter().enumerate() {
            if !self.wide_at[i] || !self.is816[i] {
                continue;
            }
            let what = match &stmt.item {
                Item::Width(WidthChange::A8) => Some("`.a8`"),
                Item::Width(WidthChange::I8) => Some("`.i8`"),
                Item::Instr(instr) if instr.mnemonic == Mnemonic::SEP => {
                    match self.constant(instr) {
                        Some(bits) if bits & 0x30 != 0 => Some("`sep` of M or X"),
                        Some(_) => None,
                        None => Some("`sep` with an operand that is not a constant"),
                    }
                }
                _ => None,
            };
            if let Some(what) = what {
                found.push((
                    i,
                    format!(
                        "{what} asks for 8-bit registers, but 16-bit ones are required here (`.require wide`, `--wide` or `width = 16`); open an exception with `.require any` ... `.require wide`"
                    ),
                ));
            }
        }
        found
    }

    /// The widths following the statements in order.
    fn linear(&self) -> Widths {
        let mut state = State::new(Flag::Is(true), Flag::Is(true));
        let mut before = Vec::with_capacity(self.stmts.len());
        for i in 0..self.stmts.len() {
            before.push((
                !self.is816[i] || state.m.width().unwrap_or(true),
                !self.is816[i] || state.x.width().unwrap_or(true),
            ));
            // Only what `rep`, `sep` and the directives say counts.
            if !matches!(
                self.instr(i).map(|i| i.mnemonic),
                Some(Mnemonic::PHP | Mnemonic::PLP | Mnemonic::XCE)
            ) {
                self.step(i, 0, &mut state);
            }
        }
        Widths {
            before,
            errors: Vec::new(),
            warnings: Vec::new(),
            forbidden: Vec::new(),
        }
    }

    /// Cut the statements into blocks.
    fn split(&mut self) {
        let mut labels: HashMap<&str, usize> = HashMap::new();
        let mut starts = vec![0usize];
        for (i, stmt) in self.stmts.iter().enumerate() {
            match &stmt.item {
                Item::Label(_) if i > 0 => starts.push(i),
                Item::Instr(instr) if end_of(instr.mnemonic) != End::Fall => starts.push(i + 1),
                _ => {}
            }
        }
        starts.retain(|&s| s < self.stmts.len());
        starts.sort_unstable();
        starts.dedup();
        for (b, &start) in starts.iter().enumerate() {
            let end = starts.get(b + 1).copied().unwrap_or(self.stmts.len());
            let mut declared = (None, None);
            let mut label = None;
            for stmt in &self.stmts[start..end] {
                match &stmt.item {
                    Item::Label(name) => {
                        label.get_or_insert_with(|| name.clone());
                        labels.entry(name).or_insert(b);
                    }
                    _ => break,
                }
            }
            // `.a8`... written just before a label say what arrives at it, as they would at the
            // top of the block with no label.
            if start > 0 && matches!(self.stmts[start].item, Item::Label(_)) {
                let mut first = start;
                while first > 0 && matches!(self.stmts[first - 1].item, Item::Width(_)) {
                    first -= 1;
                }
                for stmt in &self.stmts[first..start] {
                    match &stmt.item {
                        Item::Width(WidthChange::A8) => declared.0 = Some(true),
                        Item::Width(WidthChange::A16) => declared.0 = Some(false),
                        Item::Width(WidthChange::I8) => declared.1 = Some(true),
                        Item::Width(WidthChange::I16) => declared.1 = Some(false),
                        _ => {}
                    }
                }
            }
            for stmt in &self.stmts[start..end] {
                match &stmt.item {
                    Item::Label(_) => {}
                    Item::Width(WidthChange::A8) => declared.0 = Some(true),
                    Item::Width(WidthChange::A16) => declared.0 = Some(false),
                    Item::Width(WidthChange::I8) => declared.1 = Some(true),
                    Item::Width(WidthChange::I16) => declared.1 = Some(false),
                    _ => break,
                }
            }
            let kind = (end > start)
                .then(|| self.instr(end - 1))
                .flatten()
                .map_or(End::Fall, |i| end_of(i.mnemonic));
            self.blocks.push(Block {
                start,
                end,
                kind,
                target: None,
                declared,
                label,
            });
        }
        for b in 0..self.blocks.len() {
            let block = &self.blocks[b];
            let target = (block.kind != End::Fall && block.kind != End::Return)
                .then(|| self.instr(block.end - 1))
                .flatten()
                .and_then(|i| match &i.operand {
                    Operand::Plain {
                        expr: Expr::Name(name),
                        index: None,
                        ..
                    } => name
                        .split('\u{2}')
                        .find_map(|candidate| labels.get(candidate).copied()),
                    _ => None,
                });
            self.blocks[b].target = target;
        }
    }

    /// Find the ways into each block.
    fn link(&mut self) {
        let n = self.blocks.len();
        self.preds = vec![Vec::new(); n];
        for p in 0..n {
            let (kind, target) = (self.blocks[p].kind, self.blocks[p].target);
            let next = (p + 1 < n).then_some(p + 1);
            match kind {
                End::Fall => self.preds_add(next, Pred::Fall(p)),
                End::Branch => {
                    self.preds_add(next, Pred::Fall(p));
                    self.preds_add(target, Pred::Branch(p));
                }
                End::Jump => {
                    self.preds_add(target, Pred::Branch(p));
                    // `pea Back-1` then `jmp (Vec)`: a call by hand; the routine returns to `Back`.
                    if target.is_none()
                        && let Some(back) = self.pushed_return(p)
                    {
                        self.preds_add(Some(back), Pred::Return(p));
                    }
                }
                End::Call => {
                    self.preds_add(target, Pred::Call(p));
                    self.preds_add(next, Pred::Return(p));
                }
                End::Return => {}
            }
        }
        self.preds[0].insert(0, Pred::Start);
        // Code that nothing leads to (after a `jmp` or `rts`, with no label) carries on from the
        // code above, and is called stale here. What falls into a label from stale code is not a
        // way in, so a label after stale code is entered from outside.
        let mut stale = vec![false; n];
        for b in 1..n {
            if stale[b - 1] {
                self.preds[b].retain(|p| !matches!(p, Pred::Fall(q) if *q == b - 1));
            }
            if self.preds[b].is_empty() {
                // A label with no code after it, that nothing goes to (an end marker for
                // `cycles()`, say), is not a way in either.
                let bare = self.stmts[self.blocks[b].start..self.blocks[b].end]
                    .iter()
                    .all(|st| !matches!(st.item, Item::Instr(_)));
                if self.blocks[b].label.is_none() || bare {
                    self.preds[b].push(Pred::Stale(b - 1));
                    stale[b] = true;
                } else {
                    self.preds[b].push(Pred::External);
                }
            }
        }
        // Which blocks return from each routine that is called: those reached from its first block
        // without going into another routine.
        let routines: Vec<usize> = self
            .blocks
            .iter()
            .filter(|b| b.kind == End::Call)
            .filter_map(|b| b.target)
            .collect();
        for routine in routines {
            if self.returns.contains_key(&routine) {
                continue;
            }
            let mut seen = vec![false; n];
            let mut stack = vec![routine];
            let mut returns = Vec::new();
            let mut unfollowed = false;
            while let Some(b) = stack.pop() {
                if std::mem::replace(&mut seen[b], true) {
                    continue;
                }
                let block = &self.blocks[b];
                if block.kind == End::Return {
                    returns.push(b);
                }
                if block.kind == End::Jump
                    && block.target.is_none()
                    && self.pushed_return(b).is_none()
                {
                    unfollowed = true;
                }
                if matches!(block.kind, End::Fall | End::Branch | End::Call) && b + 1 < n {
                    stack.push(b + 1);
                }
                if matches!(block.kind, End::Branch | End::Jump)
                    && let Some(t) = block.target
                {
                    stack.push(t);
                }
            }
            returns.sort_unstable();
            if returns.is_empty() && unfollowed {
                self.opaque.insert(routine);
            }
            self.returns.insert(routine, returns);
        }
    }

    /// The block a hand-made call returns to: the label `L` of a `pea L-1` in block `p`, when the
    /// block ends in a jump (the called routine's `rts` comes back to `L`).
    fn pushed_return(&self, p: usize) -> Option<usize> {
        let block = &self.blocks[p];
        let operand = (block.start..block.end.saturating_sub(1))
            .rev()
            .filter_map(|i| self.instr(i))
            .find(|i| i.mnemonic == Mnemonic::PEA)
            .map(|i| &i.operand)?;
        let Operand::Plain {
            expr: Expr::Binary(BinOp::Sub, name, one),
            ..
        } = operand
        else {
            return None;
        };
        let (Expr::Name(name), Expr::Num { value: 1, .. }) = (&**name, &**one) else {
            return None;
        };
        name.split('\u{2}').find_map(|candidate| {
            self.blocks.iter().position(|b| {
                self.stmts[b.start..b.end]
                    .iter()
                    .take_while(|s| matches!(s.item, Item::Label(_)))
                    .any(|s| matches!(&s.item, Item::Label(l) if l == candidate))
            })
        })
    }

    fn preds_add(&mut self, to: Option<usize>, pred: Pred) {
        if let Some(to) = to {
            self.preds[to].push(pred);
        }
    }

    /// What a branch, jump or call says about where it goes, for messages.
    fn describe(&self, pred: Pred) -> String {
        let of = |p: usize| {
            self.instr(self.blocks[p].end - 1).map(|i| {
                let target = match &i.operand {
                    Operand::Plain {
                        expr: Expr::Name(name),
                        ..
                    } => format!(" {}", name.rsplit('\u{2}').next().unwrap_or(name)),
                    _ => String::new(),
                };
                format!("`{}{target}`", format!("{:?}", i.mnemonic).to_lowercase())
            })
        };
        match pred {
            Pred::Start => "the start of the program".into(),
            Pred::External => "an entry from outside".into(),
            Pred::Stale(_) => "the code above".into(),
            Pred::Fall(p) => match self.blocks[p].kind {
                End::Branch => {
                    of(p).map_or("the code above".into(), |s| format!("falling through {s}"))
                }
                _ => "falling in from the code above".into(),
            },
            Pred::Branch(p) | Pred::Call(p) => of(p).unwrap_or_else(|| "a branch".into()),
            Pred::Return(p) => format!(
                "the return from {}",
                of(p).unwrap_or_else(|| "a call".into())
            ),
        }
    }

    /// Why a width is unknown when it came from code that nothing branches or calls: say which
    /// routine that is, not just that the way in is missing.
    fn orphan_reason(&self, pred: Pred, why: &str) -> String {
        let from = match pred {
            Pred::Fall(p) | Pred::Branch(p) | Pred::Call(p) | Pred::Stale(p) | Pred::Return(p) => p,
            Pred::Start | Pred::External => return EXTERNAL.into(),
        };
        let routine = (0..self.blocks[from].end)
            .rev()
            .find_map(|i| match &self.stmts[i].item {
                Item::Label(l) => Some(l.rsplit('\u{2}').next().unwrap_or(l).to_string()),
                _ => None,
            });
        match routine {
            Some(r) => format!(
                "it is reached by {why}, in `{r}`, which nothing in this program branches or calls"
            ),
            None => format!(
                "it is reached by {why}, in code that nothing in this program branches or calls"
            ),
        }
    }

    /// The state arriving by one way into a block.
    fn arriving(&self, pred: Pred, exits: &[State], wide_here: bool) -> State {
        let routine_return = |p: usize| -> State {
            let Some(target) = self.blocks[p].target else {
                // A routine this program does not hold: assume it leaves the widths as they were.
                return exits[p].clone();
            };
            let from: Vec<(State, String)> = self.returns[&target]
                .iter()
                .filter(|&&r| exits[r].reached)
                .map(|&r| (exits[r].clone(), "a return of the routine".to_string()))
                .collect();
            let mut state = join(&from);
            if from.is_empty() && self.opaque.contains(&target) {
                let why = format!(
                    "the routine `{}` ends in a jump this program cannot follow",
                    self.blocks[target]
                        .label
                        .as_deref()
                        .unwrap_or("called here")
                );
                state = State::new(Flag::Unknown(why.clone()), Flag::Unknown(why));
            }
            state.stack = exits[p].stack.clone();
            state
        };
        match pred {
            Pred::Start => State {
                emulation: Some(true),
                ..State::new(Flag::Is(true), Flag::Is(true))
            },
            Pred::External if wide_here => State::new(Flag::Is(false), Flag::Is(false)),
            Pred::External => State::new(
                Flag::Unknown(EXTERNAL.into()),
                Flag::Unknown(EXTERNAL.into()),
            ),
            Pred::Fall(p) | Pred::Branch(p) | Pred::Stale(p) => exits[p].clone(),
            Pred::Call(p) => {
                let mut state = exits[p].clone();
                state.stack = Some(Vec::new());
                state
            }
            Pred::Return(p) => {
                if exits[p].reached {
                    routine_return(p)
                } else {
                    State::unseen()
                }
            }
        }
    }

    fn entry_of(&self, b: usize, exits: &[State]) -> State {
        let from: Vec<(State, String)> = self.preds[b]
            .iter()
            .map(|&p| {
                let mut state = self.arriving(p, exits, self.wide_at[self.blocks[b].start]);
                if !matches!(p, Pred::External) {
                    let why = self.describe(p);
                    for flag in [&mut state.m, &mut state.x] {
                        if matches!(flag, Flag::Unknown(r) if r == EXTERNAL) {
                            *flag = Flag::Unknown(self.orphan_reason(p, &why));
                        }
                    }
                }
                (state, self.describe(p))
            })
            .filter(|(s, _)| s.reached)
            .collect();
        let mut state = join(&from);
        let (m, x) = self.blocks[b].declared;
        if state.reached {
            if let Some(m) = m {
                state.m = Flag::Is(m);
            }
            if let Some(x) = x {
                state.x = Flag::Is(x);
            }
        }
        state
    }

    /// The constant that a `rep` or `sep` takes.
    fn constant(&self, instr: &Instr) -> Option<i64> {
        let Operand::Immediate(expr) = &instr.operand else {
            return None;
        };
        let env = Env {
            symbols: self.symbols,
            pc: 0,
            lenient: true,
            funcs: None,
        };
        let mut unresolved = false;
        expr.eval(&env, &mut unresolved)
            .ok()
            .filter(|_| !unresolved)
    }

    /// Carry the state over one statement.
    fn step(&self, index: usize, first: usize, state: &mut State) {
        match &self.stmts[index].item {
            // A test starts on a fresh CPU, whatever the code above left: 8 bits, or 16 if `wide`.
            Item::TestStart(_, wide) => {
                let wide = *wide || self.wide_at[index];
                state.m = Flag::Is(!wide);
                state.x = Flag::Is(!wide);
            }
            Item::Width(change) => match change {
                WidthChange::A8 => state.m = Flag::Is(true),
                WidthChange::A16 => state.m = Flag::Is(false),
                WidthChange::I8 => state.x = Flag::Is(true),
                WidthChange::I16 => state.x = Flag::Is(false),
            },
            Item::Instr(instr) => match instr.mnemonic {
                Mnemonic::REP | Mnemonic::SEP => {
                    let eight = instr.mnemonic == Mnemonic::SEP;
                    match self.constant(instr) {
                        Some(bits) => {
                            if bits & 0x20 != 0 {
                                state.m = Flag::Is(eight);
                            }
                            if bits & 0x10 != 0 {
                                state.x = Flag::Is(eight);
                            }
                        }
                        None => {
                            state.m = Flag::Unknown(BAD_REP.into());
                            state.x = Flag::Unknown(BAD_REP.into());
                        }
                    }
                }
                Mnemonic::PHP => {
                    let saved = (state.m.clone(), state.x.clone());
                    state.stack = state.stack.take().filter(|s| s.len() < 16).map(|mut s| {
                        s.push(saved);
                        s
                    });
                }
                Mnemonic::PLP => match state.stack.as_mut().and_then(Vec::pop) {
                    Some((m, x)) => (state.m, state.x) = (m, x),
                    // In emulation mode, `plp` cannot change them from 8 bits.
                    None if state.emulation == Some(true) => {
                        state.m = Flag::Is(true);
                        state.x = Flag::Is(true);
                    }
                    None => {
                        state.m = Flag::Unknown(BAD_PLP.into());
                        state.x = Flag::Unknown(BAD_PLP.into());
                    }
                },
                Mnemonic::XCE => {
                    // The carry says which mode it goes to, when the instruction before sets it.
                    let before = (index > first)
                        .then(|| self.instr(index - 1))
                        .flatten()
                        .map(|i| i.mnemonic);
                    let to_emulation = match before {
                        Some(Mnemonic::SEC) => Some(true),
                        Some(Mnemonic::CLC) => Some(false),
                        _ => None,
                    };
                    // Emulation mode holds both registers at 8 bits. Going native keeps the
                    // widths (they were 8 bits already if it was emulation, and a 16-bit width
                    // can only have been native), so only a `sec` or an `xce` from nowhere
                    // known changes anything.
                    let native_keeps = to_emulation == Some(false);
                    if to_emulation == Some(true) || (native_keeps && state.emulation == Some(true))
                    {
                        state.m = Flag::Is(true);
                        state.x = Flag::Is(true);
                    } else if !native_keeps {
                        state.m = Flag::Unknown(AFTER_XCE.into());
                        state.x = Flag::Unknown(AFTER_XCE.into());
                    }
                    state.emulation = to_emulation;
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn exit_of(&self, b: usize, entry: &State) -> State {
        if !entry.reached {
            return State::unseen();
        }
        let mut state = entry.clone();
        for i in self.blocks[b].start..self.blocks[b].end {
            self.step(i, self.blocks[b].start, &mut state);
        }
        state
    }

    fn solve(&self) -> Widths {
        let n = self.blocks.len();
        let mut entries = vec![State::unseen(); n];
        let mut exits = vec![State::unseen(); n];
        for _ in 0..(8 * n + 16) {
            let mut changed = false;
            for b in 0..n {
                let entry = self.entry_of(b, &exits);
                let exit = self.exit_of(b, &entry);
                changed |= entry != entries[b] || exit != exits[b];
                entries[b] = entry;
                exits[b] = exit;
            }
            if !changed {
                break;
            }
        }

        let mut result = Widths {
            before: vec![(true, true); self.stmts.len()],
            errors: Vec::new(),
            warnings: Vec::new(),
            forbidden: Vec::new(),
        };
        for b in 0..n {
            let mut state = entries[b].clone();
            if !state.reached {
                continue;
            }
            for i in self.blocks[b].start..self.blocks[b].end {
                result.before[i] = (
                    !self.is816[i] || state.m.width().unwrap_or(true),
                    !self.is816[i] || state.x.width().unwrap_or(true),
                );
                if self.is816[i]
                    && let Some(instr) = self.instr(i)
                    && matches!(instr.operand, Operand::Immediate(_))
                    && instr.suffix.is_none()
                    && let Some(is_m) = size_register(instr.mnemonic)
                {
                    let flag = if is_m { &state.m } else { &state.x };
                    if let Some(message) = problem(flag, is_m) {
                        result.errors.push((i, message));
                    }
                }
                self.step(i, self.blocks[b].start, &mut state);
            }
            self.check_declared(b, &exits, &mut result.errors);
        }
        result.errors.sort_by_key(|(i, _)| *i);
        self.check_calls(&entries, &mut result.warnings);
        self.check_stack(&entries, &mut result.warnings);
        result.warnings.sort_by_key(|(i, _, _)| *i);
        result.warnings.dedup();
        result
    }

    /// Pushes and pulls through each routine: one that returns with something still pushed, or
    /// that reaches a place by ways with different numbers of pushes, is a bug waiting.
    fn check_stack(&self, entries: &[State], warnings: &mut Vec<(usize, &'static str, String)>) {
        // What each routine does to the stack, in bytes, for the code that calls it: found by
        // going round until they stop changing (a routine that calls itself starts as 0).
        let mut summaries: HashMap<usize, Option<i32>> = HashMap::new();
        for _ in 0..4 {
            let found = self.stack_pass(entries, &summaries, &mut Vec::new());
            if found == summaries {
                break;
            }
            summaries = found;
        }
        self.stack_pass(entries, &summaries, warnings);
    }

    /// One walk over every routine. The result is what each routine's returns agree the stack
    /// changes by (`None`: they disagree, or it cannot be followed).
    fn stack_pass(
        &self,
        entries: &[State],
        summaries: &HashMap<usize, Option<i32>>,
        warnings: &mut Vec<(usize, &'static str, String)>,
    ) -> HashMap<usize, Option<i32>> {
        use Mnemonic::*;
        let mut found: HashMap<usize, Option<i32>> = HashMap::new();
        /// One push: what pushed it, how many bytes, and whether the `lda` before it was an
        /// immediate (the shape of the `pha` `pha` `rts` jump).
        #[derive(Clone, PartialEq)]
        struct Push {
            by: Mnemonic,
            bytes: i32,
            immediate: bool,
        }
        /// What a routine has done to the stack since it began: what it pushed and has not
        /// pulled, and how many bytes it pulled that were there before it (the return address and
        /// parameters it takes away: legitimate, and `net` is then negative).
        #[derive(Clone, PartialEq)]
        struct Stk {
            pushes: Vec<Push>,
            below: i32,
        }
        impl Stk {
            fn net(&self) -> i32 {
                self.pushes.iter().map(|p| p.bytes).sum::<i32>() - self.below
            }
            fn pull(&mut self, mut bytes: i32) {
                while bytes > 0 {
                    match self.pushes.pop() {
                        Some(mut p) if p.bytes > bytes => {
                            // Part of a wider push is pulled: what is left stays.
                            p.bytes -= bytes;
                            self.pushes.push(p);
                            return;
                        }
                        Some(p) => bytes -= p.bytes,
                        None => {
                            self.below += bytes;
                            return;
                        }
                    }
                }
            }
        }
        impl Depth for Stk {
            fn depth(&self) -> i32 {
                self.net()
            }
        }
        let n = self.blocks.len();
        let mut entry_points: Vec<usize> = vec![0];
        for (b, block) in self.blocks.iter().enumerate() {
            if block.kind == End::Call
                && let Some(t) = block.target
            {
                entry_points.push(t);
            }
            if self.preds[b].iter().any(|p| matches!(p, Pred::External)) {
                entry_points.push(b);
            }
        }
        entry_points.sort_unstable();
        entry_points.dedup();
        for entry in entry_points {
            // The net of each way out of this routine; `None` for one that cannot be followed.
            let mut ways_out: Vec<Option<i32>> = Vec::new();
            // The stack at the top of each block (`None`: not reached yet; the inner `None`:
            // cannot be followed).
            let mut at: Vec<Option<Option<Stk>>> = vec![None; n];
            at[entry] = Some(Some(Stk {
                pushes: Vec::new(),
                below: 0,
            }));
            let mut work = vec![entry];
            while let Some(b) = work.pop() {
                if !entries[b].reached {
                    continue;
                }
                let Some(Some(mut stack)) = at[b].clone() else {
                    // Not followable: still follow the control flow, with nothing known. A return
                    // here is a way out whose effect on the stack is not known.
                    if (self.blocks[b].start..self.blocks[b].end).any(|i| {
                        self.instr(i)
                            .is_some_and(|x| matches!(x.mnemonic, RTS | RTL))
                    }) {
                        ways_out.push(None);
                    }
                    let _ = self.flow_on(b, &mut at, &mut work, None);
                    continue;
                };
                let mut known = true;
                let mut widths = entries[b].clone();
                for i in self.blocks[b].start..self.blocks[b].end {
                    let (m8, x8) = (widths.m == Flag::Is(true), widths.x == Flag::Is(true));
                    self.step(i, self.blocks[b].start, &mut widths);
                    let Some(instr) = self.instr(i) else { continue };
                    // (A width that is not known counts as 8 bits: the one-byte case.)
                    let wide = |eight: bool| if eight { 1 } else { 2 };
                    match instr.mnemonic {
                        PHA | PHX | PHY | PHP | PHD | PHB | PHK => {
                            let immediate = i > 0
                                && self.instr(i - 1).is_some_and(|p| {
                                    p.mnemonic == LDA && matches!(p.operand, Operand::Immediate(_))
                                });
                            let bytes = match instr.mnemonic {
                                PHA => wide(m8),
                                PHX | PHY => wide(x8),
                                PHD => 2,
                                _ => 1,
                            };
                            stack.pushes.push(Push {
                                by: instr.mnemonic,
                                bytes,
                                immediate,
                            });
                        }
                        PLA | PLX | PLY | PLP | PLD | PLB => stack.pull(match instr.mnemonic {
                            PLA => wide(m8),
                            PLX | PLY => wide(x8),
                            PLD => 2,
                            _ => 1,
                        }),
                        // Two bytes pushed: a `pea` that a pull undoes is balanced, and addresses
                        // pushed for a jump through `rts` are the "trick" below.
                        PEA | PEI | PER => stack.pushes.push(Push {
                            by: instr.mnemonic,
                            bytes: 2,
                            immediate: true,
                        }),
                        // A call: what the routine did to the stack (a routine that takes its
                        // arguments off pulls them from this one's pushes).
                        JSR | JSL
                            if i + 1 == self.blocks[b].end && self.blocks[b].target.is_some() =>
                        {
                            match summaries.get(&self.blocks[b].target.unwrap_or(0)) {
                                Some(None) => known = false,
                                Some(Some(net)) if *net < 0 => stack.pull(-net),
                                _ => {}
                            }
                        }
                        // The stack pointer is set by hand: nothing more can be said.
                        TXS | TCS => known = false,
                        RTS | RTL | RTI if !known => ways_out.push(None),
                        RTS | RTL | RTI if known => {
                            let trick = instr.mnemonic != RTI
                                && !stack.pushes.is_empty()
                                && stack
                                    .pushes
                                    .iter()
                                    .all(|p| matches!(p.by, PHA | PEA | PEI | PER) && p.immediate);
                            if instr.mnemonic != RTI && !trick {
                                ways_out.push(Some(stack.net()));
                            }
                            if stack.net() > 0 && !trick {
                                let what: Vec<String> = stack
                                    .pushes
                                    .iter()
                                    .map(|p| format!("`{}`", format!("{:?}", p.by).to_lowercase()))
                                    .collect();
                                warnings.push((
                                    i,
                                    "W0042",
                                    format!(
                                        "this return leaves {} on the stack ({}): a push with no pull on this path",
                                        stack.net(),
                                        what.join(", ")
                                    ),
                                ));
                            }
                        }
                        _ => {}
                    }
                    if !known {
                        break;
                    }
                }
                let out = known.then_some(stack);
                // A way in with a different depth than another.
                for c in self.flow_on(b, &mut at, &mut work, out) {
                    warnings.push((
                        self.blocks[c].start,
                        "W0042",
                        "this place is reached with different numbers of pushes outstanding on different paths".to_string(),
                    ));
                }
            }
            let agreed = match ways_out.first() {
                Some(Some(first)) if ways_out.iter().all(|w| *w == Some(*first)) => Some(*first),
                Some(_) => None,
                None => Some(0),
            };
            found.insert(entry, agreed);
        }
        found
    }

    /// Hand the stack to the blocks that follow `b`.
    /// The blocks that are now reached with a different depth than another way in gave.
    fn flow_on<T: Clone + Depth>(
        &self,
        b: usize,
        at: &mut [Option<Option<T>>],
        work: &mut Vec<usize>,
        out: Option<T>,
    ) -> Vec<usize> {
        let mut conflicts = Vec::new();
        let block = &self.blocks[b];
        let n = self.blocks.len();
        let mut next = Vec::new();
        if matches!(block.kind, End::Fall | End::Branch | End::Call) && b + 1 < n {
            next.push(b + 1);
        }
        if matches!(block.kind, End::Branch | End::Jump)
            && let Some(t) = block.target
        {
            next.push(t);
        }
        for t in next {
            match &at[t] {
                None => {
                    at[t] = Some(out.clone());
                    work.push(t);
                }
                Some(old) => {
                    // A second way in: the same depth is fine; a different one cannot be followed.
                    let same = match (old, &out) {
                        (Some(a), Some(b)) => a.depth() == b.depth(),
                        (None, None) => true,
                        _ => false,
                    };
                    if !same && old.is_some() {
                        at[t] = Some(None);
                        work.push(t);
                        conflicts.push(t);
                    }
                }
            }
        }
        conflicts
    }

    /// A `jsr` of a routine that only ever returns with `rtl`, or a `jsl` of one that only returns
    /// with `rts`: the return address on the stack is the wrong size, and the program crashes.
    fn check_calls(&self, entries: &[State], warnings: &mut Vec<(usize, &'static str, String)>) {
        for (b, block) in self.blocks.iter().enumerate() {
            if block.kind != End::Call || !entries[b].reached {
                continue;
            }
            let (Some(target), Some(call)) = (block.target, self.instr(block.end - 1)) else {
                continue;
            };
            let kinds: Vec<Mnemonic> = self
                .returns
                .get(&target)
                .into_iter()
                .flatten()
                .filter_map(|&r| self.instr(self.blocks[r].end - 1).map(|i| i.mnemonic))
                .collect();
            if kinds.is_empty() {
                continue;
            }
            let name = self.blocks[target]
                .label
                .as_deref()
                .unwrap_or("the routine");
            let all = |m: Mnemonic| kinds.iter().all(|k| *k == m);
            let message = match call.mnemonic {
                Mnemonic::JSR if all(Mnemonic::RTL) => Some(format!(
                    "`jsr` calls `{name}`, which returns with `rtl`: a `jsr` pushes a 2-byte return address and `rtl` pulls 3 (use `jsl`)"
                )),
                Mnemonic::JSL if all(Mnemonic::RTS) => Some(format!(
                    "`jsl` calls `{name}`, which returns with `rts`: a `jsl` pushes a 3-byte return address and `rts` pulls 2 (use `jsr`)"
                )),
                _ => None,
            };
            if let Some(message) = message {
                warnings.push((block.end - 1, "W0041", message));
            }
        }
    }

    /// A `.a8`... at the top of a block says what arrives: every way in that is sure to be the
    /// other width is an error.
    fn check_declared(&self, b: usize, exits: &[State], errors: &mut Vec<(usize, String)>) {
        let (m, x) = self.blocks[b].declared;
        for &pred in &self.preds[b] {
            let at = match pred {
                Pred::Start | Pred::External | Pred::Stale(_) => continue,
                Pred::Fall(p) | Pred::Branch(p) | Pred::Call(p) | Pred::Return(p) => {
                    self.blocks[p].end - 1
                }
            };
            let arriving = self.arriving(pred, exits, false);
            if !arriving.reached {
                continue;
            }
            let name = self.blocks[b].label.as_deref().unwrap_or("here");
            for (declared, flag, register, short) in [
                (m, &arriving.m, "accumulator", 'a'),
                (x, &arriving.x, "index registers", 'i'),
            ] {
                if let (Some(declared), Some(arrives)) = (declared, flag.width())
                    && declared != arrives
                {
                    errors.push((
                        at,
                        format!(
                            "{} arrives at `{name}` with the {register} at {} bits, but `.{short}{}` there says {}",
                            self.describe(pred),
                            bits(arrives),
                            bits(declared),
                            bits(declared),
                        ),
                    ));
                }
            }
        }
    }
}

/// What is wrong with using this width to size an instruction, if anything.
fn problem(flag: &Flag, is_m: bool) -> Option<String> {
    let (register, say) = if is_m {
        ("accumulator (M)", "`.a8` or `.a16`")
    } else {
        ("index registers (X)", "`.i8` or `.i16`")
    };
    match flag {
        Flag::Is(_) | Flag::Unseen => None,
        Flag::Conflict(a, b) => Some(format!(
            "the width of the {register} is not the same on every path to this instruction: {a}, but {b}; say which it is with {say}"
        )),
        Flag::Unknown(why) => Some(format!(
            "the width of the {register} is not known here: {why}; say what it is with {say}, or with `rep`/`sep`"
        )),
    }
}

/// Join the states that arrive by several ways: what they agree on.
fn join(inputs: &[(State, String)]) -> State {
    if inputs.is_empty() {
        return State::unseen();
    }
    let flag = |pick: fn(&State) -> &Flag| -> Flag {
        let mut first: Option<(bool, &str)> = None;
        let mut clash: Option<(bool, &str)> = None;
        for (state, why) in inputs {
            match pick(state) {
                Flag::Unseen => {}
                Flag::Unknown(r) => return Flag::Unknown(r.clone()),
                Flag::Conflict(a, b) => return Flag::Conflict(a.clone(), b.clone()),
                Flag::Is(w) => match first {
                    None => first = Some((*w, why)),
                    Some((f, _)) if f != *w && clash.is_none() => clash = Some((*w, why)),
                    Some(_) => {}
                },
            }
        }
        match (first, clash) {
            (Some((a, wa)), Some((b, wb))) => Flag::Conflict(
                format!("{} bits by {wa}", bits(a)),
                format!("{} bits by {wb}", bits(b)),
            ),
            (Some((a, _)), None) => Flag::Is(a),
            _ => Flag::Unseen,
        }
    };
    let stack = {
        let first = &inputs[0].0.stack;
        if inputs.iter().all(|(s, _)| &s.stack == first) {
            first.clone()
        } else {
            None
        }
    };
    let emulation = {
        let first = inputs[0].0.emulation;
        inputs
            .iter()
            .all(|(s, _)| s.emulation == first)
            .then_some(first)
            .flatten()
    };
    State {
        reached: true,
        m: flag(|s| &s.m),
        x: flag(|s| &s.x),
        stack,
        emulation,
    }
}
