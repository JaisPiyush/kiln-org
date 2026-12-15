//! `import c`: names from a C header, and calls to its functions (ADR 0012).
//!
//! A function's parameters are checked against the C declaration. A pointer parameter takes
//! `&place` (lending the address for the length of the call, as in Swift) or a pointer value
//! that already exists; `&` on an ordinary parameter is an error.

use crate::hw::Hardware;
use crate::{Checker, Ty};
use kiln_cimport::CType;
use kiln_diag::Span;
use kiln_syntax::ast::*;

/// The Kiln type of a C type.
pub fn c_ty(t: &CType) -> Ty {
    match t {
        CType::Void => Ty::Void,
        CType::Bool => Ty::Bool,
        CType::Int { signed, bits } => Ty::int(*signed, *bits),
        CType::Ptr { to, mutable } => Ty::Ptr(Box::new(c_ty(to)), *mutable),
        CType::Opaque(n) => Ty::COpaque(n.clone()),
    }
}

impl Checker<'_> {
    /// Loads every `import c` of the file, reporting a header that was not provided.
    pub(crate) fn collect_cmods(&mut self, hw: &Hardware) {
        for imp in &self.parsed.file.imports {
            let ImportKind::Foreign {
                lang: ForeignLang::C,
                file,
                alias,
                ..
            } = &imp.kind
            else {
                continue;
            };
            match hw.c.get(&alias.name) {
                Some(m) => {
                    self.cmod_alias.insert(alias.name.clone(), self.cmods.len());
                    self.cmods.push(m.clone());
                }
                None => {
                    let help = hw.c_errors.get(&alias.name).cloned().unwrap_or_else(|| {
                        "the path is relative to the file that imports it".into()
                    });
                    self.diags.push(
                        kiln_diag::Diagnostic::error(
                            "E0203",
                            imp.span,
                            format!("cannot read the C header `{file}`"),
                        )
                        .with_help(help),
                    );
                }
            }
        }
    }

    /// `alias.name`: a function or an integer constant of the header.
    pub(crate) fn c_member(&mut self, m: usize, name: &str, span: Span) -> Ty {
        if let Some(i) = self.cmods[m].functions.iter().position(|f| f.name == name) {
            return Ty::CFun(m, i);
        }
        if let Some(c) = self.cmods[m].constant(name).cloned() {
            self.c_consts.insert(span.start, c.value);
            return c.ty.as_ref().map_or(Ty::IntLit, c_ty);
        }
        let msg = match self.cmods[m].skipped.iter().find(|(n, _)| n == name) {
            Some((_, why)) => format!("`{name}` is in the header but cannot be used: {why}"),
            None => format!("the header has no function or constant `{name}`"),
        };
        self.err("E0365", span, msg);
        Ty::Err
    }

    /// A call to a C function.
    pub(crate) fn c_call(&mut self, e: ExprId, m: usize, f: usize, args: &[Arg]) -> Ty {
        let span = self.ast.expr(e).span;
        let fun = self.cmods[m].functions[f].clone();
        if args.len() != fun.params.len() {
            let msg = format!(
                "`{}` takes {} arguments but {} were given",
                fun.name,
                fun.params.len(),
                args.len()
            );
            self.err("E0306", span, msg);
            for a in args {
                self.check_expr(a.value, None);
            }
            return c_ty(&fun.ret);
        }
        for (a, p) in args.iter().zip(&fun.params) {
            let sp = self.ast.expr(a.value).span;
            if a.name.is_some() {
                self.err("E0306", sp, "C functions take their arguments by position");
            }
            match &p.ty {
                CType::Ptr { to, mutable } if a.borrow => {
                    // `&place`: lend the address of a value of the pointee type.
                    let want = c_ty(to);
                    let t = self.check_expr(a.value, (want != Ty::Void).then_some(&want));
                    if want != Ty::Void {
                        self.coerce_expr(a.value, &t, &want);
                    }
                    if *mutable {
                        self.check_place(a.value);
                    }
                }
                CType::Ptr { .. } => {
                    let want = c_ty(&p.ty);
                    let t = self.check_expr(a.value, Some(&want));
                    if !matches!(t, Ty::Ptr(..)) && !t.is_poison() {
                        self.err_help(
                            "E0330",
                            sp,
                            format!("`{}` is a pointer, so the argument needs `&`", p.name),
                            "write `&` before the argument to lend its address",
                        );
                    } else {
                        self.coerce_expr(a.value, &t, &want);
                    }
                }
                other => {
                    let want = c_ty(other);
                    let t = self.check_expr(a.value, Some(&want));
                    self.coerce_expr(a.value, &t, &want);
                    if a.borrow {
                        self.err_help(
                            "E0331",
                            sp,
                            format!("`{}` is not a pointer, so `&` does not belong here", p.name),
                            "remove the `&`",
                        );
                    }
                }
            }
        }
        c_ty(&fun.ret)
    }
}
