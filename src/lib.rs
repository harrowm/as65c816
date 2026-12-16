//! The `as65c816` assembler library.
//!
//! ## Shape of the API
//!
//! The assembler is a pipeline of plain functions over typed data (source text, tokens, syntax
//! tree, symbols, [`output::Image`]). Traits appear only where something *outside* the assembler
//! plugs in, so that the command line, a language server, a WASM playground and the tests can all
//! drive the same engine:
//!
//! | Boundary | Trait | Implementations |
//! |---|---|---|
//! | Where source and `.incbin` data come from | [`source::SourceLoader`] | [`source::FsLoader`], [`source::MemoryLoader`] |
//! | Where diagnostics go | [`diag::DiagnosticSink`] | [`diag::Diagnostics`] (collects) |
//! | What the output file looks like | [`output::OutputFormat`] | [`output::RawBinary`] |
//!
//! Today also: [`encode`], the inverse of the instruction table in
//! [`m65c816-isa`](https://crates.io/crates/m65c816-isa). See `plan.md` for what is left.

pub mod arch;
pub mod asm;
#[cfg(feature = "config")]
pub mod config;
pub mod cycles;
pub mod diag;
pub mod dialect;
pub mod dialects;
pub mod disasm;
pub mod encode;
pub mod expr;
mod fixpoint;
pub mod format;
pub mod freespace;
pub mod icon;
pub mod ihex;
pub mod layout;
pub mod lexer;
pub mod linediff;
pub mod link;
pub mod listing;
pub mod lower;
#[cfg(feature = "lsp")]
pub mod lsp;
pub mod numeric;
pub mod object;
pub mod omf;
pub mod opcodes_ext;
pub mod output;
pub mod parser;
pub mod placement;
pub mod prodos;
#[cfg(feature = "config")]
pub mod project;
pub mod report;
pub mod rom;
pub mod snes;
pub mod source;
pub mod syntax;
pub mod testrun;
mod unused;
pub(crate) mod widths;
pub mod wla_link;

pub use asm::{Assembly, Options, assemble};
pub use dialects::Dialect;
