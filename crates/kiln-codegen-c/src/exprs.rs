//! Expressions. Each one becomes a C expression string; anything that needs statements (a call,
//! a `try`, an `if` used as a value) writes them first and leaves a temporary behind, so the
//! strings stay free of side effects and evaluation order follows the source.

use crate::{Dest, Gen, Global, by_pointer, ident, ints};
use kiln_check::{ParamSig, Ty};
use kiln_diag::Span;
use kiln_syntax::ast::*;

impl Gen<'_> {
    // ------------------------------------------------------------ constants

    /// The value of a compile-time integer expression, if it is one.
    pub(crate) fn const_value(&self, e: ExprId) -> Option<i128> {
        match &self.ast.expr(e).kind {
            ExprKind::Int(v) => Some(i128::from(*v)),
            ExprKind::Char(c) => Some(i128::from(*c)),
            ExprKind::Paren(x) => self.const_value(*x),
            ExprKind::Unary {
                op: UnOp::Neg,
                expr,
            } => self.const_value(*expr).map(|v| -v),
            ExprKind::Binary { op, lhs, rhs } => {
                let (a, b) = (self.const_value(*lhs)?, self.const_value(*rhs)?);
                match op {
                    BinOp::Add => a.checked_add(b),
                    BinOp::Sub => a.checked_sub(b),
                    BinOp::Mul => a.checked_mul(b),
                    BinOp::Shl => u32::try_from(b).ok().and_then(|n| a.checked_shl(n)),
                    BinOp::BitOr => Some(a | b),
                    BinOp::BitAnd => Some(a & b),
                    _ => None,
                }
            }
            ExprKind::Ident { name, .. } => match self.globals.get(name) {
                Some(Global::Const(id)) => match &self.ast.item(*id).kind {
                    ItemKind::Const { value, .. } => self.const_value(*value),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        }
    }

    fn int_const(&mut self, ty: &Ty, v: i128) -> String {
        match ty {
            Ty::Int { signed, bits } => ints::literal(*signed, *bits, v),
            Ty::Float(_) | Ty::FloatLit => {
                self.unsupported("floating-point numbers");
                "0".into()
            }
            _ => ints::literal(true, 32, v),
        }
    }

    // ------------------------------------------------------------ helpers that C needs defined

    /// Makes sure helper `op` for this integer type exists and returns its name.
    pub(crate) fn int_helper(&mut self, op: &str, ty: &Ty) -> String {
        let (signed, bits) = match ty {
            Ty::Int { signed, bits } => (*signed, *bits),
            _ => (true, 32),
        };
        let name = format!("kn_{op}_{}", ints::tag(signed, bits));
        if self.helper_done.contains(&name) {
            return name;
        }
        for dep in ints::dependencies(op) {
            let _ = self.int_helper(dep, ty);
        }
        if let Some(text) = ints::helper(op, signed, bits) {
            self.helper_done.insert(name.clone());
            self.helpers.push_str(&text);
            self.helpers.push('\n');
        }
        name
    }

    // ------------------------------------------------------------ strings

    pub(crate) fn str_literal(&mut self, text: &str) -> String {
        let mut escaped = String::new();
        for b in text.bytes() {
            match b {
                b'"' => escaped.push_str("\\\""),
                b'\\' => escaped.push_str("\\\\"),
                b'\n' => escaped.push_str("\\n"),
                0x20..=0x7E if b != b'?' => escaped.push(b as char),
                _ => escaped.push_str(&format!("\\{b:03o}")),
            }
        }
        let c = self.ctype(&Ty::Slice(Box::new(Ty::u8()), false));
        format!(
            "(({c}){{ .ptr = (const uint8_t *)\"{escaped}\", .len = {}u }})",
            text.len()
        )
    }

    // ------------------------------------------------------------ conversions

    /// Gives the value `v` of type `from` the type `to`, wrapping it in an optional or an error
    /// union when that is what the checker allowed.
    pub(crate) fn conv(&mut self, v: String, from: &Ty, to: &Ty) -> String {
        if from == to || v.is_empty() {
            return v;
        }
        match (from, to) {
            (Ty::Null, Ty::Optional(_)) => {
                let c = self.ctype(to);
                format!("(({c}){{0}})")
            }
            (Ty::Optional(_), Ty::Optional(_)) => v,
            (_, Ty::Optional(inner)) => {
                let c = self.ctype(to);
                let val = self.conv(v, from, inner);
                format!("(({c}){{ .has = true, .val = {val} }})")
            }
            (Ty::ErrorLit(n), Ty::ErrorUnion { .. }) => {
                let c = self.ctype(to);
                format!("(({c}){{ .err = KN_ERR_{n} }})")
            }
            (Ty::ErrorSet(d), Ty::ErrorUnion { set, .. }) => {
                let c = self.ctype(to);
                let code = self.convert_error(&v, Some(*d), *set);
                format!("(({c}){{ .err = {code} }})")
            }
            (
                Ty::ErrorUnion {
                    set: fset, ok: fok, ..
                },
                Ty::ErrorUnion { set: tset, ok: tok },
            ) => {
                let c = self.ctype(to);
                let code = self.convert_error(&format!("{v}.err"), *fset, *tset);
                if **tok == Ty::Void {
                    format!("(({c}){{ .err = {code} }})")
                } else {
                    let val = self.conv(format!("{v}.val"), fok, tok);
                    format!("(({c}){{ .err = {code}, .val = {val} }})")
                }
            }
            (_, Ty::ErrorUnion { ok, .. }) => {
                let c = self.ctype(to);
                if **ok == Ty::Void {
                    format!("(({c}){{0}})")
                } else {
                    let val = self.conv(v, from, ok);
                    format!("(({c}){{ .err = 0, .val = {val} }})")
                }
            }
            (Ty::Slice(_, true), Ty::Slice(_, false)) => {
                let c = self.ctype(to);
                format!("(({c}){{ .ptr = {v}.ptr, .len = {v}.len }})")
            }
            _ => v,
        }
    }

    /// Lowers `e` and converts it to `to`.
    pub(crate) fn rv_as(&mut self, e: ExprId, to: &Ty) -> String {
        let from = self.ty_of(e);
        if let (Ty::Array(_, n), Ty::Slice(..)) = (&from, to) {
            let n = *n;
            let base = self.lv(e);
            let c = self.ctype(to);
            return format!("(({c}){{ .ptr = {base}.d, .len = {n}u }})");
        }
        let v = self.rv(e);
        self.conv(v, &from, to)
    }

    // ------------------------------------------------------------ places

    pub(crate) fn is_place(&mut self, e: ExprId) -> bool {
        match &self.ast.expr(e).kind {
            ExprKind::Paren(x) => self.is_place(*x),
            ExprKind::SelfValue => true,
            ExprKind::Ident { name, .. } => {
                self.lookup(name).is_some()
                    || matches!(self.globals.get(name), Some(Global::Static))
                    || self.self_field(name).is_some()
            }
            ExprKind::Field { base, .. } => {
                matches!(self.ty_of(*base), Ty::Struct(_)) && self.is_place(*base)
            }
            ExprKind::Index { base, .. } => match self.ty_of(*base) {
                Ty::Array(..) => self.is_place(*base),
                Ty::Slice(..) => true,
                _ => false,
            },
            _ => false,
        }
    }

    fn self_field(&self, name: &str) -> Option<String> {
        let s = self.lookup("self")?;
        if let Ty::Struct(d) = &s.ty
            && self.ck.structs[*d].fields.iter().any(|f| f.name == name)
        {
            return Some(format!("{}.{}", s.access(), ident(name)));
        }
        None
    }

    /// An lvalue for `e`; a value that is not a place is first stored in a temporary.
    pub(crate) fn lv(&mut self, e: ExprId) -> String {
        let ast = self.ast;
        match &ast.expr(e).kind {
            ExprKind::Paren(x) => self.lv(*x),
            ExprKind::Field { base, name, .. } if matches!(self.ty_of(*base), Ty::Struct(_)) => {
                let b = self.lv(*base);
                format!("{b}.{}", ident(&name.name))
            }
            ExprKind::Index { base, index } => {
                let tb = self.ty_of(*base);
                let ti = self.ty_of(*index);
                let b = self.lv(*base);
                let (data, len) = match &tb {
                    Ty::Array(_, n) => (format!("{b}.d"), format!("{n}u")),
                    _ => (format!("{b}.ptr"), format!("{b}.len")),
                };
                let idx = self.checked_index(
                    *index,
                    &ti,
                    &len,
                    matches!(tb, Ty::Array(_, n) if n > 0).then_some(&tb),
                );
                format!("{data}[{idx}]")
            }
            ExprKind::Ident { .. } | ExprKind::SelfValue => self.rv(e),
            _ => {
                let t = self.ty_of(e);
                let v = self.rv(e);
                self.spill(&t, &v)
            }
        }
    }

    /// An index expression with its bounds check.
    fn checked_index(&mut self, index: ExprId, ti: &Ty, len: &str, array: Option<&Ty>) -> String {
        if let (Some(c), Some(Ty::Array(_, n))) = (self.const_value(index), array)
            && c >= 0
            && (c as u64) < *n
        {
            return c.to_string();
        }
        let v = self.rv(index);
        match ti {
            Ty::Int { signed: true, .. } => format!("kn_idx_s((int64_t){v}, {len})"),
            _ => format!("kn_idx_u((uint64_t){v}, {len})"),
        }
    }

    /// `&place`, spelled so that a pointer parameter is passed on as it is.
    pub(crate) fn addr_of(&mut self, e: ExprId) -> String {
        let place = if self.is_place(e) {
            self.lv(e)
        } else {
            let t = self.ty_of(e);
            let v = self.rv(e);
            self.spill(&t, &v)
        };
        if let Some(inner) = place.strip_prefix("(*").and_then(|s| s.strip_suffix(')'))
            && inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return inner.to_string();
        }
        format!("&{place}")
    }

    // ------------------------------------------------------------ expressions

    pub(crate) fn rv(&mut self, e: ExprId) -> String {
        let ast = self.ast;
        let node = ast.expr(e);
        self.span = node.span;
        let ty = self.ty_of(e);
        match &node.kind {
            ExprKind::Int(v) => self.int_const(&ty, i128::from(*v)),
            ExprKind::Char(c) => self.int_const(&ty, i128::from(*c)),
            ExprKind::Float(_) => {
                self.unsupported("floating-point numbers");
                "0".into()
            }
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Null => "0".into(),
            ExprKind::Str { parts, .. } => {
                if parts.is_empty() {
                    return self.str_literal("");
                }
                if parts.iter().all(|p| matches!(p, StrPart::Lit(_))) {
                    let text: String = parts
                        .iter()
                        .map(|p| match p {
                            StrPart::Lit(s) => s.as_str(),
                            StrPart::Interp { .. } => "",
                        })
                        .collect();
                    self.str_literal(&text)
                } else {
                    self.unsupported("string interpolation outside `println`");
                    "0".into()
                }
            }
            ExprKind::RawStr(s) => {
                let s = s.clone();
                self.str_literal(&s)
            }
            ExprKind::Ident { name, .. } => self.ident_value(name),
            ExprKind::SelfValue => self
                .lookup("self")
                .map_or_else(|| "0".to_string(), |l| l.access()),
            ExprKind::Paren(x) => {
                let v = self.rv(*x);
                if v.is_empty() { v } else { format!("({v})") }
            }
            ExprKind::EnumShorthand(name) => self.enum_value(&ty, name),
            ExprKind::ErrorLit(name) => format!("KN_ERR_{name}"),
            ExprKind::AnonStruct(fields) => self.anon_struct(&ty, fields),
            ExprKind::Array(items) => self.array_literal(&ty, items),
            ExprKind::Return(v) => {
                self.do_return(*v);
                String::new()
            }
            ExprKind::Break { value, .. } => {
                self.do_break(*value);
                String::new()
            }
            ExprKind::Continue { .. } => {
                self.do_continue();
                String::new()
            }
            ExprKind::Comptime(x) => match self.ct_value(e) {
                Some(v) => v,
                None => self.rv(*x),
            },
            ExprKind::Block(_)
            | ExprKind::Unsafe(_)
            | ExprKind::If { .. }
            | ExprKind::When { .. }
            | ExprKind::Loop { .. }
            | ExprKind::While { .. }
            | ExprKind::For { .. } => {
                if matches!(ty, Ty::Void | Ty::Never) {
                    self.lower_to(e, &Dest::Discard);
                    String::new()
                } else {
                    let t = self.temp_of(&ty);
                    self.lower_to(e, &Dest::Var(t.clone(), ty));
                    t
                }
            }
            ExprKind::Unary { op, expr } => self.unary(*op, *expr, &ty, node.span),
            ExprKind::Binary { op, lhs, rhs } => self.binary(*op, *lhs, *rhs),
            ExprKind::Cast { expr, .. } => {
                let from = match self.ty_of(*expr) {
                    Ty::Qty(_) => Ty::u32(),
                    t => t,
                };
                let v = self.rv(*expr);
                self.cast(v, &from, &ty)
            }
            ExprKind::Fallback { lhs, rhs } => self.fallback(*lhs, *rhs, &ty),
            ExprKind::Catch { lhs, handler } => self.catch(*lhs, handler, &ty),
            ExprKind::Call { callee, args } => self.call_expr(e, *callee, args, true),
            ExprKind::Index { .. } => self.lv(e),
            ExprKind::Slice {
                base,
                lo,
                hi,
                inclusive,
            } => self.slice_expr(*base, *lo, *hi, *inclusive, &ty),
            ExprKind::Field { name, .. } if self.ck.c_consts.contains_key(&name.span.start) => {
                let v = self.ck.c_consts[&name.span.start];
                self.int_const(&ty, i128::from(v))
            }
            ExprKind::Field { name, .. } if self.ck.units.contains_key(&name.span.start) => {
                format!("{}u", self.ck.units[&name.span.start])
            }
            ExprKind::Field { base, name, .. }
                if matches!(self.ty_of(*base), Ty::RegVal { .. }) =>
            {
                self.reg_field_value(*base, name.span.start)
            }
            ExprKind::Field { base, name, .. } => self.field_value(*base, &name.name),
            ExprKind::OptField { base, name } => self.opt_field(*base, &name.name, &ty),
            ExprKind::Range { .. } => {
                self.unsupported("a range outside `for` and slicing");
                "0".into()
            }
            ExprKind::Tuple(_)
            | ExprKind::Fun(_)
            | ExprKind::StructType(_)
            | ExprKind::Select(_)
            | ExprKind::Lock { .. } => {
                self.unsupported("this expression");
                "0".into()
            }
        }
    }

    fn ident_value(&mut self, name: &str) -> String {
        if let Some(l) = self.lookup(name) {
            return l.access();
        }
        if let Some(f) = self.self_field(name) {
            return f;
        }
        match self.globals.get(name) {
            Some(Global::Static) => format!("kn_{name}"),
            Some(Global::Const(id)) => {
                let id = *id;
                self.const_expr(id)
            }
            _ => {
                self.unsupported("this name");
                "0".into()
            }
        }
    }

    /// The value of a `const`, written out where it is used.
    fn const_expr(&mut self, id: ItemId) -> String {
        let ItemKind::Const { ty, value, .. } = &self.ast.item(id).kind else {
            return "0".into();
        };
        let t = match ty {
            Some(t) => self.ck.type_tys[t.0 as usize].clone().unwrap_or(Ty::Err),
            None => self.ty_of(*value),
        };
        let saved = std::mem::take(&mut self.f.scopes);
        self.push_scope();
        let v = self.rv_as(*value, &t);
        self.f.scopes = saved;
        v
    }

    fn enum_value(&mut self, ty: &Ty, variant: &str) -> String {
        match ty {
            Ty::Enum(d) => {
                let c = self.ctype(ty);
                format!("(({c})KN_{}_{variant})", self.ck.enums[*d].name)
            }
            _ => {
                self.unsupported("this enum value");
                "0".into()
            }
        }
    }

    fn anon_struct(&mut self, ty: &Ty, fields: &[FieldInit]) -> String {
        let Ty::Struct(d) = ty else {
            self.unsupported("this struct literal");
            return "0".into();
        };
        let def = self.ck.structs[*d].clone();
        let mut given: Vec<(String, String)> = Vec::new();
        for f in fields {
            let Some(fd) = def.fields.iter().find(|x| x.name == f.name.name) else {
                continue;
            };
            let v = match f.value {
                Some(v) => self.rv_as(v, &fd.ty),
                None => {
                    let raw = self.ident_value(&f.name.name);
                    let from = self
                        .lookup(&f.name.name)
                        .map_or_else(|| fd.ty.clone(), |l| l.ty.clone());
                    self.conv(raw, &from, &fd.ty)
                }
            };
            given.push((f.name.name.clone(), v));
        }
        self.struct_value(*d, given)
    }

    /// `((kn_S){ .a = …, .b = … })`, filling in field defaults for anything not given.
    fn struct_value(&mut self, d: usize, mut given: Vec<(String, String)>) -> String {
        let def = self.ck.structs[d].clone();
        for f in &def.fields {
            if !given.iter().any(|(n, _)| *n == f.name)
                && let Some(x) = f.default
            {
                let v = self.default_value(x, &f.ty);
                given.push((f.name.clone(), v));
            }
        }
        let c = self.ctype(&Ty::Struct(d));
        if given.is_empty() {
            return format!("(({c}){{0}})");
        }
        // Fields are written in declaration order.
        let mut parts = Vec::new();
        for f in &def.fields {
            if let Some((_, v)) = given.iter().find(|(n, _)| *n == f.name) {
                parts.push(format!(".{} = {v}", ident(&f.name)));
            }
        }
        format!("(({c}){{ {} }})", parts.join(", "))
    }

    /// A default written in a declaration, lowered where it is used but without the caller's names.
    fn default_value(&mut self, e: ExprId, ty: &Ty) -> String {
        let saved = std::mem::take(&mut self.f.scopes);
        self.push_scope();
        let v = self.rv_as(e, ty);
        self.f.scopes = saved;
        v
    }

    fn array_literal(&mut self, ty: &Ty, items: &[ExprId]) -> String {
        let Ty::Array(elem, _) = ty else {
            self.unsupported("this array literal");
            return "0".into();
        };
        let c = self.ctype(ty);
        if items.is_empty() {
            return format!("(({c}){{0}})");
        }
        let mut parts = Vec::new();
        for &i in items {
            parts.push(self.rv_as(i, elem));
        }
        format!("(({c}){{ .d = {{ {} }} }})", parts.join(", "))
    }

    fn field_value(&mut self, base: ExprId, name: &str) -> String {
        let tb = self.ty_of(base);
        match &tb {
            // `p.GP25` is the pin's number; the pin's mode lives only in its type.
            Ty::Peripherals => {
                let n = name.trim_start_matches("GP");
                format!("((uint8_t){n}u)")
            }
            Ty::TypeVal(inner) => match &**inner {
                Ty::Enum(_) => self.enum_value(inner, name),
                Ty::ErrorSet(_) => format!("KN_ERR_{name}"),
                _ => {
                    self.unsupported("this member");
                    "0".into()
                }
            },
            Ty::Struct(_) => {
                let b = self.rv(base);
                format!("{b}.{}", ident(name))
            }
            Ty::Array(_, n) if name == "len" => format!("((uint32_t){n}u)"),
            Ty::Slice(..) if name == "len" => {
                let b = self.rv(base);
                format!("{b}.len")
            }
            _ => {
                self.unsupported("this member");
                "0".into()
            }
        }
    }

    fn opt_field(&mut self, base: ExprId, name: &str, res_ty: &Ty) -> String {
        let tb = self.ty_of(base);
        let Ty::Optional(inner) = &tb else {
            self.unsupported("this `?.`");
            return "0".into();
        };
        let Ty::Struct(d) = &**inner else {
            self.unsupported("`?.` on this type");
            return "0".into();
        };
        let Some(ft) = self.ck.structs[*d]
            .fields
            .iter()
            .find(|f| f.name == name)
            .map(|f| f.ty.clone())
        else {
            self.unsupported("`?.` on a method");
            return "0".into();
        };
        let b = self.rv(base);
        let t = self.spill(&tb, &b);
        let res = self.temp_of(res_ty);
        self.line(&format!("if ({t}.has) {{"));
        self.indent += 1;
        let v = self.conv(format!("{t}.val.{}", ident(name)), &ft, res_ty);
        self.line(&format!("{res} = {v};"));
        self.indent -= 1;
        self.line("}");
        res
    }

    fn slice_expr(
        &mut self,
        base: ExprId,
        lo: Option<ExprId>,
        hi: Option<ExprId>,
        inclusive: bool,
        res: &Ty,
    ) -> String {
        let tb = self.ty_of(base);
        let b = self.lv(base);
        let (data, len) = match &tb {
            Ty::Array(_, n) => (format!("{b}.d"), format!("{n}u")),
            _ => (format!("{b}.ptr"), format!("{b}.len")),
        };
        let lo_s = match lo {
            Some(x) => {
                let t = self.ty_of(x);
                self.checked_index(x, &t, "UINT32_MAX", None)
            }
            None => "0u".into(),
        };
        let hi_s = match hi {
            Some(x) => {
                let t = self.ty_of(x);
                let i = self.checked_index(x, &t, "UINT32_MAX", None);
                if inclusive { format!("{i} + 1u") } else { i }
            }
            None => len.clone(),
        };
        let lo_v = self.spill(&Ty::u32(), &lo_s);
        let hi_v = self.spill(&Ty::u32(), &hi_s);
        self.line(&format!("kn_check_range({lo_v}, {hi_v}, {len});"));
        let c = self.ctype(res);
        format!("(({c}){{ .ptr = {data} + {lo_v}, .len = {hi_v} - {lo_v} }})")
    }

    // ------------------------------------------------------------ operators

    fn unary(&mut self, op: UnOp, x: ExprId, ty: &Ty, _span: Span) -> String {
        match op {
            UnOp::Neg => {
                if let ExprKind::Int(v) = self.ast.expr(x).kind {
                    return self.int_const(ty, -i128::from(v));
                }
                let v = self.rv(x);
                match ty {
                    Ty::Int { .. } => {
                        let h = self.int_helper("neg", ty);
                        format!("{h}({v})")
                    }
                    _ => format!("(-{v})"),
                }
            }
            UnOp::Not => {
                let v = self.rv(x);
                format!("(!{v})")
            }
            UnOp::BitNot => {
                let v = self.rv(x);
                let h = self.int_helper("not", ty);
                format!("{h}({v})")
            }
            UnOp::Try => self.try_expr(x),
            UnOp::Await => {
                self.unsupported("`await`");
                "0".into()
            }
        }
    }

    /// The type both operands of a binary operator have.
    fn operand_ty(&mut self, l: ExprId, r: ExprId) -> Ty {
        let tl = self.ty_of(l);
        let tr = self.ty_of(r);
        match (&tl, &tr) {
            (Ty::Never | Ty::Null | Ty::ErrorLit(_), t) => t.clone(),
            (t, _) => t.clone(),
        }
    }

    /// Lowers two operands in order. If the second needs statements, the first is copied to a
    /// temporary before them so it is still read first.
    fn operands(&mut self, l: ExprId, r: ExprId, tl: &Ty, tr: &Ty) -> (String, String) {
        let a = self.rv_as(l, tl);
        let mark = self.out.len();
        let b = self.rv_as(r, tr);
        if self.out.len() > mark && self.const_value(l).is_none() && !a.is_empty() {
            let name = self.new_tmp();
            let c = self.ctype(tl);
            let pad = "    ".repeat(self.indent);
            self.out
                .insert_str(mark, &format!("{pad}{c} {name} = {a};\n"));
            return (name, b);
        }
        (a, b)
    }

    fn binary(&mut self, op: BinOp, l: ExprId, r: ExprId) -> String {
        use BinOp::*;
        match op {
            And | Or => return self.logical(op, l, r),
            Shl | Shr => return self.shift(op, l, r),
            _ => {}
        }
        // Ohm's law mixes two kinds of quantity and rescales: mV / ohm is 1000 uA.
        if let Some(text) = self.ohms_law(op, l, r) {
            return text;
        }
        // A quantity is a `u32` here; the checker has already matched the dimensions.
        let t = match self.operand_ty(l, r) {
            Ty::Qty(_) => Ty::u32(),
            t => t,
        };
        let tl = self.ty_of(l);
        let tr = self.ty_of(r);
        // `opt == null`
        if matches!(op, Eq | Ne) && (matches!(tl, Ty::Null) || matches!(tr, Ty::Null)) {
            let (opt, ty) = if matches!(tl, Ty::Null) {
                (r, &tr)
            } else {
                (l, &tl)
            };
            let _ = ty;
            let v = self.rv(opt);
            return if op == Eq {
                format!("(!{v}.has)")
            } else {
                format!("{v}.has")
            };
        }
        let (a, b) = self.operands(l, r, &t, &t);
        let sym = match op {
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Gt => ">",
            Le => "<=",
            Ge => ">=",
            _ => "",
        };
        if !sym.is_empty() {
            return format!("({a} {sym} {b})");
        }
        match &t {
            Ty::Int { .. } => {
                let (name, bit) = match op {
                    Add => (Some("add"), None),
                    Sub => (Some("sub"), None),
                    Mul => (Some("mul"), None),
                    Div => (Some("div"), None),
                    Rem => (Some("rem"), None),
                    AddSat => (Some("addsat"), None),
                    SubSat => (Some("subsat"), None),
                    MulSat => (Some("mulsat"), None),
                    BitAnd => (None, Some("&")),
                    BitOr => (None, Some("|")),
                    BitXor => (None, Some("^")),
                    _ => (None, None),
                };
                if let Some(n) = name {
                    let h = self.int_helper(n, &t);
                    format!("{h}({a}, {b})")
                } else if let Some(s) = bit {
                    let c = self.ctype(&t);
                    format!("(({c})({a} {s} {b}))")
                } else {
                    "0".into()
                }
            }
            _ => {
                self.unsupported("this operator on this type");
                "0".into()
            }
        }
    }

    fn ohms_law(&mut self, op: BinOp, l: ExprId, r: ExprId) -> Option<String> {
        use kiln_check::Dim::{Current, Resistance, Voltage};
        let (tl, tr) = (self.ty_of(l), self.ty_of(r));
        let u = Ty::u32();
        let mul = self.int_helper("mul", &u);
        let div = self.int_helper("div", &u);
        match (op, tl, tr) {
            (BinOp::Div, Ty::Qty(Voltage), Ty::Qty(Resistance | Current)) => {
                let (a, b) = self.operands(l, r, &u, &u);
                Some(format!("{div}({mul}({a}, 1000u), {b})"))
            }
            (BinOp::Mul, Ty::Qty(Current), Ty::Qty(Resistance))
            | (BinOp::Mul, Ty::Qty(Resistance), Ty::Qty(Current)) => {
                let (a, b) = self.operands(l, r, &u, &u);
                Some(format!("{div}({mul}({a}, {b}), 1000u)"))
            }
            _ => None,
        }
    }

    fn logical(&mut self, op: BinOp, l: ExprId, r: ExprId) -> String {
        let a = self.rv(l);
        let (stmts, b) = self.capture(|g| g.rv(r));
        let sym = if op == BinOp::And { "&&" } else { "||" };
        if stmts.is_empty() {
            return format!("({a} {sym} {b})");
        }
        // The right side has statements, so it may only run when the left side asks for it.
        let t = self.spill(&Ty::Bool, &a);
        let test = if op == BinOp::And {
            t.clone()
        } else {
            format!("!{t}")
        };
        self.line(&format!("if ({test}) {{"));
        self.out.push_str(&indent_text(&stmts, 1));
        self.indent += 1;
        self.line(&format!("{t} = {b};"));
        self.indent -= 1;
        self.line("}");
        t
    }

    fn shift(&mut self, op: BinOp, l: ExprId, r: ExprId) -> String {
        let tl = self.ty_of(l);
        let tr = self.ty_of(r);
        let bits = match &tl {
            Ty::Int { bits, .. } => *bits,
            _ => 32,
        };
        let (a, b) = self.operands(l, r, &tl, &tr);
        let amount = match &tr {
            Ty::Int { signed: true, .. } => format!("kn_shamt_s((int64_t){b}, {bits}u)"),
            _ => format!("kn_shamt_u((uint64_t){b}, {bits}u)"),
        };
        let h = self.int_helper(if op == BinOp::Shl { "shl" } else { "shr" }, &tl);
        format!("{h}({a}, {amount})")
    }

    /// `expr as T`.
    pub(crate) fn cast(&mut self, v: String, from: &Ty, to: &Ty) -> String {
        if from == to {
            return v;
        }
        match to {
            Ty::Int { signed, bits } => {
                let c = ints::container(*signed, *bits);
                let cb = ints::container_bits(*bits);
                if u32::from(*bits) == cb {
                    return format!("(({c}){v})");
                }
                if *signed {
                    let f = if cb == 64 { "kn_sext64" } else { "kn_sext32" };
                    let u = if cb == 64 { "uint64_t" } else { "uint32_t" };
                    format!("(({c}){f}(({u}){v}, {bits}u))")
                } else {
                    let (u, mask) = if cb == 64 {
                        ("uint64_t", format!("UINT64_C({})", (1u128 << bits) - 1))
                    } else {
                        ("uint32_t", format!("{}u", (1u128 << bits) - 1))
                    };
                    format!("(({c})(({u}){v} & {mask}))")
                }
            }
            _ => {
                self.unsupported("this conversion");
                "0".into()
            }
        }
    }

    // ------------------------------------------------------------ errors and optionals

    fn try_expr(&mut self, x: ExprId) -> String {
        let t = self.ty_of(x);
        let Ty::ErrorUnion { set, ok } = &t else {
            self.unsupported("`try` on this value");
            return "0".into();
        };
        let (set, ok) = (*set, (**ok).clone());
        let v = self.rv(x);
        let tmp = self.spill(&t, &v);
        self.line(&format!("if ({tmp}.err != 0) {{"));
        self.indent += 1;
        let fn_set = match &self.f.ret {
            Ty::ErrorUnion { set, .. } => *set,
            _ => None,
        };
        let code = self.convert_error(&format!("{tmp}.err"), set, fn_set);
        self.return_error(&code);
        self.indent -= 1;
        self.line("}");
        self.f.dead = false;
        if ok == Ty::Void {
            String::new()
        } else {
            format!("{tmp}.val")
        }
    }

    fn fallback(&mut self, l: ExprId, r: ExprId, res_ty: &Ty) -> String {
        let tl = self.ty_of(l);
        let v = self.rv(l);
        let t = self.spill(&tl, &v);
        let cond = match &tl {
            Ty::Optional(_) => format!("{t}.has"),
            _ => format!("{t}.err == 0"),
        };
        let res = self.temp_of(res_ty);
        self.line(&format!("if ({cond}) {{"));
        self.indent += 1;
        self.line(&format!("{res} = {t}.val;"));
        self.indent -= 1;
        self.line("} else {");
        self.indent += 1;
        self.lower_to(r, &Dest::Var(res.clone(), res_ty.clone()));
        self.indent -= 1;
        self.line("}");
        self.f.dead = false;
        res
    }

    fn catch(&mut self, l: ExprId, handler: &CatchHandler, res_ty: &Ty) -> String {
        let tl = self.ty_of(l);
        let Ty::ErrorUnion { set, ok } = &tl else {
            self.unsupported("`catch` on this value");
            return "0".into();
        };
        let (set, ok) = (*set, (**ok).clone());
        let v = self.rv(l);
        let t = self.spill(&tl, &v);
        let has_value = ok != Ty::Void;
        let res = if has_value {
            self.temp_of(res_ty)
        } else {
            String::new()
        };
        self.line(&format!("if ({t}.err != 0) {{"));
        self.indent += 1;
        self.push_scope();
        if let Some(b) = &handler.binding {
            let ety = set.map_or(Ty::ErrorLit(String::new()), Ty::ErrorSet);
            let c = self.declare(&b.name, &ety, false);
            self.line(&format!("uint16_t {c} KN_UNUSED = {t}.err;"));
        }
        let dest = if has_value {
            Dest::Var(res.clone(), res_ty.clone())
        } else {
            Dest::Discard
        };
        self.lower_to(handler.body, &dest);
        self.pop_scope();
        self.indent -= 1;
        if has_value {
            self.line("} else {");
            self.indent += 1;
            self.line(&format!("{res} = {t}.val;"));
            self.indent -= 1;
        }
        self.line("}");
        if has_value {
            // The value may be thrown away (`f() catch e { … }` as a statement); the strict
            // warning flags reject a temporary that is set and never read.
            self.line(&format!("(void){res};"));
        }
        self.f.dead = false;
        res
    }

    // ------------------------------------------------------------ calls

    /// Lowers a call. With `want` false the result, if any, is discarded.
    pub(crate) fn call_expr(
        &mut self,
        e: ExprId,
        callee: ExprId,
        args: &[Arg],
        want: bool,
    ) -> String {
        let ast = self.ast;
        self.span = ast.expr(e).span;
        let ct = self.ty_of(callee);
        let ret = self.ty_of(e);
        match ct {
            Ty::FunItem(f) => {
                let Some(name) = self.fun_names.get(&f).cloned() else {
                    return self.builtin_call(f, args);
                };
                let sig = self.ck.funs[f].clone();
                let defaults = self.param_defaults(f);
                let vals = self.gather_args(&sig.params, &defaults, args);
                self.finish_call(&format!("{name}({})", vals.join(", ")), &ret, want)
            }
            Ty::RegFn(..) => self.reg_call(e, args, want),
            Ty::PinFn(..) => self.pin_call(e, callee, want),
            Ty::TakeFn => "((uint8_t)0u)".into(),
            Ty::CFun(m, f) => self.c_call(e, m, f, args, want),
            Ty::Method(f) => {
                let Some(name) = self.fun_names.get(&f).cloned() else {
                    self.unsupported("this method");
                    return "0".into();
                };
                let sig = self.ck.funs[f].clone();
                let self_ty = sig.self_ty.clone().unwrap_or(Ty::Err);
                let by_ptr = sig.self_mode == SelfMode::Mut
                    || (sig.self_mode == SelfMode::Plain && by_pointer(&self_ty));
                let recv = match &ast.expr(callee).kind {
                    ExprKind::Field { base, .. } => {
                        if by_ptr {
                            self.addr_of(*base)
                        } else {
                            self.rv_as(*base, &self_ty)
                        }
                    }
                    _ => match self.lookup("self").cloned() {
                        Some(l) if by_ptr && l.deref => l.c,
                        Some(l) if by_ptr => format!("&{}", l.c),
                        Some(l) => l.access(),
                        None => "0".into(),
                    },
                };
                let defaults = self.param_defaults(f);
                let mut vals = vec![recv];
                vals.extend(self.gather_args(&sig.params, &defaults, args));
                self.finish_call(&format!("{name}({})", vals.join(", ")), &ret, want)
            }
            Ty::TypeVal(inner) => match *inner {
                Ty::Struct(d) => {
                    let fields = self.ck.structs[d].fields.clone();
                    let params: Vec<ParamSig> = fields
                        .iter()
                        .map(|f| ParamSig {
                            name: f.name.clone(),
                            ty: f.ty.clone(),
                            conv: Convention::Borrowed,
                            has_default: f.default.is_some(),
                        })
                        .collect();
                    // Defaults are filled in by `struct_value`.
                    let none = vec![None; params.len()];
                    let slots = self.gather_slots(&params, &none, args, false);
                    let given: Vec<(String, String)> = fields
                        .iter()
                        .zip(slots)
                        .filter_map(|(f, s)| s.map(|v| (f.name.clone(), v)))
                        .collect();
                    self.struct_value(d, given)
                }
                _ => {
                    self.unsupported("this call");
                    "0".into()
                }
            },
            _ => {
                if let ExprKind::Field { base, name, .. } = &ast.expr(callee).kind
                    && let ExprKind::Ident { name: b, .. } = &ast.expr(*base).kind
                    && b == "log"
                    && let Some(level) = log_level(&name.name)
                {
                    self.print_call(args, Some(level));
                    return String::new();
                }
                self.unsupported("this call");
                "0".into()
            }
        }
    }

    fn param_defaults(&self, f: usize) -> Vec<Option<ExprId>> {
        match self.fun_decls.get(&f) {
            Some(d) => d.params.iter().map(|p| p.default).collect(),
            None => Vec::new(),
        }
    }

    pub(crate) fn finish_call(&mut self, text: &str, ret: &Ty, want: bool) -> String {
        match ret {
            Ty::Void => {
                self.line(&format!("{text};"));
                String::new()
            }
            Ty::Never => {
                self.line(&format!("{text};"));
                self.f.dead = true;
                String::new()
            }
            _ if want => self.spill(ret, text),
            _ => {
                self.line(&format!("{text};"));
                String::new()
            }
        }
    }

    fn gather_args(
        &mut self,
        params: &[ParamSig],
        defaults: &[Option<ExprId>],
        args: &[Arg],
    ) -> Vec<String> {
        let slots = self.gather_slots(params, defaults, args, true);
        slots
            .into_iter()
            .map(|s| s.unwrap_or_else(|| "0".into()))
            .collect()
    }

    /// Lowers the arguments in source order and arranges them by parameter. A parameter nobody
    /// passed takes its default when `fill_defaults` is set.
    fn gather_slots(
        &mut self,
        params: &[ParamSig],
        defaults: &[Option<ExprId>],
        args: &[Arg],
        fill_defaults: bool,
    ) -> Vec<Option<String>> {
        let mut slots: Vec<Option<String>> = vec![None; params.len()];
        let mut next = 0usize;
        for a in args {
            let idx = match &a.name {
                Some(n) => params.iter().position(|p| p.name == n.name),
                None => {
                    while next < params.len() && slots[next].is_some() {
                        next += 1;
                    }
                    (next < params.len()).then_some(next)
                }
            };
            let Some(i) = idx else { continue };
            let v = self.arg_value(&params[i], a);
            slots[i] = Some(v);
        }
        if fill_defaults {
            for (i, p) in params.iter().enumerate() {
                if slots[i].is_none()
                    && let Some(Some(d)) = defaults.get(i)
                {
                    let ty = p.ty.clone();
                    let v = self.default_value(*d, &ty);
                    slots[i] = Some(if p.conv == Convention::Inout || by_pointer(&p.ty) {
                        let t = self.spill(&ty, &v);
                        format!("&{t}")
                    } else {
                        v
                    });
                }
            }
        }
        slots
    }

    fn arg_value(&mut self, p: &ParamSig, a: &Arg) -> String {
        if p.conv == Convention::Inout || (p.conv == Convention::Borrowed && by_pointer(&p.ty)) {
            self.addr_of(a.value)
        } else {
            self.rv_as(a.value, &p.ty)
        }
    }

    fn builtin_call(&mut self, f: usize, args: &[Arg]) -> String {
        let name = self.ck.funs[f].name.clone();
        match name.as_str() {
            "println" => {
                self.print_call(args, None);
                String::new()
            }
            "assert" => {
                if let Some(a) = args.first() {
                    let c = self.rv(a.value);
                    self.line(&format!("if (!({})) {{", crate::stmts::bare(&c)));
                    self.indent += 1;
                    self.line("kn_panic(\"assertion failed\");");
                    self.indent -= 1;
                    self.line("}");
                }
                String::new()
            }
            "delay" => {
                if let Some(a) = args.first() {
                    let d = self.rv_as(a.value, &Ty::Qty(kiln_check::Dim::Time));
                    self.line(&format!("kn_rt_delay_us({d});"));
                }
                String::new()
            }
            "panic" => {
                if let Some(a) = args.first() {
                    let s = self.rv(a.value);
                    let t = self.spill(&Ty::Slice(Box::new(Ty::u8()), false), &s);
                    self.line(&format!("kn_panic_bytes({t}.ptr, {t}.len);"));
                }
                self.f.dead = true;
                String::new()
            }
            _ => {
                self.unsupported("this built-in function");
                "0".into()
            }
        }
    }
}

fn log_level(name: &str) -> Option<&'static str> {
    match name {
        "debug" => Some("debug"),
        "info" => Some("info"),
        "warn" => Some("warn"),
        "error" => Some("error"),
        _ => None,
    }
}

/// Indents each line of already-formatted text by `levels` more steps.
pub(crate) fn indent_text(text: &str, levels: usize) -> String {
    let pad = "    ".repeat(levels);
    let mut out = String::new();
    for l in text.lines() {
        if l.starts_with('#') || l.is_empty() {
            out.push_str(l);
        } else {
            out.push_str(&pad);
            out.push_str(l);
        }
        out.push('\n');
    }
    out
}
