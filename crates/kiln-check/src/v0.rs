//! The v0 subset: forms the parser accepts but the compiler does not implement yet.
//!
//! The spec's Christmas plan decides what v0 includes, and where the Grammar tab's table
//! disagrees the spec wins. So `extension` blocks and extension functions are in v0; unions,
//! interfaces, generics, aliases and the concurrency forms are not. Each unsupported form gets
//! one clear error, so example files never need rewriting when support arrives.

use kiln_diag::{Diagnostic, Span};
use kiln_syntax::Parsed;
use kiln_syntax::ast::*;

pub const CODE: &str = "E0250";

pub(crate) fn unsupported(diags: &mut Vec<Diagnostic>, span: Span, what: &str) {
    diags.push(
        Diagnostic::error(CODE, span, format!("{what} are not supported in v0 yet")).with_help(
            "the v0 compiler covers the Christmas plan only; this form is planned for v1",
        ),
    );
}

/// Reports every unsupported form found in the arenas and item bodies of one file.
pub fn check(parsed: &Parsed) -> Vec<Diagnostic> {
    let ast = &parsed.ast;
    let mut d = Vec::new();

    for imp in &parsed.file.imports {
        if let ImportKind::Foreign {
            lang, directives, ..
        } = &imp.kind
        {
            if *lang == ForeignLang::Cpp {
                unsupported(&mut d, imp.span, "`import cpp` imports");
            }
            if directives
                .iter()
                .any(|x| !matches!(x, ForeignDirective::Define { .. }))
            {
                unsupported(
                    &mut d,
                    imp.span,
                    "`include`, `wrap` and `patch` import directives",
                );
            }
        }
    }

    for item in &ast.items {
        match &item.kind {
            ItemKind::Union(_) => unsupported(&mut d, item.span, "unions"),
            ItemKind::Interface(_) => unsupported(&mut d, item.span, "interfaces"),
            ItemKind::TypeAlias { .. } => unsupported(&mut d, item.span, "type aliases"),
            ItemKind::Struct(s) => {
                if !s.generics.is_empty() {
                    unsupported(&mut d, s.name.span, "generic structs");
                }
                if !s.bounds.is_empty() {
                    unsupported(
                        &mut d,
                        s.name.span,
                        "interface conformance (`struct X : I`)",
                    );
                }
                members(&mut d, &s.members);
            }
            ItemKind::Extension(x) => {
                if !x.generics.is_empty() || !x.bounds.is_empty() {
                    unsupported(
                        &mut d,
                        item.span,
                        "generic extensions and interface conformance",
                    );
                }
                members(&mut d, &x.members);
            }
            ItemKind::Fun(f) => fun(&mut d, f),
            ItemKind::Enum(e) => {
                for v in &e.variants {
                    if !v.payload.is_empty() {
                        unsupported(&mut d, v.name.span, "enum variants with payloads");
                    }
                }
            }
            ItemKind::App(a) => app(&mut d, ast, a),
            ItemKind::Task(t) => {
                for p in &t.params {
                    if p.comptime {
                        unsupported(&mut d, p.name.span, "`comptime` parameters");
                    }
                }
            }
            _ => {}
        }
    }

    for e in &ast.exprs {
        match &e.kind {
            ExprKind::Select(_) => unsupported(&mut d, e.span, "`select` expressions"),
            ExprKind::Lock { .. } => unsupported(&mut d, e.span, "`lock` expressions"),
            ExprKind::Unary {
                op: UnOp::Await, ..
            } => unsupported(&mut d, e.span, "`await` expressions"),
            ExprKind::Fun(_) => unsupported(&mut d, e.span, "anonymous functions"),
            ExprKind::StructType(_) => unsupported(&mut d, e.span, "struct types as values"),
            ExprKind::Tuple(_) => unsupported(&mut d, e.span, "tuples"),
            ExprKind::Loop { label, max, .. } => {
                if label.is_some() {
                    unsupported(&mut d, e.span, "loop labels");
                }
                if max.is_some() {
                    unsupported(&mut d, e.span, "`loop(max: N)`");
                }
            }
            ExprKind::While { label: Some(_), .. } | ExprKind::For { label: Some(_), .. } => {
                unsupported(&mut d, e.span, "loop labels")
            }
            ExprKind::Break { label: Some(_), .. } | ExprKind::Continue { label: Some(_) } => {
                unsupported(&mut d, e.span, "labelled `break` and `continue`")
            }
            ExprKind::Ident { generics, .. } | ExprKind::Field { generics, .. }
                if !generics.is_empty() =>
            {
                unsupported(&mut d, e.span, "generic arguments in expressions")
            }
            ExprKind::When {
                subject: Some(_),
                arms,
            } if arms.iter().any(|a| a.guard.is_some()) => {
                unsupported(&mut d, e.span, "`when` guards")
            }
            _ => {}
        }
    }
    for t in &ast.types {
        match &t.kind {
            TypeKind::Fun { .. } => unsupported(&mut d, t.span, "function types"),
            TypeKind::Any(_) => unsupported(&mut d, t.span, "`any Interface` types"),
            TypeKind::Call { .. } => unsupported(&mut d, t.span, "types made by comptime calls"),
            TypeKind::Struct(_) => unsupported(&mut d, t.span, "anonymous struct types"),
            _ => {}
        }
    }
    for p in &ast.pats {
        if let PatKind::Variant { fields, .. } = &p.kind
            && !fields.is_empty()
        {
            unsupported(&mut d, p.span, "payload patterns");
        }
        if matches!(p.kind, PatKind::Tuple(_)) {
            unsupported(&mut d, p.span, "tuple patterns");
        }
    }
    d
}

fn fun(d: &mut Vec<Diagnostic>, f: &FunDecl) {
    if !f.generics.is_empty() {
        unsupported(d, f.name.span, "generic functions");
    }
    if !f.wheres.is_empty() {
        unsupported(d, f.name.span, "`where` clauses");
    }
    for p in &f.params {
        if p.comptime {
            unsupported(d, p.name.span, "`comptime` parameters");
        }
    }
}

fn members(d: &mut Vec<Diagnostic>, ms: &[Member]) {
    for m in ms {
        if let MemberKind::Fun(f) = &m.kind {
            fun(d, f);
        }
    }
}

fn app(d: &mut Vec<Diagnostic>, ast: &Ast, a: &AppDecl) {
    let mut tasks = 0;
    for m in &a.members {
        match m {
            AppMember::Shared { span, .. } => unsupported(d, *span, "`shared` variables"),
            AppMember::Event(e) => match e.head {
                EventHead::On(_) => unsupported(d, e.span, "`on` event blocks"),
                EventHead::After(_) => unsupported(d, e.span, "`after` event blocks"),
                EventHead::Every(_) => {}
            },
            AppMember::Item(id) => {
                let item = ast.item(*id);
                match &item.kind {
                    ItemKind::Task(t) => {
                        tasks += 1;
                        if tasks > 1 {
                            unsupported(d, t.name.span, "multiple tasks in one app");
                        }
                    }
                    ItemKind::Fun(_) => {}
                    _ => unsupported(
                        d,
                        item.span,
                        "declarations other than tasks and functions inside an `app`",
                    ),
                }
            }
        }
    }
}
