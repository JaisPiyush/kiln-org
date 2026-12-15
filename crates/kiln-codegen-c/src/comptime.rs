//! Writing out the values of `comptime` expressions as C constants.

use crate::{Gen, ints};
use kiln_check::Ty;
use kiln_comptime::Value;
use kiln_syntax::ast::ExprId;

impl Gen<'_> {
    /// The C expression for a `comptime` expression whose value is known, if it is.
    pub(crate) fn ct_value(&mut self, e: ExprId) -> Option<String> {
        let v = self.opts.comptime.get(&e.0)?.clone();
        let ty = self.ty_of(e);
        let ty = match ty {
            Ty::IntLit => Ty::i32(),
            t => t,
        };
        match (&v, &ty) {
            (Value::Array(_), Ty::Array(..)) => {
                let name = format!("kn_ct{}", e.0);
                if self.ct_done.insert(e.0) {
                    let c = self.ctype(&ty);
                    let init = self.ct_const(&v, &ty);
                    self.globals_decl
                        .push_str(&format!("static const {c} {name} = {init};\n"));
                }
                Some(name)
            }
            _ => Some(self.ct_const(&v, &ty)),
        }
    }

    fn ct_const(&mut self, v: &Value, ty: &Ty) -> String {
        match (v, ty) {
            (Value::Bool(b), _) => b.to_string(),
            (Value::Int(n), Ty::Int { signed, bits }) => ints::literal(*signed, *bits, *n),
            (Value::Int(n), _) => ints::literal(true, 32, *n),
            (Value::Array(items), Ty::Array(elem, _)) => {
                let parts: Vec<String> = items.iter().map(|i| self.ct_const(i, elem)).collect();
                if parts.is_empty() {
                    "{0}".into()
                } else {
                    format!("{{ .d = {{ {} }} }}", parts.join(", "))
                }
            }
            _ => {
                self.unsupported("this `comptime` value");
                "0".into()
            }
        }
    }
}
