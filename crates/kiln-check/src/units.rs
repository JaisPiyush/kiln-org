//! Quantities: `500.ms`, `48.MHz`, `3.3.V`. Each is a `u32` at run time, counted in the base
//! unit of its dimension (see `Dim`), so the checker works out the number and codegen prints it.

use crate::*;

impl Checker<'_> {
    /// `500.ms`: the literal in `base` scaled to the dimension's base unit.
    pub(crate) fn unit_literal(&mut self, base: ExprId, unit: &str, span: Span) -> Ty {
        let Some((dim, mul, div)) = Dim::of_unit(unit) else {
            return Ty::Err;
        };
        let scaled = match self.ast.expr(base).kind {
            ExprKind::Int(v) => {
                let n = u128::from(v) * u128::from(mul);
                (n % u128::from(div) == 0).then(|| n / u128::from(div))
            }
            ExprKind::Float(ref f) => {
                let f: f64 = f.replace('_', "").parse().unwrap_or(f64::NAN);
                let n = f * mul as f64 / div as f64;
                let r = n.round();
                ((n - r).abs() < 1e-6 * r.max(1.0) && r >= 0.0).then_some(r as u128)
            }
            _ => None,
        };
        match scaled {
            Some(n) if n <= u128::from(u32::MAX) => {
                self.units.insert(span.start, n as u32);
                Ty::Qty(dim)
            }
            Some(_) => {
                let msg = format!("`.{unit}` makes a value too large for a {}", dim.name());
                self.err_help(
                    "E0370",
                    span,
                    msg,
                    "a quantity holds at most 2^32 - 1 of its smallest unit; use a larger unit",
                );
                Ty::Err
            }
            None => {
                let msg = format!("this value cannot be written exactly in `.{unit}`");
                self.err_help(
                    "E0370",
                    span,
                    msg,
                    "use a smaller unit, such as `us` instead of `ns` or `mV` instead of `V`",
                );
                Ty::Err
            }
        }
    }

    /// Makes an open integer literal a `u32`, the type a quantity is scaled by.
    fn scalar_operand(&mut self, e: ExprId, t: &Ty) -> bool {
        match t {
            Ty::IntLit => {
                let u = Ty::u32();
                self.lit_fits(e, &u);
                self.fix_open(e, &u);
                self.expr_types[e.0 as usize] = u;
                true
            }
            Ty::Int {
                signed: false,
                bits: 32,
            } => true,
            _ => false,
        }
    }

    /// An operator with a quantity on at least one side.
    pub(crate) fn qty_binary(
        &mut self,
        op: BinOp,
        sym: &str,
        (lhs, rhs): (ExprId, ExprId),
        (tl, tr): (&Ty, &Ty),
        span: Span,
    ) -> Ty {
        use BinOp::*;
        let cmp = matches!(op, Eq | Ne | Lt | Gt | Le | Ge);
        let out = |t: Ty| if cmp { Ty::Bool } else { t };
        match (tl, tr) {
            // Ohm's law: the units are mV, uA and ohm, so each result is scaled by 1000.
            (Ty::Qty(Dim::Voltage), Ty::Qty(Dim::Resistance)) if op == Div => Ty::Qty(Dim::Current),
            (Ty::Qty(Dim::Voltage), Ty::Qty(Dim::Current)) if op == Div => Ty::Qty(Dim::Resistance),
            (Ty::Qty(Dim::Current), Ty::Qty(Dim::Resistance))
            | (Ty::Qty(Dim::Resistance), Ty::Qty(Dim::Current))
                if op == Mul =>
            {
                Ty::Qty(Dim::Voltage)
            }
            (Ty::Qty(a), Ty::Qty(b)) if a == b => match op {
                Add | Sub | AddSat | SubSat | Eq | Ne | Lt | Gt | Le | Ge => out(tl.clone()),
                Div => Ty::u32(),
                _ => self.qty_err(sym, tl, tr, span, cmp),
            },
            (Ty::Qty(_), t) if matches!(op, Mul | Div) && self.scalar_operand(rhs, t) => tl.clone(),
            (t, Ty::Qty(_)) if op == Mul && self.scalar_operand(lhs, t) => tr.clone(),
            _ => self.qty_err(sym, tl, tr, span, cmp),
        }
    }

    fn qty_err(&mut self, sym: &str, tl: &Ty, tr: &Ty, span: Span, cmp: bool) -> Ty {
        let msg = format!(
            "`{sym}` does not work on {} and {}",
            self.show(tl),
            self.show(tr)
        );
        self.err_help(
            "E0371",
            span,
            msg,
            "add, subtract and compare quantities of the same kind; multiply or divide one by a `u32`",
        );
        if cmp { Ty::Bool } else { Ty::Err }
    }
}
