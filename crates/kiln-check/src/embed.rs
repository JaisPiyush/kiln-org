//! `embed("file")`: the bytes of a file, as an `Array<u8, N>` (ADR 0017). The checker does no
//! file I/O, so the caller reads the files and passes them in `Hardware::embeds`.

use crate::*;

/// The largest file `embed` accepts; it becomes a C initializer.
pub const MAX_EMBED: usize = 1 << 20;

impl Checker<'_> {
    /// `Some(type)` if this call is `embed(…)`.
    pub(crate) fn embed_call(&mut self, callee: ExprId, args: &[Arg], span: Span) -> Option<Ty> {
        let ast = self.ast;
        let ExprKind::Ident { name, .. } = &ast.expr(callee).kind else {
            return None;
        };
        if name != "embed" || self.funs.iter().any(|f| f.name == "embed") {
            return None;
        }
        let path = match args {
            [a] if a.name.is_none() && !a.borrow => match &ast.expr(a.value).kind {
                ExprKind::Str { parts, c: false } => parts
                    .iter()
                    .map(|p| match p {
                        StrPart::Lit(s) => Some(s.as_str()),
                        StrPart::Interp { .. } => None,
                    })
                    .collect::<Option<String>>(),
                ExprKind::RawStr(s) => Some(s.clone()),
                _ => None,
            },
            _ => None,
        };
        let Some(path) = path else {
            self.err_help(
                "E0390",
                span,
                "`embed` takes one plain string: the path of a file",
                "write `comptime embed(\"assets/font.bin\")`",
            );
            return Some(Ty::Err);
        };
        match self.embeds.get(&path) {
            Some(bytes) if bytes.len() <= MAX_EMBED => {
                Some(Ty::Array(Box::new(Ty::u8()), bytes.len() as u64))
            }
            Some(bytes) => {
                let msg = format!(
                    "`{path}` is {} bytes; `embed` takes at most {MAX_EMBED}",
                    bytes.len()
                );
                self.err("E0390", span, msg);
                Some(Ty::Err)
            }
            None => {
                let why = self
                    .embed_errors
                    .get(&path)
                    .cloned()
                    .unwrap_or_else(|| "it was not loaded".into());
                self.err_help(
                    "E0390",
                    span,
                    format!("cannot embed `{path}`: {why}"),
                    "the path is relative to the file that calls `embed`",
                );
                Some(Ty::Err)
            }
        }
    }
}
