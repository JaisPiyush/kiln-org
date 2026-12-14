//! Tokens, lexer, syntax tree and parser for the Kiln language.
//!
//! This crate reads source text and nothing else: it never resolves names, reads files or
//! knows about types.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod ast;
pub mod dump;
pub mod lexer;
pub mod parser;
pub mod token;

pub use parser::{Parsed, parse};
