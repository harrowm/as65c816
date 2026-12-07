//! The `as65c816` assembler library.
//!
//! Today: [`encode`], the inverse of the instruction table in
//! [`m65c816-isa`](https://crates.io/crates/m65c816-isa). Next (see `plan.md`): lexer, parser,
//! macros, M/X tracking, layout, linking.

pub mod encode;
