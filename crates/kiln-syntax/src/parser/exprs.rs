//! Expressions and patterns (Grammar tab, sections 6 and 7).

use super::{PResult, Parser};
use crate::ast::*;
use crate::lexer::lex_range;
use crate::token::{Kw, StrPartTok, TokenKind};
use kiln_diag::Span;

#[derive(Clone, Copy)]
enum Op {
    Bin(BinOp),
    /// `..` (inclusive) or `..<`.
    Range {
        inclusive: bool,
    },
}

const BP_CMP: u8 = 3;
const BP_RANGE: u8 = 4;

impl Parser<'_> {
    pub(crate) fn parse_expr(&mut self) -> PResult<ExprId> {
        self.enter()?;
        let r = self.parse_fallback();
        self.leave();
        r
    }

    /// `a ?: b` and `a catch …`, the loosest operators, right associative.
    fn parse_fallback(&mut self) -> PResult<ExprId> {
        let start = self.span().start;
        let lhs = self.parse_bin(0)?;
        if self.at(&TokenKind::QuestionColon) {
            self.bump();
            let rhs = self.enter_then(Self::parse_fallback)?;
            let span = self.span_from(start);
            return Ok(self.alloc_expr(ExprKind::Fallback { lhs, rhs }, span));
        }
        if self.at_kw(Kw::Catch) {
            self.bump();
            let handler = self.parse_catch_handler()?;
            let span = self.span_from(start);
            return Ok(self.alloc_expr(ExprKind::Catch { lhs, handler }, span));
        }
        Ok(lhs)
    }

    fn enter_then(&mut self, f: fn(&mut Self) -> PResult<ExprId>) -> PResult<ExprId> {
        self.enter()?;
        let r = f(self);
        self.leave();
        r
    }

    /// Rule 2: after `catch`, `IDENT {` binds the error; anything else is an expression.
    fn parse_catch_handler(&mut self) -> PResult<CatchHandler> {
        if matches!(self.kind(), TokenKind::Ident(_)) && self.peek_kind(1) == &TokenKind::LBrace {
            let binding = Some(self.expect_ident()?);
            let body = self.parse_block_expr()?;
            return Ok(CatchHandler { binding, body });
        }
        if self.at(&TokenKind::LBrace) {
            let body = self.parse_block_expr()?;
            return Ok(CatchHandler {
                binding: None,
                body,
            });
        }
        let body = self.enter_then(Self::parse_fallback)?;
        Ok(CatchHandler {
            binding: None,
            body,
        })
    }

    pub(crate) fn parse_block_expr(&mut self) -> PResult<ExprId> {
        let block = self.parse_block()?;
        let span = block.span;
        Ok(self.alloc_expr(ExprKind::Block(block), span))
    }

    fn bin_op(&self) -> Option<(Op, u8)> {
        use BinOp::*;
        Some(match self.kind() {
            TokenKind::OrOr => (Op::Bin(Or), 1),
            TokenKind::AndAnd => (Op::Bin(And), 2),
            TokenKind::EqEq => (Op::Bin(Eq), BP_CMP),
            TokenKind::NotEq => (Op::Bin(Ne), BP_CMP),
            TokenKind::Lt => (Op::Bin(Lt), BP_CMP),
            TokenKind::Gt => (Op::Bin(Gt), BP_CMP),
            TokenKind::LtEq => (Op::Bin(Le), BP_CMP),
            TokenKind::GtEq => (Op::Bin(Ge), BP_CMP),
            TokenKind::DotDot => (Op::Range { inclusive: true }, BP_RANGE),
            TokenKind::DotDotLt => (Op::Range { inclusive: false }, BP_RANGE),
            TokenKind::Pipe => (Op::Bin(BitOr), 5),
            TokenKind::Caret => (Op::Bin(BitXor), 6),
            TokenKind::Amp => (Op::Bin(BitAnd), 7),
            TokenKind::Shl => (Op::Bin(Shl), 8),
            TokenKind::Shr => (Op::Bin(Shr), 8),
            TokenKind::Plus => (Op::Bin(Add), 9),
            TokenKind::Minus => (Op::Bin(Sub), 9),
            TokenKind::PlusPipe => (Op::Bin(AddSat), 9),
            TokenKind::MinusPipe => (Op::Bin(SubSat), 9),
            TokenKind::Star => (Op::Bin(Mul), 10),
            TokenKind::Slash => (Op::Bin(Div), 10),
            TokenKind::Percent => (Op::Bin(Rem), 10),
            TokenKind::StarPipe => (Op::Bin(MulSat), 10),
            _ => return None,
        })
    }

    /// Precedence climbing over levels 4–13 of the table.
    fn parse_bin(&mut self, min_bp: u8) -> PResult<ExprId> {
        let start = self.span().start;
        let mut lhs = self.parse_cast()?;
        while let Some((op, bp)) = self.bin_op() {
            if bp < min_bp {
                break;
            }
            if self.restrict_gt && matches!(op, Op::Bin(BinOp::Gt | BinOp::Shr)) {
                break;
            }
            self.bump();
            match op {
                Op::Range { inclusive } => {
                    let hi = if self.can_start_expr() && !self.at(&TokenKind::LBrace) {
                        Some(self.parse_bin(bp + 1)?)
                    } else {
                        None
                    };
                    let span = self.span_from(start);
                    lhs = self.alloc_expr(
                        ExprKind::Range {
                            lo: Some(lhs),
                            hi,
                            inclusive,
                        },
                        span,
                    );
                }
                Op::Bin(op) => {
                    let rhs = self.parse_bin(bp + 1)?;
                    let span = self.span_from(start);
                    lhs = self.alloc_expr(ExprKind::Binary { op, lhs, rhs }, span);
                }
            }
            // Comparisons and ranges do not chain: `a < b < c` is an error.
            if (bp == BP_CMP || bp == BP_RANGE) && matches!(self.bin_op(), Some((_, b)) if b == bp)
            {
                let span = self.span();
                let what = if bp == BP_CMP {
                    "comparisons"
                } else {
                    "ranges"
                };
                return Err(self
                    .error_at("E0103", span, format!("{what} cannot be chained"))
                    .with_chain_help(self));
            }
        }
        Ok(lhs)
    }

    fn parse_cast(&mut self) -> PResult<ExprId> {
        let start = self.span().start;
        let mut e = self.parse_prefix()?;
        while self.at_kw(Kw::As) {
            self.bump();
            let ty = self.parse_type_inner(true)?;
            let span = self.span_from(start);
            e = self.alloc_expr(ExprKind::Cast { expr: e, ty }, span);
        }
        Ok(e)
    }

    fn parse_prefix(&mut self) -> PResult<ExprId> {
        let start = self.span().start;
        let op = match self.kind() {
            TokenKind::Minus => UnOp::Neg,
            TokenKind::Bang => UnOp::Not,
            TokenKind::Tilde => UnOp::BitNot,
            TokenKind::Kw(Kw::Try) => UnOp::Try,
            TokenKind::Kw(Kw::Await) => UnOp::Await,
            TokenKind::Amp => {
                let span = self.span();
                return Err(self.error_at(
                    "E0104",
                    span,
                    "`&` is only allowed directly in a call's argument list, as in `f(&x)`",
                ));
            }
            _ => return self.parse_postfix(),
        };
        self.bump();
        let expr = self.enter_then(Self::parse_prefix)?;
        let span = self.span_from(start);
        Ok(self.alloc_expr(ExprKind::Unary { op, expr }, span))
    }

    pub(crate) fn parse_postfix(&mut self) -> PResult<ExprId> {
        let start = self.span().start;
        let mut e = self.parse_primary()?;
        loop {
            if self.ast.expr(e).kind.is_block_like() {
                break;
            }
            match self.kind() {
                TokenKind::LParen => {
                    let args = self.parse_call_args()?;
                    let span = self.span_from(start);
                    e = self.alloc_expr(ExprKind::Call { callee: e, args }, span);
                }
                TokenKind::LBracket => {
                    self.bump();
                    let saved = std::mem::replace(&mut self.restrict_gt, false);
                    let r = self.parse_index_or_slice(e, start);
                    self.restrict_gt = saved;
                    e = r?;
                    self.expect(&TokenKind::RBracket)?;
                    // The node was built before `]`; widen its span to include it.
                    let end = self.prev_end();
                    self.ast.exprs[e.0 as usize].span.end = end;
                }
                TokenKind::Dot => {
                    self.bump();
                    let name = self.expect_ident()?;
                    let generics = if self.at(&TokenKind::Lt) {
                        self.try_generic_args().unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    let span = self.span_from(start);
                    e = self.alloc_expr(
                        ExprKind::Field {
                            base: e,
                            name,
                            generics,
                        },
                        span,
                    );
                }
                TokenKind::QuestionDot => {
                    self.bump();
                    let name = self.expect_ident()?;
                    let span = self.span_from(start);
                    e = self.alloc_expr(ExprKind::OptField { base: e, name }, span);
                }
                _ => break,
            }
        }
        Ok(e)
    }

    fn parse_index_or_slice(&mut self, base: ExprId, start: u32) -> PResult<ExprId> {
        if matches!(self.kind(), TokenKind::DotDot | TokenKind::DotDotLt) {
            let inclusive = self.at(&TokenKind::DotDot);
            self.bump();
            let hi = if self.at(&TokenKind::RBracket) {
                None
            } else {
                Some(self.parse_bin(BP_RANGE + 1)?)
            };
            let span = self.span_from(start);
            return Ok(self.alloc_expr(
                ExprKind::Slice {
                    base,
                    lo: None,
                    hi,
                    inclusive,
                },
                span,
            ));
        }
        let index = self.parse_expr()?;
        let span = self.span_from(start);
        if let ExprKind::Range { lo, hi, inclusive } = self.ast.expr(index).kind {
            return Ok(self.alloc_expr(
                ExprKind::Slice {
                    base,
                    lo,
                    hi,
                    inclusive,
                },
                span,
            ));
        }
        Ok(self.alloc_expr(ExprKind::Index { base, index }, span))
    }

    /// `( args )` with the `(` as the current token.
    pub(crate) fn parse_call_args(&mut self) -> PResult<Vec<Arg>> {
        self.expect(&TokenKind::LParen)?;
        let saved = std::mem::replace(&mut self.restrict_gt, false);
        let r = self.parse_call_args_inner();
        self.restrict_gt = saved;
        r
    }

    fn parse_call_args_inner(&mut self) -> PResult<Vec<Arg>> {
        let mut args = Vec::new();
        while !self.at(&TokenKind::RParen) {
            let name = if matches!(self.kind(), TokenKind::Ident(_))
                && self.peek_kind(1) == &TokenKind::Colon
            {
                let n = self.expect_ident()?;
                self.bump();
                Some(n)
            } else {
                None
            };
            let borrow = self.eat(&TokenKind::Amp);
            let value = self.parse_expr()?;
            args.push(Arg {
                name,
                borrow,
                value,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen)?;
        Ok(args)
    }

    /// True if the current token can begin an expression (used after `return`, `break` and `..`).
    pub(crate) fn can_start_expr(&self) -> bool {
        match self.kind() {
            TokenKind::Ident(_)
            | TokenKind::Int(_)
            | TokenKind::Float(_)
            | TokenKind::Str { .. }
            | TokenKind::RawStr(_)
            | TokenKind::Char(_)
            | TokenKind::LParen
            | TokenKind::LBracket
            | TokenKind::LBrace
            | TokenKind::Dot
            | TokenKind::Minus
            | TokenKind::Bang
            | TokenKind::Tilde => true,
            TokenKind::Kw(k) => matches!(
                k,
                Kw::True
                    | Kw::False
                    | Kw::Null
                    | Kw::SelfValue
                    | Kw::Try
                    | Kw::Await
                    | Kw::If
                    | Kw::When
                    | Kw::Loop
                    | Kw::While
                    | Kw::For
                    | Kw::Select
                    | Kw::Lock
                    | Kw::Unsafe
                    | Kw::Comptime
                    | Kw::Fun
                    | Kw::Struct
                    | Kw::Return
                    | Kw::Break
                    | Kw::Continue
                    | Kw::Error
            ),
            _ => false,
        }
    }

    fn parse_primary(&mut self) -> PResult<ExprId> {
        let start = self.span().start;
        let kind = match self.kind().clone() {
            TokenKind::Int(v) => {
                self.bump();
                ExprKind::Int(v)
            }
            TokenKind::Float(s) => {
                self.bump();
                ExprKind::Float(s)
            }
            TokenKind::Char(c) => {
                self.bump();
                ExprKind::Char(c)
            }
            TokenKind::RawStr(s) => {
                self.bump();
                ExprKind::RawStr(s)
            }
            TokenKind::Str { parts, c } => {
                self.bump();
                let parts = self.convert_str_parts(parts);
                ExprKind::Str { parts, c }
            }
            TokenKind::Kw(Kw::True) => {
                self.bump();
                ExprKind::Bool(true)
            }
            TokenKind::Kw(Kw::False) => {
                self.bump();
                ExprKind::Bool(false)
            }
            TokenKind::Kw(Kw::Null) => {
                self.bump();
                ExprKind::Null
            }
            TokenKind::Kw(Kw::SelfValue) => {
                self.bump();
                ExprKind::SelfValue
            }
            TokenKind::Ident(name) => {
                // Rule 8: an identifier directly followed by `@` is a loop label.
                if self.peek_kind(1) == &TokenKind::At
                    && matches!(
                        self.peek_kind(2),
                        TokenKind::Kw(Kw::Loop | Kw::While | Kw::For)
                    )
                {
                    let label = self.expect_ident()?;
                    self.bump();
                    return self.parse_loop_like(Some(Label(label)), start);
                }
                self.bump();
                let generics = if self.at(&TokenKind::Lt) {
                    self.try_generic_args().unwrap_or_default()
                } else {
                    Vec::new()
                };
                ExprKind::Ident { name, generics }
            }
            TokenKind::LParen => return self.parse_paren_or_tuple(start),
            TokenKind::LBracket => {
                self.bump();
                let saved = std::mem::replace(&mut self.restrict_gt, false);
                let items = self.parse_expr_list(&TokenKind::RBracket);
                self.restrict_gt = saved;
                let items = items?;
                self.expect(&TokenKind::RBracket)?;
                ExprKind::Array(items)
            }
            TokenKind::Dot => {
                self.bump();
                if self.at(&TokenKind::LBrace) {
                    ExprKind::AnonStruct(self.parse_field_inits()?)
                } else {
                    ExprKind::EnumShorthand(self.expect_ident()?.name)
                }
            }
            TokenKind::Kw(Kw::Error) => {
                self.bump();
                self.expect(&TokenKind::Dot)?;
                ExprKind::ErrorLit(self.expect_ident()?.name)
            }
            TokenKind::Kw(Kw::Fun) => {
                self.bump();
                let params = self.parse_param_list()?;
                let ret = if self.eat(&TokenKind::Colon) {
                    Some(self.parse_type()?)
                } else {
                    None
                };
                let body = self.parse_block()?;
                ExprKind::Fun(Box::new(FunExpr { params, ret, body }))
            }
            TokenKind::Kw(Kw::Struct) => {
                self.bump();
                ExprKind::StructType(self.parse_struct_body()?)
            }
            TokenKind::Kw(Kw::Return) => {
                self.bump();
                let value = if self.can_start_expr() {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                ExprKind::Return(value)
            }
            TokenKind::Kw(Kw::Break) => {
                self.bump();
                let label = self.parse_jump_label()?;
                let value = if self.can_start_expr() {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                ExprKind::Break { label, value }
            }
            TokenKind::Kw(Kw::Continue) => {
                self.bump();
                ExprKind::Continue {
                    label: self.parse_jump_label()?,
                }
            }
            TokenKind::Kw(Kw::Unsafe) => {
                self.bump();
                ExprKind::Unsafe(self.parse_block()?)
            }
            TokenKind::Kw(Kw::Comptime) => {
                self.bump();
                let inner = if self.at(&TokenKind::LBrace) {
                    self.parse_block_expr()?
                } else {
                    self.parse_postfix()?
                };
                ExprKind::Comptime(inner)
            }
            TokenKind::LBrace => return self.parse_block_expr(),
            TokenKind::Kw(Kw::If) => return self.parse_if(),
            TokenKind::Kw(Kw::When) => return self.parse_when(),
            TokenKind::Kw(Kw::Loop | Kw::While | Kw::For) => {
                return self.parse_loop_like(None, start);
            }
            TokenKind::Kw(Kw::Select) => return self.parse_select(),
            TokenKind::Kw(Kw::Lock) => {
                self.bump();
                let target = self.parse_postfix()?;
                let body = if self.at(&TokenKind::LBrace) {
                    Some(self.parse_block()?)
                } else {
                    None
                };
                ExprKind::Lock { target, body }
            }
            _ => return Err(self.unexpected("an expression")),
        };
        let span = self.span_from(start);
        Ok(self.alloc_expr(kind, span))
    }

    fn parse_jump_label(&mut self) -> PResult<Option<Ident>> {
        if self.eat(&TokenKind::At) {
            Ok(Some(self.expect_ident()?))
        } else {
            Ok(None)
        }
    }

    fn parse_paren_or_tuple(&mut self, start: u32) -> PResult<ExprId> {
        self.bump();
        let saved = std::mem::replace(&mut self.restrict_gt, false);
        let r = self.parse_paren_inner();
        self.restrict_gt = saved;
        let kind = r?;
        let span = self.span_from(start);
        Ok(self.alloc_expr(kind, span))
    }

    fn parse_paren_inner(&mut self) -> PResult<ExprKind> {
        let first = self.parse_expr()?;
        if self.at(&TokenKind::Comma) {
            let mut items = vec![first];
            while self.eat(&TokenKind::Comma) {
                if self.at(&TokenKind::RParen) {
                    break;
                }
                items.push(self.parse_expr()?);
            }
            self.expect(&TokenKind::RParen)?;
            return Ok(ExprKind::Tuple(items));
        }
        self.expect(&TokenKind::RParen)?;
        Ok(ExprKind::Paren(first))
    }

    fn parse_expr_list(&mut self, close: &TokenKind) -> PResult<Vec<ExprId>> {
        let mut items = Vec::new();
        while !self.at(close) {
            items.push(self.parse_expr()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        Ok(items)
    }

    fn parse_field_inits(&mut self) -> PResult<Vec<FieldInit>> {
        self.expect(&TokenKind::LBrace)?;
        let saved = std::mem::replace(&mut self.restrict_gt, false);
        let r = self.parse_field_inits_inner();
        self.restrict_gt = saved;
        r
    }

    fn parse_field_inits_inner(&mut self) -> PResult<Vec<FieldInit>> {
        let mut out = Vec::new();
        loop {
            self.skip_semis();
            if self.at(&TokenKind::RBrace) {
                break;
            }
            let name = self.expect_ident()?;
            let value = if self.eat(&TokenKind::Colon) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            out.push(FieldInit { name, value });
            if !self.eat(&TokenKind::Comma) {
                self.skip_semis();
                break;
            }
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(out)
    }

    // ------------------------------------------------------------ strings

    fn convert_str_parts(&mut self, parts: Vec<StrPartTok>) -> Vec<StrPart> {
        parts
            .into_iter()
            .map(|p| match p {
                StrPartTok::Lit(s) => StrPart::Lit(s),
                StrPartTok::Interp { expr, spec } => StrPart::Interp {
                    expr: self.parse_interp(expr.0, expr.1),
                    spec,
                },
            })
            .collect()
    }

    /// Parses the expression inside `{…}` of a string by re-lexing just that byte range.
    fn parse_interp(&mut self, start: u32, end: u32) -> ExprIdOrErr {
        let src = self.src;
        if src[start as usize..end as usize].trim().is_empty() {
            return ExprIdOrErr::Err;
        }
        let lexed = lex_range(src, start as usize, end as usize);
        for d in lexed.diags {
            self.error(d);
        }
        let tokens = std::mem::replace(&mut self.tokens, lexed.tokens);
        let pos = std::mem::replace(&mut self.pos, 0);
        let half = std::mem::replace(&mut self.half_gt, false);
        let restrict = std::mem::replace(&mut self.restrict_gt, false);
        let r = self.parse_expr();
        let ok = match r {
            Ok(id) if self.at_eof() => Some(id),
            Ok(_) => {
                self.unexpected("the end of the interpolation");
                None
            }
            Err(_) => None,
        };
        self.tokens = tokens;
        self.pos = pos;
        self.half_gt = half;
        self.restrict_gt = restrict;
        ok.map_or(ExprIdOrErr::Err, ExprIdOrErr::Ok)
    }

    // ------------------------------------------------------------ control flow

    fn parse_condition(&mut self) -> PResult<Condition> {
        if self.eat_kw(Kw::Val) {
            let name = self.expect_ident()?;
            self.expect(&TokenKind::Eq)?;
            let value = self.parse_expr()?;
            return Ok(Condition::Unwrap { name, value });
        }
        Ok(Condition::Expr(self.parse_expr()?))
    }

    fn parse_if(&mut self) -> PResult<ExprId> {
        self.enter()?;
        let r = self.parse_if_inner();
        self.leave();
        r
    }

    fn parse_if_inner(&mut self) -> PResult<ExprId> {
        let start = self.expect_kw(Kw::If)?.start;
        let cond = self.parse_condition()?;
        let then = self.parse_block()?;
        let els = if self.eat_kw(Kw::Else) {
            if self.at_kw(Kw::If) {
                Some(self.parse_if()?)
            } else {
                Some(self.parse_block_expr()?)
            }
        } else {
            None
        };
        let span = self.span_from(start);
        Ok(self.alloc_expr(ExprKind::If { cond, then, els }, span))
    }

    fn parse_loop_like(&mut self, label: Option<Label>, start: u32) -> PResult<ExprId> {
        let kind = match self.kind() {
            TokenKind::Kw(Kw::Loop) => {
                self.bump();
                let mut max = None;
                if self.at(&TokenKind::LParen) {
                    self.bump();
                    if !self.at_word("max") {
                        return Err(self.unexpected("`max`"));
                    }
                    self.bump();
                    self.expect(&TokenKind::Colon)?;
                    max = Some(self.parse_expr()?);
                    self.expect(&TokenKind::RParen)?;
                }
                let body = self.parse_block()?;
                ExprKind::Loop { label, max, body }
            }
            TokenKind::Kw(Kw::While) => {
                self.bump();
                let cond = self.parse_condition()?;
                let body = self.parse_block()?;
                ExprKind::While { label, cond, body }
            }
            TokenKind::Kw(Kw::For) => {
                self.bump();
                let binding = if self.eat(&TokenKind::LParen) {
                    let a = self.expect_ident()?;
                    self.expect(&TokenKind::Comma)?;
                    let b = self.expect_ident()?;
                    self.expect(&TokenKind::RParen)?;
                    ForBinding::Pair(a, b)
                } else {
                    ForBinding::One(self.expect_ident()?)
                };
                self.expect_kw(Kw::In)?;
                let iter = self.parse_expr()?;
                let body = self.parse_block()?;
                ExprKind::For {
                    label,
                    binding,
                    iter,
                    body,
                }
            }
            _ => return Err(self.unexpected("`loop`, `while` or `for`")),
        };
        let span = self.span_from(start);
        Ok(self.alloc_expr(kind, span))
    }

    fn parse_when(&mut self) -> PResult<ExprId> {
        let start = self.expect_kw(Kw::When)?.start;
        let subject = if self.at(&TokenKind::LBrace) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(&TokenKind::LBrace)?;
        let saved = std::mem::replace(&mut self.restrict_gt, false);
        let arms = self.parse_when_arms(subject);
        self.restrict_gt = saved;
        let arms = arms?;
        self.expect(&TokenKind::RBrace)?;
        let span = self.span_from(start);
        Ok(self.alloc_expr(ExprKind::When { subject, arms }, span))
    }

    fn parse_when_arms(&mut self, subject: Option<ExprId>) -> PResult<Vec<WhenArm>> {
        let mut arms = Vec::new();
        loop {
            while self.at_semi() || self.at(&TokenKind::Comma) {
                self.bump();
            }
            if self.at(&TokenKind::RBrace) {
                break;
            }
            if self.at_eof() {
                return Err(self.unexpected("`}`"));
            }
            let before = self.pos;
            match self.parse_when_arm(subject) {
                Ok(arm) => arms.push(arm),
                // Recover inside the `when`, so one bad arm does not unbalance the enclosing braces.
                Err(_) => self.sync_stmt(),
            }
            if self.pos == before {
                self.bump();
            }
        }
        Ok(arms)
    }

    fn parse_when_arm(&mut self, subject: Option<ExprId>) -> PResult<WhenArm> {
        {
            let start = self.span().start;
            let mut patterns = Vec::new();
            let mut guard = None;
            let is_else = self.eat_kw(Kw::Else);
            if !is_else && subject.is_none() {
                // Without a subject each arm is a condition, tested in order like an `if` chain.
                guard = Some(self.parse_expr()?);
            } else if !is_else {
                patterns.push(self.parse_pattern()?);
                while self.eat(&TokenKind::Comma) {
                    patterns.push(self.parse_pattern()?);
                }
                if self.eat_kw(Kw::If) {
                    guard = Some(self.parse_expr()?);
                }
            }
            self.expect(&TokenKind::Arrow)?;
            let body = if self.at(&TokenKind::LBrace) {
                self.parse_block_expr()?
            } else {
                self.parse_expr()?
            };
            if !(self.at_semi()
                || self.at(&TokenKind::Comma)
                || self.at(&TokenKind::RBrace)
                || self.prev_is_rbrace())
            {
                return Err(self.unexpected("the end of this `when` arm"));
            }
            Ok(WhenArm {
                patterns,
                guard,
                is_else,
                body,
                span: self.span_from(start),
            })
        }
    }

    fn parse_select(&mut self) -> PResult<ExprId> {
        let start = self.expect_kw(Kw::Select)?.start;
        self.expect(&TokenKind::LBrace)?;
        let mut arms = Vec::new();
        loop {
            self.skip_semis();
            if self.at(&TokenKind::RBrace) {
                break;
            }
            if self.at_eof() {
                return Err(self.unexpected("`}`"));
            }
            let before = self.pos;
            match self.parse_select_arm() {
                Ok(arm) => arms.push(arm),
                Err(_) => self.sync_stmt(),
            }
            if self.pos == before {
                self.bump();
            }
        }
        self.expect(&TokenKind::RBrace)?;
        let span = self.span_from(start);
        Ok(self.alloc_expr(ExprKind::Select(arms), span))
    }

    fn parse_select_arm(&mut self) -> PResult<SelectArm> {
        self.expect_kw(Kw::Await)?;
        let source = self.parse_expr()?;
        self.expect(&TokenKind::Arrow)?;
        let body = if self.at(&TokenKind::LBrace) {
            self.parse_block_expr()?
        } else {
            self.parse_expr()?
        };
        Ok(SelectArm { source, body })
    }

    // ------------------------------------------------------------ patterns

    pub(crate) fn parse_pattern(&mut self) -> PResult<PatId> {
        self.enter()?;
        let r = self.parse_pattern_inner();
        self.leave();
        r
    }

    fn parse_pattern_literal(&mut self) -> PResult<ExprId> {
        if self.at(&TokenKind::Minus) {
            let start = self.bump().start;
            let expr = self.parse_primary()?;
            let span = self.span_from(start);
            return Ok(self.alloc_expr(
                ExprKind::Unary {
                    op: UnOp::Neg,
                    expr,
                },
                span,
            ));
        }
        self.parse_primary()
    }

    fn parse_pattern_payload(&mut self) -> PResult<Vec<PatId>> {
        let mut fields = Vec::new();
        if self.eat(&TokenKind::LParen) {
            while !self.at(&TokenKind::RParen) {
                fields.push(self.parse_pattern()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RParen)?;
        }
        Ok(fields)
    }

    fn parse_pattern_inner(&mut self) -> PResult<PatId> {
        let start = self.span().start;
        let kind = match self.kind().clone() {
            TokenKind::Ident(n) if n == "_" => {
                self.bump();
                PatKind::Wildcard
            }
            TokenKind::Kw(Kw::Null) => {
                self.bump();
                PatKind::Null
            }
            TokenKind::Int(_)
            | TokenKind::Float(_)
            | TokenKind::Str { .. }
            | TokenKind::RawStr(_)
            | TokenKind::Char(_)
            | TokenKind::Minus
            | TokenKind::Kw(Kw::True | Kw::False) => {
                let lo = self.parse_pattern_literal()?;
                let mut hi = None;
                let mut inclusive = true;
                if matches!(self.kind(), TokenKind::DotDot | TokenKind::DotDotLt) {
                    inclusive = self.at(&TokenKind::DotDot);
                    self.bump();
                    hi = Some(self.parse_pattern_literal()?);
                }
                PatKind::Literal { lo, hi, inclusive }
            }
            TokenKind::Dot => {
                self.bump();
                let name = self.expect_ident()?;
                let fields = self.parse_pattern_payload()?;
                PatKind::Variant {
                    path: Vec::new(),
                    name,
                    fields,
                }
            }
            TokenKind::Kw(Kw::Error) => {
                let kw = self.bump();
                self.expect(&TokenKind::Dot)?;
                let name = self.expect_ident()?;
                let fields = self.parse_pattern_payload()?;
                PatKind::Variant {
                    path: vec![Ident {
                        name: "error".into(),
                        span: kw,
                    }],
                    name,
                    fields,
                }
            }
            TokenKind::Ident(_) => {
                if self.peek_kind(1) == &TokenKind::Dot {
                    let mut path = self.parse_path()?;
                    let name = path.pop().unwrap_or_else(|| Ident {
                        name: String::new(),
                        span: Span::default(),
                    });
                    let fields = self.parse_pattern_payload()?;
                    PatKind::Variant { path, name, fields }
                } else {
                    PatKind::Bind(self.expect_ident()?)
                }
            }
            TokenKind::LParen => {
                self.bump();
                let mut items = Vec::new();
                while !self.at(&TokenKind::RParen) {
                    items.push(self.parse_pattern()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen)?;
                PatKind::Tuple(items)
            }
            _ => return Err(self.unexpected("a pattern")),
        };
        let span = self.span_from(start);
        Ok(self.alloc_pat(kind, span))
    }
}

/// Small helper so the chained-comparison error can carry a help line.
trait ChainHelp {
    fn with_chain_help(self, p: &mut Parser<'_>) -> Self;
}

impl ChainHelp for super::Bail {
    fn with_chain_help(self, p: &mut Parser<'_>) -> Self {
        if let Some(d) = p.diags.last_mut() {
            d.help = Some("write each comparison separately and join them with `&&`".into());
        }
        self
    }
}
