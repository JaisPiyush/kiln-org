//! The pieces of the `kiln` command that tests also use: running the compiler on a file, and
//! building and running the C it produces.

pub mod boards;
pub mod bootsel;
pub mod host_test;
pub mod project;
pub mod rp2040;
pub mod serial;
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

/// Loads what a source file imports from outside Kiln: SVD files and C headers. A path is
/// relative to the importing file. Anything that cannot be read is left out, and the checker
/// reports it at the `import` (with libclang's reason for a header).
pub fn load_hardware(
    parsed: &kiln_syntax::Parsed,
    dir: &std::path::Path,
    cb: &toolchain::CBuild,
) -> kiln_check::Hardware {
    use kiln_syntax::ast::{ExprKind, ForeignDirective, ForeignLang, ImportKind};
    let dir = dir.to_path_buf();
    let mut hw = kiln_check::Hardware {
        board: cb.board.clone(),
        ..kiln_check::Hardware::default()
    };
    load_embeds(parsed, &dir, &mut hw);
    for imp in &parsed.file.imports {
        let ImportKind::Foreign {
            lang,
            file,
            alias,
            directives,
        } = &imp.kind
        else {
            continue;
        };
        match lang {
            ForeignLang::Svd => {
                // A file next to the program wins; otherwise a chip file that ships with `kiln`.
                let text = std::fs::read_to_string(dir.join(file))
                    .ok()
                    .or_else(|| builtin_svd(file).map(str::to_string));
                if let Some(text) = text
                    && let Ok(dev) = kiln_svd::parse(&text)
                {
                    hw.svd.insert(file.clone(), dev);
                }
            }
            ForeignLang::C => {
                let mut include_dirs = vec![dir.clone()];
                include_dirs.extend(cb.includes.iter().cloned());
                let mut opts = kiln_cimport::Options {
                    include_dirs,
                    defines: cb.defines.clone(),
                    ..kiln_cimport::Options::default()
                };
                for d in directives {
                    if let ForeignDirective::Define { name, value } = d {
                        let v = value.and_then(|e| match &parsed.ast.expr(e).kind {
                            ExprKind::Int(v) => Some(v.to_string()),
                            _ => None,
                        });
                        opts.defines.push((name.name.clone(), v));
                    }
                }
                if let Ok(t) = toolchain::find_tools()
                    && let Some(res) = toolchain::resource_dir(&t)
                {
                    opts.extra_args = vec!["-resource-dir".into(), res];
                }
                // Find the header the way the C compiler will: next to the program, then in the
                // include folders.
                let header = std::iter::once(&dir)
                    .chain(cb.includes.iter())
                    .map(|d| d.join(file))
                    .find(|p| p.is_file())
                    .unwrap_or_else(|| dir.join(file));
                match kiln_cimport::import(&header, &opts) {
                    Ok(m) => {
                        hw.c.insert(alias.name.clone(), m);
                    }
                    Err(e) => {
                        hw.c_errors.insert(alias.name.clone(), e);
                    }
                }
            }
            ForeignLang::Cpp => {}
        }
    }
    hw
}

/// The SVD files that ship inside `kiln`, so a new project needs no copy of them.
pub fn builtin_svd(name: &str) -> Option<&'static str> {
    match name {
        "RP2040.svd" => Some(include_str!("../../../chips/rp2040/RP2040.svd")),
        _ => None,
    }
}

/// Reads every file named by `embed("…")`, relative to the program.
fn load_embeds(parsed: &kiln_syntax::Parsed, dir: &std::path::Path, hw: &mut kiln_check::Hardware) {
    use kiln_syntax::ast::{ExprKind, StrPart};
    for e in &parsed.ast.exprs {
        let ExprKind::Call { callee, args } = &e.kind else {
            continue;
        };
        if !matches!(&parsed.ast.expr(*callee).kind, ExprKind::Ident { name, .. } if name == "embed")
        {
            continue;
        }
        let Some(a) = args.first() else { continue };
        let path: Option<String> = match &parsed.ast.expr(a.value).kind {
            ExprKind::Str { parts, .. } => parts
                .iter()
                .map(|p| match p {
                    StrPart::Lit(s) => Some(s.as_str()),
                    StrPart::Interp { .. } => None,
                })
                .collect(),
            ExprKind::RawStr(s) => Some(s.clone()),
            _ => None,
        };
        let Some(path) = path else { continue };
        match std::fs::read(dir.join(&path)) {
            Ok(b) => {
                hw.embeds.insert(path, b);
            }
            Err(err) => {
                hw.embed_errors.insert(path, err.to_string());
            }
        }
    }
}

/// Everything from source text to C: parse, check, generate.
pub fn compile_to_c(file: &SourceFile, entry: bool) -> Result<String, Vec<Diagnostic>> {
    let base = std::path::Path::new(&file.name)
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    compile_to_c_in(file, &base, &toolchain::CBuild::default(), entry)
}

/// Like [`compile_to_c`], with the folder that imports are relative to and the project's C settings.
pub fn compile_to_c_in(
    file: &SourceFile,
    base: &std::path::Path,
    cb: &toolchain::CBuild,
    entry: bool,
) -> Result<String, Vec<Diagnostic>> {
    compile_with(file, base, cb, entry, false)
}

/// C for the host test runner: the `@test` functions, registers modelled in memory.
pub fn compile_tests_in(
    file: &SourceFile,
    base: &std::path::Path,
    cb: &toolchain::CBuild,
) -> Result<String, Vec<Diagnostic>> {
    compile_with(file, base, cb, true, true)
}

fn compile_with(
    file: &SourceFile,
    base: &std::path::Path,
    cb: &toolchain::CBuild,
    entry: bool,
    test: bool,
) -> Result<String, Vec<Diagnostic>> {
    compile_full(file, base, cb, entry, test, false).map(|(c, _)| c)
}

/// Like [`compile_to_c`], also returning the prototypes of the `@export` functions.
pub fn compile_exports(
    file: &SourceFile,
    base: &std::path::Path,
    cb: &toolchain::CBuild,
) -> Result<(String, Vec<String>), Vec<Diagnostic>> {
    compile_full(file, base, cb, true, false, false)
}

/// C for the emulator: the `@test` functions run in order on a real register map (`--sim`).
pub fn compile_sim_tests_in(
    file: &SourceFile,
    base: &std::path::Path,
    cb: &toolchain::CBuild,
) -> Result<String, Vec<Diagnostic>> {
    compile_full(file, base, cb, true, true, true).map(|(c, _)| c)
}

/// The text of the C header for a program's `@export` functions.
pub fn export_header(name: &str, protos: &[String]) -> String {
    let guard: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    let mut h = format!(
        "/* Generated by kiln: the functions of {name}.kn that C may call. */\n#ifndef KILN_{guard}_H\n#define KILN_{guard}_H\n\n#include <stdbool.h>\n#include <stdint.h>\n\n"
    );
    for p in protos {
        h.push_str(&format!("{p};\n"));
    }
    h.push_str("\n#endif\n");
    h
}

fn compile_full(
    file: &SourceFile,
    base: &std::path::Path,
    cb: &toolchain::CBuild,
    entry: bool,
    test: bool,
    sim: bool,
) -> Result<(String, Vec<String>), Vec<Diagnostic>> {
    let parsed = kiln_syntax::parse(&file.text);
    if !parsed.diags.is_empty() {
        return Err(parsed.diags);
    }
    let checked = kiln_check::check_with(&parsed, &load_hardware(&parsed, base, cb));
    if !checked.diags.is_empty() {
        return Err(checked.diags);
    }
    let ct = kiln_comptime::evaluate(&parsed, &checked);
    if !ct.diags.is_empty() {
        return Err(ct.diags);
    }
    let opts = kiln_codegen_c::Options {
        entry,
        test,
        sim,
        comptime: ct.values,
    };
    kiln_codegen_c::generate_with_exports(file, &parsed, &checked, &opts)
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
