//! C names for Kiln types, and the typedefs behind them.

use crate::ints;
use crate::{Gen, ident};
use kiln_check::Ty;
use kiln_syntax::ast::ItemKind;

impl Gen<'_> {
    /// A short name for a type, used inside C identifiers: `u8`, `arr_u8_4`, `res_void`.
    pub(crate) fn tag(&mut self, t: &Ty) -> String {
        match t {
            Ty::Void | Ty::Never => "void".into(),
            Ty::Bool => "bool".into(),
            Ty::Int { signed, bits } => ints::tag(*signed, *bits),
            Ty::IntLit => "i32".into(),
            Ty::Float(b) => format!("f{b}"),
            Ty::FloatLit => "f32".into(),
            Ty::Struct(d) => self.ck.structs[*d].name.clone(),
            Ty::Enum(d) => self.ck.enums[*d].name.clone(),
            Ty::ErrorSet(_) | Ty::ErrorLit(_) => "err".into(),
            Ty::Array(e, n) => format!("arr_{}_{n}", self.tag(e)),
            Ty::Slice(e, false) => format!("slice_{}", self.tag(e)),
            Ty::Slice(e, true) => format!("mslice_{}", self.tag(e)),
            Ty::Optional(e) => format!("opt_{}", self.tag(e)),
            Ty::ErrorUnion { ok, .. } => format!("res_{}", self.tag(ok)),
            Ty::Ptr(e, false) => format!("ptr_{}", self.tag(e)),
            Ty::Ptr(e, true) => format!("mptr_{}", self.tag(e)),
            Ty::RegVal { .. } | Ty::Qty(_) => "u32".into(),
            Ty::Peripherals | Ty::Pin(..) => "u8".into(),
            Ty::COpaque(name) => name.replace(' ', "_"),
            _ => "unknown".into(),
        }
    }

    /// The C type for a Kiln type, defining any typedef it needs the first time it is asked for.
    pub(crate) fn ctype(&mut self, t: &Ty) -> String {
        match t {
            Ty::Void | Ty::Never => "void".into(),
            Ty::Bool => "bool".into(),
            Ty::Int { signed, bits } => ints::container(*signed, *bits).into(),
            Ty::IntLit => "int32_t".into(),
            Ty::Float(_) | Ty::FloatLit => {
                self.unsupported("floating-point numbers");
                "float".into()
            }
            Ty::ErrorSet(_) | Ty::ErrorLit(_) => "uint16_t".into(),
            Ty::RegVal { .. } | Ty::Qty(_) => "uint32_t".into(),
            Ty::Peripherals | Ty::Pin(..) => "uint8_t".into(),
            Ty::COpaque(name) => name.clone(),
            Ty::Struct(d) => {
                let name = format!("kn_{}", self.ck.structs[*d].name);
                if self.type_done.insert(name.clone()) {
                    self.define_struct(*d, &name);
                }
                name
            }
            Ty::Enum(d) => {
                let name = format!("kn_{}", self.ck.enums[*d].name);
                if self.type_done.insert(name.clone()) {
                    self.define_enum(*d, &name);
                }
                name
            }
            Ty::Array(e, n) => {
                let elem = self.ctype(e);
                let name = format!("kn_{}", self.tag(t));
                if self.type_done.insert(name.clone()) {
                    let len = (*n).max(1);
                    self.types.push_str(&format!(
                        "typedef struct {{\n    {elem} d[{len}];\n}} {name};\n\n"
                    ));
                }
                name
            }
            Ty::Slice(e, mutable) => {
                let elem = self.ctype(e);
                let name = format!("kn_{}", self.tag(t));
                if self.type_done.insert(name.clone()) {
                    let q = if *mutable { "" } else { "const " };
                    self.types.push_str(&format!(
                        "typedef struct {{\n    {q}{elem} *ptr;\n    uint32_t len;\n}} {name};\n\n"
                    ));
                }
                name
            }
            Ty::Optional(e) => {
                let inner = self.ctype(e);
                let name = format!("kn_{}", self.tag(t));
                if self.type_done.insert(name.clone()) {
                    self.types.push_str(&format!(
                        "typedef struct {{\n    bool has;\n    {inner} val;\n}} {name};\n\n"
                    ));
                }
                name
            }
            Ty::ErrorUnion { ok, .. } => {
                let inner = self.ctype(ok);
                let name = format!("kn_{}", self.tag(t));
                if self.type_done.insert(name.clone()) {
                    if **ok == Ty::Void {
                        self.types.push_str(&format!(
                            "typedef struct {{\n    uint16_t err;\n}} {name};\n\n"
                        ));
                    } else {
                        self.types.push_str(&format!(
                            "typedef struct {{\n    uint16_t err;\n    {inner} val;\n}} {name};\n\n"
                        ));
                    }
                }
                name
            }
            Ty::Ptr(e, mutable) => {
                let elem = self.ctype(e);
                let q = if *mutable { "" } else { "const " };
                format!("{q}{elem} *")
            }
            _ => {
                self.unsupported("a value of this type");
                "int".into()
            }
        }
    }

    fn define_struct(&mut self, d: usize, name: &str) {
        let fields = self.ck.structs[d].fields.clone();
        let mut body = String::new();
        for f in &fields {
            let t = self.ctype(&f.ty);
            body.push_str(&format!("    {t} {};\n", ident(&f.name)));
        }
        if fields.is_empty() {
            body.push_str("    char unused_;\n");
        }
        self.types
            .push_str(&format!("typedef struct {{\n{body}}} {name};\n\n"));
    }

    fn define_enum(&mut self, d: usize, name: &str) {
        let def = self.ck.enums[d].clone();
        let backing = self.ctype(&def.backing);
        let mut values: Vec<String> = Vec::new();
        let mut next: i128 = 0;
        let explicit: Vec<Option<kiln_syntax::ast::ExprId>> = match &self.ast.item(def.item).kind {
            ItemKind::Enum(e) => e.variants.iter().map(|v| v.value).collect(),
            _ => Vec::new(),
        };
        for (i, v) in def.variants.iter().enumerate() {
            if let Some(Some(x)) = explicit.get(i)
                && let Some(c) = self.const_value(*x)
            {
                next = c;
            }
            values.push(format!("    KN_{}_{v} = {next},\n", def.name));
            next += 1;
        }
        self.types.push_str(&format!(
            "typedef {backing} {name};\nenum {{\n{}}};\n\n",
            values.concat()
        ));
    }

    /// The all-zero value of a type, for `var x: T` without a value.
    pub(crate) fn zero(&mut self, t: &Ty) -> String {
        match t {
            Ty::Bool => "false".into(),
            Ty::Int { .. } | Ty::Enum(_) | Ty::ErrorSet(_) | Ty::ErrorLit(_) | Ty::IntLit => {
                "0".into()
            }
            Ty::Ptr(..) => "0".into(),
            _ => "{0}".into(),
        }
    }

    /// Every variant name an error set accepts, including those of the sets it includes.
    pub(crate) fn set_variants(&self, d: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = vec![false; self.ck.errors.len()];
        self.collect_variants(d, &mut out, &mut seen);
        out
    }

    fn collect_variants(&self, d: usize, out: &mut Vec<String>, seen: &mut [bool]) {
        if seen[d] {
            return;
        }
        seen[d] = true;
        for v in &self.ck.errors[d].variants {
            if !out.contains(&v.name) {
                out.push(v.name.clone());
            }
        }
        for &i in &self.ck.errors[d].includes {
            self.collect_variants(i, out, seen);
        }
    }

    /// Converts an error code from one set to another: identity when the target has every
    /// variant, otherwise through the target's wrapping variant (`Bus(I2cError)`).
    pub(crate) fn convert_error(
        &mut self,
        code: &str,
        from: Option<usize>,
        to: Option<usize>,
    ) -> String {
        let (Some(a), Some(b)) = (from, to) else {
            return code.to_string();
        };
        if a == b {
            return code.to_string();
        }
        let target = self.set_variants(b);
        let source = self.set_variants(a);
        if source.iter().all(|v| target.contains(v)) {
            return code.to_string();
        }
        let name = format!(
            "kn_errconv_{}_{}",
            self.ck.errors[a].name, self.ck.errors[b].name
        );
        if self.helper_done.insert(name.clone()) {
            let wrapper = self.ck.errors[b].variants.iter().find(|v| {
                matches!(&v.wraps, Some(Ty::ErrorSet(w)) if *w == a || self.set_variants(*w).iter().any(|n| source.contains(n)))
            });
            let mut text =
                format!("KN_INLINE uint16_t {name}(uint16_t e)\n{{\n    switch (e) {{\n");
            if let Some(w) = wrapper {
                for v in source.iter().filter(|v| !target.contains(v)) {
                    text.push_str(&format!("    case KN_ERR_{v}:\n"));
                }
                text.push_str(&format!("        return KN_ERR_{};\n", w.name));
            }
            text.push_str("    default:\n        return e;\n    }\n}\n\n");
            self.helpers.push_str(&text);
        }
        format!("{name}({code})")
    }

    /// Methods declared inside a struct or extension get their name from the receiver.
    pub(crate) fn method_prefix(&mut self, self_ty: Option<&Ty>) -> String {
        match self_ty {
            Some(t) => format!("{}_", self.tag(t)),
            None => String::new(),
        }
    }
}
