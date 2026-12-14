//! Hand-written recursive-descent parser (Grammar tab, sections 2–7).

mod exprs;
mod items;
mod stmts;
mod types;

use crate::ast::*;
use crate::lexer::lex;
use crate::token::{Kw, Token, TokenKind};
use kiln_diag::{Diagnostic, Span};

/// Nesting deeper than this is a normal error, never a stack overflow.
pub const MAX_DEPTH: u32 = 256;
/// A stage stops reporting after this many errors and says how many more it found.
const MAX_ERRORS: usize = 50;

/// The result of parsing one file.
pub struct Parsed {
    pub ast: Ast,
    pub file: File,
    pub diags: Vec<Diagnostic>,
}

/// Parses one source file. Never panics on any input; problems come back as diagnostics.
pub fn parse(src: &str) -> Parsed {
    let lexed = lex(src);
    let mut p = Parser::new(src, lexed.tokens);
    let file = p.parse_file();
    let mut diags = lexed.diags;
    diags.append(&mut p.diags);
    diags.sort_by_key(|d| d.span.start);
    if p.suppressed > 0 {
        let end = src.len();
        diags.push(Diagnostic::error(
            "E0100",
            Span::new(end, end),
            format!("and {} more errors", p.suppressed),
        ));
    }
    Parsed {
        ast: p.ast,
        file,
        diags,
    }
}

/// Marks that a diagnostic was already reported; the caller recovers and carries on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bail;
pub(crate) type PResult<T> = Result<T, Bail>;

const GT: TokenKind = TokenKind::Gt;

pub(crate) struct Snapshot {
    pos: usize,
    half_gt: bool,
    diags: usize,
    exprs: usize,
    types: usize,
    pats: usize,
    items: usize,
}

pub(crate) struct Parser<'a> {
    pub(crate) src: &'a str,
    pub(crate) tokens: Vec<Token>,
    pub(crate) pos: usize,
    /// True when the first `>` of a `>>` token has been consumed as the end of a generic list.
    pub(crate) half_gt: bool,
    pub(crate) ast: Ast,
    pub(crate) diags: Vec<Diagnostic>,
    suppressed: usize,
    eof_reported: bool,
    depth: u32,
    /// Inside a generic argument expression, `>` closes the list instead of comparing.
    pub(crate) restrict_gt: bool,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str, tokens: Vec<Token>) -> Parser<'a> {
        Parser {
            src,
            tokens,
            pos: 0,
            half_gt: false,
            ast: Ast::default(),
            diags: Vec::new(),
            suppressed: 0,
            eof_reported: false,
            depth: 0,
            restrict_gt: false,
        }
    }

    // ------------------------------------------------------------ token access

    pub(crate) fn kind(&self) -> &TokenKind {
        if self.half_gt {
            &GT
        } else {
            &self.tokens[self.pos].kind
        }
    }

    pub(crate) fn peek_kind(&self, n: usize) -> &TokenKind {
        let i = (self.pos + n).min(self.tokens.len() - 1);
        &self.tokens[i].kind
    }

    pub(crate) fn span(&self) -> Span {
        self.tokens[self.pos].span
    }

    pub(crate) fn prev_end(&self) -> u32 {
        if self.pos == 0 {
            0
        } else {
            self.tokens[self.pos - 1].span.end
        }
    }

    pub(crate) fn span_from(&self, start: u32) -> Span {
        Span {
            start,
            end: self.prev_end().max(start),
        }
    }

    pub(crate) fn at(&self, k: &TokenKind) -> bool {
        self.kind() == k
    }

    pub(crate) fn at_kw(&self, kw: Kw) -> bool {
        matches!(self.kind(), TokenKind::Kw(k) if *k == kw)
    }

    pub(crate) fn at_semi(&self) -> bool {
        self.kind().is_semi()
    }

    pub(crate) fn at_eof(&self) -> bool {
        matches!(self.kind(), TokenKind::Eof)
    }

    /// True at an identifier with exactly this text (for contextual words like `where`).
    pub(crate) fn at_word(&self, word: &str) -> bool {
        matches!(self.kind(), TokenKind::Ident(s) if s == word)
    }

    pub(crate) fn bump(&mut self) -> Span {
        let sp = self.span();
        // Consuming a token whose first `>` was already taken consumes its second half.
        self.half_gt = false;
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        sp
    }

    pub(crate) fn eat(&mut self, k: &TokenKind) -> bool {
        if self.at(k) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub(crate) fn eat_kw(&mut self, kw: Kw) -> bool {
        if self.at_kw(kw) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub(crate) fn expect(&mut self, k: &TokenKind) -> PResult<Span> {
        if self.at(k) {
            Ok(self.bump())
        } else {
            Err(self.unexpected(&format!("`{}`", k.punct_text())))
        }
    }

    pub(crate) fn expect_kw(&mut self, kw: Kw) -> PResult<Span> {
        if self.at_kw(kw) {
            Ok(self.bump())
        } else {
            Err(self.unexpected(&format!("`{}`", kw.text())))
        }
    }

    pub(crate) fn expect_ident(&mut self) -> PResult<Ident> {
        if let TokenKind::Ident(name) = self.kind() {
            let name = name.clone();
            let span = self.bump();
            Ok(Ident { name, span })
        } else {
            Err(self.unexpected("a name"))
        }
    }

    /// Consumes the `>` that closes a generic list, splitting a `>>` token in two when needed.
    pub(crate) fn expect_gt(&mut self) -> PResult<()> {
        if self.half_gt {
            self.half_gt = false;
            self.pos += 1;
            return Ok(());
        }
        match self.kind() {
            TokenKind::Gt => {
                self.bump();
                Ok(())
            }
            TokenKind::Shr => {
                self.half_gt = true;
                Ok(())
            }
            _ => Err(self.unexpected("`>`")),
        }
    }

    pub(crate) fn skip_semis(&mut self) {
        while self.at_semi() {
            self.bump();
        }
    }

    // ------------------------------------------------------------ diagnostics

    pub(crate) fn error(&mut self, d: Diagnostic) {
        if self.diags.len() >= MAX_ERRORS {
            self.suppressed += 1;
        } else {
            self.diags.push(d);
        }
    }

    /// Reports "expected X, found Y" at the current token.
    pub(crate) fn unexpected(&mut self, expected: &str) -> Bail {
        // One root cause, one error: a bad character was already reported by the lexer, and
        // every unclosed delimiter at the end of the file has the same cause as the first.
        if matches!(self.kind(), TokenKind::Error) || (self.at_eof() && self.eof_reported) {
            return Bail;
        }
        if self.at_eof() {
            self.eof_reported = true;
        }
        let found = self.kind().describe();
        let mut d = Diagnostic::error(
            "E0101",
            self.span(),
            format!("expected {expected}, found {found}"),
        );
        if matches!(self.kind(), TokenKind::AutoSemi) {
            d = d.with_help(
                "a line break ends a statement here; to continue an expression, end the line with an operator or comma",
            );
        }
        self.error(d);
        Bail
    }

    pub(crate) fn error_at(
        &mut self,
        code: &'static str,
        span: Span,
        msg: impl Into<String>,
    ) -> Bail {
        self.error(Diagnostic::error(code, span, msg));
        Bail
    }

    pub(crate) fn enter(&mut self) -> PResult<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            let span = self.span();
            self.error(
                Diagnostic::error("E0102", span, "this is nested too deeply")
                    .with_help("split it into smaller pieces"),
            );
            return Err(Bail);
        }
        Ok(())
    }

    pub(crate) fn leave(&mut self) {
        self.depth -= 1;
    }

    // ------------------------------------------------------------ arenas and speculation

    pub(crate) fn alloc_expr(&mut self, kind: ExprKind, span: Span) -> ExprId {
        self.ast.exprs.push(Expr { kind, span });
        ExprId(self.ast.exprs.len() as u32 - 1)
    }

    pub(crate) fn alloc_type(&mut self, kind: TypeKind, span: Span) -> TypeId {
        self.ast.types.push(TypeNode { kind, span });
        TypeId(self.ast.types.len() as u32 - 1)
    }

    pub(crate) fn alloc_pat(&mut self, kind: PatKind, span: Span) -> PatId {
        self.ast.pats.push(Pattern { kind, span });
        PatId(self.ast.pats.len() as u32 - 1)
    }

    pub(crate) fn alloc_item(&mut self, item: Item) -> ItemId {
        self.ast.items.push(item);
        ItemId(self.ast.items.len() as u32 - 1)
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        Snapshot {
            pos: self.pos,
            half_gt: self.half_gt,
            diags: self.diags.len(),
            exprs: self.ast.exprs.len(),
            types: self.ast.types.len(),
            pats: self.ast.pats.len(),
            items: self.ast.items.len(),
        }
    }

    /// Rewinds to `s`, dropping every diagnostic and node created since.
    pub(crate) fn restore(&mut self, s: Snapshot) {
        self.pos = s.pos;
        self.half_gt = s.half_gt;
        self.diags.truncate(s.diags);
        self.ast.exprs.truncate(s.exprs);
        self.ast.types.truncate(s.types);
        self.ast.pats.truncate(s.pats);
        self.ast.items.truncate(s.items);
    }

    // ------------------------------------------------------------ recovery

    /// Skips to the end of the current statement: past the next `;`, or up to a closing `}`.
    pub(crate) fn sync_stmt(&mut self) {
        let mut depth = 0usize;
        loop {
            match self.kind() {
                TokenKind::Eof => return,
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => {
                    if depth == 0 {
                        return;
                    }
                    depth -= 1;
                }
                TokenKind::Semi | TokenKind::AutoSemi if depth == 0 => {
                    self.bump();
                    return;
                }
                _ => {}
            }
            self.bump();
        }
    }

    /// Skips to the end of the current top-level item.
    pub(crate) fn sync_item(&mut self) {
        let mut depth = 0usize;
        loop {
            match self.kind() {
                TokenKind::Eof => return,
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        self.bump();
                        return;
                    }
                }
                TokenKind::Semi | TokenKind::AutoSemi if depth == 0 => {
                    self.bump();
                    return;
                }
                _ => {}
            }
            self.bump();
        }
    }

    // ------------------------------------------------------------ file

    fn parse_file(&mut self) -> File {
        let mut file = File::default();
        self.skip_semis();
        while !self.at_eof() {
            let before = self.pos;
            if self.at_kw(Kw::Import) {
                match self.parse_import() {
                    Ok(imp) => {
                        if !file.items.is_empty() {
                            self.error(Diagnostic::error(
                                "E0105",
                                imp.span,
                                "imports must come before every other item",
                            ));
                        }
                        file.imports.push(imp);
                        self.end_of_item();
                    }
                    Err(Bail) => self.sync_item(),
                }
            } else {
                match self.parse_item() {
                    Ok(id) => {
                        file.items.push(id);
                        self.end_of_item();
                    }
                    Err(Bail) => self.sync_item(),
                }
            }
            self.skip_semis();
            if self.pos == before {
                self.bump();
            }
        }
        file
    }

    /// After a top-level item: a `;`, a line break or the end of the file.
    fn end_of_item(&mut self) {
        if self.at_semi() || self.at_eof() || self.prev_is_rbrace() {
            return;
        }
        self.unexpected("the end of the line");
        self.sync_item();
    }

    pub(crate) fn prev_is_rbrace(&self) -> bool {
        self.pos > 0 && self.tokens[self.pos - 1].kind == TokenKind::RBrace
    }
}
