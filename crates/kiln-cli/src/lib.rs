//! The pieces of the `kiln` command that tests also use: running the compiler on a file, and
//! building and running the C it produces.

pub mod toolchain;

mod pages {
    include!(concat!(env!("OUT_DIR"), "/error_pages.rs"));
}

/// The documentation page for an error code such as `E0302`, if there is one.
pub fn explain(code: &str) -> Option<&'static str> {
    let code = code.to_ascii_uppercase();
    pages::PAGES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, text)| *text)
}

use kiln_diag::{Diagnostic, SourceFile, render};

/// Reads a file the way every command does: UTF-8, with `\r\n` turned into `\n`.
pub fn read_source(path: &str) -> Result<SourceFile, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    Ok(SourceFile::new(path, text.replace("\r\n", "\n")))
}

/// Everything from source text to C: parse, check, generate.
pub fn compile_to_c(file: &SourceFile, entry: bool) -> Result<String, Vec<Diagnostic>> {
    let parsed = kiln_syntax::parse(&file.text);
    if !parsed.diags.is_empty() {
        return Err(parsed.diags);
    }
    let checked = kiln_check::check(&parsed);
    if !checked.diags.is_empty() {
        return Err(checked.diags);
    }
    kiln_codegen_c::generate(file, &parsed, &checked, &kiln_codegen_c::Options { entry })
}

/// Renders diagnostics the way the command line prints them.
pub fn render_all(diags: &[Diagnostic], file: &SourceFile) -> String {
    let mut out = String::new();
    for d in diags {
        out.push_str(&render(d, file));
        out.push('\n');
    }
    out
}
