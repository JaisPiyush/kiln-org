//! The interpreter behind [`crate::evaluate`].

use crate::{Failure, Value};
use kiln_check::{Checked, Ty};
use kiln_diag::Span;
use kiln_syntax::Parsed;
use kiln_syntax::ast::*;
use std::collections::BTreeMap;

/// Steps one `comptime` expression may take before the compiler gives up.
const FUEL: u64 = 20_000_000;
const MAX_DEPTH: usize = 64;

enum Ctl {
    Fail(Failure),
    Break,
    Continue,
    Return(Value),
}

type R = Result<Value, Ctl>;

fn unsupported(span: Span, what: &str) -> Ctl {
    Ctl::Fail(Failure {
        code: "E0380",
        span: Some(span),
        msg: format!("{what} cannot be evaluated at compile time yet"),
    })
}

fn math(span: Span, msg: impl Into<String>) -> Ctl {
    Ctl::Fail(Failure {
        code: "E0381",
        span: Some(span),
        msg: msg.into(),
    })
}

pub(crate) struct Eval<'a> {
    ast: &'a Ast,
    ck: &'a Checked,
    funs: BTreeMap<String, ItemId>,
    consts: BTreeMap<String, ExprId>,
    cache: BTreeMap<String, Value>,
    scopes: Vec<BTreeMap<String, Value>>,
    fuel: u64,
    depth: usize,
}

impl<'a> Eval<'a> {
    pub(crate) fn new(parsed: &'a Parsed, ck: &'a Checked) -> Eval<'a> {
        let mut funs = BTreeMap::new();
        let mut consts = BTreeMap::new();
        for &id in &parsed.file.items {
            match &parsed.ast.item(id).kind {
                ItemKind::Fun(f) if f.receiver.is_empty() => {
                    funs.insert(f.name.name.clone(), id);
                }
                ItemKind::Const { name, value, .. } => {
                    consts.insert(name.name.clone(), *value);
                }
                _ => {}
            }
        }
        Eval {
            ast: &parsed.ast,
            ck,
            funs,
            consts,
            cache: BTreeMap::new(),
            scopes: Vec::new(),
            fuel: FUEL,
            depth: 0,
        }
    }

    /// Evaluates the expression inside one `comptime`.
    pub(crate) fn run_root(&mut self, e: ExprId) -> Result<Value, Failure> {
        self.fuel = FUEL;
        self.scopes = vec![BTreeMap::new()];
        self.depth = 0;
        match self.expr(e) {
            Ok(v) => Ok(v),
            Err(Ctl::Fail(f)) => Err(f),
            Err(_) => Err(Failure {
                code: "E0380",
                span: Some(self.ast.expr(e).span),
                msg: "`break`, `continue` or `return` outside of a loop or function".into(),
            }),
        }
    }

    fn ty(&self, e: ExprId) -> &Ty {
        &self.ck.expr_types[e.0 as usize]
    }

    fn span(&self, e: ExprId) -> Span {
        self.ast.expr(e).span
    }

    fn tick(&mut self, span: Span) -> Result<(), Ctl> {
        if self.fuel == 0 {
            return Err(math(
                span,
                "this `comptime` code ran for too many steps; is a loop endless?",
            ));
        }
        self.fuel -= 1;
        Ok(())
    }

    fn lookup(&mut self, name: &str, span: Span) -> R {
        for s in self.scopes.iter().rev() {
            if let Some(v) = s.get(name) {
                return Ok(v.clone());
            }
        }
        if let Some(v) = self.cache.get(name) {
            return Ok(v.clone());
        }
        if let Some(&e) = self.consts.get(name) {
            let saved = std::mem::replace(&mut self.scopes, vec![BTreeMap::new()]);
            let v = self.expr(e);
            self.scopes = saved;
            let v = v?;
            self.cache.insert(name.to_string(), v.clone());
            return Ok(v);
        }
        Err(unsupported(span, &format!("`{name}`")))
    }

    fn set(&mut self, name: &str, v: Value, span: Span) -> Result<(), Ctl> {
        for s in self.scopes.iter_mut().rev() {
            if let Some(slot) = s.get_mut(name) {
                *slot = v;
                return Ok(());
            }
        }
        Err(unsupported(span, &format!("changing `{name}`")))
    }

    fn zero(&self, t: &Ty, span: Span) -> R {
        Ok(match t {
            Ty::Bool => Value::Bool(false),
            Ty::Int { .. } | Ty::IntLit => Value::Int(0),
            Ty::Array(e, n) => {
                let z = self.zero(e, span)?;
                Value::Array(vec![z; *n as usize])
            }
            _ => return Err(unsupported(span, "a value of this type")),
        })
    }

    // ------------------------------------------------------------ expressions

    fn expr(&mut self, e: ExprId) -> R {
        let node = self.ast.expr(e);
        let span = node.span;
        self.tick(span)?;
        match &node.kind {
            ExprKind::Int(v) => Ok(Value::Int(i128::from(*v))),
            ExprKind::Char(c) => Ok(Value::Int(i128::from(*c))),
            ExprKind::Bool(b) => Ok(Value::Bool(*b)),
            ExprKind::Paren(x) | ExprKind::Comptime(x) => self.expr(*x),
            ExprKind::Ident { name, .. } => self.lookup(name, span),
            ExprKind::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for &i in items {
                    out.push(self.expr(i)?);
                }
                Ok(Value::Array(out))
            }
            ExprKind::Block(b) => {
                self.scopes.push(BTreeMap::new());
                let r = self.block(b);
                self.scopes.pop();
                r
            }
            ExprKind::If { cond, then, els } => {
                let Condition::Expr(c) = cond else {
                    return Err(unsupported(span, "`if val`"));
                };
                if self.truth(*c)? {
                    self.scopes.push(BTreeMap::new());
                    let r = self.block(then);
                    self.scopes.pop();
                    r
                } else if let Some(x) = els {
                    self.expr(*x)
                } else {
                    Ok(Value::Void)
                }
            }
            ExprKind::While { label, cond, body } => {
                if label.is_some() {
                    return Err(unsupported(span, "a labelled loop"));
                }
                let Condition::Expr(c) = cond else {
                    return Err(unsupported(span, "`while val`"));
                };
                while self.truth(*c)? {
                    self.tick(span)?;
                    if self.body(body)? {
                        break;
                    }
                }
                Ok(Value::Void)
            }
            ExprKind::Loop { label, body, .. } => {
                if label.is_some() {
                    return Err(unsupported(span, "a labelled loop"));
                }
                loop {
                    self.tick(span)?;
                    if self.body(body)? {
                        break;
                    }
                }
                Ok(Value::Void)
            }
            ExprKind::For {
                label,
                binding,
                iter,
                body,
            } => self.for_loop(label.is_some(), binding, *iter, body, span),
            ExprKind::Return(v) => {
                let v = match v {
                    Some(x) => self.expr(*x)?,
                    None => Value::Void,
                };
                Err(Ctl::Return(v))
            }
            ExprKind::Break { label, value } => {
                if label.is_some() || value.is_some() {
                    return Err(unsupported(span, "`break` with a label or a value"));
                }
                Err(Ctl::Break)
            }
            ExprKind::Continue { label } => {
                if label.is_some() {
                    return Err(unsupported(span, "`continue` with a label"));
                }
                Err(Ctl::Continue)
            }
            ExprKind::Unary { op, expr } => self.unary(e, *op, *expr),
            ExprKind::Binary { op, lhs, rhs } => self.binary(e, *op, *lhs, *rhs),
            ExprKind::Cast { expr, ty } => {
                let v = self.expr(*expr)?;
                let target = self.ck.type_tys[ty.0 as usize].clone().unwrap_or(Ty::Err);
                match (v, &target) {
                    (Value::Int(n), Ty::Int { signed, bits }) => {
                        Ok(Value::Int(wrap(n, *signed, *bits)))
                    }
                    (Value::Bool(b), Ty::Int { .. }) => Ok(Value::Int(i128::from(b))),
                    _ => Err(unsupported(span, "this conversion")),
                }
            }
            ExprKind::Index { base, index } => {
                let b = self.expr(*base)?;
                let i = self.expr(*index)?;
                match (b, i) {
                    (Value::Array(a), Value::Int(i)) => usize::try_from(i)
                        .ok()
                        .and_then(|i| a.get(i).cloned())
                        .ok_or_else(|| {
                            math(
                                span,
                                format!("index {i} is outside an array of {}", a.len()),
                            )
                        }),
                    _ => Err(unsupported(span, "this indexing")),
                }
            }
            ExprKind::Field { base, name, .. } if name.name == "len" => match self.expr(*base)? {
                Value::Array(a) => Ok(Value::Int(a.len() as i128)),
                _ => Err(unsupported(span, "`.len` here")),
            },
            ExprKind::Call { callee, args } => self.call(*callee, args, span),
            _ => Err(unsupported(span, "this expression")),
        }
    }

    fn truth(&mut self, c: ExprId) -> Result<bool, Ctl> {
        match self.expr(c)? {
            Value::Bool(b) => Ok(b),
            _ => Err(unsupported(self.span(c), "this condition")),
        }
    }

    /// Runs a loop body once; true means the loop should stop.
    fn body(&mut self, b: &Block) -> Result<bool, Ctl> {
        self.scopes.push(BTreeMap::new());
        let r = self.block(b);
        self.scopes.pop();
        match r {
            Ok(_) | Err(Ctl::Continue) => Ok(false),
            Err(Ctl::Break) => Ok(true),
            Err(e) => Err(e),
        }
    }

    fn for_loop(
        &mut self,
        labelled: bool,
        binding: &ForBinding,
        iter: ExprId,
        body: &Block,
        span: Span,
    ) -> R {
        let ForBinding::One(name) = binding else {
            return Err(unsupported(span, "this `for` binding"));
        };
        if labelled {
            return Err(unsupported(span, "a labelled loop"));
        }
        let ExprKind::Range {
            lo: Some(lo),
            hi: Some(hi),
            inclusive,
        } = &self.ast.expr(iter).kind
        else {
            return Err(unsupported(span, "a `for` over anything but a range"));
        };
        let (Value::Int(lo), Value::Int(hi)) = (self.expr(*lo)?, self.expr(*hi)?) else {
            return Err(unsupported(span, "this range"));
        };
        let end = if *inclusive { hi + 1 } else { hi };
        let mut i = lo;
        while i < end {
            self.tick(span)?;
            self.scopes.push(BTreeMap::new());
            if let Some(s) = self.scopes.last_mut() {
                s.insert(name.name.clone(), Value::Int(i));
            }
            let r = self.block(body);
            self.scopes.pop();
            match r {
                Ok(_) | Err(Ctl::Continue) => {}
                Err(Ctl::Break) => break,
                Err(e) => return Err(e),
            }
            i += 1;
        }
        Ok(Value::Void)
    }

    fn block(&mut self, b: &Block) -> R {
        for s in &b.stmts {
            self.stmt(s)?;
        }
        match b.tail {
            Some(t) => self.expr(t),
            None => Ok(Value::Void),
        }
    }

    // ------------------------------------------------------------ statements

    fn stmt(&mut self, s: &Stmt) -> Result<(), Ctl> {
        self.tick(s.span)?;
        match &s.kind {
            StmtKind::Local(l) => {
                if l.is_tuple || l.binding.len() != 1 {
                    return Err(unsupported(s.span, "a tuple binding"));
                }
                let name = &l.binding[0];
                let v = match (l.value, l.ty) {
                    (Some(v), _) => self.expr(v)?,
                    (None, Some(t)) => {
                        let t = self.ck.type_tys[t.0 as usize].clone().unwrap_or(Ty::Err);
                        self.zero(&t, s.span)?
                    }
                    (None, None) => return Err(unsupported(s.span, "a variable with no type")),
                };
                if let Some(sc) = self.scopes.last_mut() {
                    sc.insert(name.name.clone(), v);
                }
                Ok(())
            }
            StmtKind::Assign { target, op, value } => self.assign(*target, *op, *value, s.span),
            StmtKind::Expr(e) => self.expr(*e).map(|_| ()),
            StmtKind::Item(_) => Ok(()),
            _ => Err(unsupported(s.span, "this statement")),
        }
    }

    fn assign(
        &mut self,
        target: ExprId,
        op: AssignOp,
        value: ExprId,
        span: Span,
    ) -> Result<(), Ctl> {
        let rhs = self.expr(value)?;
        // Which place the target names: a variable, then the indexes into it.
        let mut idx: Vec<ExprId> = Vec::new();
        let mut cur = target;
        let name = loop {
            match &self.ast.expr(cur).kind {
                ExprKind::Index { base, index } => {
                    idx.push(*index);
                    cur = *base;
                }
                ExprKind::Paren(x) => cur = *x,
                ExprKind::Ident { name, .. } => break name.clone(),
                _ => return Err(unsupported(span, "assigning to this")),
            }
        };
        idx.reverse();
        let mut path = Vec::new();
        for i in idx {
            match self.expr(i)? {
                Value::Int(n) => path.push((n, self.span(i))),
                _ => return Err(unsupported(span, "this index")),
            }
        }
        let mut whole = self.lookup(&name, span)?;
        let t = self.ty(target).clone();
        {
            let mut slot = &mut whole;
            for (n, sp) in &path {
                let Value::Array(a) = slot else {
                    return Err(unsupported(span, "indexing this"));
                };
                let len = a.len();
                slot = usize::try_from(*n)
                    .ok()
                    .and_then(|i| a.get_mut(i))
                    .ok_or_else(|| math(*sp, format!("index {n} is outside an array of {len}")))?;
            }
            let new = match op {
                AssignOp::Assign => rhs,
                _ => {
                    let bop = match op {
                        AssignOp::Add => BinOp::Add,
                        AssignOp::Sub => BinOp::Sub,
                        AssignOp::Mul => BinOp::Mul,
                        AssignOp::Div => BinOp::Div,
                        AssignOp::Rem => BinOp::Rem,
                        AssignOp::And => BinOp::BitAnd,
                        AssignOp::Or => BinOp::BitOr,
                        AssignOp::Xor => BinOp::BitXor,
                        AssignOp::Shl => BinOp::Shl,
                        AssignOp::Shr => BinOp::Shr,
                        AssignOp::AddSat => BinOp::AddSat,
                        AssignOp::SubSat => BinOp::SubSat,
                        _ => return Err(unsupported(span, "this assignment")),
                    };
                    arith(bop, slot.clone(), rhs, &t, span)?
                }
            };
            *slot = new;
        }
        self.set(&name, whole, span)
    }

    // ------------------------------------------------------------ operators

    fn unary(&mut self, e: ExprId, op: UnOp, x: ExprId) -> R {
        let span = self.span(e);
        let t = self.ty(e).clone();
        match (op, self.expr(x)?) {
            (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
            (UnOp::Neg, Value::Int(n)) => fit(-n, &t, span),
            (UnOp::BitNot, Value::Int(n)) => match t {
                Ty::Int { signed, bits } => Ok(Value::Int(wrap(!n, signed, bits))),
                _ => Err(unsupported(span, "`~` on this type")),
            },
            _ => Err(unsupported(span, "this operator")),
        }
    }

    fn binary(&mut self, e: ExprId, op: BinOp, l: ExprId, r: ExprId) -> R {
        let span = self.span(e);
        match op {
            BinOp::And | BinOp::Or => {
                let a = self.truth(l)?;
                if (op == BinOp::And) != a {
                    return Ok(Value::Bool(a));
                }
                Ok(Value::Bool(self.truth(r)?))
            }
            _ => {
                let a = self.expr(l)?;
                let b = self.expr(r)?;
                // Comparisons produce `bool`, so the operands' type decides the range.
                let t = if matches!(
                    op,
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge
                ) {
                    Ty::Bool
                } else {
                    self.ty(e).clone()
                };
                arith(op, a, b, &t, span)
            }
        }
    }

    // ------------------------------------------------------------ calls

    fn call(&mut self, callee: ExprId, args: &[Arg], span: Span) -> R {
        let ExprKind::Ident { name, .. } = &self.ast.expr(callee).kind else {
            return Err(unsupported(span, "this call"));
        };
        if name == "embed" && !self.funs.contains_key("embed") {
            let path = args
                .first()
                .and_then(|a| match &self.ast.expr(a.value).kind {
                    ExprKind::Str { parts, .. } => Some(
                        parts
                            .iter()
                            .map(|p| match p {
                                StrPart::Lit(s) => s.as_str(),
                                StrPart::Interp { .. } => "",
                            })
                            .collect::<String>(),
                    ),
                    ExprKind::RawStr(s) => Some(s.clone()),
                    _ => None,
                });
            let bytes = path.and_then(|p| self.ck.embeds.get(&p));
            return match bytes {
                Some(b) => Ok(Value::Array(
                    b.iter().map(|&x| Value::Int(i128::from(x))).collect(),
                )),
                None => Err(unsupported(span, "this `embed`")),
            };
        }
        let Some(&item) = self.funs.get(name) else {
            return Err(unsupported(span, &format!("calling `{name}`")));
        };
        let ItemKind::Fun(f) = &self.ast.item(item).kind else {
            return Err(unsupported(span, "this call"));
        };
        let Some(body) = &f.body else {
            return Err(unsupported(
                span,
                &format!("calling `{name}`, which has no body,"),
            ));
        };
        if self.depth >= MAX_DEPTH {
            return Err(math(span, "`comptime` calls are nested too deeply"));
        }
        let mut frame = BTreeMap::new();
        for (i, p) in f.params.iter().enumerate() {
            let arg = args
                .iter()
                .find(|a| a.name.as_ref().is_some_and(|n| n.name == p.name.name))
                .or_else(|| args.iter().filter(|a| a.name.is_none()).nth(i));
            if arg.is_some_and(|a| a.borrow) || p.convention == Convention::Inout {
                return Err(unsupported(span, "an `inout` argument"));
            }
            let v = match (arg, p.default) {
                (Some(a), _) => self.expr(a.value)?,
                (None, Some(d)) => self.expr(d)?,
                (None, None) => return Err(unsupported(span, "a missing argument")),
            };
            frame.insert(p.name.name.clone(), v);
        }
        // A call sees only its own parameters, never the caller's variables.
        let saved = std::mem::replace(&mut self.scopes, vec![frame]);
        self.depth += 1;
        let r = self.block(body);
        self.depth -= 1;
        self.scopes = saved;
        match r {
            Ok(v) | Err(Ctl::Return(v)) => Ok(v),
            Err(e) => Err(e),
        }
    }
}

/// Wraps `n` to an integer type, the way `as` does.
fn wrap(n: i128, signed: bool, bits: u8) -> i128 {
    let m = 1i128 << bits;
    let r = n.rem_euclid(m);
    if signed && r >= m / 2 { r - m } else { r }
}

fn fit(n: i128, t: &Ty, span: Span) -> R {
    if let Ty::Int { signed, bits } = t {
        let (lo, hi) = kiln_check::int_range(*signed, *bits);
        if n < lo || n > hi {
            return Err(math(
                span,
                format!("{n} does not fit in the type of this expression"),
            ));
        }
    }
    Ok(Value::Int(n))
}

fn arith(op: BinOp, a: Value, b: Value, t: &Ty, span: Span) -> R {
    use BinOp::*;
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => {
            let range = match t {
                Ty::Int { signed, bits } => Some(kiln_check::int_range(*signed, *bits)),
                _ => None,
            };
            Ok(match op {
                Eq => Value::Bool(x == y),
                Ne => Value::Bool(x != y),
                Lt => Value::Bool(x < y),
                Gt => Value::Bool(x > y),
                Le => Value::Bool(x <= y),
                Ge => Value::Bool(x >= y),
                Add => return fit(x + y, t, span),
                Sub => return fit(x - y, t, span),
                Mul => return fit(x.saturating_mul(y), t, span),
                Div | Rem => {
                    if y == 0 {
                        return Err(math(span, "division by zero"));
                    }
                    return fit(if op == Div { x / y } else { x % y }, t, span);
                }
                AddSat | SubSat | MulSat => {
                    let n = match op {
                        AddSat => x + y,
                        SubSat => x - y,
                        _ => x.saturating_mul(y),
                    };
                    Value::Int(range.map_or(n, |(lo, hi)| n.clamp(lo, hi)))
                }
                BitAnd => Value::Int(x & y),
                BitOr => Value::Int(x | y),
                BitXor => Value::Int(x ^ y),
                Shl | Shr => {
                    let Ty::Int { signed, bits } = t else {
                        return Err(unsupported(span, "a shift on this type"));
                    };
                    if y < 0 || y >= i128::from(*bits) {
                        return Err(math(
                            span,
                            format!("shifting by {y} is too far for {bits} bits"),
                        ));
                    }
                    Value::Int(if op == Shl {
                        wrap(x << y, *signed, *bits)
                    } else {
                        x >> y
                    })
                }
                And | Or => return Err(unsupported(span, "this operator")),
            })
        }
        (Value::Bool(x), Value::Bool(y)) => match op {
            Eq => Ok(Value::Bool(x == y)),
            Ne => Ok(Value::Bool(x != y)),
            _ => Err(unsupported(span, "this operator on `bool`")),
        },
        _ => Err(unsupported(span, "this operator")),
    }
}
