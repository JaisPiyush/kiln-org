//! Expressions and patterns.

use crate::v0::unsupported;
use crate::*;
use kiln_resolve::SymKind;
use std::collections::BTreeSet;

/// Looks through `T?` and `E!T` so a literal can take the type of what it will be wrapped in.
fn peel(t: Option<&Ty>) -> Option<&Ty> {
    match t? {
        Ty::Optional(inner) => peel(Some(inner)),
        Ty::ErrorUnion { ok, .. } => peel(Some(ok)),
        other => Some(other),
    }
}

/// What a `when` has covered so far.
#[derive(Default)]
struct Coverage {
    variants: BTreeSet<String>,
    bools: [bool; 2],
    null: bool,
    catch_all: bool,
}

impl Checker<'_> {
    pub(crate) fn check_expr(&mut self, e: ExprId, expected: Option<&Ty>) -> Ty {
        let ty = self.check_expr_inner(e, expected);
        self.expr_types[e.0 as usize] = ty.clone();
        ty
    }

    pub(crate) fn span_of(&self, e: ExprId) -> Span {
        self.ast.expr(e).span
    }

    // ------------------------------------------------------------ literals

    fn int_literal(&mut self, span: Span, v: i128, expected: Option<&Ty>) -> Ty {
        match peel(expected) {
            Some(t @ Ty::Int { signed, bits }) => {
                let (lo, hi) = int_range(*signed, *bits);
                if v < lo || v > hi {
                    let msg = format!("`{v}` does not fit in {} ({lo} to {hi})", self.show(t));
                    self.err_help("E0304", span, msg, "use a wider type, or a smaller value");
                }
                t.clone()
            }
            _ => Ty::IntLit,
        }
    }

    /// Checks that an integer-valued expression fits `ty`, when its value is known.
    pub(crate) fn lit_fits(&mut self, e: ExprId, ty: &Ty) {
        if let (Some(v), Ty::Int { signed, bits }) = (self.const_int(e), ty) {
            let (lo, hi) = int_range(*signed, *bits);
            if v < lo || v > hi {
                let msg = format!("`{v}` does not fit in {} ({lo} to {hi})", self.show(ty));
                let span = self.span_of(e);
                self.err_help("E0304", span, msg, "use a wider type, or a smaller value");
            }
        }
    }

    // ------------------------------------------------------------ names

    pub(crate) fn item_type(&mut self, item: ItemId) -> Ty {
        match self.item_tys.get(&item) {
            Some(Some(t)) => return t.clone(),
            Some(None) => {
                let span = self.ast.item(item).span;
                self.err("E0305", span, "this constant depends on itself");
                return Ty::Err;
            }
            None => {}
        }
        self.item_tys.insert(item, None);
        let ast = self.ast;
        // Evaluate in a clean context so the caller's locals are not visible.
        let scopes = std::mem::take(&mut self.scopes);
        let ctx = std::mem::take(&mut self.ctx);
        let ty = match &ast.item(item).kind {
            ItemKind::Const { ty, value, .. } => {
                let declared = ty.map(|t| self.resolve_type(t));
                let found = self.check_expr(*value, declared.as_ref());
                match declared {
                    Some(d) => {
                        let sp = self.span_of(*value);
                        self.coerce(sp, &found, &d);
                        d
                    }
                    None => self.default_binding(*value, found),
                }
            }
            ItemKind::Static { ty, .. } => self.resolve_type(*ty),
            _ => Ty::Err,
        };
        self.scopes = scopes;
        self.ctx = ctx;
        self.item_tys.insert(item, Some(ty.clone()));
        ty
    }

    /// The type a binding gets from its initialiser when no type is written.
    pub(crate) fn default_binding(&mut self, value: ExprId, found: Ty) -> Ty {
        let span = self.span_of(value);
        match found {
            Ty::Null => {
                self.err_help(
                    "E0305",
                    span,
                    "cannot tell the type of `null`",
                    "write the type: `val x: u8? = null`",
                );
                Ty::Err
            }
            Ty::ErrorLit(_) => {
                self.err_help(
                    "E0305",
                    span,
                    "cannot tell the error set of this value",
                    "write the type of the binding",
                );
                Ty::Err
            }
            Ty::Void => {
                self.err("E0302", span, "this expression has no value to store");
                Ty::Err
            }
            Ty::Never => Ty::Err,
            other => other.defaulted(),
        }
    }

    fn check_ident(&mut self, e: ExprId, name: &str, span: Span, expected: Option<&Ty>) -> Ty {
        if let Some(l) = self.lookup_local(name) {
            let (ty, open) = (l.ty.clone(), l.open);
            if let Some(i) = open {
                self.open_lits[i].uses.push(e);
                if let Some(exp) = peel(expected) {
                    self.fix_open(e, exp);
                    return self.lookup_local(name).map_or(ty, |l| l.ty.clone());
                }
            }
            return ty;
        }
        if let Some(t) = self.self_field(name) {
            return t;
        }
        if let Some(self_ty) = self.ctx.last().and_then(|c| c.self_ty.clone()) {
            let key = self.type_key(&self_ty);
            if let Some(&f) = self.methods.get(&key).and_then(|m| m.get(name)) {
                return Ty::Method(f);
            }
        }
        if let Some(kind) = self.module_kind(name) {
            return match kind {
                SymKind::Fun(item) => self
                    .fun_of_item
                    .get(&item)
                    .map_or(Ty::Err, |&f| Ty::FunItem(f)),
                SymKind::Struct(item) => Ty::TypeVal(Box::new(Ty::Struct(self.item_def[&item]))),
                SymKind::Enum(item) => Ty::TypeVal(Box::new(Ty::Enum(self.item_def[&item]))),
                SymKind::ErrorSet(item) => {
                    Ty::TypeVal(Box::new(Ty::ErrorSet(self.item_def[&item])))
                }
                SymKind::Const(item) | SymKind::Static(item) => self.item_type(item),
                SymKind::Import if self.board_names.contains(name) => {
                    Ty::TypeVal(Box::new(Ty::Peripherals))
                }
                SymKind::Import => self
                    .svd_chip(name)
                    .map(Ty::Chip)
                    .or_else(|| self.cmod_alias.get(name).map(|&m| Ty::CMod(m)))
                    .unwrap_or(Ty::Unknown),
                SymKind::App(_) => Ty::Unknown,
            };
        }
        if let Some(&f) = self.builtins.get(name) {
            return Ty::FunItem(f);
        }
        if name == "log" {
            return Ty::Unknown;
        }
        let mut probe = String::new();
        probe.push_str(name);
        if let Ok(t) = self.try_prim(&probe) {
            return Ty::TypeVal(Box::new(t));
        }
        self.err("E0303", span, format!("cannot find `{name}` in this scope"));
        Ty::Err
    }

    /// Looks a name up where no expression exists, as in the `.{ x }` shorthand.
    fn check_ident_by_name(&mut self, name: &str, span: Span) -> Ty {
        if let Some(l) = self.lookup_local(name) {
            return l.ty.clone().defaulted();
        }
        self.check_ident(ExprId(0), name, span, None)
    }

    fn try_prim(&mut self, name: &str) -> Result<Ty, ()> {
        let before = self.diags.len();
        let id = Ident {
            name: name.to_string(),
            span: Span::default(),
        };
        // Primitive names only: anything else would report an error, which we discard.
        let ty = match name {
            "bool" | "usize" | "isize" | "f32" | "f64" => {
                self.resolve_path_type(&[id], &[], Span::default())
            }
            n if n.len() > 1 && (n.starts_with('u') || n.starts_with('i')) => {
                self.resolve_path_type(&[id], &[], Span::default())
            }
            _ => return Err(()),
        };
        let failed = self.diags.len() > before;
        self.diags.truncate(before);
        if failed || ty.is_poison() {
            Err(())
        } else {
            Ok(ty)
        }
    }

    // ------------------------------------------------------------ places

    /// Checks that `e` names something that may be changed, reporting why not.
    pub(crate) fn check_place(&mut self, e: ExprId) {
        let ast = self.ast;
        let node = ast.expr(e);
        match &node.kind {
            ExprKind::Paren(x) => self.check_place(*x),
            ExprKind::Ident { name, .. } => {
                if let Some(l) = self.lookup_local(name) {
                    match l.kind {
                        LocalKind::Var | LocalKind::ParamInout | LocalKind::ParamOwned => {}
                        LocalKind::Val => self.err_help(
                            "E0340",
                            node.span,
                            format!("cannot change `{name}` because it is declared with `val`"),
                            "declare it with `var` instead",
                        ),
                        LocalKind::ParamBorrowed => self.err_help(
                            "E0341",
                            node.span,
                            format!(
                                "cannot change `{name}` because parameters are borrowed read-only"
                            ),
                            "mark the parameter `inout` and pass it with `&`",
                        ),
                    }
                } else if self.self_field(name).is_some() {
                    self.check_self_mut(node.span, name);
                } else {
                    match self.module_kind(name) {
                        Some(SymKind::Static(item)) => {
                            if let ItemKind::Static { mutable: false, .. } = ast.item(item).kind {
                                self.err_help(
                                    "E0343",
                                    node.span,
                                    format!("`{name}` is a `static`, which cannot change"),
                                    "declare it `static mut`",
                                );
                            }
                        }
                        Some(SymKind::Const(_)) => self.err(
                            "E0340",
                            node.span,
                            format!("`{name}` is a constant and cannot change"),
                        ),
                        Some(SymKind::Import) | None => {}
                        Some(_) => self.err("E0344", node.span, "this cannot be assigned to"),
                    }
                }
            }
            ExprKind::SelfValue => self.check_self_mut(node.span, "self"),
            ExprKind::Field { base, .. } => self.check_place(*base),
            ExprKind::Index { base, .. } => match self.expr_types[base.0 as usize].clone() {
                Ty::Slice(_, true) => {}
                Ty::Slice(_, false) => self.err_help(
                    "E0345",
                    node.span,
                    "cannot write through a read-only `Slice`",
                    "take a `MutSlice` parameter instead",
                ),
                _ => self.check_place(*base),
            },
            _ => {
                if !self.expr_types[e.0 as usize].is_poison() {
                    self.err("E0344", node.span, "this expression cannot be assigned to");
                }
            }
        }
    }

    fn check_self_mut(&mut self, span: Span, what: &str) {
        if let Some(c) = self.ctx.last()
            && c.self_ty.is_some()
            && c.self_mode == SelfMode::Plain
        {
            self.err_help(
                "E0342",
                span,
                format!("`{what}` is part of a value this method only reads"),
                "mark the method `mut fun` so it may change fields",
            );
        }
    }

    // ------------------------------------------------------------ the main match

    fn check_expr_inner(&mut self, e: ExprId, expected: Option<&Ty>) -> Ty {
        let ast = self.ast;
        let node = ast.expr(e);
        let span = node.span;
        match &node.kind {
            ExprKind::Int(v) => self.int_literal(span, *v as i128, expected),
            ExprKind::Float(_) => match peel(expected) {
                Some(t @ Ty::Float(_)) => t.clone(),
                _ => Ty::FloatLit,
            },
            ExprKind::Char(c) => match peel(expected) {
                Some(t @ Ty::Int { .. }) => self.int_literal(span, *c as i128, Some(t)),
                _ if *c < 128 => Ty::u8(),
                _ => Ty::u32(),
            },
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Null => Ty::Null,
            ExprKind::Str { parts, c } => {
                for p in parts {
                    if let StrPart::Interp {
                        expr: ExprIdOrErr::Ok(x),
                        ..
                    } = p
                    {
                        self.check_expr(*x, None);
                    }
                }
                if *c {
                    unsupported(&mut self.diags, span, "C strings");
                    Ty::Unknown
                } else {
                    Ty::Slice(Box::new(Ty::u8()), false)
                }
            }
            ExprKind::RawStr(_) => Ty::Slice(Box::new(Ty::u8()), false),
            ExprKind::Ident { name, .. } => self.check_ident(e, name, span, expected),
            ExprKind::SelfValue => match self.ctx.last().and_then(|c| c.self_ty.clone()) {
                Some(t) => t,
                None => {
                    self.err("E0303", span, "`self` only exists inside methods");
                    Ty::Err
                }
            },
            ExprKind::Paren(x) => self.check_expr(*x, expected),
            ExprKind::Tuple(_) | ExprKind::Fun(_) | ExprKind::StructType(_) => Ty::Unknown,
            ExprKind::EnumShorthand(name) => match peel(expected) {
                Some(Ty::Enum(d)) => {
                    let d = *d;
                    if !self.enums[d].variants.contains(name) {
                        self.err(
                            "E0308",
                            span,
                            format!("enum `{}` has no variant `{name}`", self.enums[d].name),
                        );
                        return Ty::Err;
                    }
                    Ty::Enum(d)
                }
                Some(t) if t.is_poison() => Ty::Unknown,
                Some(t) => {
                    let msg = format!("`.{name}` is not a value of {}", self.show(t));
                    self.err("E0302", span, msg);
                    Ty::Err
                }
                None => {
                    self.err_help(
                        "E0305",
                        span,
                        format!("cannot tell which enum `.{name}` belongs to"),
                        "write the enum name, as in `Mode.Idle`, or give the binding a type",
                    );
                    Ty::Err
                }
            },
            ExprKind::AnonStruct(fields) => match peel(expected) {
                Some(Ty::Struct(d)) => {
                    let d = *d;
                    self.check_anon_struct(d, fields, span);
                    Ty::Struct(d)
                }
                Some(t) if t.is_poison() => Ty::Unknown,
                _ => {
                    self.err_help(
                        "E0305",
                        span,
                        "cannot tell which struct `.{ … }` builds",
                        "write the struct name, as in `Config(baud: 9600)`, or give the binding a type",
                    );
                    Ty::Err
                }
            },
            ExprKind::Array(items) => self.check_array(items, expected, span),
            ExprKind::ErrorLit(name) => Ty::ErrorLit(name.clone()),
            ExprKind::Return(v) => {
                self.check_return(*v, span);
                Ty::Never
            }
            ExprKind::Break { value, .. } => {
                self.check_break(*value, span);
                Ty::Never
            }
            ExprKind::Continue { .. } => {
                if self.ctx.last().is_none_or(|c| c.loops.is_empty()) {
                    self.err("E0312", span, "`continue` is only allowed inside a loop");
                }
                Ty::Never
            }
            ExprKind::Unsafe(b) => self.check_block(b, expected),
            ExprKind::Comptime(x) => self.check_expr(*x, expected),
            ExprKind::Block(b) => self.check_block(b, expected),
            ExprKind::If { cond, then, els } => self.check_if(cond, then, *els, expected),
            ExprKind::When { subject, arms } => self.check_when(*subject, arms, expected, span),
            ExprKind::Loop { body, .. } => {
                let pins = self.pin_uses.clone();
                self.push_loop(true);
                self.check_block(body, None);
                let l = self.pop_loop();
                self.pins_in_loop(&pins);
                if l.has_break {
                    l.break_ty.unwrap_or(Ty::Void)
                } else {
                    Ty::Never
                }
            }
            ExprKind::While { cond, body, .. } => {
                self.push_scope();
                self.check_condition(cond);
                let pins = self.pin_uses.clone();
                self.push_loop(false);
                self.check_block(body, None);
                self.pop_loop();
                self.pins_in_loop(&pins);
                self.pop_scope();
                Ty::Void
            }
            ExprKind::For {
                binding,
                iter,
                body,
                ..
            } => {
                let pins = self.pin_uses.clone();
                self.check_for(binding, *iter, body);
                self.pins_in_loop(&pins);
                Ty::Void
            }
            ExprKind::Select(_) | ExprKind::Lock { .. } => Ty::Unknown,
            ExprKind::Unary { op, expr } => self.check_unary(*op, *expr, expected, span),
            ExprKind::Binary { op, lhs, rhs } => self.check_binary(*op, *lhs, *rhs, expected, span),
            ExprKind::Cast { expr, ty } => {
                let target = self.resolve_type(*ty);
                let from = self.check_expr(*expr, None);
                let ok = from.is_poison()
                    || target.is_poison()
                    || from == target
                    || (from.is_numeric() && target.is_numeric())
                    || (matches!(from, Ty::Qty(_)) && matches!(target, Ty::Int { .. }))
                    || (matches!(from, Ty::Bool | Ty::Enum(_)) && matches!(target, Ty::Int { .. }));
                if !ok {
                    let msg = format!(
                        "cannot convert {} to {} with `as`",
                        self.show(&from),
                        self.show(&target)
                    );
                    self.err("E0310", span, msg);
                }
                target
            }
            ExprKind::Range { lo, hi, .. } => {
                let tl = lo.map(|x| self.check_expr(x, None));
                let th = hi.map(|x| self.check_expr(x, None));
                match (tl, th) {
                    (Some(a), Some(b)) => {
                        match self.unify_operands(lo.unwrap_or(e), hi.unwrap_or(e), &a, &b) {
                            Some(t) if t.is_int() || t.is_poison() => Ty::Range(Box::new(t)),
                            _ => {
                                let msg = format!(
                                    "a range needs two integers of the same type, found {} and {}",
                                    self.show(&a),
                                    self.show(&b)
                                );
                                self.err_help("E0309", span, msg, "convert one side with `as`");
                                Ty::Err
                            }
                        }
                    }
                    (Some(a), None) | (None, Some(a)) => Ty::Range(Box::new(a)),
                    (None, None) => Ty::Err,
                }
            }
            ExprKind::Fallback { lhs, rhs } => {
                let tl = self.check_expr(*lhs, None);
                match tl {
                    Ty::Optional(t) | Ty::ErrorUnion { ok: t, .. } => {
                        let tr = self.check_expr(*rhs, Some(&t));
                        let sp = self.span_of(*rhs);
                        self.coerce(sp, &tr, &t);
                        *t
                    }
                    t if t.is_poison() => {
                        self.check_expr(*rhs, None);
                        t
                    }
                    t => {
                        let msg = format!(
                            "`?:` needs an optional or an error union on the left, found {}",
                            self.show(&t)
                        );
                        self.err_help(
                            "E0317",
                            span,
                            msg,
                            "only `T?` and `E!T` values can be missing",
                        );
                        self.check_expr(*rhs, None);
                        Ty::Err
                    }
                }
            }
            ExprKind::Catch { lhs, handler } => {
                let tl = self.check_expr(*lhs, None);
                let (ok, set) = match tl {
                    Ty::ErrorUnion { ok, set } => (*ok, set),
                    t if t.is_poison() => (Ty::Unknown, None),
                    t => {
                        let msg = format!(
                            "`catch` needs an error union on the left, found {}",
                            self.show(&t)
                        );
                        self.err_help("E0315", span, msg, "only values of type `E!T` can fail");
                        (Ty::Err, None)
                    }
                };
                self.push_scope();
                if let Some(b) = &handler.binding {
                    let ety = set.map_or(Ty::Unknown, Ty::ErrorSet);
                    self.declare(b, ety, LocalKind::Val);
                }
                let th = self.check_expr(handler.body, Some(&ok));
                self.pop_scope();
                let sp = self.span_of(handler.body);
                self.coerce(sp, &th, &ok);
                ok
            }
            ExprKind::Call { callee, args } => self.check_call(e, *callee, args),
            ExprKind::Index { base, index } => {
                let tb = self.check_expr(*base, None);
                let ti = self.check_expr(*index, None);
                if !ti.is_int() && !ti.is_poison() {
                    let msg = format!("an index must be an integer, found {}", self.show(&ti));
                    let sp = self.span_of(*index);
                    self.err("E0350", sp, msg);
                }
                self.elem_of(&tb, span, "index")
            }
            ExprKind::Slice { base, lo, hi, .. } => {
                let tb = self.check_expr(*base, None);
                for b in [lo, hi].into_iter().flatten() {
                    let t = self.check_expr(*b, None);
                    if !t.is_int() && !t.is_poison() {
                        let msg =
                            format!("a slice bound must be an integer, found {}", self.show(&t));
                        let sp = self.span_of(*b);
                        self.err("E0350", sp, msg);
                    }
                }
                match tb {
                    Ty::Array(t, _) => Ty::Slice(t, false),
                    Ty::Slice(t, m) => Ty::Slice(t, m),
                    t if t.is_poison() => t,
                    t => {
                        let msg = format!("cannot slice {}", self.show(&t));
                        self.err("E0350", span, msg);
                        Ty::Err
                    }
                }
            }
            ExprKind::Field { base, name, .. } => {
                let tb = self.check_expr(*base, None);
                self.check_field(&tb, &name.name, name.span, *base)
            }
            ExprKind::OptField { base, name } => {
                let tb = self.check_expr(*base, None);
                match tb {
                    Ty::Optional(inner) => {
                        let t = self.check_field(&inner, &name.name, name.span, *base);
                        match t {
                            t @ (Ty::Optional(_) | Ty::Err | Ty::Unknown) => t,
                            t => Ty::Optional(Box::new(t)),
                        }
                    }
                    t if t.is_poison() => Ty::Unknown,
                    t => {
                        let msg = format!(
                            "`?.` needs an optional on the left, found {}",
                            self.show(&t)
                        );
                        self.err_help(
                            "E0317",
                            span,
                            msg,
                            "use `.` for values that are always present",
                        );
                        Ty::Err
                    }
                }
            }
        }
    }

    fn elem_of(&mut self, t: &Ty, span: Span, what: &str) -> Ty {
        match t {
            Ty::Array(e, _) | Ty::Slice(e, _) => (**e).clone(),
            t if t.is_poison() => Ty::Unknown,
            t => {
                let msg = format!("cannot {what} {}", self.show(t));
                self.err("E0350", span, msg);
                Ty::Err
            }
        }
    }

    // ------------------------------------------------------------ fields and methods

    fn check_field(&mut self, base: &Ty, name: &str, span: Span, base_expr: ExprId) -> Ty {
        match base {
            Ty::Chip(_) | Ty::Periph(..) | Ty::Reg(..) | Ty::RegVal { .. } => {
                self.hw_field(base, name, span)
            }
            Ty::Peripherals => self.board_field(name, span),
            Ty::Pin(n, mode) => self.pin_member(*n, *mode, name, span),
            Ty::CMod(m) => self.c_member(*m, name, span),
            Ty::TypeVal(inner) => match &**inner {
                Ty::Peripherals if name == "take" => Ty::TakeFn,
                Ty::Enum(d) => {
                    if self.enums[*d].variants.iter().any(|v| v == name) {
                        Ty::Enum(*d)
                    } else {
                        self.err(
                            "E0308",
                            span,
                            format!("enum `{}` has no variant `{name}`", self.enums[*d].name),
                        );
                        Ty::Err
                    }
                }
                Ty::ErrorSet(d) => {
                    if self.set_has(*d, name) {
                        Ty::ErrorSet(*d)
                    } else {
                        self.err(
                            "E0308",
                            span,
                            format!(
                                "error set `{}` has no variant `{name}`",
                                self.errors[*d].name
                            ),
                        );
                        Ty::Err
                    }
                }
                t if t.is_poison() => Ty::Unknown,
                t => {
                    let msg = format!(
                        "{} has no member `{name}`",
                        self.show(&Ty::TypeVal(Box::new(t.clone())))
                    );
                    self.err("E0308", span, msg);
                    Ty::Err
                }
            },
            Ty::Struct(d) => {
                if let Some(f) = self.structs[*d].fields.iter().find(|f| f.name == name) {
                    return f.ty.clone();
                }
                if let Some(m) = self.find_method(base, name) {
                    return m;
                }
                let msg = format!(
                    "`{}` has no field or method `{name}`",
                    self.structs[*d].name
                );
                self.err("E0308", span, msg);
                Ty::Err
            }
            Ty::Array(..) | Ty::Slice(..) if name == "len" => Ty::u32(),
            Ty::IntLit | Ty::FloatLit if Dim::of_unit(name).is_some() => {
                self.unit_literal(base_expr, name, span)
            }
            // Integer methods such as `5.bit(0)` are not implemented yet.
            Ty::IntLit | Ty::FloatLit if matches!(name, "bit" | "kbit") => Ty::Unknown,
            Ty::Optional(_) => {
                self.err_help(
                    "E0317",
                    span,
                    format!("cannot use `.{name}` on an optional value"),
                    "write `?.` to continue only when it is present, or unwrap it with `?:`",
                );
                Ty::Err
            }
            Ty::ErrorUnion { .. } => {
                self.err_help(
                    "E0315",
                    span,
                    format!("cannot use `.{name}` on a value that may be an error"),
                    "unwrap it with `try` or `catch` first",
                );
                Ty::Err
            }
            t if t.is_poison() => Ty::Unknown,
            t => {
                let recv = t.clone().defaulted();
                if let Some(m) = self.find_method(&recv, name) {
                    return m;
                }
                let msg = format!("{} has no member `{name}`", self.show(&recv));
                self.err("E0308", span, msg);
                Ty::Err
            }
        }
    }

    fn find_method(&self, recv: &Ty, name: &str) -> Option<Ty> {
        let key = self.type_key(recv);
        self.methods.get(&key)?.get(name).map(|&f| Ty::Method(f))
    }

    // ------------------------------------------------------------ calls

    fn check_call(&mut self, e: ExprId, callee: ExprId, args: &[Arg]) -> Ty {
        let ast = self.ast;
        let span = self.span_of(e);
        if let Some(t) = self.embed_call(callee, args, span) {
            return t;
        }
        let ct = self.check_expr(callee, None);
        match ct {
            Ty::FunItem(f) => {
                let sig = self.funs[f].clone();
                self.check_args(&sig.params, args, span, &format!("`{}`", sig.name));
                sig.ret
            }
            Ty::RegFn(c, p, r, m) => self.hw_call(e, c, p, r, m, args),
            Ty::PinFn(n, mode, m) => self.pin_call(e, n, mode, m, args),
            Ty::TakeFn => {
                if !self.in_test {
                    self.err_help(
                        "E0396",
                        span,
                        "`Peripherals.take()` only works inside a `@test` function",
                        "a program receives its peripherals as the parameter of `task main`",
                    );
                }
                Ty::Peripherals
            }
            Ty::CFun(m, f) => self.c_call(e, m, f, args),
            Ty::Method(f) => {
                let sig = self.funs[f].clone();
                if sig.self_mode != SelfMode::Plain {
                    match &ast.expr(callee).kind {
                        ExprKind::Field { base, .. } => self.check_place(*base),
                        ExprKind::Ident { name, .. } => {
                            self.check_self_mut(self.span_of(callee), name)
                        }
                        _ => {}
                    }
                }
                self.check_args(&sig.params, args, span, &format!("`{}`", sig.name));
                sig.ret
            }
            Ty::TypeVal(inner) => match *inner {
                Ty::Struct(d) => {
                    let params: Vec<ParamSig> = self.structs[d]
                        .fields
                        .iter()
                        .map(|f| ParamSig {
                            name: f.name.clone(),
                            ty: f.ty.clone(),
                            conv: Convention::Borrowed,
                            has_default: f.default.is_some(),
                        })
                        .collect();
                    let what = format!("`{}`", self.structs[d].name);
                    self.check_args(&params, args, span, &what);
                    Ty::Struct(d)
                }
                other => {
                    for a in args {
                        self.check_expr(a.value, None);
                    }
                    if !other.is_poison() {
                        let msg = format!("{} is a type, not a function", self.show(&other));
                        self.err_help("E0307", span, msg, "convert numbers with `value as u8`");
                    }
                    Ty::Err
                }
            },
            t if t.is_poison() => {
                for a in args {
                    self.check_expr(a.value, None);
                }
                Ty::Unknown
            }
            t => {
                for a in args {
                    self.check_expr(a.value, None);
                }
                let msg = format!("cannot call {}", self.show(&t));
                self.err("E0307", span, msg);
                Ty::Err
            }
        }
    }

    fn check_args(&mut self, params: &[ParamSig], args: &[Arg], span: Span, what: &str) {
        let mut provided = vec![false; params.len()];
        let mut next = 0usize;
        let mut reported_count = false;
        let mut had_error = false;
        for a in args {
            let idx = match &a.name {
                Some(n) => match params.iter().position(|p| p.name == n.name) {
                    Some(i) if provided[i] => {
                        self.err(
                            "E0306",
                            n.span,
                            format!("argument `{}` is given twice", n.name),
                        );
                        had_error = true;
                        None
                    }
                    Some(i) => Some(i),
                    None => {
                        self.err(
                            "E0306",
                            n.span,
                            format!("{what} has no parameter named `{}`", n.name),
                        );
                        had_error = true;
                        None
                    }
                },
                None => {
                    while next < params.len() && provided[next] {
                        next += 1;
                    }
                    if next >= params.len() {
                        if !reported_count {
                            reported_count = true;
                            let msg = format!(
                                "{what} takes {} arguments but {} were given",
                                params.len(),
                                args.len()
                            );
                            self.err("E0306", span, msg);
                        }
                        had_error = true;
                        None
                    } else {
                        next += 1;
                        Some(next - 1)
                    }
                }
            };
            match idx {
                Some(i) => {
                    provided[i] = true;
                    self.check_arg(&params[i], a);
                }
                None => {
                    self.check_expr(a.value, None);
                }
            }
        }
        if let Some(i) = (0..params.len())
            .find(|&i| !provided[i] && !params[i].has_default)
            .filter(|_| !had_error)
        {
            let msg = format!("missing argument `{}` in call to {what}", params[i].name);
            self.err("E0306", span, msg);
        }
    }

    fn check_arg(&mut self, p: &ParamSig, a: &Arg) {
        let t = self.check_expr(a.value, Some(&p.ty));
        let sp = self.span_of(a.value);
        self.coerce_expr(a.value, &t, &p.ty);
        match (p.conv, a.borrow) {
            (Convention::Inout, false) => self.err_help(
                "E0330",
                sp,
                format!(
                    "`{}` is an `inout` parameter, so the argument needs `&`",
                    p.name
                ),
                "write `&` before the argument to show it may change",
            ),
            (Convention::Inout, true) => self.check_place(a.value),
            (_, true) => self.err_help(
                "E0331",
                sp,
                format!(
                    "`{}` is not an `inout` parameter, so `&` does not belong here",
                    p.name
                ),
                "remove the `&`, or mark the parameter `inout`",
            ),
            _ => {}
        }
    }

    fn check_anon_struct(&mut self, d: DefId, fields: &[FieldInit], span: Span) {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for f in fields {
            let Some(def) = self.structs[d]
                .fields
                .iter()
                .find(|x| x.name == f.name.name)
                .cloned()
            else {
                let msg = format!("`{}` has no field `{}`", self.structs[d].name, f.name.name);
                self.err("E0351", f.name.span, msg);
                if let Some(v) = f.value {
                    self.check_expr(v, None);
                }
                continue;
            };
            if !seen.insert(f.name.name.clone()) {
                self.err(
                    "E0351",
                    f.name.span,
                    format!("field `{}` is given twice", f.name.name),
                );
            }
            let t = match f.value {
                Some(v) => {
                    let t = self.check_expr(v, Some(&def.ty));
                    let sp = self.span_of(v);
                    self.coerce(sp, &t, &def.ty);
                    continue;
                }
                None => self.check_ident_by_name(&f.name.name, f.name.span),
            };
            self.coerce(f.name.span, &t, &def.ty);
        }
        let missing: Vec<String> = self.structs[d]
            .fields
            .iter()
            .filter(|f| f.default.is_none() && !seen.contains(&f.name))
            .map(|f| format!("`{}`", f.name))
            .collect();
        if !missing.is_empty() {
            let msg = format!(
                "missing {} for `{}`",
                missing.join(", "),
                self.structs[d].name
            );
            self.err("E0351", span, msg);
        }
    }

    fn check_array(&mut self, items: &[ExprId], expected: Option<&Ty>, span: Span) -> Ty {
        let elem_expected = match expected {
            Some(Ty::Array(t, _)) => Some((**t).clone()),
            _ => None,
        };
        let mut elem = elem_expected.clone();
        for &i in items {
            let t = self.check_expr(i, elem.as_ref());
            match &elem {
                Some(el) => {
                    let sp = self.span_of(i);
                    self.coerce(sp, &t, el);
                }
                None => elem = Some(t.defaulted()),
            }
        }
        let len = items.len() as u64;
        if let Some(Ty::Array(t, n)) = expected
            && *n != len
        {
            let msg = format!("expected {n} elements, found {len}");
            self.err("E0302", span, msg);
            return Ty::Array(t.clone(), *n);
        }
        match elem {
            Some(t) => Ty::Array(Box::new(t), len),
            None => {
                self.err_help(
                    "E0305",
                    span,
                    "cannot tell the element type of an empty array",
                    "give the binding a type",
                );
                Ty::Err
            }
        }
    }

    // ------------------------------------------------------------ return, break, loops

    fn check_return(&mut self, value: Option<ExprId>, span: Span) {
        let Some(ret) = self.ctx.last().map(|c| c.ret.clone()) else {
            if let Some(v) = value {
                self.check_expr(v, None);
            }
            self.err("E0312", span, "`return` is only allowed inside a function");
            return;
        };
        match value {
            Some(v) => {
                let t = self.check_expr(v, Some(&ret));
                self.coerce_expr(v, &t, &ret);
            }
            None => {
                let ok = matches!(&ret, Ty::Void | Ty::Err | Ty::Unknown)
                    || matches!(&ret, Ty::ErrorUnion { ok, .. } if **ok == Ty::Void);
                if !ok {
                    let msg = format!("this function must return {}", self.show(&ret));
                    self.err_help("E0313", span, msg, "write `return value`");
                }
            }
        }
    }

    fn check_break(&mut self, value: Option<ExprId>, span: Span) {
        let Some(c) = self.ctx.last() else { return };
        let Some(l) = c.loops.last() else {
            if let Some(v) = value {
                self.check_expr(v, None);
            }
            self.err("E0312", span, "`break` is only allowed inside a loop");
            return;
        };
        let is_loop = l.is_loop;
        let prior = l.break_ty.clone();
        let t = match value {
            Some(v) => {
                if !is_loop {
                    let sp = self.span_of(v);
                    self.err_help(
                        "E0312",
                        sp,
                        "only `loop` can break with a value",
                        "use `loop` instead of `while` or `for`",
                    );
                }
                let t = self.check_expr(v, prior.as_ref());
                if let Some(p) = &prior {
                    let sp = self.span_of(v);
                    self.coerce(sp, &t, p);
                }
                t.defaulted()
            }
            None => Ty::Void,
        };
        if let Some(l) = self.ctx.last_mut().and_then(|c| c.loops.last_mut()) {
            l.has_break = true;
            if l.break_ty.is_none() {
                l.break_ty = Some(t);
            }
        }
    }

    pub(crate) fn push_loop(&mut self, is_loop: bool) {
        if let Some(c) = self.ctx.last_mut() {
            c.loops.push(LoopCtx {
                is_loop,
                has_break: false,
                break_ty: None,
            });
        }
    }

    pub(crate) fn pop_loop(&mut self) -> LoopCtx {
        self.ctx
            .last_mut()
            .and_then(|c| c.loops.pop())
            .unwrap_or(LoopCtx {
                is_loop: false,
                has_break: false,
                break_ty: None,
            })
    }

    fn check_for(&mut self, binding: &ForBinding, iter: ExprId, body: &Block) {
        let ast = self.ast;
        self.push_scope();
        match binding {
            ForBinding::One(name) => {
                let t = self.check_expr(iter, None);
                let elem = match t {
                    Ty::Range(t) => t.defaulted(),
                    Ty::Array(t, _) | Ty::Slice(t, _) => *t,
                    t if t.is_poison() => Ty::Unknown,
                    t => {
                        let msg = format!("cannot loop over {}", self.show(&t));
                        let sp = self.span_of(iter);
                        self.err_help(
                            "E0302",
                            sp,
                            msg,
                            "loop over a range like `0..<n`, an array, or a slice",
                        );
                        Ty::Err
                    }
                };
                self.declare(name, elem, LocalKind::Val);
            }
            ForBinding::Pair(i, x) => {
                let mut elem = Ty::Err;
                let mut ok = false;
                if let ExprKind::Call { callee, args } = &ast.expr(iter).kind
                    && args.is_empty()
                    && let ExprKind::Field { base, name, .. } = &ast.expr(*callee).kind
                    && name.name == "enumerate"
                {
                    ok = true;
                    let tb = self.check_expr(*base, None);
                    elem = match tb {
                        Ty::Array(t, _) | Ty::Slice(t, _) => *t,
                        t if t.is_poison() => Ty::Unknown,
                        t => {
                            let msg = format!("cannot enumerate {}", self.show(&t));
                            self.err("E0302", self.span_of(*base), msg);
                            Ty::Err
                        }
                    };
                }
                if !ok {
                    let sp = self.span_of(iter);
                    self.err_help(
                        "E0302",
                        sp,
                        "a loop with two names needs `.enumerate()`",
                        "write `for (i, x) in items.enumerate()`",
                    );
                    self.check_expr(iter, None);
                }
                self.declare(i, Ty::u32(), LocalKind::Val);
                self.declare(x, elem, LocalKind::Val);
            }
        }
        self.push_loop(false);
        self.check_block(body, None);
        self.pop_loop();
        self.pop_scope();
    }

    // ------------------------------------------------------------ if and when

    /// Checks an `if`/`while` condition, declaring the unwrapped name for `val x = opt`.
    pub(crate) fn check_condition(&mut self, cond: &Condition) {
        match cond {
            Condition::Expr(c) => {
                let t = self.check_expr(*c, Some(&Ty::Bool));
                let sp = self.span_of(*c);
                if !t.is_poison() && t != Ty::Bool {
                    let msg = format!("a condition must be `bool`, found {}", self.show(&t));
                    let help = if matches!(t, Ty::Int { .. } | Ty::IntLit) {
                        "compare explicitly, for example `x != 0`"
                    } else {
                        "write a comparison"
                    };
                    self.err_help("E0311", sp, msg, help);
                }
            }
            Condition::Unwrap { name, value } => {
                let t = self.check_expr(*value, None);
                let inner = match t {
                    Ty::Optional(i) => *i,
                    t if t.is_poison() => Ty::Unknown,
                    t => {
                        let msg = format!("`if val` needs an optional, found {}", self.show(&t));
                        let sp = self.span_of(*value);
                        self.err_help(
                            "E0317",
                            sp,
                            msg,
                            "only `T?` values can be unwrapped this way",
                        );
                        Ty::Err
                    }
                };
                self.declare(name, inner, LocalKind::Val);
            }
        }
    }

    /// A pin taken inside a loop body is taken again on the next turn.
    fn pins_in_loop(&mut self, before: &std::collections::BTreeMap<u8, Span>) {
        let new: Vec<(u8, Span)> = self
            .pin_uses
            .iter()
            .filter(|(n, _)| !before.contains_key(*n))
            .map(|(n, sp)| (*n, *sp))
            .collect();
        for (n, sp) in new {
            self.err_help(
                "E0412",
                sp,
                format!("GP{n} is taken inside a loop, so the second turn takes it again"),
                "take the pin before the loop and use the value inside it",
            );
        }
    }

    fn check_if(
        &mut self,
        cond: &Condition,
        then: &Block,
        els: Option<ExprId>,
        expected: Option<&Ty>,
    ) -> Ty {
        self.push_scope();
        self.check_condition(cond);
        // Each branch starts from the pins taken so far; afterwards all of them count as taken.
        let base = self.pin_uses.clone();
        let exp = expected.filter(|t| els.is_some() && !t.is_poison());
        let tt = self.check_block(then, exp);
        self.pop_scope();
        // Without `else` there is no value; whoever needs one reports the mismatch.
        let Some(els) = els else { return Ty::Void };
        let after_then = std::mem::replace(&mut self.pin_uses, base);
        let te = self.check_expr(els, exp);
        self.pin_uses.extend(after_then);
        let branches = vec![(then.span, tt), (self.span_of(els), te)];
        self.merge_branches(branches, expected)
    }

    /// Gives `if` and `when` one type: the expected one, or that of the first branch that produces a value.
    fn merge_branches(&mut self, branches: Vec<(Span, Ty)>, expected: Option<&Ty>) -> Ty {
        let target = match expected {
            Some(t) if !t.is_poison() => Some(t.clone()),
            _ => {
                let non_never: Vec<&Ty> = branches
                    .iter()
                    .map(|b| &b.1)
                    .filter(|t| **t != Ty::Never)
                    .collect();
                non_never
                    .iter()
                    .find(|t| !matches!(t, Ty::IntLit | Ty::FloatLit))
                    .or(non_never.first())
                    .map(|t| (*t).clone())
            }
        };
        let Some(target) = target else {
            return Ty::Never;
        };
        for (sp, t) in &branches {
            self.coerce(*sp, t, &target);
        }
        if branches.iter().all(|b| b.1 == Ty::Never) {
            Ty::Never
        } else {
            target
        }
    }

    fn check_when(
        &mut self,
        subject: Option<ExprId>,
        arms: &[WhenArm],
        expected: Option<&Ty>,
        span: Span,
    ) -> Ty {
        let subject_ty = subject.map(|s| self.check_expr(s, None).defaulted());
        let mut cov = Coverage::default();
        let mut has_else = false;
        let mut branches = Vec::new();
        let base = self.pin_uses.clone();
        let mut taken = base.clone();
        for arm in arms {
            self.pin_uses = base.clone();
            self.push_scope();
            if arm.is_else {
                has_else = true;
            }
            for &p in &arm.patterns {
                if let Some(st) = &subject_ty {
                    self.check_pattern(p, st, &mut cov);
                }
            }
            if let Some(g) = arm.guard {
                let t = self.check_expr(g, Some(&Ty::Bool));
                if !t.is_poison() && t != Ty::Bool {
                    let msg = format!("a condition must be `bool`, found {}", self.show(&t));
                    let sp = self.span_of(g);
                    self.err("E0311", sp, msg);
                }
            }
            let t = self.check_expr(arm.body, expected);
            branches.push((self.span_of(arm.body), t));
            self.pop_scope();
            taken.extend(std::mem::take(&mut self.pin_uses));
        }
        self.pin_uses = taken;
        self.check_exhaustive(subject_ty.as_ref(), &cov, has_else, span);
        if branches.is_empty() {
            Ty::Never
        } else {
            self.merge_branches(branches, expected)
        }
    }

    fn check_exhaustive(
        &mut self,
        subject: Option<&Ty>,
        cov: &Coverage,
        has_else: bool,
        span: Span,
    ) {
        if has_else || cov.catch_all {
            return;
        }
        let missing: Vec<String> = match subject {
            None => {
                self.err_help(
                    "E0314",
                    span,
                    "a `when` without a subject needs an `else` arm",
                    "add `else -> …` for when no condition matches",
                );
                return;
            }
            Some(Ty::Enum(d)) => {
                let def = &self.enums[*d];
                def.variants
                    .iter()
                    .filter(|v| !cov.variants.contains(*v))
                    .map(|v| format!("{}.{v}", def.name))
                    .collect()
            }
            Some(Ty::ErrorSet(d)) => {
                let def = &self.errors[*d];
                def.variants
                    .iter()
                    .filter(|v| !cov.variants.contains(&v.name))
                    .map(|v| format!("error.{}", v.name))
                    .collect()
            }
            Some(Ty::Bool) => {
                let mut m = Vec::new();
                if !cov.bools[0] {
                    m.push("false".to_string());
                }
                if !cov.bools[1] {
                    m.push("true".to_string());
                }
                m
            }
            Some(Ty::Optional(_)) => {
                if cov.null {
                    vec!["a present value".to_string()]
                } else {
                    vec!["null".to_string()]
                }
            }
            Some(t) if t.is_poison() => return,
            Some(t) => {
                let msg = format!(
                    "this `when` needs an `else` arm, because not every {} value is listed",
                    self.show(t)
                );
                self.err_help("E0314", span, msg, "add `else -> …`");
                return;
            }
        };
        if !missing.is_empty() {
            let msg = format!("this `when` does not cover {}", missing.join(", "));
            self.err_help("E0314", span, msg, "add arms for them, or an `else` arm");
        }
    }

    fn check_pattern(&mut self, p: PatId, subject: &Ty, cov: &mut Coverage) {
        let ast = self.ast;
        let pat = ast.pat(p);
        match &pat.kind {
            PatKind::Wildcard => cov.catch_all = true,
            PatKind::Bind(id) => {
                cov.catch_all = true;
                self.declare(id, subject.clone(), LocalKind::Val);
            }
            PatKind::Null => {
                if !matches!(subject, Ty::Optional(_)) && !subject.is_poison() {
                    let msg = format!(
                        "`null` can only match an optional, but this value is {}",
                        self.show(subject)
                    );
                    self.err("E0314", pat.span, msg);
                }
                cov.null = true;
            }
            PatKind::Literal { lo, hi, .. } => {
                if let Ty::Enum(_) | Ty::ErrorSet(_) = subject {
                    self.err_help(
                        "E0314",
                        pat.span,
                        "this value is an enum, so match it with `.Variant`",
                        "write the variant name",
                    );
                    return;
                }
                for x in [Some(*lo), *hi].into_iter().flatten() {
                    let t = self.check_expr(x, Some(subject));
                    let sp = self.span_of(x);
                    self.coerce(sp, &t, subject);
                    if let ExprKind::Bool(b) = ast.expr(x).kind {
                        cov.bools[usize::from(b)] = true;
                    }
                }
            }
            PatKind::Variant { path, name, .. } => match subject {
                Ty::Enum(d) => {
                    let def = &self.enums[*d];
                    if let Some(q) = path.last()
                        && q.name != def.name
                    {
                        let msg = format!("`{}` is not a variant of `{}`", q.name, def.name);
                        self.err("E0314", pat.span, msg);
                        return;
                    }
                    if !def.variants.contains(&name.name) {
                        let msg = format!("enum `{}` has no variant `{}`", def.name, name.name);
                        self.err("E0308", name.span, msg);
                        return;
                    }
                    cov.variants.insert(name.name.clone());
                }
                Ty::ErrorSet(d) => {
                    if !self.set_has(*d, &name.name) {
                        let msg = format!(
                            "error set `{}` has no variant `{}`",
                            self.errors[*d].name, name.name
                        );
                        self.err("E0308", name.span, msg);
                        return;
                    }
                    cov.variants.insert(name.name.clone());
                }
                t if t.is_poison() => {}
                t => {
                    let msg = format!("a variant pattern cannot match {}", self.show(t));
                    self.err("E0314", pat.span, msg);
                }
            },
            PatKind::Tuple(_) => {}
        }
    }

    // ------------------------------------------------------------ operators

    /// Finds the common type of two operands, letting an open literal take the other side's type.
    fn unify_operands(&mut self, l: ExprId, r: ExprId, tl: &Ty, tr: &Ty) -> Option<Ty> {
        if tl.is_poison() {
            return Some(tr.clone());
        }
        if tr.is_poison() || tl == tr {
            return Some(tl.clone());
        }
        match (tl, tr) {
            (Ty::IntLit, t @ Ty::Int { .. }) => {
                self.lit_fits(l, t);
                self.fix_open(l, t);
                self.expr_types[l.0 as usize] = t.clone();
                Some(t.clone())
            }
            (t @ Ty::Int { .. }, Ty::IntLit) => {
                self.lit_fits(r, t);
                self.fix_open(r, t);
                self.expr_types[r.0 as usize] = t.clone();
                Some(t.clone())
            }
            (Ty::FloatLit, t @ Ty::Float(_)) => {
                self.fix_open(l, t);
                self.expr_types[l.0 as usize] = t.clone();
                Some(t.clone())
            }
            (t @ Ty::Float(_), Ty::FloatLit) => {
                self.fix_open(r, t);
                self.expr_types[r.0 as usize] = t.clone();
                Some(t.clone())
            }
            (Ty::Never, t) | (t, Ty::Never) => Some(t.clone()),
            (Ty::ErrorSet(d), Ty::ErrorLit(n)) | (Ty::ErrorLit(n), Ty::ErrorSet(d))
                if self.set_has(*d, n) =>
            {
                Some(Ty::ErrorSet(*d))
            }
            _ => None,
        }
    }

    fn check_unary(&mut self, op: UnOp, expr: ExprId, expected: Option<&Ty>, span: Span) -> Ty {
        match op {
            UnOp::Neg => {
                // `-128` must fit i8 even though `128` alone does not.
                if let ExprKind::Int(v) = self.ast.expr(expr).kind {
                    let t = self.int_literal(span, -(v as i128), expected);
                    self.expr_types[expr.0 as usize] = t.clone();
                    return t;
                }
                let exp = expected.filter(|t| t.is_numeric());
                let t = self.check_expr(expr, exp);
                match &t {
                    Ty::Int { signed: false, .. } => {
                        let msg = format!(
                            "cannot negate {}, which has no negative values",
                            self.show(&t)
                        );
                        self.err_help("E0309", span, msg, "use a signed type such as `i32`");
                        Ty::Err
                    }
                    t if t.is_numeric() || t.is_poison() => t.clone(),
                    t => {
                        let msg = format!("cannot negate {}", self.show(t));
                        self.err("E0309", span, msg);
                        Ty::Err
                    }
                }
            }
            UnOp::Not => {
                let t = self.check_expr(expr, Some(&Ty::Bool));
                if t == Ty::Bool || t.is_poison() {
                    return Ty::Bool;
                }
                let msg = format!("`!` needs a `bool`, found {}", self.show(&t));
                let help = if t.is_int() {
                    "use `~` to flip the bits of an integer"
                } else {
                    "write a comparison"
                };
                self.err_help("E0309", span, msg, help);
                Ty::Err
            }
            UnOp::BitNot => {
                let t = self.check_expr(expr, expected.filter(|t| t.is_int()));
                if t.is_int() || t.is_poison() {
                    return t;
                }
                let msg = format!("`~` needs an integer, found {}", self.show(&t));
                self.err_help("E0309", span, msg, "use `!` for a `bool`");
                Ty::Err
            }
            UnOp::Try => self.check_try(expr, span),
            UnOp::Await => Ty::Unknown,
        }
    }

    fn check_try(&mut self, expr: ExprId, span: Span) -> Ty {
        let t = self.check_expr(expr, None);
        let (set, ok) = match t {
            Ty::ErrorUnion { set, ok } => (set, *ok),
            t if t.is_poison() => return Ty::Unknown,
            Ty::Optional(_) => {
                self.err_help(
                    "E0315",
                    span,
                    "`try` is for errors, but this value is an optional",
                    "unwrap an optional with `?:` or `if val`",
                );
                return Ty::Err;
            }
            t => {
                let msg = format!("`try` needs a value that can fail, found {}", self.show(&t));
                self.err_help(
                    "E0315",
                    span,
                    msg,
                    "only `E!T` values can be used with `try`",
                );
                return Ty::Err;
            }
        };
        let Some(ctx) = self.ctx.last() else {
            self.err("E0315", span, "`try` is only allowed inside a function");
            return ok;
        };
        if ctx.kind == CtxKind::Event {
            self.err_help(
                "E0315",
                span,
                "`try` cannot be used inside an event block, because there is nowhere to send the error",
                "handle it with `catch`",
            );
            return ok;
        }
        match ctx.ret.clone() {
            Ty::ErrorUnion { set: fset, .. } => {
                if let (Some(a), Some(b)) = (set, fset)
                    && !self.set_compatible(a, b)
                {
                    let msg = format!(
                        "`{}` errors cannot be returned from a function that returns `{}`",
                        self.errors[a].name, self.errors[b].name
                    );
                    let help = format!(
                        "add a variant to `{}` that wraps it, such as `Inner({})`",
                        self.errors[b].name, self.errors[a].name
                    );
                    self.err_help("E0316", span, msg, help);
                }
            }
            r if r.is_poison() => {}
            r => {
                let msg = format!(
                    "`try` needs the function to return an error union, but it returns {}",
                    self.show(&r)
                );
                self.err_help(
                    "E0315",
                    span,
                    msg,
                    "change the return type to `!T`, or handle the error with `catch`",
                );
            }
        }
        ok
    }

    fn check_binary(
        &mut self,
        op: BinOp,
        lhs: ExprId,
        rhs: ExprId,
        expected: Option<&Ty>,
        span: Span,
    ) -> Ty {
        use BinOp::*;
        let sym = match op {
            Mul => "*",
            Div => "/",
            Rem => "%",
            MulSat => "*|",
            Add => "+",
            Sub => "-",
            AddSat => "+|",
            SubSat => "-|",
            Shl => "<<",
            Shr => ">>",
            BitAnd => "&",
            BitXor => "^",
            BitOr => "|",
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Gt => ">",
            Le => "<=",
            Ge => ">=",
            And => "&&",
            Or => "||",
        };
        match op {
            And | Or => {
                let tl = self.check_expr(lhs, Some(&Ty::Bool));
                let tr = self.check_expr(rhs, Some(&Ty::Bool));
                for (t, e) in [(tl, lhs), (tr, rhs)] {
                    if t != Ty::Bool && !t.is_poison() {
                        let msg = format!(
                            "`{sym}` needs `bool` on both sides, found {}",
                            self.show(&t)
                        );
                        let sp = self.span_of(e);
                        self.err_help("E0309", sp, msg, "write a comparison");
                    }
                }
                Ty::Bool
            }
            Shl | Shr => {
                let tl = self.check_expr(lhs, expected.filter(|t| t.is_int()));
                let tr = self.check_expr(rhs, None);
                if !(tl.is_int() || tl.is_poison()) || !(tr.is_int() || tr.is_poison()) {
                    let msg = format!(
                        "`{sym}` needs integers, found {} and {}",
                        self.show(&tl),
                        self.show(&tr)
                    );
                    self.err("E0309", span, msg);
                    return Ty::Err;
                }
                tl
            }
            _ => {
                let arith = matches!(
                    op,
                    Mul | Div
                        | Rem
                        | MulSat
                        | Add
                        | Sub
                        | AddSat
                        | SubSat
                        | BitAnd
                        | BitXor
                        | BitOr
                );
                let exp = if arith {
                    expected.filter(|t| t.is_numeric())
                } else {
                    None
                };
                let tl = self.check_expr(lhs, exp);
                let hint = if tl.is_poison() || matches!(tl, Ty::IntLit | Ty::FloatLit) {
                    exp.cloned()
                } else {
                    Some(tl.clone())
                };
                let hint = match (&tl, op) {
                    (Ty::Qty(_), Mul | Div) => Some(Ty::u32()),
                    _ => hint,
                };
                let tr = self.check_expr(rhs, hint.as_ref());
                if matches!(tl, Ty::Qty(_)) || matches!(tr, Ty::Qty(_)) {
                    return self.qty_binary(op, sym, (lhs, rhs), (&tl, &tr), span);
                }
                let Some(t) = self.unify_operands(lhs, rhs, &tl, &tr) else {
                    if matches!(
                        (&tl, &tr),
                        (Ty::Optional(_), Ty::Null) | (Ty::Null, Ty::Optional(_))
                    ) && matches!(op, Eq | Ne)
                    {
                        return Ty::Bool;
                    }
                    let msg = format!(
                        "`{sym}` needs both sides to have the same type, found {} and {}",
                        self.show(&tl),
                        self.show(&tr)
                    );
                    self.err_help("E0309", span, msg, "convert one side with `as`");
                    return if matches!(op, Eq | Ne | Lt | Gt | Le | Ge) {
                        Ty::Bool
                    } else {
                        Ty::Err
                    };
                };
                let ok = match op {
                    Eq | Ne => {
                        t.is_numeric()
                            || matches!(t, Ty::Bool | Ty::Enum(_) | Ty::ErrorSet(_))
                            || t.is_poison()
                    }
                    Lt | Gt | Le | Ge => t.is_numeric() || t.is_poison(),
                    BitAnd | BitXor | BitOr => t.is_int() || t.is_poison(),
                    _ => t.is_numeric() || t.is_poison(),
                };
                if !ok {
                    let msg = format!("`{sym}` does not work on {}", self.show(&t));
                    let help = match op {
                        Eq | Ne if matches!(t, Ty::Struct(_)) => {
                            Some("compare the fields you care about")
                        }
                        BitAnd | BitOr | BitXor if t == Ty::Bool => {
                            Some("use `&&` and `||` for `bool`")
                        }
                        _ => None,
                    };
                    match help {
                        Some(h) => self.err_help("E0309", span, msg, h),
                        None => self.err("E0309", span, msg),
                    }
                    return if matches!(op, Eq | Ne | Lt | Gt | Le | Ge) {
                        Ty::Bool
                    } else {
                        Ty::Err
                    };
                }
                if matches!(op, Eq | Ne | Lt | Gt | Le | Ge) {
                    Ty::Bool
                } else {
                    t
                }
            }
        }
    }
}
