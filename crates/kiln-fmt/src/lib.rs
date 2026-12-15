//! `kiln fmt`: one canonical format, no options (ADR 0014).
//!
//! The formatter keeps the author's line breaks, because in Kiln a newline can end a statement
//! and moving one could change a program. Everything else is decided here: indentation, the
//! space between tokens, blank lines and where trailing comments line up.
//!
//! Two promises are enforced on every run, not just in tests: a file that does not parse is
//! refused, and the output must lex to exactly the tokens of the input (comments and spacing
//! aside). If that ever fails the result is an internal error and nothing is returned.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use kiln_diag::Diagnostic;
use kiln_syntax::lexer::lex;
use kiln_syntax::token::{Kw, Token, TokenKind as K};

/// Why a file was not formatted.
#[derive(Debug)]
pub enum FmtError {
    /// The file has syntax errors; the formatter does not guess.
    Syntax(Vec<Diagnostic>),
    /// A bug in the formatter: the output would not mean the same program.
    Internal(String),
}

const INDENT: usize = 4;

/// Formats Kiln source text. Formatting the result again gives the same text.
pub fn format(src: &str) -> Result<String, FmtError> {
    let parsed = kiln_syntax::parse(src);
    if !parsed.diags.is_empty() {
        return Err(FmtError::Syntax(parsed.diags));
    }
    let lexed = lex(src);
    let out = layout(src, &lexed.tokens);
    let before = fingerprint(src, &lexed.tokens);
    let after = fingerprint(&out, &lex(&out).tokens);
    if before != after {
        let at = before
            .iter()
            .zip(&after)
            .position(|(a, b)| a != b)
            .unwrap_or(before.len().min(after.len()));
        return Err(FmtError::Internal(format!(
            "the formatted text would not mean the same program (token {at}: `{}` became `{}`); this is a bug in kiln fmt",
            before.get(at).map_or("end", String::as_str),
            after.get(at).map_or("end", String::as_str),
        )));
    }
    Ok(out)
}

/// Each token as a string that does not depend on where it sits in the file.
fn fingerprint(src: &str, tokens: &[Token]) -> Vec<String> {
    use kiln_syntax::token::StrPartTok;
    // A statement end right before the end of the file means nothing, and adding a final
    // newline to a file that lacks one makes the lexer insert it.
    let mut end = tokens.len();
    while end > 0 && matches!(tokens[end - 1].kind, K::Eof | K::AutoSemi) {
        end -= 1;
    }
    tokens[..end]
        .iter()
        .map(|t| match &t.kind {
            K::Str { parts, c } => {
                let mut s = format!("str(c={c}):");
                for p in parts {
                    match p {
                        StrPartTok::Lit(l) => s.push_str(&format!("L{l:?}")),
                        StrPartTok::Interp { expr, spec } => {
                            let text = src.get(expr.0 as usize..expr.1 as usize).unwrap_or("");
                            // Spacing inside an interpolation is the author's.
                            let squeezed: String = text.split_whitespace().collect();
                            s.push_str(&format!("I{squeezed}:{spec:?}"));
                        }
                    }
                }
                s
            }
            other => format!("{other:?}"),
        })
        .collect()
}

// ------------------------------------------------------------------ the layout

struct Tok<'a> {
    kind: &'a K,
    text: &'a str,
    start: usize,
    end: usize,
    /// The lexer put a statement end between the previous token and this one.
    auto_before: bool,
}

enum Ev {
    Nl,
    Comment(String),
}

/// Splits the text between two tokens into newlines and comments.
fn scan_gap(gap: &str) -> Vec<Ev> {
    let b = gap.as_bytes();
    let mut ev = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\n' => {
                ev.push(Ev::Nl);
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                let end = gap[i..].find('\n').map_or(b.len(), |n| i + n);
                ev.push(Ev::Comment(gap[i..end].trim_end().to_string()));
                i = end;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let mut depth = 0;
                let mut j = i;
                while j < b.len() {
                    if b[j] == b'/' && b.get(j + 1) == Some(&b'*') {
                        depth += 1;
                        j += 2;
                    } else if b[j] == b'*' && b.get(j + 1) == Some(&b'/') {
                        depth -= 1;
                        j += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        j += 1;
                    }
                }
                ev.push(Ev::Comment(gap[i..j].to_string()));
                i = j;
            }
            _ => i += 1,
        }
    }
    ev
}

enum Item {
    Code {
        indent: usize,
        text: String,
        trailing: Option<String>,
        closer_first: bool,
    },
    Comment {
        text: String,
    },
    Blank,
}

struct Open {
    kind: K,
    line: usize,
    /// The `{` of `import a.b.{X, Y}`.
    import_set: bool,
}

fn is_closer(k: &K) -> bool {
    matches!(k, K::RParen | K::RBrace | K::RBracket)
}

/// A token after which a `-`, `&`, `!` and the like is a binary operator.
fn ends_operand(k: &K) -> bool {
    matches!(
        k,
        K::Ident(_)
            | K::Int(_)
            | K::Float(_)
            | K::Str { .. }
            | K::RawStr(_)
            | K::Char(_)
            | K::RParen
            | K::RBracket
            | K::Kw(Kw::True | Kw::False | Kw::Null | Kw::SelfValue | Kw::Error)
    )
}

fn is_binary_op(k: &K) -> bool {
    matches!(
        k,
        K::Plus
            | K::Minus
            | K::Star
            | K::Slash
            | K::Percent
            | K::PlusPipe
            | K::MinusPipe
            | K::StarPipe
            | K::Shl
            | K::Shr
            | K::Pipe
            | K::Caret
            | K::Amp
            | K::EqEq
            | K::NotEq
            | K::LtEq
            | K::GtEq
            | K::AndAnd
            | K::OrOr
            | K::Eq
            | K::PlusEq
            | K::MinusEq
            | K::StarEq
            | K::SlashEq
            | K::PercentEq
            | K::AmpEq
            | K::PipeEq
            | K::CaretEq
            | K::ShlEq
            | K::ShrEq
            | K::PlusPipeEq
            | K::MinusPipeEq
            | K::Arrow
            | K::QuestionColon
            | K::Kw(Kw::As)
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sp {
    Yes,
    No,
    /// Unsure: keep the author's choice of space or no space.
    Keep,
}

/// The space between two neighbouring tokens on one line. `a_unary` says that `a` is a prefix
/// operator (`-x`, `&x`, `!x`).
fn spacing(a: &K, a_unary: bool, b: &K, b_unary: bool, in_set: bool, decl_head: bool) -> Sp {
    use K::*;
    // `import a.b.{X, Y}`: the spec writes import sets without padding.
    if in_set && (matches!(a, LBrace) || matches!(b, RBrace)) {
        return Sp::No;
    }
    // Labels (`outer@ loop`, `break@outer`) and `?:` are written both ways; keep the author's.
    if matches!(a, At | QuestionColon) || matches!(b, At | QuestionColon) {
        return Sp::Keep;
    }
    // `struct S : I` and `x: u8`: a conformance colon keeps its space, a field colon has none.
    if matches!(b, Colon) && decl_head {
        return Sp::Keep;
    }
    // After a prefix operator, a bracket, `@` or `.`: never a space.
    if a_unary || matches!(a, LParen | LBracket | Dot | QuestionDot | Tilde) {
        return Sp::No;
    }
    // Before a closer, a comma, a `;`, a `:` or a postfix `?`: never a space.
    if matches!(b, RParen | RBracket | Comma | Semi | Colon | Question) {
        return Sp::No;
    }
    if matches!(b, Dot | QuestionDot) {
        return if ends_operand(a) || matches!(a, RBrace | Gt) {
            Sp::No
        } else {
            Sp::Yes
        };
    }
    if matches!(a, Comma | Semi | Colon) {
        return Sp::Yes;
    }
    // Braces.
    if matches!(a, LBrace) {
        return if matches!(b, RBrace) { Sp::No } else { Sp::Yes };
    }
    if matches!(b, RBrace) {
        return Sp::Yes;
    }
    if matches!(b, LBrace) {
        return if matches!(a, Dot | LParen | LBracket) {
            Sp::No
        } else {
            Sp::Yes
        };
    }
    // Calls and indexing bind to what they follow; after a keyword or operator there is a space.
    if matches!(b, LParen) {
        return match a {
            Ident(_) | RParen | RBracket | K::Kw(kiln_syntax::token::Kw::SelfValue) => Sp::No,
            // `fun(x)` and `loop(max: 8)` are written without a space.
            K::Kw(kiln_syntax::token::Kw::Fun | kiln_syntax::token::Kw::Loop) => Sp::No,
            Gt => Sp::Keep,
            _ => Sp::Yes,
        };
    }
    if matches!(b, LBracket) {
        return match a {
            Ident(_)
            | RParen
            | RBracket
            | K::Kw(kiln_syntax::token::Kw::SelfValue)
            | Str { .. } => Sp::No,
            Gt => Sp::Keep,
            _ => Sp::Yes,
        };
    }
    // Ambiguous: generics or comparison, ranges, and `E!T` against `!x`.
    if matches!(a, Lt | Gt | Shl | Shr | DotDot | DotDotLt | Bang)
        || matches!(b, Lt | Gt | Shl | Shr | DotDot | DotDotLt | Bang)
    {
        return Sp::Keep;
    }
    if b_unary {
        return Sp::Yes;
    }
    Sp::Yes
}

fn layout(src: &str, tokens: &[Token]) -> String {
    // Real tokens only; the lexer's inserted `;` is remembered as a flag on the next token.
    let mut toks: Vec<Tok> = Vec::new();
    let mut auto = false;
    for t in tokens {
        match t.kind {
            K::AutoSemi => auto = true,
            K::Eof => {}
            _ => {
                toks.push(Tok {
                    kind: &t.kind,
                    text: &src[t.span.start as usize..t.span.end as usize],
                    start: t.span.start as usize,
                    end: t.span.end as usize,
                    auto_before: auto,
                });
                auto = false;
            }
        }
    }

    let mut items: Vec<Item> = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let mut line_id = 0usize;
    // The line being built, and the kinds needed to space the next token.
    let mut cur: Option<(usize, String, Option<String>, bool)> = None; // indent, text, trailing, closer_first
    let mut prev: Option<usize> = None; // index of the previous real token
    let mut prev_unary = false;

    let flush = |cur: &mut Option<(usize, String, Option<String>, bool)>, items: &mut Vec<Item>| {
        if let Some((indent, text, trailing, closer_first)) = cur.take() {
            items.push(Item::Code {
                indent,
                text,
                trailing,
                closer_first,
            });
        }
    };

    let tail = tokens.last().map_or(src.len(), |t| t.span.start as usize);
    for i in 0..=toks.len() {
        let gap_start = prev.map_or(0, |p| toks[p].end);
        let gap_end = toks.get(i).map_or(tail.max(gap_start), |t| t.start);
        let events = scan_gap(&src[gap_start..gap_end.max(gap_start)]);

        let mut newline_seen = false;
        let mut nl_count = 0usize;
        let mut inline: Vec<String> = Vec::new();
        // `/* note */ code` at the start of a line stays on that line.
        let mut lead: Vec<String> = Vec::new();
        for (k, ev) in events.iter().enumerate() {
            match ev {
                Ev::Nl => {
                    nl_count += 1;
                    newline_seen = true;
                }
                Ev::Comment(c) => {
                    let same_line = !newline_seen && prev.is_some() && cur.is_some();
                    let more_code_follows = events.get(k + 1).is_none() && i < toks.len();
                    let one_line_block = c.starts_with("/*") && !c.contains('\n');
                    if same_line && one_line_block && more_code_follows {
                        inline.push(c.clone());
                    } else if !same_line && one_line_block && more_code_follows {
                        lead.push(c.clone());
                    } else if same_line {
                        if let Some((_, _, tr, _)) = cur.as_mut() {
                            match tr {
                                Some(t) => {
                                    t.push(' ');
                                    t.push_str(c);
                                }
                                None => *tr = Some(c.clone()),
                            }
                        }
                    } else {
                        flush(&mut cur, &mut items);
                        if nl_count >= 2
                            && !items.is_empty()
                            && !matches!(items.last(), Some(Item::Blank))
                        {
                            items.push(Item::Blank);
                        }
                        items.push(Item::Comment { text: c.clone() });
                        nl_count = 0;
                    }
                }
            }
        }
        let Some(b) = toks.get(i) else { break };
        let new_line = newline_seen || prev.is_none();
        let closer = is_closer(b.kind);
        if new_line {
            flush(&mut cur, &mut items);
            if nl_count >= 2 && !items.is_empty() && !matches!(items.last(), Some(Item::Blank)) {
                items.push(Item::Blank);
            }
            line_id += 1;
            if closer {
                stack.pop();
            }
            // Indent: one level for every earlier line that opened something still open.
            let mut level = 0;
            let mut last = None;
            for o in &stack {
                if last != Some(o.line) {
                    level += 1;
                    last = Some(o.line);
                }
            }
            // A statement that continues on this line is indented one more, unless a bracket
            // already indents it.
            if let Some(p) = prev {
                let a = toks[p].kind;
                let in_brace = stack.last().is_none_or(|o| matches!(o.kind, K::LBrace));
                let after_closing_brace_else =
                    matches!(a, K::RBrace) && matches!(b.kind, K::Kw(Kw::Else | Kw::Catch));
                if !b.auto_before
                    && in_brace
                    && !closer
                    && !matches!(a, K::LBrace | K::Semi | K::Comma | K::RBrace)
                    && !after_closing_brace_else
                {
                    level += 1;
                }
                if !b.auto_before
                    && in_brace
                    && matches!(a, K::RBrace)
                    && !after_closing_brace_else
                    && !closer
                    && matches!(b.kind, K::Dot | K::QuestionDot | K::QuestionColon)
                {
                    level += 1;
                }
            }
            let mut text = String::new();
            for c in &lead {
                text.push_str(c);
                text.push(' ');
            }
            text.push_str(b.text);
            cur = Some((level, text, None, closer));
            if !closer {
                // nothing to pop
            }
        } else if let Some((_, text, _, _)) = cur.as_mut() {
            let a_idx = prev.unwrap_or(0);
            let a = toks[a_idx].kind;
            let b_unary = matches!(b.kind, K::Minus | K::Amp | K::Bang | K::Star | K::Plus)
                && !(ends_operand(a));
            // At a closer the innermost open bracket is still the one it closes.
            let in_set = stack.last().is_some_and(|o| o.import_set);
            let decl_head = [
                "struct ",
                "extension ",
                "interface ",
                "union ",
                "private struct ",
                "private extension ",
                "private interface ",
            ]
            .iter()
            .any(|k| text.starts_with(k));
            let mut sp = spacing(a, prev_unary, b.kind, b_unary, in_set, decl_head);
            if sp == Sp::Keep {
                sp = if src[toks[a_idx].end..b.start].trim().is_empty()
                    && !src[toks[a_idx].end..b.start].is_empty()
                {
                    Sp::Yes
                } else {
                    Sp::No
                };
            }
            for c in &inline {
                text.push(' ');
                text.push_str(c);
            }
            if !inline.is_empty() || sp == Sp::Yes {
                text.push(' ');
            }
            if closer {
                stack.pop();
            }
            text.push_str(b.text);
        }
        // Track what this token opens.
        if matches!(b.kind, K::LParen | K::LBrace | K::LBracket) {
            let import_set = matches!(b.kind, K::LBrace)
                && prev.is_some_and(|p| matches!(toks[p].kind, K::Dot))
                && cur.as_ref().is_some_and(|c| c.1.starts_with("import "));
            stack.push(Open {
                kind: b.kind.clone(),
                line: line_id,
                import_set,
            });
        }
        prev_unary = matches!(
            b.kind,
            K::Minus | K::Amp | K::Bang | K::Star | K::Plus | K::Tilde
        ) && !prev.is_some_and(|p| ends_operand(toks[p].kind))
            && !(matches!(b.kind, K::Bang) && prev.is_none());
        let _ = is_binary_op;
        prev = Some(i);
    }
    flush(&mut cur, &mut items);
    render(items)
}

/// Joins lines: removes stray blank lines, aligns trailing comments, resolves comment indents.
fn render(mut items: Vec<Item>) -> String {
    // No blank line at the start or end, right after `{`, or right before a closer.
    let mut i = 0;
    while i < items.len() {
        let drop = matches!(items[i], Item::Blank)
            && (i == 0
                || i + 1 == items.len()
                || matches!(&items[i - 1], Item::Code { text, .. } if text.ends_with('{'))
                || matches!(
                    items.get(i + 1),
                    Some(Item::Code {
                        closer_first: true,
                        ..
                    })
                ));
        if drop {
            items.remove(i);
        } else {
            i += 1;
        }
    }
    while matches!(items.last(), Some(Item::Blank)) {
        items.pop();
    }

    // Indent of each own-line comment: that of the code after it, one deeper before a closer.
    let mut comment_indent = vec![0usize; items.len()];
    let mut next: Option<usize> = None;
    for i in (0..items.len()).rev() {
        match &items[i] {
            Item::Code {
                indent,
                closer_first,
                ..
            } => next = Some(if *closer_first { indent + 1 } else { *indent }),
            Item::Comment { .. } => comment_indent[i] = next.unwrap_or(0),
            Item::Blank => {}
        }
    }

    // Trailing comments of consecutive lines line up.
    let width = |indent: usize, text: &str| indent * INDENT + text.chars().count();
    let mut col = vec![0usize; items.len()];
    let mut i = 0;
    while i < items.len() {
        let has = |it: &Item| matches!(it, Item::Code { text, trailing: Some(_), .. } if !text.contains('\n'));
        if has(&items[i]) {
            let mut j = i;
            let mut max = 0;
            while j < items.len() && has(&items[j]) {
                if let Item::Code { indent, text, .. } = &items[j] {
                    max = max.max(width(*indent, text));
                }
                j += 1;
            }
            for c in col.iter_mut().take(j).skip(i) {
                *c = max + 2;
            }
            i = j;
        } else {
            i += 1;
        }
    }

    let mut out = String::new();
    for (i, it) in items.iter().enumerate() {
        match it {
            Item::Blank => out.push('\n'),
            Item::Comment { text } => {
                out.push_str(&" ".repeat(comment_indent[i] * INDENT));
                out.push_str(text);
                out.push('\n');
            }
            Item::Code {
                indent,
                text,
                trailing,
                ..
            } => {
                let mut line = format!("{}{}", " ".repeat(indent * INDENT), text);
                if let Some(t) = trailing {
                    let pad = if text.contains('\n') {
                        2
                    } else {
                        col[i].saturating_sub(width(*indent, text))
                    };
                    line.push_str(&" ".repeat(pad.max(2)));
                    line.push_str(t);
                }
                out.push_str(&line);
                out.push('\n');
            }
        }
    }
    out
}
