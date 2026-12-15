//! Items, function bodies, blocks and statements.

use crate::v0::unsupported;
use crate::*;

impl Checker<'_> {
    pub(crate) fn check_items(&mut self) {
        let items = self.parsed.file.items.clone();
        for id in items {
            self.check_item(id);
        }
    }

    fn check_item(&mut self, id: ItemId) {
        let ast = self.ast;
        let item = ast.item(id);
        match &item.kind {
            ItemKind::Fun(f) => {
                if item
                    .decorators
                    .iter()
                    .any(|d| d.path.len() == 1 && d.path[0].name == "test")
                    && (!f.params.is_empty() || !f.generics.is_empty())
                {
                    self.err_help(
                        "E0392",
                        f.name.span,
                        "a `@test` function takes no parameters",
                        "write `@test fun name() { … }`",
                    );
                }
                if let Some(&fid) = self.fun_of_item.get(&id) {
                    if item
                        .decorators
                        .iter()
                        .any(|d| d.path.len() == 1 && d.path[0].name == "test")
                        && !matches!(self.funs[fid].ret, Ty::Void | Ty::Err | Ty::Unknown)
                    {
                        self.err_help(
                            "E0392",
                            f.name.span,
                            "a `@test` function returns nothing",
                            "a test passes when it ends and fails when an `assert` or a panic stops it",
                        );
                    }
                    self.in_test = item
                        .decorators
                        .iter()
                        .any(|d| d.path.len() == 1 && d.path[0].name == "test");
                    self.check_fun(fid, f);
                    self.in_test = false;
                }
            }
            ItemKind::Struct(s) => {
                let Some(&def) = self.item_def.get(&id) else {
                    return;
                };
                for m in &s.members {
                    match &m.kind {
                        MemberKind::Field {
                            default: Some(d), ..
                        } => {
                            let name = match &m.kind {
                                MemberKind::Field { name, .. } => name.name.clone(),
                                _ => String::new(),
                            };
                            if let Some(f) = self.structs[def]
                                .fields
                                .iter()
                                .find(|f| f.name == name)
                                .cloned()
                            {
                                let t = self.check_expr(*d, Some(&f.ty));
                                self.coerce(ast.expr(*d).span, &t, &f.ty);
                            }
                        }
                        MemberKind::Fun(f) => self.check_member_fun(m.span.start, f),
                        _ => {}
                    }
                }
            }
            ItemKind::Extension(x) => {
                for m in &x.members {
                    if let MemberKind::Fun(f) = &m.kind {
                        self.check_member_fun(m.span.start, f);
                    }
                }
            }
            ItemKind::Enum(e) => {
                let Some(&def) = self.item_def.get(&id) else {
                    return;
                };
                let backing = self.enums[def].backing.clone();
                for v in &e.variants {
                    if let Some(x) = v.value {
                        let t = self.check_expr(x, Some(&backing));
                        self.coerce(ast.expr(x).span, &t, &backing);
                    }
                }
            }
            ItemKind::Const { .. } => {
                self.item_type(id);
            }
            ItemKind::Static { ty, value, .. } => {
                let t = self.item_type(id);
                if let Some(v) = value {
                    let found = self.check_expr(*v, Some(&t));
                    self.coerce(ast.expr(*v).span, &found, &t);
                }
                let _ = ty;
            }
            ItemKind::App(a) => {
                for m in &a.members {
                    match m {
                        AppMember::Event(e) => self.check_event(e),
                        AppMember::Item(tid) => self.check_item(*tid),
                        AppMember::Shared { .. } => {}
                    }
                }
            }
            ItemKind::Task(t) => {
                if let Some(&fid) = self.fun_of_item.get(&id) {
                    let sig = self.funs[fid].clone();
                    self.check_body(t.name.span, &sig, &t.params, &t.body);
                }
            }
            ItemKind::Comptime(b) => {
                self.ctx.push(FnCtx {
                    kind: CtxKind::Fun,
                    ret: Ty::Void,
                    self_ty: None,
                    self_mode: SelfMode::Plain,
                    loops: Vec::new(),
                });
                self.check_block(b, None);
                self.ctx.pop();
            }
            ItemKind::Error(_)
            | ItemKind::Union(_)
            | ItemKind::Interface(_)
            | ItemKind::TypeAlias { .. } => {}
        }
    }

    fn check_member_fun(&mut self, key: u32, f: &FunDecl) {
        if let Some(&fid) = self.member_fun.get(&key) {
            self.check_fun(fid, f);
        }
    }

    fn check_fun(&mut self, fid: usize, f: &FunDecl) {
        let Some(body) = &f.body else { return };
        let sig = self.funs[fid].clone();
        self.check_body(f.name.span, &sig, &f.params, body);
    }

    /// Checks one function, method or task body against its signature.
    fn check_body(&mut self, name_span: Span, sig: &FunSig, params: &[Param], body: &Block) {
        self.pin_uses.clear();
        self.push_scope();
        self.ctx.push(FnCtx {
            kind: CtxKind::Fun,
            ret: sig.ret.clone(),
            self_ty: sig.self_ty.clone(),
            self_mode: sig.self_mode,
            loops: Vec::new(),
        });
        for (p, ps) in params.iter().zip(&sig.params) {
            let kind = match ps.conv {
                Convention::Borrowed => LocalKind::ParamBorrowed,
                Convention::Inout => LocalKind::ParamInout,
                Convention::Consuming => LocalKind::ParamOwned,
            };
            self.declare(&p.name, ps.ty.clone(), kind);
            if let Some(d) = p.default {
                let t = self.check_expr(d, Some(&ps.ty));
                self.coerce(self.ast.expr(d).span, &t, &ps.ty);
            }
        }
        let ret = sig.ret.clone();
        let expect_value = !matches!(ret, Ty::Void | Ty::Err | Ty::Unknown);
        let t = self.check_block(body, expect_value.then_some(&ret));
        if expect_value && t != Ty::Never {
            let ok_without_value = matches!(&ret, Ty::ErrorUnion { ok, .. } if **ok == Ty::Void);
            if t == Ty::Void {
                // The body ends without producing a value.
                if !ok_without_value {
                    let msg = format!(
                        "`{}` can reach its end without returning {}",
                        sig.name,
                        self.show(&ret)
                    );
                    self.err_help("E0313", name_span, msg, "return a value on every path");
                }
            } else if let Some(tail) = body.tail {
                self.coerce_expr(tail, &t, &ret);
            }
        }
        self.ctx.pop();
        self.pop_scope();
    }

    pub(crate) fn check_event(&mut self, e: &EventBlock) {
        match &e.head {
            EventHead::Every(x) => {
                let t = self.check_expr(*x, Some(&Ty::Qty(Dim::Time)));
                self.coerce(self.ast.expr(*x).span, &t, &Ty::Qty(Dim::Time));
            }
            EventHead::On(_) | EventHead::After(_) => {
                // Inside a task body the v0 pass has not seen it, so report it here.
                if self.ctx.last().is_some() {
                    unsupported(&mut self.diags, e.span, "`on` and `after` event blocks");
                }
            }
        }
        let (self_ty, self_mode) = self.ctx.last().map_or((None, SelfMode::Plain), |c| {
            (c.self_ty.clone(), c.self_mode)
        });
        self.ctx.push(FnCtx {
            kind: CtxKind::Event,
            ret: Ty::Void,
            self_ty,
            self_mode,
            loops: Vec::new(),
        });
        self.check_block(&e.body, None);
        self.ctx.pop();
    }

    // ------------------------------------------------------------ blocks and statements

    pub(crate) fn check_block(&mut self, b: &Block, expected: Option<&Ty>) -> Ty {
        self.push_scope();
        let mut diverges = false;
        for s in &b.stmts {
            if self.check_stmt(s) {
                diverges = true;
            }
        }
        let tail = b.tail.map(|t| self.check_expr(t, expected));
        self.pop_scope();
        if diverges {
            return Ty::Never;
        }
        tail.unwrap_or(Ty::Void)
    }

    /// Checks a statement; returns true if control cannot continue past it.
    fn check_stmt(&mut self, s: &Stmt) -> bool {
        match &s.kind {
            StmtKind::Local(l) => {
                if l.is_tuple {
                    unsupported(&mut self.diags, s.span, "tuple bindings");
                    if let Some(v) = l.value {
                        self.check_expr(v, None);
                    }
                    for n in &l.binding {
                        self.declare(n, Ty::Unknown, LocalKind::Val);
                    }
                    return false;
                }
                let name = &l.binding[0];
                let declared = l.ty.map(|t| self.resolve_type(t));
                let mut diverges = false;
                let ty = match (l.value, declared) {
                    (Some(v), d) => {
                        let t = self.check_expr(v, d.as_ref());
                        diverges = t == Ty::Never;
                        match d {
                            Some(d) => {
                                self.coerce_expr(v, &t, &d);
                                d
                            }
                            None if matches!(t, Ty::IntLit | Ty::FloatLit) => {
                                let kind = if l.mutable {
                                    LocalKind::Var
                                } else {
                                    LocalKind::Val
                                };
                                self.declare_open(name, t, kind, v);
                                return diverges;
                            }
                            None => self.default_binding(v, t),
                        }
                    }
                    (None, Some(d)) => {
                        if !l.mutable {
                            self.err_help(
                                "E0305",
                                name.span,
                                format!("`val {}` needs a value", name.name),
                                "give it a value, or use `var` to assign it later",
                            );
                        }
                        d
                    }
                    (None, None) => {
                        self.err_help(
                            "E0305",
                            name.span,
                            format!("`{}` needs a type or a value", name.name),
                            "write `var x: u8` or `val x = 0`",
                        );
                        Ty::Err
                    }
                };
                self.declare(
                    name,
                    ty,
                    if l.mutable {
                        LocalKind::Var
                    } else {
                        LocalKind::Val
                    },
                );
                diverges
            }
            StmtKind::Assign { target, op, value } => {
                self.check_assign(*target, *op, *value);
                false
            }
            StmtKind::Expr(e) => self.check_expr(*e, None) == Ty::Never,
            StmtKind::Defer {
                on_error_only,
                body,
            } => {
                if *on_error_only {
                    let returns_error = self.ctx.last().is_some_and(|c| {
                        matches!(c.ret, Ty::ErrorUnion { .. } | Ty::Err | Ty::Unknown)
                    });
                    if !returns_error {
                        self.err_help(
                            "E0315",
                            s.span,
                            "`errdefer` only runs when the function returns an error, but this one cannot",
                            "use `defer`, or change the return type to `!T`",
                        );
                    }
                }
                self.check_expr(*body, None);
                false
            }
            StmtKind::Event(e) => {
                self.check_event(e);
                false
            }
            StmtKind::Item(_) => {
                unsupported(&mut self.diags, s.span, "declarations inside functions");
                false
            }
        }
    }

    fn check_assign(&mut self, target: ExprId, op: AssignOp, value: ExprId) {
        let ast = self.ast;
        let mut pre: Option<Ty> = None;
        let mut tt = self.check_expr(target, None);
        self.check_place(target);
        // `var total = 0; total += byte` decides that `total` is a byte-sized integer.
        if matches!(tt, Ty::IntLit | Ty::FloatLit) && !matches!(op, AssignOp::Shl | AssignOp::Shr) {
            let tv = self.check_expr(value, None);
            if matches!(tv, Ty::Int { .. } | Ty::Float(_)) {
                self.fix_open(target, &tv);
                tt = tv.clone();
            }
            pre = Some(tv);
        }
        let vsp = ast.expr(value).span;
        let sym = match op {
            AssignOp::Assign => "=",
            AssignOp::Add => "+=",
            AssignOp::Sub => "-=",
            AssignOp::Mul => "*=",
            AssignOp::Div => "/=",
            AssignOp::Rem => "%=",
            AssignOp::And => "&=",
            AssignOp::Or => "|=",
            AssignOp::Xor => "^=",
            AssignOp::Shl => "<<=",
            AssignOp::Shr => ">>=",
            AssignOp::AddSat => "+|=",
            AssignOp::SubSat => "-|=",
        };
        let bitwise = matches!(
            op,
            AssignOp::And | AssignOp::Or | AssignOp::Xor | AssignOp::Shl | AssignOp::Shr
        );
        if op != AssignOp::Assign && !tt.is_poison() {
            let ok = if bitwise {
                tt.is_int()
            } else {
                tt.is_numeric()
            };
            if !ok {
                let msg = format!("`{sym}` does not work on {}", self.show(&tt));
                self.err("E0309", ast.expr(target).span, msg);
                self.check_expr(value, None);
                return;
            }
        }
        if matches!(op, AssignOp::Shl | AssignOp::Shr) {
            let tv = match pre.take() {
                Some(tv) => tv,
                None => self.check_expr(value, None),
            };
            if !tv.is_int() && !tv.is_poison() {
                let msg = format!(
                    "a shift amount must be an integer, found {}",
                    self.show(&tv)
                );
                self.err("E0309", vsp, msg);
            }
            return;
        }
        let tv = match pre {
            Some(tv) => tv,
            None => self.check_expr(value, Some(&tt)),
        };
        self.coerce_expr(value, &tv, &tt);
        let _ = vsp;
    }
}
