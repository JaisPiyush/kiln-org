//! Statements, control flow, and the cleanup that runs when a scope is left.

use crate::{DeferRec, Dest, Exit, Gen, LoopRec, Scope, Vars};
use kiln_check::Ty;
use kiln_syntax::ast::*;

/// A name introduced by a condition or pattern, declared at the top of the branch it guards.
type Binding = (String, Ty, String);

impl Gen<'_> {
    // ------------------------------------------------------------ statements

    pub(crate) fn stmt(&mut self, s: &Stmt) {
        self.mark(s.span);
        match &s.kind {
            StmtKind::Local(l) => self.local(l),
            StmtKind::Assign { target, op, value } => self.assign(*target, *op, *value),
            StmtKind::Expr(e) => self.lower_to(*e, &Dest::Discard),
            StmtKind::Defer {
                on_error_only,
                body,
            } => {
                let vars: Vec<Vars> = self.f.scopes.iter().map(|s| s.vars.clone()).collect();
                if let Some(sc) = self.f.scopes.last_mut() {
                    sc.defers.push(DeferRec {
                        body: *body,
                        err_only: *on_error_only,
                        vars,
                    });
                }
            }
            StmtKind::Event(_) => self.unsupported("`every` blocks inside other statements"),
            StmtKind::Item(_) => self.unsupported("declarations inside functions"),
        }
    }

    fn local(&mut self, l: &LocalDecl) {
        let Some(name) = l.binding.first() else {
            return;
        };
        let declared = l.ty.and_then(|t| self.ck.type_tys[t.0 as usize].clone());
        match l.value {
            Some(v) => {
                let vt = self.ty_of(v);
                if vt == Ty::Never {
                    self.lower_to(v, &Dest::Discard);
                    return;
                }
                let t = declared.unwrap_or(vt);
                let val = self.rv_as(v, &t);
                let c = self.declare(&name.name, &t, false);
                let ct = self.ctype(&t);
                self.line(&format!("{ct} {c} KN_UNUSED = {val};"));
            }
            None => {
                let t = declared.unwrap_or(Ty::Err);
                let c = self.declare(&name.name, &t, false);
                let ct = self.ctype(&t);
                let zero = self.zero(&t);
                self.line(&format!("{ct} {c} KN_UNUSED = {zero};"));
            }
        }
    }

    fn assign(&mut self, target: ExprId, op: AssignOp, value: ExprId) {
        let tt = self.ty_of(target);
        let place = self.lv(target);
        if op == AssignOp::Assign {
            self.lower_to(value, &Dest::Var(place, tt));
            return;
        }
        let shift = matches!(op, AssignOp::Shl | AssignOp::Shr);
        let rhs_ty = if shift { self.ty_of(value) } else { tt.clone() };
        let v = self.rv_as(value, &rhs_ty);
        let name = match op {
            AssignOp::Add => "add",
            AssignOp::Sub => "sub",
            AssignOp::Mul => "mul",
            AssignOp::Div => "div",
            AssignOp::Rem => "rem",
            AssignOp::AddSat => "addsat",
            AssignOp::SubSat => "subsat",
            AssignOp::Shl => "shl",
            AssignOp::Shr => "shr",
            _ => "",
        };
        if !matches!(tt, Ty::Int { .. }) {
            self.unsupported("compound assignment on this type");
            return;
        }
        let bits = match &tt {
            Ty::Int { bits, .. } => *bits,
            _ => 32,
        };
        let expr = if shift {
            let amount = match &rhs_ty {
                Ty::Int { signed: true, .. } => format!("kn_shamt_s((int64_t){v}, {bits}u)"),
                _ => format!("kn_shamt_u((uint64_t){v}, {bits}u)"),
            };
            let h = self.int_helper(name, &tt);
            format!("{h}({place}, {amount})")
        } else if !name.is_empty() {
            let h = self.int_helper(name, &tt);
            format!("{h}({place}, {v})")
        } else {
            let sym = match op {
                AssignOp::And => "&",
                AssignOp::Or => "|",
                _ => "^",
            };
            let c = self.ctype(&tt);
            format!("(({c})({place} {sym} {v}))")
        };
        self.line(&format!("{place} = {expr};"));
    }

    // ------------------------------------------------------------ lowering into a destination

    /// Lowers `e` and stores its value in `dest`. Control flow is written as C control flow.
    pub(crate) fn lower_to(&mut self, e: ExprId, dest: &Dest) {
        let ast = self.ast;
        match &ast.expr(e).kind {
            ExprKind::Paren(x) => self.lower_to(*x, dest),
            ExprKind::Comptime(x) if !self.opts.comptime.contains_key(&e.0) => {
                self.lower_to(*x, dest);
            }
            ExprKind::Block(b) | ExprKind::Unsafe(b) => self.block_into(b, dest),
            ExprKind::If { cond, then, els } => self.if_into(cond, then, *els, dest),
            ExprKind::When { subject, arms } => self.when_into(*subject, arms, dest),
            ExprKind::Loop { body, .. } => self.loop_into(e, body, dest),
            ExprKind::While { cond, body, .. } => self.while_into(cond, body),
            ExprKind::For {
                binding,
                iter,
                body,
                ..
            } => self.for_into(binding, *iter, body),
            ExprKind::Call { callee, args } if matches!(dest, Dest::Discard) => {
                self.call_expr(e, *callee, args, false);
            }
            _ => match dest {
                Dest::Discard => {
                    let v = self.rv(e);
                    if !v.is_empty() && !v.starts_with("kn_t") {
                        self.line(&format!("(void){v};"));
                    }
                }
                Dest::Var(name, ty) => {
                    let from = self.ty_of(e);
                    let v = self.rv_as(e, ty);
                    if !matches!(from, Ty::Never | Ty::Void) && !v.is_empty() {
                        self.line(&format!("{name} = {v};"));
                    }
                }
            },
        }
    }

    pub(crate) fn block_into(&mut self, b: &Block, dest: &Dest) {
        self.line("{");
        self.indent += 1;
        self.block_inner(b, dest, None);
        self.indent -= 1;
        self.line("}");
    }

    /// The contents of a block, without braces: a scope, the statements, the value, the cleanups.
    fn block_inner(&mut self, b: &Block, dest: &Dest, binding: Option<Binding>) {
        self.push_scope();
        if let Some((name, ty, init)) = binding {
            let c = self.declare(&name, &ty, false);
            let ct = self.ctype(&ty);
            self.line(&format!("{ct} {c} KN_UNUSED = {init};"));
        }
        for s in &b.stmts {
            self.stmt(s);
        }
        if let Some(t) = b.tail {
            self.mark(self.ast.expr(t).span);
            self.lower_to(t, dest);
        }
        if !self.f.dead {
            let top = self.f.scopes.len() - 1;
            self.run_defers(top, Exit::Ok);
        }
        self.pop_scope();
    }

    /// Lowers one branch at one more level of indentation; returns whether it cannot fall through.
    fn branch(&mut self, b: &Block, dest: &Dest, binding: Option<Binding>) -> bool {
        self.indent += 1;
        self.f.dead = false;
        self.block_inner(b, dest, binding);
        let dead = self.f.dead;
        self.indent -= 1;
        dead
    }

    // ------------------------------------------------------------ if

    fn condition(&mut self, cond: &Condition) -> (String, Option<Binding>) {
        match cond {
            Condition::Expr(c) => (self.rv(*c), None),
            Condition::Unwrap { name, value } => {
                let t = self.ty_of(*value);
                let v = self.rv(*value);
                let tmp = self.spill(&t, &v);
                let inner = match &t {
                    Ty::Optional(i) => (**i).clone(),
                    _ => Ty::Err,
                };
                (
                    format!("{tmp}.has"),
                    Some((name.name.clone(), inner, format!("{tmp}.val"))),
                )
            }
        }
    }

    fn if_into(&mut self, cond: &Condition, then: &Block, els: Option<ExprId>, dest: &Dest) {
        let (c, binding) = self.condition(cond);
        self.line(&format!("if ({}) {{", bare(&c)));
        let then_dead = self.branch(then, dest, binding);
        match els {
            None => {
                self.line("}");
                self.f.dead = false;
            }
            Some(x) => {
                let dead = self.else_part(x, dest, then_dead);
                self.f.dead = dead;
            }
        }
    }

    /// Emits `} else …` and the closing brace. Returns true if every branch ends dead.
    fn else_part(&mut self, x: ExprId, dest: &Dest, dead_so_far: bool) -> bool {
        let ast = self.ast;
        if let ExprKind::If {
            cond: Condition::Expr(c),
            then,
            els,
        } = &ast.expr(x).kind
        {
            // `else if` stays flat when its condition needs no statements of its own.
            self.indent += 1;
            let (stmts, cs) = self.capture(|g| g.rv(*c));
            self.indent -= 1;
            if stmts.is_empty() {
                self.line(&format!("}} else if ({}) {{", bare(&cs)));
                let d = self.branch(then, dest, None);
                return match els {
                    None => {
                        self.line("}");
                        false
                    }
                    Some(y) => self.else_part(*y, dest, dead_so_far && d),
                };
            }
        }
        self.line("} else {");
        self.indent += 1;
        self.f.dead = false;
        self.lower_to(x, dest);
        let d = self.f.dead;
        self.indent -= 1;
        self.line("}");
        dead_so_far && d
    }

    // ------------------------------------------------------------ when

    fn when_into(&mut self, subject: Option<ExprId>, arms: &[WhenArm], dest: &Dest) {
        self.line("{");
        self.indent += 1;
        let subj: Option<(String, Ty)> = subject.map(|s| {
            let t = self.ty_of(s);
            let v = self.rv(s);
            (self.spill(&t, &v), t)
        });
        let has_else = arms.iter().any(|a| a.is_else);
        let mut nest = 0usize;
        let mut all_dead = true;
        let mut opened = false;
        for (i, arm) in arms.iter().enumerate() {
            let last = i + 1 == arms.len();
            let (cond, binding) = self.arm_condition(arm, subj.as_ref());
            let unconditional = arm.is_else || cond == "true" || (last && !has_else);
            if unconditional && !opened {
                self.line("{");
            } else if unconditional {
                self.line("} else {");
            } else if !opened {
                self.line(&format!("if ({}) {{", bare(&cond)));
            } else {
                // The condition may need statements of its own; keep them out of the chain.
                self.line("} else {");
                self.indent += 1;
                nest += 1;
                self.line(&format!("if ({}) {{", bare(&cond)));
            }
            opened = true;
            self.indent += 1;
            self.f.dead = false;
            self.push_scope();
            if let Some((name, ty, init)) = binding {
                let c = self.declare(&name, &ty, false);
                let ct = self.ctype(&ty);
                self.line(&format!("{ct} {c} KN_UNUSED = {init};"));
            }
            self.lower_to(arm.body, dest);
            self.pop_scope();
            all_dead &= self.f.dead;
            self.indent -= 1;
            if unconditional {
                break;
            }
        }
        if opened {
            self.line("}");
        }
        for _ in 0..nest {
            self.indent -= 1;
            self.line("}");
        }
        self.indent -= 1;
        self.line("}");
        self.f.dead = all_dead && opened && (has_else || !arms.is_empty());
    }

    fn arm_condition(
        &mut self,
        arm: &WhenArm,
        subj: Option<&(String, Ty)>,
    ) -> (String, Option<Binding>) {
        if arm.is_else {
            return ("true".into(), None);
        }
        let Some((sv, st)) = subj else {
            // `when` without a subject: each arm is a condition.
            return match arm.guard {
                Some(g) => (self.rv(g), None),
                None => ("true".into(), None),
            };
        };
        let mut conds: Vec<String> = Vec::new();
        let mut binding = None;
        for &p in &arm.patterns {
            let (c, b) = self.pattern(p, sv, st);
            if b.is_some() {
                binding = b;
            }
            conds.push(c);
        }
        let cond = if conds.iter().any(|c| c == "true") {
            "true".to_string()
        } else {
            conds.join(" || ")
        };
        (cond, binding)
    }

    fn pattern(&mut self, p: PatId, sv: &str, st: &Ty) -> (String, Option<Binding>) {
        let ast = self.ast;
        let pat = ast.pat(p);
        match &pat.kind {
            PatKind::Wildcard => ("true".into(), None),
            PatKind::Bind(id) => (
                "true".into(),
                Some((id.name.clone(), st.clone(), sv.to_string())),
            ),
            PatKind::Null => (format!("!{sv}.has"), None),
            PatKind::Literal { lo, hi, inclusive } => {
                let a = self.rv_as(*lo, st);
                match hi {
                    None => (format!("{sv} == {a}"), None),
                    Some(h) => {
                        let b = self.rv_as(*h, st);
                        let op = if *inclusive { "<=" } else { "<" };
                        (format!("({sv} >= {a} && {sv} {op} {b})"), None)
                    }
                }
            }
            PatKind::Variant { name, .. } => match st {
                Ty::Enum(d) => (
                    format!("{sv} == KN_{}_{}", self.ck.enums[*d].name, name.name),
                    None,
                ),
                _ => (format!("{sv} == KN_ERR_{}", name.name), None),
            },
            PatKind::Tuple(_) => {
                self.unsupported("tuple patterns");
                ("false".into(), None)
            }
        }
    }

    // ------------------------------------------------------------ loops

    fn loop_body(
        &mut self,
        depth: usize,
        dest: Option<(String, Ty)>,
        f: impl FnOnce(&mut Self),
    ) -> bool {
        self.f.loops.push(LoopRec { depth, dest });
        self.indent += 1;
        self.f.dead = false;
        f(self);
        self.indent -= 1;
        self.f.loops.pop();
        true
    }

    fn loop_into(&mut self, e: ExprId, body: &Block, dest: &Dest) {
        let ty = self.ty_of(e);
        let value_dest = match dest {
            Dest::Var(n, t) if !matches!(ty, Ty::Void | Ty::Never) => Some((n.clone(), t.clone())),
            _ => None,
        };
        self.line("for (;;) {");
        let depth = self.f.scopes.len();
        let broke_before = self.f.tmp;
        let _ = broke_before;
        let marker = self.out.len();
        self.loop_body(depth, value_dest, |g| {
            g.block_inner(body, &Dest::Discard, None);
        });
        let has_break = self.out[marker..].contains("break;");
        self.line("}");
        self.f.dead = !has_break;
    }

    fn while_into(&mut self, cond: &Condition, body: &Block) {
        let depth = self.f.scopes.len();
        match cond {
            Condition::Expr(c) => {
                self.indent += 1;
                let (stmts, cs) = self.capture(|g| g.rv(*c));
                self.indent -= 1;
                if stmts.is_empty() {
                    self.line(&format!("while ({}) {{", bare(&cs)));
                    self.loop_body(depth, None, |g| g.block_inner(body, &Dest::Discard, None));
                } else {
                    self.line("for (;;) {");
                    self.out.push_str(&stmts);
                    self.loop_body(depth, None, |g| {
                        g.line(&format!("if (!{cs}) {{"));
                        g.line("    break;");
                        g.line("}");
                        g.block_inner(body, &Dest::Discard, None);
                    });
                }
            }
            Condition::Unwrap { name, value } => {
                self.line("for (;;) {");
                self.loop_body(depth, None, |g| {
                    let t = g.ty_of(*value);
                    let v = g.rv(*value);
                    let tmp = g.spill(&t, &v);
                    g.line(&format!("if (!{tmp}.has) {{"));
                    g.line("    break;");
                    g.line("}");
                    let inner = match &t {
                        Ty::Optional(i) => (**i).clone(),
                        _ => Ty::Err,
                    };
                    g.block_inner(
                        body,
                        &Dest::Discard,
                        Some((name.name.clone(), inner, format!("{tmp}.val"))),
                    );
                });
            }
        }
        self.line("}");
        self.f.dead = false;
    }

    fn for_into(&mut self, binding: &ForBinding, iter: ExprId, body: &Block) {
        let ast = self.ast;
        let depth = self.f.scopes.len();
        match (binding, &ast.expr(iter).kind) {
            (
                ForBinding::One(name),
                ExprKind::Range {
                    lo: Some(lo),
                    hi: Some(hi),
                    inclusive,
                },
            ) => {
                let elem = match self.ty_of(iter) {
                    Ty::Range(t) => *t,
                    _ => Ty::i32(),
                };
                let bits = match &elem {
                    Ty::Int { bits, .. } => *bits,
                    _ => 32,
                };
                let a = self.rv_as(*lo, &elem);
                let b = self.rv_as(*hi, &elem);
                let hi_t = self.spill(&elem, &b);
                let k = self.new_tmp();
                let ct = self.ctype(&elem);
                let wide = if bits < 64 {
                    "int64_t".to_string()
                } else {
                    ct.clone()
                };
                let cmp = if *inclusive { "<=" } else { "<" };
                self.line(&format!(
                    "for ({wide} {k} = ({wide}){a}; {k} {cmp} ({wide}){hi_t}; {k}++) {{"
                ));
                let init = format!("({ct}){k}");
                self.loop_body(depth, None, |g| {
                    g.block_inner(
                        body,
                        &Dest::Discard,
                        Some((name.name.clone(), elem.clone(), init)),
                    );
                });
            }
            (ForBinding::One(name), _) => self.for_items(depth, None, name, iter, body),
            (ForBinding::Pair(i, x), ExprKind::Call { callee, .. }) => {
                if let ExprKind::Field { base, .. } = &ast.expr(*callee).kind {
                    self.for_items(depth, Some(i), x, *base, body);
                } else {
                    self.unsupported("this `for` loop");
                }
            }
            _ => self.unsupported("this `for` loop"),
        }
        self.line("}");
        self.f.dead = false;
    }

    /// `for x in array_or_slice`, optionally with an index (`.enumerate()`).
    fn for_items(
        &mut self,
        depth: usize,
        index: Option<&Ident>,
        name: &Ident,
        base: ExprId,
        body: &Block,
    ) {
        let tb = self.ty_of(base);
        let (elem, data, len) = match &tb {
            Ty::Array(e, n) => {
                let b = self.lv(base);
                ((**e).clone(), format!("{b}.d"), format!("{n}u"))
            }
            Ty::Slice(e, _) => {
                let b = self.lv(base);
                ((**e).clone(), format!("{b}.ptr"), format!("{b}.len"))
            }
            _ => {
                self.unsupported("looping over this value");
                return;
            }
        };
        let k = self.new_tmp();
        self.line(&format!("for (uint32_t {k} = 0; {k} < {len}; {k}++) {{"));
        let item = format!("{data}[{k}]");
        let index_binding = index.map(|i| (i.name.clone(), Ty::u32(), k.clone()));
        self.loop_body(depth, None, |g| {
            g.push_scope();
            if let Some((n, t, init)) = index_binding {
                let c = g.declare(&n, &t, false);
                g.line(&format!("uint32_t {c} KN_UNUSED = {init};"));
            }
            g.block_inner(
                body,
                &Dest::Discard,
                Some((name.name.clone(), elem.clone(), item)),
            );
            g.pop_scope();
        });
    }

    // ------------------------------------------------------------ leaving scopes

    /// Runs the `defer`s of every scope from the innermost out to `down_to`, newest first.
    pub(crate) fn run_defers(&mut self, down_to: usize, exit: Exit) {
        let n = self.f.scopes.len();
        let dead = self.f.dead;
        for si in (down_to..n).rev() {
            let count = self.f.scopes[si].defers.len();
            for di in (0..count).rev() {
                let (body, err_only, vars) = {
                    let d = &self.f.scopes[si].defers[di];
                    (d.body, d.err_only, d.vars.clone())
                };
                let guard = match (&exit, err_only) {
                    (Exit::Ok, true) => continue,
                    (Exit::Maybe(c), true) => Some(c.clone()),
                    _ => None,
                };
                // The body sees the names that were visible where the `defer` was written.
                let scopes = vars
                    .into_iter()
                    .map(|v| Scope {
                        vars: v,
                        defers: Vec::new(),
                    })
                    .collect();
                let saved = std::mem::replace(&mut self.f.scopes, scopes);
                if let Some(g) = &guard {
                    self.line(&format!("if ({g}) {{"));
                    self.indent += 1;
                }
                self.lower_to(body, &Dest::Discard);
                if guard.is_some() {
                    self.indent -= 1;
                    self.line("}");
                }
                self.f.scopes = saved;
            }
        }
        self.f.dead = dead;
    }

    fn any_defers(&self) -> bool {
        self.f.scopes.iter().any(|s| !s.defers.is_empty())
    }

    /// Returns the error `code` from the current function, running `defer` and `errdefer` first.
    pub(crate) fn return_error(&mut self, code: &str) {
        let ret = self.f.ret.clone();
        let c = self.ctype(&ret);
        let code = if self.any_defers() {
            let t = self.spill(&Ty::ErrorSet(0), code);
            self.run_defers(0, Exit::Error);
            t
        } else {
            code.to_string()
        };
        self.line(&format!("return (({c}){{ .err = {code} }});"));
        self.f.dead = true;
    }

    pub(crate) fn do_return(&mut self, value: Option<ExprId>) {
        let ret = self.f.ret.clone();
        let c = self.ctype(&ret);
        match value {
            None => {
                self.run_defers(0, Exit::Ok);
                match &ret {
                    Ty::ErrorUnion { .. } => self.line(&format!("return (({c}){{0}});")),
                    _ => self.line("return;"),
                }
            }
            Some(v) => {
                let t = self.ty_of(v);
                if t == Ty::Never {
                    self.lower_to(v, &Dest::Discard);
                    self.f.dead = true;
                    return;
                }
                if ret == Ty::Void {
                    self.lower_to(v, &Dest::Discard);
                    self.run_defers(0, Exit::Ok);
                    self.line("return;");
                    self.f.dead = true;
                    return;
                }
                let val = self.rv_as(v, &ret);
                if self.any_defers() {
                    let tmp = self.spill(&ret, &val);
                    let exit = match (&ret, &t) {
                        (Ty::ErrorUnion { .. }, Ty::ErrorLit(_) | Ty::ErrorSet(_)) => Exit::Error,
                        (Ty::ErrorUnion { .. }, Ty::ErrorUnion { .. }) => {
                            Exit::Maybe(format!("{tmp}.err != 0"))
                        }
                        _ => Exit::Ok,
                    };
                    self.run_defers(0, exit);
                    self.line(&format!("return {tmp};"));
                } else {
                    self.line(&format!("return {val};"));
                }
            }
        }
        self.f.dead = true;
    }

    pub(crate) fn do_break(&mut self, value: Option<ExprId>) {
        let Some((depth, dest)) = self.f.loops.last().map(|l| (l.depth, l.dest.clone())) else {
            self.unsupported("`break` here");
            return;
        };
        if let Some(v) = value {
            match dest {
                Some((name, ty)) => self.lower_to(v, &Dest::Var(name, ty)),
                None => self.lower_to(v, &Dest::Discard),
            }
        }
        self.run_defers(depth, Exit::Ok);
        self.line("break;");
        self.f.dead = true;
    }

    pub(crate) fn do_continue(&mut self) {
        let Some(depth) = self.f.loops.last().map(|l| l.depth) else {
            self.unsupported("`continue` here");
            return;
        };
        self.run_defers(depth, Exit::Ok);
        self.line("continue;");
        self.f.dead = true;
    }
}

/// Drops one pair of parentheses that wraps the whole text, which clang warns about inside `if ( )`.
pub(crate) fn bare(s: &str) -> &str {
    let b = s.as_bytes();
    if b.first() != Some(&b'(') || b.last() != Some(&b')') {
        return s;
    }
    let mut depth = 0i32;
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 && i + 1 != b.len() {
                    return s;
                }
            }
            _ => {}
        }
    }
    &s[1..s.len() - 1]
}
