//! A stable, readable S-expression rendering of the syntax tree, used by parse snapshot tests.

use crate::Parsed;
use crate::ast::*;

/// Renders a whole parsed file. The output depends only on the tree, never on IDs or spans.
pub fn dump(parsed: &Parsed) -> String {
    let d = Dump { ast: &parsed.ast };
    let mut out = String::new();
    for imp in &parsed.file.imports {
        out += &d.import(imp);
        out.push('\n');
    }
    for &id in &parsed.file.items {
        out += &d.item(id, 0);
        out.push('\n');
    }
    out
}

struct Dump<'a> {
    ast: &'a Ast,
}

fn pad(n: usize) -> String {
    "  ".repeat(n)
}

fn path(p: &[Ident]) -> String {
    p.iter()
        .map(|i| i.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

fn bounds(b: &[Vec<Ident>]) -> String {
    b.iter().map(|p| path(p)).collect::<Vec<_>>().join(" + ")
}

impl Dump<'_> {
    fn import(&self, imp: &Import) -> String {
        match &imp.kind {
            ImportKind::Kiln {
                path: p,
                set,
                alias,
            } => {
                let mut s = format!("(import {}", path(p));
                if let Some(set) = set {
                    let names: Vec<String> = set
                        .iter()
                        .map(|n| match &n.alias {
                            Some(a) => format!("{} as {}", n.name.name, a.name),
                            None => n.name.name.clone(),
                        })
                        .collect();
                    s += &format!(" {{{}}}", names.join(", "));
                }
                if let Some(a) = alias {
                    s += &format!(" as {}", a.name);
                }
                s + ")"
            }
            ImportKind::Foreign {
                lang,
                file,
                alias,
                directives,
            } => {
                let mut s =
                    format!("(import-{:?} {:?} as {}", lang, file, alias.name).to_lowercase();
                for d in directives {
                    s += &match d {
                        ForeignDirective::Define { name, value } => match value {
                            Some(v) => format!(" (define {} {})", name.name, self.expr(*v, 0)),
                            None => format!(" (define {})", name.name),
                        },
                        ForeignDirective::Include(f) => format!(" (include {f:?})"),
                        ForeignDirective::Patch(f) => format!(" (patch {f:?})"),
                        ForeignDirective::Wrap { func, error, map } => {
                            let m: Vec<String> = map
                                .iter()
                                .map(|(a, b)| {
                                    format!("{} -> {}", self.expr(*a, 0), self.expr(*b, 0))
                                })
                                .collect();
                            format!(
                                " (wrap {} {} [{}])",
                                func.name,
                                self.ty(*error),
                                m.join(", ")
                            )
                        }
                    };
                }
                s + ")"
            }
        }
    }

    fn decorators(&self, ds: &[Decorator]) -> String {
        ds.iter()
            .map(|d| {
                if d.args.is_empty() {
                    format!("@{} ", path(&d.path))
                } else {
                    format!("@{}({}) ", path(&d.path), self.args(&d.args, 0))
                }
            })
            .collect()
    }

    fn generics_params(&self, g: &[GenericParam]) -> String {
        if g.is_empty() {
            return String::new();
        }
        let v: Vec<String> = g
            .iter()
            .map(|p| match p {
                GenericParam::Type { name, bounds: b } if b.is_empty() => name.name.clone(),
                GenericParam::Type { name, bounds: b } => format!("{}: {}", name.name, bounds(b)),
                GenericParam::Comptime { name, ty } => {
                    format!("comptime {}: {}", name.name, self.ty(*ty))
                }
            })
            .collect();
        format!("<{}>", v.join(", "))
    }

    fn params(&self, ps: &[Param]) -> String {
        let v: Vec<String> = ps
            .iter()
            .map(|p| {
                let conv = match p.convention {
                    Convention::Borrowed => "",
                    Convention::Inout => "inout ",
                    Convention::Consuming => "consuming ",
                };
                let mut s = format!(
                    "{}{}{}: {}{}",
                    self.decorators(&p.decorators),
                    if p.comptime { "comptime " } else { "" },
                    p.name.name,
                    conv,
                    self.ty(p.ty)
                );
                if let Some(d) = p.default {
                    s += &format!(" = {}", self.expr(d, 0));
                }
                s
            })
            .collect();
        format!("({})", v.join(", "))
    }

    fn fun(&self, f: &FunDecl, ind: usize) -> String {
        let mode = match f.self_mode {
            SelfMode::Plain => "",
            SelfMode::Mut => "mut ",
            SelfMode::Consuming => "consuming ",
        };
        let recv = if f.receiver.is_empty() {
            String::new()
        } else {
            format!("{}.", path(&f.receiver))
        };
        let mut s = format!(
            "({mode}fun {recv}{}{}{}",
            f.name.name,
            self.generics_params(&f.generics),
            self.params(&f.params)
        );
        if let Some(r) = f.ret {
            s += &format!(" : {}", self.ty(r));
        }
        for w in &f.wheres {
            s += &format!(" where {}: {}", w.name.name, bounds(&w.bounds));
        }
        match &f.body {
            Some(b) => s += &format!(" {}", self.block(b, ind)),
            None => s += " ;",
        }
        s + ")"
    }

    fn members(&self, ms: &[Member], ind: usize) -> String {
        let mut s = String::new();
        for m in ms {
            s += &format!(
                "\n{}{}{}",
                pad(ind + 1),
                self.decorators(&m.decorators),
                if m.private { "private " } else { "" }
            );
            s += &match &m.kind {
                MemberKind::Field { name, ty, default } => {
                    let mut f = format!("(field {}: {}", name.name, self.ty(*ty));
                    if let Some(d) = default {
                        f += &format!(" = {}", self.expr(*d, ind + 1));
                    }
                    f + ")"
                }
                MemberKind::Fun(f) => self.fun(f, ind + 1),
                MemberKind::Item(id) => self.item(*id, ind + 1),
            };
        }
        s
    }

    fn variants(&self, vs: &[Variant]) -> String {
        vs.iter()
            .map(|v| {
                let mut s = format!("{}{}", self.decorators(&v.decorators), v.name.name);
                if !v.payload.is_empty() {
                    let p: Vec<String> = v.payload.iter().map(|t| self.ty(*t)).collect();
                    s += &format!("({})", p.join(", "));
                }
                if let Some(e) = v.value {
                    s += &format!(" = {}", self.expr(e, 0));
                }
                s
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn event(&self, e: &EventBlock, ind: usize) -> String {
        let (kw, head) = match &e.head {
            EventHead::On(x) => ("on", x),
            EventHead::Every(x) => ("every", x),
            EventHead::After(x) => ("after", x),
        };
        format!(
            "({}{} {} {})",
            self.decorators(&e.decorators),
            kw,
            self.expr(*head, ind),
            self.block(&e.body, ind)
        )
    }

    fn item(&self, id: ItemId, ind: usize) -> String {
        let it = self.ast.item(id);
        let pre = format!(
            "{}{}",
            self.decorators(&it.decorators),
            if it.private { "private " } else { "" }
        );
        let body = match &it.kind {
            ItemKind::Fun(f) => self.fun(f, ind),
            ItemKind::Struct(s) | ItemKind::Union(s) => {
                let kw = if matches!(it.kind, ItemKind::Struct(_)) {
                    "struct"
                } else {
                    "union"
                };
                let b = if s.bounds.is_empty() {
                    String::new()
                } else {
                    format!(" : {}", bounds(&s.bounds))
                };
                format!(
                    "({kw} {}{}{b}{})",
                    s.name.name,
                    self.generics_params(&s.generics),
                    self.members(&s.members, ind)
                )
            }
            ItemKind::Enum(e) => {
                let b = e
                    .backing
                    .map_or(String::new(), |t| format!(" : {}", self.ty(t)));
                format!("(enum {}{b} [{}])", e.name.name, self.variants(&e.variants))
            }
            ItemKind::Error(ErrorDecl::Set { name, variants }) => {
                format!("(error {} [{}])", name.name, self.variants(variants))
            }
            ItemKind::Error(ErrorDecl::Union { name, parts }) => {
                format!("(error {} = {})", name.name, bounds(parts))
            }
            ItemKind::Interface(i) => {
                let mut s = format!(
                    "(interface {}{}",
                    i.name.name,
                    self.generics_params(&i.generics)
                );
                if !i.bounds.is_empty() {
                    s += &format!(" : {}", bounds(&i.bounds));
                }
                for m in &i.methods {
                    s += &format!(
                        "\n{}{}{}",
                        pad(ind + 1),
                        self.decorators(&m.decorators),
                        self.fun(&m.fun, ind + 1)
                    );
                }
                s + ")"
            }
            ItemKind::Extension(x) => {
                let b = if x.bounds.is_empty() {
                    String::new()
                } else {
                    format!(" : {}", bounds(&x.bounds))
                };
                format!(
                    "(extension {}{}{b}{})",
                    path(&x.target),
                    self.generics_params(&x.generics),
                    self.members(&x.members, ind)
                )
            }
            ItemKind::Const { name, ty, value } => {
                let t = ty.map_or(String::new(), |t| format!(": {} ", self.ty(t)));
                format!("(val {} {t}= {})", name.name, self.expr(*value, ind))
            }
            ItemKind::Static {
                mutable,
                name,
                ty,
                value,
            } => {
                let mut s = format!(
                    "(static {}{}: {}",
                    if *mutable { "mut " } else { "" },
                    name.name,
                    self.ty(*ty)
                );
                if let Some(v) = value {
                    s += &format!(" = {}", self.expr(*v, ind));
                }
                s + ")"
            }
            ItemKind::TypeAlias { name, generics, ty } => {
                format!(
                    "(type {}{} = {})",
                    name.name,
                    self.generics_params(generics),
                    self.ty(*ty)
                )
            }
            ItemKind::App(a) => {
                let mut s = format!("(app {}", a.name.name);
                for m in &a.members {
                    s += &format!("\n{}", pad(ind + 1));
                    s += &match m {
                        AppMember::Shared {
                            name, ty, value, ..
                        } => {
                            let mut x = format!("(shared var {}: {}", name.name, self.ty(*ty));
                            if let Some(v) = value {
                                x += &format!(" = {}", self.expr(*v, ind + 1));
                            }
                            x + ")"
                        }
                        AppMember::Event(e) => self.event(e, ind + 1),
                        AppMember::Item(i) => self.item(*i, ind + 1),
                    };
                }
                s + ")"
            }
            ItemKind::Task(t) => {
                let r = t
                    .ret
                    .map_or(String::new(), |r| format!(" : {}", self.ty(r)));
                format!(
                    "(task {}{}{r} {})",
                    t.name.name,
                    self.params(&t.params),
                    self.block(&t.body, ind)
                )
            }
            ItemKind::Comptime(b) => format!("(comptime {})", self.block(b, ind)),
        };
        format!("{pre}{body}")
    }

    // ---------------------------------------------------------------- types

    fn generic_args(&self, g: &[GenericArg]) -> String {
        if g.is_empty() {
            return String::new();
        }
        let v: Vec<String> = g
            .iter()
            .map(|a| match a {
                GenericArg::Type(t) => self.ty(*t),
                GenericArg::Expr(e) => self.expr(*e, 0),
            })
            .collect();
        format!("<{}>", v.join(", "))
    }

    fn ty(&self, id: TypeId) -> String {
        match &self.ast.ty(id).kind {
            TypeKind::Path { path: p, generics } => {
                format!("{}{}", path(p), self.generic_args(generics))
            }
            TypeKind::Call { path: p, args } => format!("{}({})", path(p), self.args(args, 0)),
            TypeKind::Optional(t) => format!("{}?", self.ty(*t)),
            TypeKind::ErrorUnion { set, ok } => {
                format!(
                    "{}!{}",
                    set.as_ref().map_or(String::new(), |s| path(s)),
                    self.ty(*ok)
                )
            }
            TypeKind::Any(p) => format!("any {}", path(p)),
            TypeKind::Fun { params, ret } => {
                let p: Vec<String> = params.iter().map(|t| self.ty(*t)).collect();
                format!("({}) -> {}", p.join(", "), self.ty(*ret))
            }
            TypeKind::Paren(t) => format!("({})", self.ty(*t)),
            TypeKind::Struct(ms) => format!("(struct{})", self.members(ms, 0)),
            TypeKind::TypeKw => "type".into(),
        }
    }

    // ---------------------------------------------------------------- statements

    fn block(&self, b: &Block, ind: usize) -> String {
        if b.stmts.is_empty() && b.tail.is_none() {
            return "{}".into();
        }
        let mut s = String::from("{");
        for st in &b.stmts {
            s += &format!("\n{}{}", pad(ind + 1), self.stmt(st, ind + 1));
        }
        if let Some(t) = b.tail {
            s += &format!("\n{}=> {}", pad(ind + 1), self.expr(t, ind + 1));
        }
        s + &format!("\n{}}}", pad(ind))
    }

    fn stmt(&self, st: &Stmt, ind: usize) -> String {
        match &st.kind {
            StmtKind::Local(l) => {
                let names: Vec<&str> = l.binding.iter().map(|i| i.name.as_str()).collect();
                let name = if l.is_tuple {
                    format!("({})", names.join(", "))
                } else {
                    names.join("")
                };
                let mut s = format!("({} {name}", if l.mutable { "var" } else { "val" });
                if let Some(t) = l.ty {
                    s += &format!(": {}", self.ty(t));
                }
                if let Some(v) = l.value {
                    s += &format!(" = {}", self.expr(v, ind));
                }
                s + ")"
            }
            StmtKind::Assign { target, op, value } => {
                format!(
                    "(assign {:?} {} {})",
                    op,
                    self.expr(*target, ind),
                    self.expr(*value, ind)
                )
            }
            StmtKind::Expr(e) => self.expr(*e, ind),
            StmtKind::Defer {
                on_error_only,
                body,
            } => {
                format!(
                    "({} {})",
                    if *on_error_only { "errdefer" } else { "defer" },
                    self.expr(*body, ind)
                )
            }
            StmtKind::Event(e) => self.event(e, ind),
            StmtKind::Item(i) => self.item(*i, ind),
        }
    }

    // ---------------------------------------------------------------- expressions

    fn args(&self, args: &[Arg], ind: usize) -> String {
        args.iter()
            .map(|a| {
                format!(
                    "{}{}{}",
                    a.name
                        .as_ref()
                        .map_or(String::new(), |n| format!("{}: ", n.name)),
                    if a.borrow { "&" } else { "" },
                    self.expr(a.value, ind)
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn cond(&self, c: &Condition, ind: usize) -> String {
        match c {
            Condition::Unwrap { name, value } => {
                format!("val {} = {}", name.name, self.expr(*value, ind))
            }
            Condition::Expr(e) => self.expr(*e, ind),
        }
    }

    fn label(l: &Option<Label>) -> String {
        l.as_ref()
            .map_or(String::new(), |l| format!("{}@ ", l.0.name))
    }

    fn opt(&self, e: Option<ExprId>, ind: usize) -> String {
        e.map_or("_".into(), |e| self.expr(e, ind))
    }

    fn expr(&self, id: ExprId, ind: usize) -> String {
        match &self.ast.expr(id).kind {
            ExprKind::Int(v) => v.to_string(),
            ExprKind::Float(s) => s.clone(),
            ExprKind::Str { parts, c } => {
                let mut s = String::from(if *c { "c\"" } else { "\"" });
                for p in parts {
                    match p {
                        StrPart::Lit(t) => s += &t.escape_debug().to_string(),
                        StrPart::Interp { expr, spec } => {
                            let e = match expr {
                                ExprIdOrErr::Ok(e) => self.expr(*e, ind),
                                ExprIdOrErr::Err => "<error>".into(),
                            };
                            match spec {
                                Some(sp) => s += &format!("{{{e}:{sp}}}"),
                                None => s += &format!("{{{e}}}"),
                            }
                        }
                    }
                }
                s + "\""
            }
            ExprKind::RawStr(s) => format!("\"\"\"{}\"\"\"", s.escape_debug()),
            ExprKind::Char(c) => format!("'{}'", char::from_u32(*c).unwrap_or('?').escape_debug()),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Null => "null".into(),
            ExprKind::Ident { name, generics } => format!("{name}{}", self.generic_args(generics)),
            ExprKind::SelfValue => "self".into(),
            ExprKind::Paren(e) => format!("({})", self.expr(*e, ind)),
            ExprKind::Tuple(es) => {
                format!(
                    "(tuple {})",
                    es.iter()
                        .map(|e| self.expr(*e, ind))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
            }
            ExprKind::EnumShorthand(n) => format!(".{n}"),
            ExprKind::AnonStruct(fs) => {
                let v: Vec<String> = fs
                    .iter()
                    .map(|f| match f.value {
                        Some(v) => format!("{}: {}", f.name.name, self.expr(v, ind)),
                        None => f.name.name.clone(),
                    })
                    .collect();
                format!(".{{{}}}", v.join(", "))
            }
            ExprKind::Array(es) => format!(
                "[{}]",
                es.iter()
                    .map(|e| self.expr(*e, ind))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ExprKind::ErrorLit(n) => format!("error.{n}"),
            ExprKind::Fun(f) => {
                let r = f
                    .ret
                    .map_or(String::new(), |r| format!(" : {}", self.ty(r)));
                format!(
                    "(lambda{}{r} {})",
                    self.params(&f.params),
                    self.block(&f.body, ind)
                )
            }
            ExprKind::StructType(ms) => format!("(struct{})", self.members(ms, ind)),
            ExprKind::Return(v) => v.map_or("(return)".into(), |v| {
                format!("(return {})", self.expr(v, ind))
            }),
            ExprKind::Break { label, value } => {
                let mut s = String::from("(break");
                if let Some(l) = label {
                    s += &format!("@{}", l.name);
                }
                if let Some(v) = value {
                    s += &format!(" {}", self.expr(*v, ind));
                }
                s + ")"
            }
            ExprKind::Continue { label } => match label {
                Some(l) => format!("(continue@{})", l.name),
                None => "(continue)".into(),
            },
            ExprKind::Unsafe(b) => format!("(unsafe {})", self.block(b, ind)),
            ExprKind::Comptime(e) => format!("(comptime {})", self.expr(*e, ind)),
            ExprKind::Block(b) => self.block(b, ind),
            ExprKind::If { cond, then, els } => {
                let mut s = format!("(if {} {}", self.cond(cond, ind), self.block(then, ind));
                if let Some(e) = els {
                    s += &format!(" else {}", self.expr(*e, ind));
                }
                s + ")"
            }
            ExprKind::When { subject, arms } => {
                let mut s = format!(
                    "(when {}",
                    subject.map_or("_".into(), |e| self.expr(e, ind))
                );
                for a in arms {
                    s += &format!("\n{}", pad(ind + 1));
                    if a.is_else {
                        s += "else";
                    } else {
                        let ps: Vec<String> = a.patterns.iter().map(|p| self.pat(*p)).collect();
                        s += &ps.join(", ");
                        if let Some(g) = a.guard {
                            s += &format!(" if {}", self.expr(g, ind + 1));
                        }
                    }
                    s += &format!(" -> {}", self.expr(a.body, ind + 1));
                }
                s + ")"
            }
            ExprKind::Loop { label, max, body } => {
                let m = max.map_or(String::new(), |m| format!("(max: {}) ", self.expr(m, ind)));
                format!("({}loop {m}{})", Self::label(label), self.block(body, ind))
            }
            ExprKind::While { label, cond, body } => {
                format!(
                    "({}while {} {})",
                    Self::label(label),
                    self.cond(cond, ind),
                    self.block(body, ind)
                )
            }
            ExprKind::For {
                label,
                binding,
                iter,
                body,
            } => {
                let b = match binding {
                    ForBinding::One(a) => a.name.clone(),
                    ForBinding::Pair(a, b) => format!("({}, {})", a.name, b.name),
                };
                format!(
                    "({}for {b} in {} {})",
                    Self::label(label),
                    self.expr(*iter, ind),
                    self.block(body, ind)
                )
            }
            ExprKind::Select(arms) => {
                let mut s = String::from("(select");
                for a in arms {
                    s += &format!(
                        "\n{}await {} -> {}",
                        pad(ind + 1),
                        self.expr(a.source, ind + 1),
                        self.expr(a.body, ind + 1)
                    );
                }
                s + ")"
            }
            ExprKind::Lock { target, body } => match body {
                Some(b) => format!("(lock {} {})", self.expr(*target, ind), self.block(b, ind)),
                None => format!("(lock {})", self.expr(*target, ind)),
            },
            ExprKind::Unary { op, expr } => format!(
                "({} {})",
                format!("{op:?}").to_lowercase(),
                self.expr(*expr, ind)
            ),
            ExprKind::Binary { op, lhs, rhs } => {
                format!(
                    "({} {} {})",
                    format!("{op:?}").to_lowercase(),
                    self.expr(*lhs, ind),
                    self.expr(*rhs, ind)
                )
            }
            ExprKind::Cast { expr, ty } => {
                format!("(as {} {})", self.expr(*expr, ind), self.ty(*ty))
            }
            ExprKind::Range { lo, hi, inclusive } => {
                format!(
                    "({} {} {})",
                    if *inclusive { ".." } else { "..<" },
                    self.opt(*lo, ind),
                    self.opt(*hi, ind)
                )
            }
            ExprKind::Fallback { lhs, rhs } => {
                format!("(?: {} {})", self.expr(*lhs, ind), self.expr(*rhs, ind))
            }
            ExprKind::Catch { lhs, handler } => {
                let b = handler
                    .binding
                    .as_ref()
                    .map_or(String::new(), |b| format!("{} ", b.name));
                format!(
                    "(catch {} {b}{})",
                    self.expr(*lhs, ind),
                    self.expr(handler.body, ind)
                )
            }
            ExprKind::Call { callee, args } => format!(
                "(call {} [{}])",
                self.expr(*callee, ind),
                self.args(args, ind)
            ),
            ExprKind::Index { base, index } => format!(
                "(index {} {})",
                self.expr(*base, ind),
                self.expr(*index, ind)
            ),
            ExprKind::Slice {
                base,
                lo,
                hi,
                inclusive,
            } => format!(
                "(slice {} {} {} {})",
                self.expr(*base, ind),
                self.opt(*lo, ind),
                if *inclusive { ".." } else { "..<" },
                self.opt(*hi, ind)
            ),
            ExprKind::Field {
                base,
                name,
                generics,
            } => {
                format!(
                    "(. {} {}{})",
                    self.expr(*base, ind),
                    name.name,
                    self.generic_args(generics)
                )
            }
            ExprKind::OptField { base, name } => {
                format!("(?. {} {})", self.expr(*base, ind), name.name)
            }
        }
    }

    fn pat(&self, id: PatId) -> String {
        match &self.ast.pat(id).kind {
            PatKind::Wildcard => "_".into(),
            PatKind::Null => "null".into(),
            PatKind::Bind(i) => i.name.clone(),
            PatKind::Literal { lo, hi, inclusive } => match hi {
                Some(h) => format!(
                    "{}{}{}",
                    self.expr(*lo, 0),
                    if *inclusive { ".." } else { "..<" },
                    self.expr(*h, 0)
                ),
                None => self.expr(*lo, 0),
            },
            PatKind::Variant {
                path: p,
                name,
                fields,
            } => {
                let mut s = if p.is_empty() {
                    format!(".{}", name.name)
                } else {
                    format!("{}.{}", path(p), name.name)
                };
                if !fields.is_empty() {
                    let f: Vec<String> = fields.iter().map(|f| self.pat(*f)).collect();
                    s += &format!("({})", f.join(", "));
                }
                s
            }
            PatKind::Tuple(ps) => format!(
                "({})",
                ps.iter()
                    .map(|p| self.pat(*p))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}
