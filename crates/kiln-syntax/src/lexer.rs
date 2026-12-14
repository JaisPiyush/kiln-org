//! The lexer: source text to tokens, including the newline-to-semicolon rule.

use crate::token::{Kw, StrPartTok, Token, TokenKind};
use kiln_diag::{Diagnostic, Span};

/// The result of lexing: tokens (always ending in `Eof`) plus any diagnostics.
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub diags: Vec<Diagnostic>,
}

/// Lexes a whole file.
pub fn lex(src: &str) -> Lexed {
    Lexer::new(src, 0, src.len(), true).run()
}

/// Lexes `src[start..end]` with spans relative to the whole file. Used for string interpolations,
/// where newlines never end a statement.
pub fn lex_range(src: &str, start: usize, end: usize) -> Lexed {
    Lexer::new(src, start, end, false).run()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delim {
    Paren,
    Bracket,
    Brace,
    /// The `{` of a `when` block: arms start with `.Variant` or `else`, so those never continue a line.
    WhenBrace,
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    end: usize,
    tokens: Vec<Token>,
    diags: Vec<Diagnostic>,
    stack: Vec<Delim>,
    newline_semis: bool,
    newline_seen: Option<Span>,
    last_ends_stmt: bool,
    when_pending: Option<usize>,
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Matches `u?q[0-9]+`, the integer part of a fixed-point type name.
fn is_fixed_point_prefix(s: &str) -> bool {
    let rest = s.strip_prefix('u').unwrap_or(s);
    rest.strip_prefix('q')
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str, start: usize, end: usize, newline_semis: bool) -> Lexer<'a> {
        Lexer {
            src,
            bytes: src.as_bytes(),
            pos: start,
            end,
            tokens: Vec::new(),
            diags: Vec::new(),
            stack: if newline_semis {
                Vec::new()
            } else {
                vec![Delim::Paren]
            },
            newline_semis,
            newline_seen: None,
            last_ends_stmt: false,
            when_pending: None,
        }
    }

    fn err(&mut self, code: &'static str, start: usize, end: usize, msg: impl Into<String>) {
        self.diags.push(Diagnostic::error(
            code,
            Span::new(start, end.max(start)),
            msg,
        ));
    }

    fn peek_byte(&self, off: usize) -> u8 {
        let i = self.pos + off;
        if i < self.end { self.bytes[i] } else { 0 }
    }

    fn run(mut self) -> Lexed {
        loop {
            self.skip_trivia();
            if self.pos >= self.end {
                if let Some(sp) = self.newline_seen.take() {
                    self.tokens.push(Token {
                        kind: TokenKind::AutoSemi,
                        span: sp,
                    });
                }
                // Point end-of-file errors at the last line of code, not the empty line after it.
                let eof = if self.newline_semis {
                    self.src[..self.end].trim_end().len()
                } else {
                    self.end
                };
                self.tokens.push(Token {
                    kind: TokenKind::Eof,
                    span: Span::new(eof, eof),
                });
                break;
            }
            let Some(tok) = self.next_token() else {
                continue;
            };
            if let Some(sp) = self.newline_seen.take()
                && !self.continues_line(&tok)
            {
                self.tokens.push(Token {
                    kind: TokenKind::AutoSemi,
                    span: sp,
                });
            }
            self.after_token(&tok.kind);
            self.tokens.push(tok);
        }
        Lexed {
            tokens: self.tokens,
            diags: self.diags,
        }
    }

    fn top_is_when(&self) -> bool {
        self.stack.last() == Some(&Delim::WhenBrace)
    }

    /// True if `tok`, first on a new line, continues the previous line (Ambiguities, rule 4).
    fn continues_line(&self, tok: &Token) -> bool {
        match tok.kind {
            TokenKind::Dot => !self.top_is_when(),
            TokenKind::QuestionDot | TokenKind::QuestionColon | TokenKind::Kw(Kw::Catch) => true,
            TokenKind::Kw(Kw::Else) => {
                if self.top_is_when() {
                    let mut i = tok.span.end as usize;
                    while i < self.end && matches!(self.bytes[i], b' ' | b'\t') {
                        i += 1;
                    }
                    !(self.bytes.get(i) == Some(&b'-') && self.bytes.get(i + 1) == Some(&b'>'))
                } else {
                    true
                }
            }
            _ => false,
        }
    }

    /// Updates delimiter tracking and the "does this token end a statement" flag.
    fn after_token(&mut self, kind: &TokenKind) {
        match kind {
            TokenKind::LParen => self.stack.push(Delim::Paren),
            TokenKind::LBracket => self.stack.push(Delim::Bracket),
            TokenKind::LBrace => {
                if self.when_pending == Some(self.stack.len()) {
                    self.when_pending = None;
                    self.stack.push(Delim::WhenBrace);
                } else {
                    self.stack.push(Delim::Brace);
                }
            }
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                if self.stack.len() > usize::from(!self.newline_semis) {
                    self.stack.pop();
                }
            }
            TokenKind::Kw(Kw::When) => self.when_pending = Some(self.stack.len()),
            _ => {}
        }
        self.last_ends_stmt = matches!(
            kind,
            TokenKind::Ident(_)
                | TokenKind::Int(_)
                | TokenKind::Float(_)
                | TokenKind::Str { .. }
                | TokenKind::RawStr(_)
                | TokenKind::Char(_)
                | TokenKind::RParen
                | TokenKind::RBracket
                | TokenKind::RBrace
                | TokenKind::Question
                // Not in the spec's list: `>` closes generics (`buf: Array<u8, 4>`) and `type` ends `T: type`.
                | TokenKind::Gt
                | TokenKind::Shr
                | TokenKind::Kw(
                    Kw::Return | Kw::Break | Kw::Continue | Kw::True | Kw::False | Kw::Null | Kw::SelfValue | Kw::Type
                )
        );
    }

    fn skip_trivia(&mut self) {
        while self.pos < self.end {
            let b = self.bytes[self.pos];
            match b {
                b'\n' => {
                    if self.newline_semis
                        && self.last_ends_stmt
                        && self.newline_seen.is_none()
                        && !matches!(self.stack.last(), Some(Delim::Paren | Delim::Bracket))
                    {
                        self.newline_seen = Some(Span::new(self.pos, self.pos + 1));
                    }
                    self.pos += 1;
                }
                b' ' | b'\t' | b'\r' => self.pos += 1,
                b'/' if self.peek_byte(1) == b'/' => {
                    while self.pos < self.end && self.bytes[self.pos] != b'\n' {
                        self.pos += 1;
                    }
                }
                b'/' if self.peek_byte(1) == b'*' => self.skip_block_comment(),
                _ => break,
            }
        }
    }

    fn skip_block_comment(&mut self) {
        let start = self.pos;
        let mut depth = 0usize;
        while self.pos < self.end {
            if self.peek_byte(0) == b'/' && self.peek_byte(1) == b'*' {
                depth += 1;
                self.pos += 2;
            } else if self.peek_byte(0) == b'*' && self.peek_byte(1) == b'/' {
                depth -= 1;
                self.pos += 2;
                if depth == 0 {
                    return;
                }
            } else {
                self.pos += 1;
            }
        }
        self.err(
            "E0001",
            start,
            start + 2,
            "this block comment is never closed",
        );
    }

    fn tok(&self, kind: TokenKind, start: usize) -> Option<Token> {
        Some(Token {
            kind,
            span: Span::new(start, self.pos),
        })
    }

    fn next_token(&mut self) -> Option<Token> {
        let start = self.pos;
        let b = self.bytes[start];
        if is_ident_start(b) {
            while self.pos < self.end && is_ident_continue(self.bytes[self.pos]) {
                self.pos += 1;
            }
            // Fixed-point type names such as `q16.16` and `uq8.8` are single identifiers.
            if is_fixed_point_prefix(&self.src[start..self.pos])
                && self.peek_byte(0) == b'.'
                && self.peek_byte(1).is_ascii_digit()
            {
                self.pos += 1;
                while self.pos < self.end && self.bytes[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
            }
            let text = &self.src[start..self.pos];
            if text == "c"
                && self.peek_byte(0) == b'"'
                && !(self.peek_byte(1) == b'"' && self.peek_byte(2) == b'"')
            {
                return self.lex_string(start, true);
            }
            if let Some(kw) = Kw::from_text(text) {
                return self.tok(TokenKind::Kw(kw), start);
            }
            return self.tok(TokenKind::Ident(text.to_string()), start);
        }
        if b.is_ascii_digit() {
            return self.lex_number();
        }
        match b {
            b'"' => return self.lex_string(start, false),
            b'\'' => return self.lex_char(),
            _ => {}
        }
        if !b.is_ascii() {
            let ch = self.src[start..].chars().next().unwrap_or('?');
            self.pos += ch.len_utf8();
            self.err(
                "E0002",
                start,
                self.pos,
                format!("unexpected character `{ch}`"),
            );
            return self.tok(TokenKind::Error, start);
        }
        self.lex_punct()
    }

    fn lex_punct(&mut self) -> Option<Token> {
        use TokenKind::*;
        let start = self.pos;
        let c0 = self.peek_byte(0);
        let c1 = self.peek_byte(1);
        let c2 = self.peek_byte(2);
        let (kind, len) = match (c0, c1, c2) {
            (b'(', ..) => (LParen, 1),
            (b')', ..) => (RParen, 1),
            (b'{', ..) => (LBrace, 1),
            (b'}', ..) => (RBrace, 1),
            (b'[', ..) => (LBracket, 1),
            (b']', ..) => (RBracket, 1),
            (b',', ..) => (Comma, 1),
            (b';', ..) => (Semi, 1),
            (b':', ..) => (Colon, 1),
            (b'.', b'.', b'<') => (DotDotLt, 3),
            (b'.', b'.', _) => (DotDot, 2),
            (b'.', ..) => (Dot, 1),
            (b'@', ..) => (At, 1),
            (b'?', b'.', _) => (QuestionDot, 2),
            (b'?', b':', _) => (QuestionColon, 2),
            (b'?', ..) => (Question, 1),
            (b'!', b'=', _) => (NotEq, 2),
            (b'!', ..) => (Bang, 1),
            (b'&', b'&', _) => (AndAnd, 2),
            (b'&', b'=', _) => (AmpEq, 2),
            (b'&', ..) => (Amp, 1),
            (b'+', b'|', b'=') => (PlusPipeEq, 3),
            (b'+', b'|', _) => (PlusPipe, 2),
            (b'+', b'=', _) => (PlusEq, 2),
            (b'+', ..) => (Plus, 1),
            (b'-', b'|', b'=') => (MinusPipeEq, 3),
            (b'-', b'|', _) => (MinusPipe, 2),
            (b'-', b'>', _) => (Arrow, 2),
            (b'-', b'=', _) => (MinusEq, 2),
            (b'-', ..) => (Minus, 1),
            (b'*', b'|', _) => (StarPipe, 2),
            (b'*', b'=', _) => (StarEq, 2),
            (b'*', ..) => (Star, 1),
            (b'/', b'=', _) => (SlashEq, 2),
            (b'/', ..) => (Slash, 1),
            (b'%', b'=', _) => (PercentEq, 2),
            (b'%', ..) => (Percent, 1),
            (b'|', b'|', _) => (OrOr, 2),
            (b'|', b'=', _) => (PipeEq, 2),
            (b'|', ..) => (Pipe, 1),
            (b'^', b'=', _) => (CaretEq, 2),
            (b'^', ..) => (Caret, 1),
            (b'~', ..) => (Tilde, 1),
            (b'=', b'=', _) => (EqEq, 2),
            (b'=', ..) => (Eq, 1),
            (b'<', b'<', b'=') => (ShlEq, 3),
            (b'<', b'<', _) => (Shl, 2),
            (b'<', b'=', _) => (LtEq, 2),
            (b'<', ..) => (Lt, 1),
            (b'>', b'>', b'=') => (ShrEq, 3),
            (b'>', b'>', _) => (Shr, 2),
            (b'>', b'=', _) => (GtEq, 2),
            (b'>', ..) => (Gt, 1),
            _ => {
                self.pos += 1;
                self.err(
                    "E0002",
                    start,
                    self.pos,
                    format!("unexpected character `{}`", c0 as char),
                );
                return self.tok(TokenKind::Error, start);
            }
        };
        self.pos += len;
        self.tok(kind, start)
    }

    fn lex_number(&mut self) -> Option<Token> {
        let start = self.pos;
        let c1 = self.peek_byte(1);
        if self.bytes[start] == b'0' && matches!(c1, b'x' | b'b' | b'o') {
            let radix = match c1 {
                b'x' => 16,
                b'b' => 2,
                _ => 8,
            };
            self.pos += 2;
            let digits_start = self.pos;
            while self.pos < self.end && is_ident_continue(self.bytes[self.pos]) {
                self.pos += 1;
            }
            let digits: String = self.src[digits_start..self.pos]
                .chars()
                .filter(|&c| c != '_')
                .collect();
            if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
                self.err(
                    "E0003",
                    start,
                    self.pos,
                    "this number has no digits or has a digit that does not fit its base",
                );
                return self.tok(TokenKind::Int(0), start);
            }
            return match u64::from_str_radix(&digits, radix) {
                Ok(v) => self.tok(TokenKind::Int(v), start),
                Err(_) => {
                    self.err(
                        "E0003",
                        start,
                        self.pos,
                        "this integer does not fit in 64 bits",
                    );
                    self.tok(TokenKind::Int(0), start)
                }
            };
        }
        let scan_digits = |l: &mut Lexer| {
            while l.pos < l.end && (l.bytes[l.pos].is_ascii_digit() || l.bytes[l.pos] == b'_') {
                l.pos += 1;
            }
        };
        scan_digits(self);
        let mut is_float = false;
        // A `.` is a decimal point only when a digit follows it, so `500.ms` is a member access.
        if self.peek_byte(0) == b'.' && self.peek_byte(1).is_ascii_digit() {
            self.pos += 1;
            scan_digits(self);
            is_float = true;
        }
        if matches!(self.peek_byte(0), b'e' | b'E') {
            let n1 = self.peek_byte(1);
            let ok = n1.is_ascii_digit()
                || (matches!(n1, b'+' | b'-') && self.peek_byte(2).is_ascii_digit());
            if ok {
                self.pos += 2;
                scan_digits(self);
                is_float = true;
            }
        }
        let text = &self.src[start..self.pos];
        if is_float {
            return self.tok(TokenKind::Float(text.replace('_', "")), start);
        }
        match text.replace('_', "").parse::<u64>() {
            Ok(v) => self.tok(TokenKind::Int(v), start),
            Err(_) => {
                self.err(
                    "E0003",
                    start,
                    self.pos,
                    "this integer does not fit in 64 bits",
                );
                self.tok(TokenKind::Int(0), start)
            }
        }
    }

    /// Decodes one escape; `self.pos` is at the character after the backslash.
    fn lex_escape(&mut self) -> char {
        let start = self.pos - 1;
        let c = self.peek_byte(0);
        self.pos += 1;
        match c {
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'0' => '\0',
            b'\\' => '\\',
            b'"' => '"',
            b'\'' => '\'',
            b'{' => '{',
            b'}' => '}',
            b'x' => {
                let h = &self.src[self.pos.min(self.end)..(self.pos + 2).min(self.end)];
                match u8::from_str_radix(h, 16) {
                    Ok(v) if h.len() == 2 && v < 0x80 => {
                        self.pos += 2;
                        v as char
                    }
                    _ => {
                        self.err(
                            "E0004",
                            start,
                            self.pos,
                            "`\\x` needs two hex digits no greater than 7F",
                        );
                        '?'
                    }
                }
            }
            b'u' if self.peek_byte(0) == b'{' => {
                let close = self.src[self.pos..self.end].find('}');
                let Some(close) = close else {
                    self.err("E0004", start, self.pos, "`\\u{` is never closed");
                    return '?';
                };
                let hex = &self.src[self.pos + 1..self.pos + close];
                self.pos += close + 1;
                match u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
                    Some(ch) => ch,
                    None => {
                        self.err(
                            "E0004",
                            start,
                            self.pos,
                            "this is not a valid Unicode code point",
                        );
                        '?'
                    }
                }
            }
            _ => {
                // Step over a whole UTF-8 character so the next slice stays valid.
                while self.pos < self.end && !self.src.is_char_boundary(self.pos) {
                    self.pos += 1;
                }
                self.err("E0004", start, self.pos, "unknown escape sequence");
                '?'
            }
        }
    }

    fn lex_char(&mut self) -> Option<Token> {
        let start = self.pos;
        self.pos += 1;
        let value = match self.peek_byte(0) {
            b'\\' => {
                self.pos += 1;
                self.lex_escape()
            }
            b'\'' | b'\n' | 0 => {
                self.err(
                    "E0004",
                    start,
                    self.pos,
                    "this character literal is empty or unterminated",
                );
                return self.tok(TokenKind::Char(0), start);
            }
            _ => {
                let ch = self.src[self.pos..].chars().next().unwrap_or('?');
                self.pos += ch.len_utf8();
                ch
            }
        };
        if self.peek_byte(0) == b'\'' {
            self.pos += 1;
        } else {
            self.err(
                "E0004",
                start,
                self.pos,
                "this character literal is never closed",
            );
        }
        self.tok(TokenKind::Char(value as u32), start)
    }

    fn lex_string(&mut self, start: usize, c: bool) -> Option<Token> {
        if c {
            self.pos += 1; // the `c` prefix
        }
        if !c && self.peek_byte(1) == b'"' && self.peek_byte(2) == b'"' {
            return self.lex_raw_string(start);
        }
        self.pos += 1; // opening quote
        let mut parts: Vec<StrPartTok> = Vec::new();
        let mut cur = String::new();
        loop {
            if self.pos >= self.end || self.bytes[self.pos] == b'\n' {
                self.err("E0001", start, start + 1, "this string is never closed");
                break;
            }
            match self.bytes[self.pos] {
                b'"' => {
                    self.pos += 1;
                    break;
                }
                b'\\' => {
                    self.pos += 1;
                    let ch = self.lex_escape();
                    cur.push(ch);
                }
                b'{' if self.peek_byte(1) == b'{' => {
                    cur.push('{');
                    self.pos += 2;
                }
                b'}' if self.peek_byte(1) == b'}' => {
                    cur.push('}');
                    self.pos += 2;
                }
                b'}' => {
                    self.err(
                        "E0004",
                        self.pos,
                        self.pos + 1,
                        "a lone `}` in a string; write `}}` for a brace",
                    );
                    cur.push('}');
                    self.pos += 1;
                }
                b'{' => {
                    if !cur.is_empty() {
                        parts.push(StrPartTok::Lit(std::mem::take(&mut cur)));
                    }
                    match self.scan_interp() {
                        Some(p) => parts.push(p),
                        None => break,
                    }
                }
                _ => {
                    let ch = self.src[self.pos..].chars().next().unwrap_or('?');
                    cur.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
        if !cur.is_empty() || parts.is_empty() {
            parts.push(StrPartTok::Lit(cur));
        }
        self.tok(TokenKind::Str { parts, c }, start)
    }

    /// Scans `{expr:spec}` with `self.pos` at the `{`. Returns `None` if it is never closed.
    fn scan_interp(&mut self) -> Option<StrPartTok> {
        let open = self.pos;
        let expr_start = open + 1;
        let mut i = expr_start;
        let mut depth = 0usize;
        let mut expr_end = None;
        while i < self.end {
            match self.bytes[i] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                b'}' => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                b'"' => {
                    i += 1;
                    while i < self.end && self.bytes[i] != b'"' {
                        if self.bytes[i] == b'\\' {
                            i += 1;
                        }
                        i += 1;
                    }
                }
                b'\'' => {
                    // A character literal such as '}' must not close the interpolation.
                    let mut j = i + 1;
                    if self.bytes.get(j) == Some(&b'\\') {
                        j += 1;
                    }
                    j += 1;
                    while j < self.end
                        && j < i + 12
                        && self.bytes[j] != b'\''
                        && !self.bytes[j].is_ascii_whitespace()
                    {
                        j += 1;
                    }
                    if self.bytes.get(j) == Some(&b'\'') {
                        i = j;
                    }
                }
                b':' if depth == 0 && expr_end.is_none() && self.bytes[i - 1] != b'?' => {
                    // The first top-level `:` starts the format spec, which runs to the closing `}`.
                    expr_end = Some(i);
                    while i < self.end && self.bytes[i] != b'}' {
                        i += 1;
                    }
                    break;
                }
                b'\n' => break,
                _ => {}
            }
            i += 1;
        }
        if i >= self.end || self.bytes[i] != b'}' {
            self.err(
                "E0001",
                open,
                open + 1,
                "this `{` in a string is never closed; write `{{` for a literal brace",
            );
            self.pos = i.min(self.end);
            return None;
        }
        let (e_end, spec) = match expr_end {
            Some(e) => (e, Some(self.src[e + 1..i].to_string())),
            None => (i, None),
        };
        if self.src[expr_start..e_end].trim().is_empty() {
            self.err(
                "E0005",
                open,
                i + 1,
                "there is no expression between these braces; write `{{` for a literal brace",
            );
        }
        self.pos = i + 1;
        Some(StrPartTok::Interp {
            expr: (expr_start as u32, e_end as u32),
            spec,
        })
    }

    fn lex_raw_string(&mut self, start: usize) -> Option<Token> {
        let body = self.pos + 3;
        let Some(close) = self.src[body..self.end].find("\"\"\"") else {
            self.err("E0001", start, start + 3, "this raw string is never closed");
            self.pos = self.end;
            return self.tok(TokenKind::RawStr(String::new()), start);
        };
        let mut text = &self.src[body..body + close];
        self.pos = body + close + 3;
        // A newline right after the opening quotes is not part of the string.
        if let Some(nl) = text.find('\n')
            && text[..nl].trim().is_empty()
        {
            text = &text[nl + 1..];
        }
        let mut lines: Vec<&str> = text
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        // A closing quote alone on its line leaves a whitespace-only last line.
        if lines.len() > 1 && lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let indent = lines
            .iter()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.len() - l.trim_start_matches([' ', '\t']).len())
            .min()
            .unwrap_or(0);
        let out: Vec<&str> = lines
            .iter()
            .map(|l| {
                if l.len() >= indent {
                    &l[indent..]
                } else {
                    l.trim_start()
                }
            })
            .collect();
        self.tok(TokenKind::RawStr(out.join("\n")), start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TokenKind::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        let l = lex(src);
        assert!(l.diags.is_empty(), "{:?}", l.diags);
        l.tokens.into_iter().map(|t| t.kind).collect()
    }

    fn id(s: &str) -> TokenKind {
        Ident(s.into())
    }

    #[test]
    fn unit_literals_are_member_access() {
        assert_eq!(kinds("500.ms"), vec![Int(500), Dot, id("ms"), Eof]);
        assert_eq!(kinds("3.3.V")[..3], [Float("3.3".into()), Dot, id("V")]);
    }

    #[test]
    fn ranges_are_not_floats() {
        assert_eq!(kinds("0..<n")[..3], [Int(0), DotDotLt, id("n")]);
        assert_eq!(kinds("1..5")[..3], [Int(1), DotDot, Int(5)]);
    }

    #[test]
    fn newline_inserts_semicolon_only_after_statement_enders() {
        assert_eq!(kinds("a\nb"), vec![id("a"), AutoSemi, id("b"), Eof]);
        assert_eq!(kinds("a +\nb"), vec![id("a"), Plus, id("b"), Eof]);
        assert_eq!(
            kinds("f(a,\nb)"),
            vec![id("f"), LParen, id("a"), Comma, id("b"), RParen, Eof]
        );
    }

    #[test]
    fn newlines_ignored_inside_parens() {
        assert_eq!(
            kinds("f(a\nb)")[..5],
            [id("f"), LParen, id("a"), id("b"), RParen]
        );
    }

    #[test]
    fn continuation_tokens_join_lines() {
        let k = kinds("a\n.b()\n?: c");
        assert!(!k.contains(&AutoSemi));
        let k = kinds("if x { a }\nelse { b }");
        assert!(!k.contains(&AutoSemi));
    }

    #[test]
    fn when_arms_may_start_with_dot_or_else() {
        let k = kinds("when x {\n .A -> 1\n .B -> 2\n else -> 3\n}");
        assert_eq!(k.iter().filter(|t| **t == AutoSemi).count(), 3);
    }

    #[test]
    fn fixed_point_type_names_are_identifiers() {
        assert_eq!(kinds("q16.16")[..2], [id("q16.16"), Eof]);
        assert_eq!(kinds("uq8.8")[..2], [id("uq8.8"), Eof]);
        assert_eq!(kinds("q15")[..2], [id("q15"), Eof]);
        assert_eq!(kinds("x.q16")[..3], [id("x"), Dot, id("q16")]);
    }

    #[test]
    fn numbers() {
        assert_eq!(kinds("0xFF_FF")[0], Int(0xFFFF));
        assert_eq!(kinds("0b1010")[0], Int(10));
        assert_eq!(kinds("1_000")[0], Int(1000));
        assert_eq!(kinds("1e3")[0], Float("1e3".into()));
        assert_eq!(kinds("2.5e-3")[0], Float("2.5e-3".into()));
    }

    #[test]
    fn integer_overflow_is_an_error() {
        let l = lex("99999999999999999999");
        assert_eq!(l.diags.len(), 1);
    }

    #[test]
    fn strings_with_interpolation() {
        let l = lex(r#""temp {t:.2}, {{x}} {lock presses}""#);
        assert!(l.diags.is_empty());
        match &l.tokens[0].kind {
            Str { parts, c } => {
                assert!(!c);
                assert_eq!(parts.len(), 4);
                assert!(matches!(&parts[1], StrPartTok::Interp { spec: Some(s), .. } if s == ".2"));
                assert_eq!(parts[2], StrPartTok::Lit(", {x} ".into()));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn fallback_operator_in_interpolation_is_not_a_format_spec() {
        let l = lex(r#""{a ?: 0}""#);
        assert!(l.diags.is_empty());
        assert!(
            matches!(&l.tokens[0].kind, Str { parts, .. } if matches!(&parts[0], StrPartTok::Interp { spec: None, .. }))
        );
    }

    #[test]
    fn c_strings_and_chars() {
        assert!(matches!(&kinds(r#"c"hi""#)[0], Str { c: true, .. }));
        assert_eq!(kinds(r"'a'")[0], Char(97));
        assert_eq!(kinds(r"'\n'")[0], Char(10));
        assert_eq!(kinds(r"'\u{1F600}'")[0], Char(0x1F600));
    }

    #[test]
    fn raw_strings_strip_indent() {
        let k = kinds("\"\"\"\n    a\n      b\n    \"\"\"");
        assert_eq!(k[0], RawStr("a\n  b".into()));
    }

    #[test]
    fn nested_block_comments() {
        assert_eq!(kinds("a /* x /* y */ z */ b")[..2], [id("a"), id("b")]);
    }

    #[test]
    fn saturating_and_shift_operators() {
        assert_eq!(
            kinds("a +| b -|= c")[..5],
            [id("a"), PlusPipe, id("b"), MinusPipeEq, id("c")]
        );
        assert_eq!(kinds("a >>= 1")[1], ShrEq);
    }

    #[test]
    fn unterminated_things_report_errors() {
        assert!(!lex("\"abc").diags.is_empty());
        assert!(!lex("/* abc").diags.is_empty());
        assert!(!lex("'a").diags.is_empty());
        assert!(!lex("\u{3bb}").diags.is_empty());
    }
}
