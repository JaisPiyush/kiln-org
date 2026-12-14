//! Types (Grammar tab, section 4).

use super::{PResult, Parser};
use crate::ast::*;
use crate::token::{Kw, TokenKind};

impl Parser<'_> {
    /// Parses a type in a declaration position.
    pub(crate) fn parse_type(&mut self) -> PResult<TypeId> {
        self.enter()?;
        let r = self.parse_type_inner(false);
        self.leave();
        r
    }

    /// `in_expr` is set after `as`, where `u8 < x` must stay a comparison.
    pub(crate) fn parse_type_inner(&mut self, in_expr: bool) -> PResult<TypeId> {
        let start = self.span().start;
        if self.eat(&TokenKind::Bang) {
            let ok = self.parse_type_inner(in_expr)?;
            let span = self.span_from(start);
            return Ok(self.alloc_type(TypeKind::ErrorUnion { set: None, ok }, span));
        }
        let mut ty = self.parse_base_type(in_expr)?;
        if self.at(&TokenKind::Bang) {
            let set = match &self.ast.ty(ty).kind {
                TypeKind::Path { path, generics } if generics.is_empty() => Some(path.clone()),
                _ => None,
            };
            if let Some(set) = set {
                self.bump();
                let ok = self.parse_type_inner(in_expr)?;
                let span = self.span_from(start);
                return Ok(self.alloc_type(TypeKind::ErrorUnion { set: Some(set), ok }, span));
            }
        }
        while self.at(&TokenKind::Question) {
            self.bump();
            let span = self.span_from(start);
            ty = self.alloc_type(TypeKind::Optional(ty), span);
        }
        Ok(ty)
    }

    fn parse_base_type(&mut self, in_expr: bool) -> PResult<TypeId> {
        let start = self.span().start;
        match self.kind() {
            TokenKind::Kw(Kw::Any) => {
                self.bump();
                let path = self.parse_path()?;
                let span = self.span_from(start);
                Ok(self.alloc_type(TypeKind::Any(path), span))
            }
            TokenKind::Kw(Kw::Type) => {
                self.bump();
                let span = self.span_from(start);
                Ok(self.alloc_type(TypeKind::TypeKw, span))
            }
            TokenKind::Kw(Kw::Struct) => {
                self.bump();
                let members = self.parse_struct_body()?;
                let span = self.span_from(start);
                Ok(self.alloc_type(TypeKind::Struct(members), span))
            }
            TokenKind::LParen => {
                if self.paren_is_fun_type() {
                    self.bump();
                    let mut params = Vec::new();
                    while !self.at(&TokenKind::RParen) {
                        params.push(self.parse_type()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RParen)?;
                    self.expect(&TokenKind::Arrow)?;
                    let ret = self.parse_type()?;
                    let span = self.span_from(start);
                    Ok(self.alloc_type(TypeKind::Fun { params, ret }, span))
                } else {
                    self.bump();
                    let inner = self.parse_type()?;
                    self.expect(&TokenKind::RParen)?;
                    let span = self.span_from(start);
                    Ok(self.alloc_type(TypeKind::Paren(inner), span))
                }
            }
            TokenKind::Ident(_) => {
                let path = self.parse_path()?;
                if self.at(&TokenKind::Lt) {
                    let generics = if in_expr {
                        self.try_generic_args().unwrap_or_default()
                    } else {
                        self.parse_generic_args()?
                    };
                    let span = self.span_from(start);
                    return Ok(self.alloc_type(TypeKind::Path { path, generics }, span));
                }
                if self.at(&TokenKind::LParen) && !in_expr {
                    // A comptime call that returns a type: RingBuffer(u16, 64).
                    let args = self.parse_call_args()?;
                    let span = self.span_from(start);
                    return Ok(self.alloc_type(TypeKind::Call { path, args }, span));
                }
                let span = self.span_from(start);
                Ok(self.alloc_type(
                    TypeKind::Path {
                        path,
                        generics: Vec::new(),
                    },
                    span,
                ))
            }
            _ => Err(self.unexpected("a type")),
        }
    }

    /// Rule 10: `(` starts a function type when the matching `)` is followed by `->`.
    fn paren_is_fun_type(&self) -> bool {
        let mut depth = 0usize;
        let mut i = self.pos;
        while i < self.tokens.len() {
            match self.tokens[i].kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return self
                            .tokens
                            .get(i + 1)
                            .is_some_and(|t| t.kind == TokenKind::Arrow);
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            i += 1;
        }
        false
    }

    /// `a.b.c`
    pub(crate) fn parse_path(&mut self) -> PResult<Vec<Ident>> {
        let mut path = vec![self.expect_ident()?];
        while self.at(&TokenKind::Dot) && matches!(self.peek_kind(1), TokenKind::Ident(_)) {
            self.bump();
            path.push(self.expect_ident()?);
        }
        Ok(path)
    }

    /// `<A, B, 64>` with the `<` as the current token.
    pub(crate) fn parse_generic_args(&mut self) -> PResult<Vec<GenericArg>> {
        self.expect(&TokenKind::Lt)?;
        let mut args = Vec::new();
        loop {
            if matches!(self.kind(), TokenKind::Gt | TokenKind::Shr) {
                break;
            }
            args.push(self.parse_generic_arg()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect_gt()?;
        Ok(args)
    }

    /// Rule 3: in an expression, `<` opens generic arguments only if they parse completely and
    /// are followed by one of `( ) , . ; ] }`. Otherwise it is a less-than and nothing changes.
    pub(crate) fn try_generic_args(&mut self) -> Option<Vec<GenericArg>> {
        let snap = self.snapshot();
        if let Ok(args) = self.parse_generic_args() {
            let follows = !self.half_gt
                && matches!(
                    self.kind(),
                    TokenKind::LParen
                        | TokenKind::RParen
                        | TokenKind::Comma
                        | TokenKind::Dot
                        | TokenKind::Semi
                        | TokenKind::AutoSemi
                        | TokenKind::RBracket
                        | TokenKind::RBrace
                );
            if follows {
                return Some(args);
            }
        }
        self.restore(snap);
        None
    }

    fn parse_generic_arg(&mut self) -> PResult<GenericArg> {
        let starts_expr = matches!(
            self.kind(),
            TokenKind::Int(_)
                | TokenKind::Float(_)
                | TokenKind::Str { .. }
                | TokenKind::RawStr(_)
                | TokenKind::Char(_)
                | TokenKind::Minus
                | TokenKind::Kw(Kw::True | Kw::False)
        );
        if !starts_expr {
            let snap = self.snapshot();
            if let Ok(t) = self.parse_type()
                && matches!(
                    self.kind(),
                    TokenKind::Comma | TokenKind::Gt | TokenKind::Shr
                )
            {
                return Ok(GenericArg::Type(t));
            }
            self.restore(snap);
        }
        let saved = std::mem::replace(&mut self.restrict_gt, true);
        let e = self.parse_expr();
        self.restrict_gt = saved;
        Ok(GenericArg::Expr(e?))
    }
}
