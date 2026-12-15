//! Compile-time evaluation of `comptime` expressions (ADR 0016).
//!
//! This runs after the checker and before code generation. It walks the checked syntax tree with
//! a small interpreter that knows integers, booleans and arrays, which is enough for lookup
//! tables such as CRC and sine tables. The result is a value for every `comptime` expression,
//! which the C backend writes out as a constant.

use kiln_check::{Checked, Ty};
use kiln_diag::{Diagnostic, Span};
use kiln_syntax::Parsed;
use kiln_syntax::ast::*;
use std::collections::BTreeMap;

mod eval;

/// A value known at compile time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Void,
    Bool(bool),
    Int(i128),
    Array(Vec<Value>),
}

/// The values of the `comptime` expressions, by `ExprId`, and the errors found on the way.
#[derive(Debug, Default)]
pub struct Comptime {
    pub values: BTreeMap<u32, Value>,
    pub diags: Vec<Diagnostic>,
}

/// Evaluates every `comptime` expression of a program that checked without errors.
pub fn evaluate(parsed: &Parsed, checked: &Checked) -> Comptime {
    let mut out = Comptime::default();
    let mut ev = eval::Eval::new(parsed, checked);
    for (i, e) in parsed.ast.exprs.iter().enumerate() {
        let ExprKind::Comptime(inner) = &e.kind else {
            continue;
        };
        match ev.run_root(*inner) {
            Ok(v) => {
                out.values.insert(i as u32, v);
            }
            Err(f) => out.diags.push(f.into_diag(e.span)),
        }
    }
    out.diags.sort_by_key(|d| (d.span.start, d.code));
    out.diags.dedup();
    out
}

/// Why evaluation stopped.
pub(crate) struct Failure {
    pub code: &'static str,
    pub span: Option<Span>,
    pub msg: String,
}

impl Failure {
    pub(crate) fn into_diag(self, fallback: Span) -> Diagnostic {
        Diagnostic::error(self.code, self.span.unwrap_or(fallback), self.msg)
    }
}

/// True if `t` is a type the evaluator can produce.
pub fn is_supported(t: &Ty) -> bool {
    match t {
        Ty::Bool | Ty::Int { .. } | Ty::IntLit | Ty::Void => true,
        Ty::Array(e, _) => is_supported(e),
        _ => false,
    }
}
