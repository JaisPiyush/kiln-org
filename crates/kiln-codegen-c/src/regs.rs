//! Register accesses from `import svd`: one volatile load or store per Kiln access (ADR 0011).

use crate::Gen;
use kiln_check::RegOp;
use kiln_syntax::ast::{Arg, ExprId};

impl Gen<'_> {
    /// `reg.read()`, `.write(…)`, `.modify(…)` and `.clear(…)`.
    pub(crate) fn reg_call(&mut self, e: ExprId, _args: &[Arg], want: bool) -> String {
        let Some(acc) = self.ck.reg_ops.get(&e.0).cloned() else {
            self.unsupported("this register access");
            return "0".into();
        };
        let cty = match acc.bits {
            8 => "uint8_t",
            16 => "uint16_t",
            32 => "uint32_t",
            _ => {
                self.unsupported("registers wider than 32 bits");
                return "0".into();
            }
        };
        let place = format!("(*(volatile {cty} *)(uintptr_t)0x{:x}u)", acc.addr);
        match acc.op {
            RegOp::Read => {
                let v = format!("((uint32_t){place})");
                if want {
                    v
                } else {
                    self.line(&format!("(void){v};"));
                    String::new()
                }
            }
            RegOp::Write { base, fields } => {
                let mut terms = vec![format!("0x{base:x}u")];
                for f in &fields {
                    let v = self.rv(f.value);
                    terms.push(format!("((uint32_t)({v}) << {})", f.shift));
                }
                self.line(&format!("{place} = ({cty})({});", terms.join(" | ")));
                String::new()
            }
            RegOp::Modify { keep, fields } => {
                let mut vals = Vec::new();
                for f in &fields {
                    let v = self.rv(f.value);
                    vals.push(format!("((uint32_t)({v}) << {})", f.shift));
                }
                let t = self.new_tmp();
                self.line(&format!("uint32_t {t} = (uint32_t){place};"));
                let mut terms = vec![format!("({t} & 0x{keep:x}u)")];
                terms.extend(vals);
                self.line(&format!("{place} = ({cty})({});", terms.join(" | ")));
                String::new()
            }
            RegOp::Clear { mask } => {
                self.line(&format!("{place} = ({cty})0x{mask:x}u;"));
                String::new()
            }
        }
    }

    /// `value.FIELD` on the result of `read()`.
    pub(crate) fn reg_field_value(&mut self, base: ExprId, name_start: u32) -> String {
        let Some(f) = self.ck.reg_fields.get(&name_start).copied() else {
            self.unsupported("this register field");
            return "0".into();
        };
        let b = self.rv(base);
        if f.is_bool {
            return format!("((({b} >> {}) & 1u) != 0u)", f.shift);
        }
        let width = f.mask.count_ones();
        let c = crate::ints::container(false, width as u8);
        format!("(({c})(({b} >> {}) & 0x{:x}u))", f.shift, f.mask)
    }
}

impl Gen<'_> {
    /// A call to a function of an imported C header: the arguments are lent or converted to the
    /// parameter types of the C declaration, and the call is plain C.
    pub(crate) fn c_call(
        &mut self,
        e: ExprId,
        m: usize,
        f: usize,
        args: &[Arg],
        want: bool,
    ) -> String {
        let fun = self.ck.cmods[m].functions[f].clone();
        let mut vals = Vec::new();
        for (a, p) in args.iter().zip(&fun.params) {
            if a.borrow {
                vals.push(self.addr_of(a.value));
            } else {
                let to = kiln_check::c_ty(&p.ty);
                vals.push(self.rv_as(a.value, &to));
            }
        }
        let ret = self.ty_of(e);
        self.finish_call(&format!("{}({})", fun.name, vals.join(", ")), &ret, want)
    }
}
