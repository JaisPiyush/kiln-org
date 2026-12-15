//! `@export fun f(…)`: the C ABI for a Kiln function (ADR 0021). The function keeps its Kiln
//! form; a wrapper with the plain name `f` takes C types and calls it. A slice parameter
//! becomes a pointer and a length.

use crate::{Gen, ints};
use kiln_check::Ty;
use kiln_syntax::ast::*;

impl Gen<'_> {
    /// The C type of a value that may cross the boundary, or `None`.
    fn export_type(&self, t: &Ty) -> Option<String> {
        match t {
            Ty::Void => Some("void".into()),
            Ty::Bool => Some("bool".into()),
            Ty::Int { signed, bits } => Some(ints::container(*signed, *bits).into()),
            Ty::Qty(_) => Some("uint32_t".into()),
            _ => None,
        }
    }

    pub(crate) fn gen_exports(&mut self) {
        if self.opts.test {
            return;
        }
        for &id in &self.parsed.file.items.clone() {
            let item = self.ast.item(id);
            let exported = item
                .decorators
                .iter()
                .any(|d| d.path.len() == 1 && d.path[0].name == "export");
            let ItemKind::Fun(f) = &item.kind else {
                continue;
            };
            if !exported {
                continue;
            }
            self.span = f.name.span;
            let Some(&fid) = self.ck.fun_of_item.get(&id) else {
                continue;
            };
            let Some(kiln_name) = self.fun_names.get(&fid).cloned() else {
                continue;
            };
            let sig = self.ck.funs[fid].clone();
            let mut params = Vec::new();
            let mut args = Vec::new();
            let mut ok = true;
            for (p, ps) in f.params.iter().zip(&sig.params) {
                let name = &p.name.name;
                match &ps.ty {
                    Ty::Slice(elem, writable) if ps.conv != Convention::Inout => {
                        let Some(et) = self.export_type(elem).filter(|t| t != "void") else {
                            ok = false;
                            break;
                        };
                        let q = if *writable { "" } else { "const " };
                        let st = self.ctype(&ps.ty);
                        params.push(format!("{q}{et} *{name}, uint32_t {name}_len"));
                        args.push(format!("({st}){{ .ptr = {name}, .len = {name}_len }}"));
                    }
                    t if ps.conv != Convention::Inout => {
                        let Some(ct) = self.export_type(t).filter(|t| t != "void") else {
                            ok = false;
                            break;
                        };
                        params.push(format!("{ct} {name}"));
                        args.push(name.clone());
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            let ret = self.export_type(&sig.ret);
            let Some(ret) = ret.filter(|_| ok) else {
                self.diags.push(
                    kiln_diag::Diagnostic::error(
                        "E0397",
                        f.name.span,
                        format!("`{}` cannot be exported to C with this signature", f.name.name),
                    )
                    .with_help(
                        "an exported function takes and returns integers, `bool` and quantities, and takes slices of them",
                    ),
                );
                continue;
            };
            let plist = if params.is_empty() {
                "void".to_string()
            } else {
                params.join(", ")
            };
            let proto = format!("{ret} {}({plist})", f.name.name);
            let call = format!("{kiln_name}({})", args.join(", "));
            let body = if ret == "void" {
                format!("    {call};\n")
            } else {
                format!("    return {call};\n")
            };
            self.defs.push_str(&format!("{proto}\n{{\n{body}}}\n\n"));
            self.protos.push_str(&format!("{proto};\n"));
            self.export_protos.push(proto);
        }
    }
}
