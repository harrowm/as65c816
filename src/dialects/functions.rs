//! Which functions each language has, as data. A function that only another assembler has is not a
//! function here: the real tool rejects it, so a program that builds with us must build with it.
//! (Checked against asar 1.91's function table, WLA-DX's `functions.rst`, ca65's name list and
//! merlin32, which has no functions at all.)

use super::Dialect;

/// Which names followed by `(` the parser reads as a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallNames {
    /// None: `name(` is a name and a parenthesis (ca65's functions are dotted; Merlin has none).
    None,
    /// WLA-DX's own functions.
    Wla,
    /// The native syntax's math functions and its extras.
    Native,
}

impl CallNames {
    pub fn is_call(self, name: &str) -> bool {
        match self {
            CallNames::None => false,
            CallNames::Wla => {
                name.starts_with("wla_")
                    || WLA_FUNCTIONS.contains(&name.to_ascii_lowercase().as_str())
            }
            CallNames::Native => crate::expr::is_native_call(name),
        }
    }
}

/// WLA-DX's functions that take numbers (its manual's list; the ones about strings, tokens and
/// files are read elsewhere).
const WLA_FUNCTIONS: &[&str] = &[
    "abs", "acos", "asc", "asin", "atan", "atan2", "bank", "bankbyte", "ceil", "clamp", "cos",
    "cosh", "floor", "hibyte", "lobyte", "log", "log10", "max", "min", "pow", "round", "sign",
    "sin", "sinh", "sqrt", "tan", "tanh",
];

/// asar's built-in functions (the manual's list and `asar_math.cpp`'s table). A name that is not
/// here is an error unless the program defined a function of that name.
pub const ASAR_FUNCTIONS: &[&str] = &[
    "read1",
    "read2",
    "read3",
    "read4",
    "readfile1",
    "readfile2",
    "readfile3",
    "readfile4",
    "canread",
    "canread1",
    "canread2",
    "canread3",
    "canread4",
    "canreadfile",
    "canreadfile1",
    "canreadfile2",
    "canreadfile3",
    "canreadfile4",
    "filesize",
    "getfilestatus",
    "sqrt",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "arcsin",
    "arccos",
    "arctan",
    "log",
    "log2",
    "log10",
    "snestopc",
    "pctosnes",
    "min",
    "max",
    "clamp",
    "safediv",
    "select",
    "not",
    "bank",
    "equal",
    "notequal",
    "less",
    "lessequal",
    "greater",
    "greaterequal",
    "and",
    "or",
    "nand",
    "nor",
    "xor",
    "round",
    "floor",
    "ceil",
    "defined",
    "sizeof",
    "objectsize",
    "datasize",
    "stringsequal",
    "stringsequalnocase",
    "char",
    "stringlength",
    "pc",
    "realbase",
    "bin",
    "dec",
    "hex",
    "double",
];

impl Dialect {
    /// How the parser tells a call from a name in front of a parenthesis.
    pub fn call_names(self) -> CallNames {
        match self {
            Dialect::Native => CallNames::Native,
            Dialect::Wla => CallNames::Wla,
            Dialect::Ca65 | Dialect::Merlin | Dialect::Asar => CallNames::None,
        }
    }
}
