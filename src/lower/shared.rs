//! State that more than one front end keeps while reading: the unnamed labels (`+`, `--`) that
//! asar's and WLA-DX's text front ends both leave to the native reader, and the arithmetic mode
//! that every dialect's expressions are worked out in. Native syntax leaves it as it starts.

use std::collections::HashMap;

#[derive(Default)]
pub(super) struct SharedState {
    /// The ROM-patching directives (asar's, and native syntax's with `--rom-directives`).
    pub(super) rom: super::rom::RomState,
    /// Unnamed labels (`+`, `--`, ...): how many of each have been defined so far.
    pub(super) anonymous: HashMap<String, usize>,
    /// A prefix for the names of unnamed labels: a macro that keeps its own sets them apart from
    /// the caller's (WLA-DX's `ISOLATED`, asar's macros).
    pub(super) anon_prefix: String,
    /// The character table (`.charmap`, asar's `table`): what a character in a string stands for,
    /// and the ones `pushtable` / `.pushcharmap` saved.
    pub(super) char_table: HashMap<char, i64>,
    pub(super) table_stack: Vec<HashMap<char, i64>>,
    /// asar's `math pri` and `math round` (and what `asar 1.90` makes the default).
    pub(super) math_pri: bool,
    pub(super) math_round: bool,
    pub(super) default_math_pri: bool,
    pub(super) default_math_round_off: bool,
}
