//! The common lowerer's state, grouped by what it is about (the front ends' own state is in
//! their files: `AsarState`, `WlaState`, `Ca65State`, `SharedState`).

use super::*;

/// Where the reading is: the scope names are made in (`.proc`, namespaces, macros).
#[derive(Default)]
pub(super) struct Scopes {
    /// The scope of `@local` names: the last global label, plus a suffix inside macro expansions.
    pub(super) scope: String,
    /// ca65's `.scope` and `.proc`: the names of the ones that are open, outermost first, and how
    /// many unnamed ones there have been.
    pub(super) scope_path: Vec<String>,
    /// Where each of the open ones was opened.
    pub(super) scope_opened: Vec<Loc>,
    pub(super) anon_scopes: usize,
    /// The scopes macros were called in (see `scoped`).
    pub(super) outer_scopes: Vec<String>,
}

/// The names: what each is worth now, which are known, and which were used.
#[derive(Default)]
pub(super) struct Names {
    /// Constants known while reading (`-D`, and `=` equates that need no labels): what `.if` can see.
    pub(super) consts: HashMap<String, i64>,
    /// The equates whose value is a decimal (`TAU = 6.28...`): the whole number in `consts` is the
    /// value cut for an integer field, and this keeps the fraction for math that uses the name.
    pub(super) decimals: HashMap<String, f64>,
    /// Every name defined so far (for `.ifdef`).
    pub(super) known: HashSet<String>,
    /// Symbols that can be set again (`name .set v`, `name := v`): how many times so far.
    /// Each setting is its own symbol (`name#1`, `name#2`), and `alias` says which one a name means now.
    pub(super) mutables: HashMap<String, usize>,
    pub(super) alias: HashMap<String, String>,
    /// Words made to mean `=` by `.define word =`, as in `carry equ 1`.
    pub(super) eq_aliases: HashSet<String>,
    /// Names used in an expression so far (what `.referenced` asks).
    pub(super) used: HashSet<String>,
    /// Every name an expression used, in the order first used (for `auto_import`).
    pub(super) referenced: Vec<String>,
    pub(super) referenced_set: HashSet<String>,
}

/// The CPU and segment the code is for, as the program has set them.
pub(super) struct Machine {
    /// The CPU the instructions are for (`arch`).
    pub(super) arch: Arch,
    /// The CPU and segment now, and those saved by `.pushcpu` and `.pushseg`.
    pub(super) cpu: CpuLevel,
    /// The register widths as ca65 follows them while reading: 8 or 16.
    pub(super) asize: i64,
    pub(super) isize: i64,
    /// ca65's `.setcpu "none"`: macros may be named like instructions.
    pub(super) no_cpu: bool,
    pub(super) cpu_stack: Vec<CpuLevel>,
    pub(super) segment: Option<String>,
    pub(super) seg_stack: Vec<Option<String>>,
}

impl Machine {
    pub(super) fn new(arch: Arch) -> Self {
        Machine {
            arch,
            cpu: CpuLevel::W65C816,
            asize: 8,
            isize: 8,
            no_cpu: false,
            cpu_stack: Vec::new(),
            segment: None,
            seg_stack: Vec::new(),
        }
    }
}
