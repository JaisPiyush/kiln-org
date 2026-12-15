//! Embeds `docs/errors/*.md` so `kiln explain E0xxx` works without the source tree.

use std::fmt::Write;

fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/errors");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|n| n.starts_with('E') && n.ends_with(".md"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut src = String::from("pub const PAGES: &[(&str, &str)] = &[\n");
    for n in &names {
        let code = n.trim_end_matches(".md");
        let path = dir.join(n);
        let _ = writeln!(
            src,
            "    (\"{code}\", include_str!(r\"{}\")),",
            path.display()
        );
    }
    src.push_str("];\n");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default())
        .join("error_pages.rs");
    let _ = std::fs::write(out, src);
}
