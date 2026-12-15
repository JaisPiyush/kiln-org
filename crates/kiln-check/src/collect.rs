//! Turning declarations into definitions and signatures, and written types into [`Ty`].

use crate::v0::unsupported;
use crate::*;
use kiln_resolve::SymKind;

/// The names of primitive types, as written in source.
fn prim_type(name: &str) -> Option<Ty> {
    match name {
        "bool" => Some(Ty::Bool),
        "void" => Some(Ty::Void),
        "never" => Some(Ty::Never),
        // The v0 target is a 32-bit Cortex-M0, so sizes are 32 bits.
        "usize" => Some(Ty::int(false, 32)),
        "isize" => Some(Ty::int(true, 32)),
        "f32" => Some(Ty::Float(32)),
        "f64" => Some(Ty::Float(64)),
        "Duration" => Some(Ty::Qty(Dim::Time)),
        "Frequency" => Some(Ty::Qty(Dim::Freq)),
        "Voltage" => Some(Ty::Qty(Dim::Voltage)),
        "Resistance" => Some(Ty::Qty(Dim::Resistance)),
        "Current" => Some(Ty::Qty(Dim::Current)),
        "DataSize" => Some(Ty::Qty(Dim::Size)),
        "Baud" => Some(Ty::Qty(Dim::Baud)),
        _ => {
            let (signed, rest) = match name.as_bytes().first()? {
                b'u' => (false, &name[1..]),
                b'i' => (true, &name[1..]),
                _ => return None,
            };
            if rest.is_empty()
                || !rest.bytes().all(|b| b.is_ascii_digit())
                || (rest.len() > 1 && rest.starts_with('0'))
            {
                return None;
            }
            let bits: u8 = rest.parse().ok()?;
            (1..=64).contains(&bits).then_some(Ty::Int { signed, bits })
        }
    }
}

/// Matches `u?q[0-9]+(\.[0-9]+)?`, a fixed-point type name.
fn is_fixed_point(name: &str) -> bool {
    let rest = name.strip_prefix('u').unwrap_or(name);
    let Some(rest) = rest.strip_prefix('q') else {
        return false;
    };
    let mut parts = rest.splitn(2, '.');
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    parts.next().is_some_and(digits) && parts.next().is_none_or(digits)
}

impl Checker<'_> {
    /// Builds every definition and signature, before any body is checked.
    pub(crate) fn collect(&mut self) {
        self.register_builtins();
        let items = self.parsed.file.items.clone();
        // Pass A: reserve an ID for every named type so declarations can refer to each other.
        for &id in &items {
            match &self.ast.item(id).kind {
                ItemKind::Struct(s) => {
                    self.item_def.insert(id, self.structs.len());
                    self.structs.push(StructDef {
                        name: s.name.name.clone(),
                        item: id,
                        fields: Vec::new(),
                    });
                }
                ItemKind::Enum(e) => {
                    self.item_def.insert(id, self.enums.len());
                    let backing = if e.variants.len() > 256 {
                        Ty::int(false, 16)
                    } else {
                        Ty::u8()
                    };
                    self.enums.push(EnumDef {
                        name: e.name.name.clone(),
                        item: id,
                        variants: Vec::new(),
                        backing,
                    });
                }
                ItemKind::Error(ErrorDecl::Set { name, .. } | ErrorDecl::Union { name, .. }) => {
                    self.item_def.insert(id, self.errors.len());
                    self.errors.push(ErrorDef {
                        name: name.name.clone(),
                        item: id,
                        variants: Vec::new(),
                        includes: Vec::new(),
                    });
                }
                _ => {}
            }
        }
        // Pass B: fill them in.
        for &id in &items {
            let item = self.ast.item(id);
            match &item.kind {
                ItemKind::Struct(s) => {
                    let def = self.item_def[&id];
                    let mut fields: Vec<FieldDef> = Vec::new();
                    for m in &s.members {
                        match &m.kind {
                            MemberKind::Field { name, ty, default } => {
                                let ty = self.resolve_type(*ty);
                                if fields.iter().any(|f| f.name == name.name) {
                                    self.err(
                                        "E0201",
                                        name.span,
                                        format!("field `{}` is already declared", name.name),
                                    );
                                }
                                fields.push(FieldDef {
                                    name: name.name.clone(),
                                    ty,
                                    default: *default,
                                });
                            }
                            MemberKind::Item(_) => unsupported(
                                &mut self.diags,
                                m.span,
                                "declarations nested inside a struct",
                            ),
                            MemberKind::Fun(_) => {}
                        }
                    }
                    self.structs[def].fields = fields;
                }
                ItemKind::Enum(e) => {
                    let def = self.item_def[&id];
                    if let Some(b) = e.backing {
                        let t = self.resolve_type(b);
                        if matches!(t, Ty::Int { .. }) {
                            self.enums[def].backing = t;
                        } else if !t.is_poison() {
                            let span = self.ast.ty(b).span;
                            self.err(
                                "E0302",
                                span,
                                "an enum is backed by an integer type such as `u8`",
                            );
                        }
                    }
                    let mut names: Vec<String> = Vec::new();
                    for v in &e.variants {
                        if names.contains(&v.name.name) {
                            self.err(
                                "E0201",
                                v.name.span,
                                format!("variant `{}` is already declared", v.name.name),
                            );
                        }
                        names.push(v.name.name.clone());
                    }
                    self.enums[def].variants = names;
                }
                ItemKind::Error(ErrorDecl::Set { variants, .. }) => {
                    let def = self.item_def[&id];
                    let mut out: Vec<ErrorVariant> = Vec::new();
                    for v in variants {
                        let wraps = v.payload.first().map(|t| self.resolve_type(*t));
                        if out.iter().any(|o| o.name == v.name.name) {
                            self.err(
                                "E0201",
                                v.name.span,
                                format!("variant `{}` is already declared", v.name.name),
                            );
                        }
                        out.push(ErrorVariant {
                            name: v.name.name.clone(),
                            wraps,
                        });
                    }
                    self.errors[def].variants = out;
                }
                ItemKind::Error(ErrorDecl::Union { parts, .. }) => {
                    let def = self.item_def[&id];
                    let mut includes = Vec::new();
                    for p in parts {
                        if let Ty::ErrorSet(d) = self.resolve_path_type(p, &[], p[0].span) {
                            includes.push(d);
                        } else if !self.module_is_import(p) {
                            self.err(
                                "E0301",
                                p[0].span,
                                format!("`{}` is not an error set", p[0].name),
                            );
                        }
                    }
                    self.errors[def].includes = includes;
                }
                _ => {}
            }
        }
        // Pass C: signatures and methods.
        for &id in &items {
            let item = self.ast.item(id);
            match &item.kind {
                ItemKind::Fun(f) if f.receiver.is_empty() => {
                    let fid = self.make_sig(f, None);
                    self.fun_of_item.insert(id, fid);
                }
                ItemKind::Fun(f) => {
                    let target = self.resolve_path_type(&f.receiver, &[], f.receiver[0].span);
                    let fid = self.make_sig(f, Some(target.clone()));
                    self.fun_of_item.insert(id, fid);
                    self.register_method(&target, &f.name, fid);
                }
                ItemKind::Struct(s) => {
                    let ty = Ty::Struct(self.item_def[&id]);
                    self.collect_methods(&ty, &s.members);
                }
                ItemKind::Extension(x) => {
                    let target = self.resolve_path_type(&x.target, &[], x.target[0].span);
                    self.collect_methods(&target, &x.members);
                }
                ItemKind::App(a) => {
                    for m in &a.members {
                        if let AppMember::Item(tid) = m {
                            let titem = self.ast.item(*tid);
                            match &titem.kind {
                                ItemKind::Task(t) => {
                                    let params = self.params_of(&t.params);
                                    let ret = t.ret.map_or(Ty::Void, |r| self.resolve_type(r));
                                    self.funs.push(FunSig {
                                        name: t.name.name.clone(),
                                        self_mode: SelfMode::Plain,
                                        self_ty: None,
                                        params,
                                        ret,
                                    });
                                    self.fun_of_item.insert(*tid, self.funs.len() - 1);
                                }
                                ItemKind::Fun(f) => {
                                    let fid = self.make_sig(f, None);
                                    self.fun_of_item.insert(*tid, fid);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn register_builtins(&mut self) {
        let add = |c: &mut Self, name: &'static str, params: Vec<(&str, Ty)>, ret: Ty| {
            let params = params
                .into_iter()
                .map(|(n, ty)| ParamSig {
                    name: n.into(),
                    ty,
                    conv: Convention::Borrowed,
                    has_default: false,
                })
                .collect();
            c.funs.push(FunSig {
                name: name.into(),
                self_mode: SelfMode::Plain,
                self_ty: None,
                params,
                ret,
            });
            c.builtins.insert(name, c.funs.len() - 1);
        };
        add(self, "println", vec![("value", Ty::Unknown)], Ty::Void);
        add(
            self,
            "panic",
            vec![("message", Ty::Slice(Box::new(Ty::u8()), false))],
            Ty::Never,
        );
        add(self, "assert", vec![("condition", Ty::Bool)], Ty::Void);
        add(
            self,
            "delay",
            vec![("duration", Ty::Qty(Dim::Time))],
            Ty::Void,
        );
    }

    fn params_of(&mut self, params: &[Param]) -> Vec<ParamSig> {
        params
            .iter()
            .map(|p| ParamSig {
                name: p.name.name.clone(),
                ty: self.resolve_type(p.ty),
                conv: p.convention,
                has_default: p.default.is_some(),
            })
            .collect()
    }

    fn make_sig(&mut self, f: &FunDecl, self_ty: Option<Ty>) -> usize {
        if f.self_mode != SelfMode::Plain && self_ty.is_none() {
            self.err_help(
                "E0321",
                f.name.span,
                "`mut` and `consuming` only apply to methods",
                "put this function inside a struct or an `extension`",
            );
        }
        let params = self.params_of(&f.params);
        let ret = f.ret.map_or(Ty::Void, |r| self.resolve_type(r));
        self.funs.push(FunSig {
            name: f.name.name.clone(),
            self_mode: f.self_mode,
            self_ty,
            params,
            ret,
        });
        self.funs.len() - 1
    }

    fn collect_methods(&mut self, self_ty: &Ty, members: &[Member]) {
        for m in members {
            if let MemberKind::Fun(f) = &m.kind {
                let fid = self.make_sig(f, Some(self_ty.clone()));
                // Member functions are looked up by their span when their body is checked.
                self.member_funs_insert(m.span.start, fid);
                self.register_method(self_ty, &f.name, fid);
            }
        }
    }

    fn member_funs_insert(&mut self, key: u32, fid: usize) {
        self.member_fun.insert(key, fid);
    }

    fn register_method(&mut self, self_ty: &Ty, name: &Ident, fid: usize) {
        if self_ty.is_poison() {
            return;
        }
        if let Ty::Struct(d) = self_ty
            && self.structs[*d].fields.iter().any(|f| f.name == name.name)
        {
            self.err(
                "E0201",
                name.span,
                format!("`{}` is already a field of this struct", name.name),
            );
            return;
        }
        let key = self.type_key(self_ty);
        let table = self.methods.entry(key).or_default();
        if table.contains_key(&name.name) {
            self.err(
                "E0201",
                name.span,
                format!("method `{}` is already defined for this type", name.name),
            );
        } else {
            table.insert(name.name.clone(), fid);
        }
    }

    // ------------------------------------------------------------ written types

    /// True if the path starts at an imported name, whose meaning is not known yet.
    pub(crate) fn module_is_import(&self, path: &[Ident]) -> bool {
        path.first()
            .is_some_and(|p| matches!(self.module_kind(&p.name), Some(SymKind::Import)))
    }

    pub(crate) fn resolve_type(&mut self, id: TypeId) -> Ty {
        let t = self.resolve_type_inner(id);
        self.type_tys[id.0 as usize] = Some(t.clone());
        t
    }

    fn resolve_type_inner(&mut self, id: TypeId) -> Ty {
        let ast = self.ast;
        let node = ast.ty(id);
        match &node.kind {
            TypeKind::Path { path, generics } => self.resolve_path_type(path, generics, node.span),
            TypeKind::Optional(t) => Ty::Optional(Box::new(self.resolve_type(*t))),
            TypeKind::Paren(t) => self.resolve_type(*t),
            TypeKind::ErrorUnion { set, ok } => {
                let ok = Box::new(self.resolve_type(*ok));
                let set = match set {
                    None => None,
                    Some(path) => match self.resolve_path_type(path, &[], node.span) {
                        Ty::ErrorSet(d) => Some(d),
                        Ty::Unknown | Ty::Err => None,
                        other => {
                            let msg = format!("`{}` is not an error set", self.show(&other));
                            self.err_help(
                                "E0301",
                                path[0].span,
                                msg,
                                "declare one with `error Name { … }`",
                            );
                            None
                        }
                    },
                };
                Ty::ErrorUnion { set, ok }
            }
            // The v0 pass already reported these.
            TypeKind::Call { .. }
            | TypeKind::Fun { .. }
            | TypeKind::Any(_)
            | TypeKind::Struct(_)
            | TypeKind::TypeKw => Ty::Unknown,
        }
    }

    pub(crate) fn resolve_path_type(
        &mut self,
        path: &[Ident],
        generics: &[GenericArg],
        span: Span,
    ) -> Ty {
        let first = &path[0];
        if path.len() > 1 {
            if self.module_is_import(path) {
                return Ty::Unknown;
            }
            self.err("E0301", first.span, format!("cannot find `{}`", first.name));
            return Ty::Err;
        }
        let name = first.name.as_str();
        if generics.is_empty() && self.board_names.contains(name) {
            return Ty::Peripherals;
        }
        if generics.is_empty()
            && let Some(t) = prim_type(name)
        {
            return t;
        }
        match name {
            "Array" => {
                if let [GenericArg::Type(t), len] = generics {
                    let elem = self.resolve_type(*t);
                    // A bare name such as `N` parses as a type; here it names a constant.
                    let (value, sp) = match len {
                        GenericArg::Expr(n) => (self.const_int(*n), self.ast.expr(*n).span),
                        GenericArg::Type(n) => {
                            let node = self.ast.ty(*n);
                            let v = match &node.kind {
                                TypeKind::Path { path, generics }
                                    if path.len() == 1 && generics.is_empty() =>
                                {
                                    self.const_name(&path[0].name)
                                }
                                _ => None,
                            };
                            (v, node.span)
                        }
                    };
                    return match value {
                        Some(len) if len >= 0 => Ty::Array(Box::new(elem), len as u64),
                        _ => {
                            self.err(
                                "E0301",
                                sp,
                                "the length of an `Array` must be a constant number",
                            );
                            Ty::Err
                        }
                    };
                }
                self.err_help(
                    "E0301",
                    span,
                    "`Array` needs an element type and a length",
                    "write `Array<u8, 16>`",
                );
                return Ty::Err;
            }
            "Slice" | "MutSlice" | "Ptr" | "MutPtr" => {
                if let [GenericArg::Type(t)] = generics {
                    let elem = Box::new(self.resolve_type(*t));
                    return match name {
                        "Slice" => Ty::Slice(elem, false),
                        "MutSlice" => Ty::Slice(elem, true),
                        "Ptr" => Ty::Ptr(elem, false),
                        _ => Ty::Ptr(elem, true),
                    };
                }
                self.err(
                    "E0301",
                    span,
                    format!("`{name}` needs one element type, as in `{name}<u8>`"),
                );
                return Ty::Err;
            }
            "CString" => {
                unsupported(&mut self.diags, span, "`CString` values");
                return Ty::Unknown;
            }
            _ => {}
        }
        if is_fixed_point(name) {
            unsupported(&mut self.diags, span, "fixed-point types");
            return Ty::Unknown;
        }
        match self.module_kind(name) {
            Some(SymKind::Import) => Ty::Unknown,
            Some(SymKind::Struct(item))
            | Some(SymKind::Enum(item))
            | Some(SymKind::ErrorSet(item)) => {
                if !generics.is_empty() {
                    unsupported(&mut self.diags, span, "generic types");
                    return Ty::Unknown;
                }
                let def = self.item_def[&item];
                match self.ast.item(item).kind {
                    ItemKind::Struct(_) => Ty::Struct(def),
                    ItemKind::Enum(_) => Ty::Enum(def),
                    _ => Ty::ErrorSet(def),
                }
            }
            Some(_) => {
                self.err("E0301", first.span, format!("`{name}` is not a type"));
                Ty::Err
            }
            None => {
                self.err(
                    "E0301",
                    first.span,
                    format!("cannot find the type `{name}`"),
                );
                Ty::Err
            }
        }
    }

    // ------------------------------------------------------------ constants

    /// The value of an integer expression the compiler can compute, such as an array length.
    pub(crate) fn const_int(&self, e: ExprId) -> Option<i128> {
        self.const_int_depth(e, 0)
    }

    fn const_int_depth(&self, e: ExprId, depth: u32) -> Option<i128> {
        if depth > 32 {
            return None;
        }
        let rec = |x: ExprId| self.const_int_depth(x, depth + 1);
        match &self.ast.expr(e).kind {
            ExprKind::Int(v) => Some(*v as i128),
            ExprKind::Char(c) => Some(*c as i128),
            ExprKind::Paren(x) => rec(*x),
            ExprKind::Unary {
                op: UnOp::Neg,
                expr,
            } => rec(*expr).map(|v| -v),
            ExprKind::Binary { op, lhs, rhs } => {
                let (a, b) = (rec(*lhs)?, rec(*rhs)?);
                match op {
                    BinOp::Add => a.checked_add(b),
                    BinOp::Sub => a.checked_sub(b),
                    BinOp::Mul => a.checked_mul(b),
                    BinOp::Div => a.checked_div(b),
                    BinOp::Rem => a.checked_rem(b),
                    BinOp::Shl => u32::try_from(b)
                        .ok()
                        .filter(|s| *s < 100)
                        .and_then(|s| a.checked_shl(s)),
                    BinOp::Shr => u32::try_from(b).ok().filter(|s| *s < 100).map(|s| a >> s),
                    BinOp::BitAnd => Some(a & b),
                    BinOp::BitOr => Some(a | b),
                    BinOp::BitXor => Some(a ^ b),
                    _ => None,
                }
            }
            ExprKind::Ident { name, .. } => self.const_name_depth(name, depth + 1),
            _ => None,
        }
    }

    /// The value of a top-level `val` with this name, if it is a computable integer.
    pub(crate) fn const_name(&self, name: &str) -> Option<i128> {
        self.const_name_depth(name, 0)
    }

    fn const_name_depth(&self, name: &str, depth: u32) -> Option<i128> {
        match self.module_kind(name)? {
            SymKind::Const(item) => match &self.ast.item(item).kind {
                ItemKind::Const { value, .. } => self.const_int_depth(*value, depth),
                _ => None,
            },
            _ => None,
        }
    }
}
