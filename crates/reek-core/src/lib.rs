//! Reek 6.5.0's code smells, computed from Prism's syntax tree.

pub mod ast;
pub mod code_comment;
mod comments;
pub mod config;
pub mod context;
pub mod detectors;
mod encodings;
pub mod examiner;
pub mod node;
pub mod ruby_format;
pub mod ruby_inspect;
pub mod ruby_regexp;
mod single_byte_encodings;
pub mod source;
mod translate;
pub mod yaml;

/// The Reek version whose smells this crate reproduces.
pub const REEK_COMPAT: &str = "6.5.0";
