//! Blocks and statements (Grammar tab, section 5).

use super::{PResult, Parser};
use crate::ast::*;
use crate::token::{Kw, TokenKind};

fn assign_op(k: &TokenKind) -> Option<AssignOp> {
    Some(match k {
        TokenKind::Eq => AssignOp::Assign,
        TokenKind::PlusEq => AssignOp::Add,
        TokenKind::MinusEq => AssignOp::Sub,
        TokenKind::StarEq => AssignOp::Mul,
        TokenKind::SlashEq => AssignOp::Div,
        TokenKind::PercentEq => AssignOp::Rem,
        TokenKind::AmpEq => AssignOp::And,
        TokenKind::PipeEq => AssignOp::Or,
        TokenKind::CaretEq => AssignOp::Xor,
        TokenKind::ShlEq => AssignOp::Shl,
        TokenKind::ShrEq => AssignOp::Shr,
        TokenKind::PlusPipeEq => AssignOp::AddSat,
        TokenKind::MinusPipeEq => AssignOp::SubSat,
        _ => return None,
    })
}

impl Parser<'_> {
    /// `{ stmts [expr] }`. The last expression is the block's value when it has no typed `;`.
    pub(crate) fn parse_block(&mut self) -> PResult<Block> {
        self.enter()?;
        let saved = std::mem::replace(&mut self.restrict_gt, false);
        let r = self.parse_block_inner();
        self.restrict_gt = saved;
        self.leave();
        r
    }

    fn parse_block_inner(&mut self) -> PResult<Block> {
        let start = self.expect(&TokenKind::LBrace)?.start;
        let mut stmts = Vec::new();
        let mut tail = None;
        loop {
            self.skip_semis();
            if self.at(&TokenKind::RBrace) {
                break;
            }
            if self.at_eof() {
                return Err(self.unexpected("`}`"));
            }
            let before = self.pos;
            match self.parse_stmt() {
                Ok(stmt) => {
                    let typed = self.at(&TokenKind::Semi);
                    let terminated = self.at_semi();
                    if terminated {
                        self.bump();
                    }
                    let value_of_block = match &stmt.kind {
                        StmtKind::Expr(e) if !typed => {
                            // Rule 5: an expression whose `;` was inserted (or absent) before `}` is the value.
                            self.skip_auto_semis_before_rbrace().then_some(*e)
                        }
                        _ => None,
                    };
                    if let Some(e) = value_of_block {
                        tail = Some(e);
                    } else {
                        if !(terminated || self.at(&TokenKind::RBrace) || self.prev_is_rbrace()) {
                            self.unexpected("`;` or the end of the line");
                            self.sync_stmt();
                        }
                        stmts.push(stmt);
                    }
                }
                Err(_) => self.sync_stmt(),
            }
            if self.pos == before {
                self.bump();
            }
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(Block {
            stmts,
            tail,
            span: self.span_from(start),
        })
    }

    /// True if only inserted semicolons separate us from the closing `}` (consuming them).
    fn skip_auto_semis_before_rbrace(&mut self) -> bool {
        let mut i = 0;
        while self.peek_kind(i) == &TokenKind::AutoSemi {
            i += 1;
        }
        if self.peek_kind(i) == &TokenKind::RBrace {
            for _ in 0..i {
                self.bump();
            }
            true
        } else {
            false
        }
    }

    fn is_local_item_start(&self) -> bool {
        match self.kind() {
            TokenKind::Kw(Kw::Fun) => matches!(self.peek_kind(1), TokenKind::Ident(_)),
            TokenKind::Kw(Kw::Mut | Kw::Consuming) => self.peek_kind(1) == &TokenKind::Kw(Kw::Fun),
            TokenKind::Kw(Kw::Struct | Kw::Type | Kw::Error) => {
                matches!(self.peek_kind(1), TokenKind::Ident(_))
            }
            TokenKind::Kw(
                Kw::Union | Kw::Enum | Kw::Interface | Kw::Extension | Kw::Static | Kw::Private,
            ) => true,
            _ => false,
        }
    }

    pub(crate) fn parse_stmt(&mut self) -> PResult<Stmt> {
        let start = self.span().start;
        let kind = match self.kind() {
            TokenKind::Kw(Kw::Val | Kw::Var) => StmtKind::Local(self.parse_local_decl()?),
            TokenKind::Kw(Kw::Defer | Kw::Errdefer) => {
                let on_error_only = self.at_kw(Kw::Errdefer);
                self.bump();
                let body = if self.at(&TokenKind::LBrace) {
                    self.parse_block_expr()?
                } else {
                    self.parse_expr()?
                };
                StmtKind::Defer {
                    on_error_only,
                    body,
                }
            }
            TokenKind::At => {
                let decorators = self.parse_decorators()?;
                if matches!(self.kind(), TokenKind::Kw(Kw::On | Kw::Every | Kw::After)) {
                    StmtKind::Event(self.parse_event_block(decorators)?)
                } else {
                    StmtKind::Item(self.parse_item_with(decorators)?)
                }
            }
            TokenKind::Kw(Kw::On | Kw::Every | Kw::After) => {
                StmtKind::Event(self.parse_event_block(Vec::new())?)
            }
            _ if self.is_local_item_start() => StmtKind::Item(self.parse_item_with(Vec::new())?),
            _ => {
                let e = self.parse_expr()?;
                if let Some(op) = assign_op(self.kind()) {
                    self.bump();
                    let value = self.parse_expr()?;
                    StmtKind::Assign {
                        target: e,
                        op,
                        value,
                    }
                } else {
                    StmtKind::Expr(e)
                }
            }
        };
        Ok(Stmt {
            kind,
            span: self.span_from(start),
        })
    }

    fn parse_local_decl(&mut self) -> PResult<LocalDecl> {
        let mutable = self.at_kw(Kw::Var);
        self.bump();
        let (binding, is_tuple) = if self.eat(&TokenKind::LParen) {
            let mut names = vec![self.expect_ident()?];
            while self.eat(&TokenKind::Comma) {
                names.push(self.expect_ident()?);
            }
            self.expect(&TokenKind::RParen)?;
            (names, true)
        } else {
            (vec![self.expect_ident()?], false)
        };
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let value = if self.eat(&TokenKind::Eq) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        Ok(LocalDecl {
            mutable,
            binding,
            is_tuple,
            ty,
            value,
        })
    }
}
