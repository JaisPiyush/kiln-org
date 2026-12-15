//! Projects: `kiln new`, finding `kiln.toml`, and building what it describes (ADR 0013).
//!
//! Everything a build writes goes under `target/kiln/debug/` in the project. Nothing in `src/`
//! or anywhere else is changed.

use crate::toolchain::{self, CBuild, Tools};
use crate::{compile_to_c_in, read_source, rp2040};
use kiln_diag::{Diagnostic, SourceFile};
use kiln_manifest::Manifest;
use std::path::{Path, PathBuf};

/// A project on disk.
pub struct Project {
    pub root: PathBuf,
    pub manifest: Manifest,
    /// The chip to build for: the manifest's own, or the selected board's.
    pub chip: String,
    /// The selected board, if the manifest names one.
    pub board: Option<crate::boards::Board>,
}

/// Why a command stopped; each maps to an exit code (developer guide, "Exit codes").
pub enum Failure {
    /// Bad usage or an invalid `kiln.toml`: exit 2.
    Usage(String),
    /// The user's program has errors: exit 1.
    Program(Vec<Diagnostic>, SourceFile),
    /// The program builds but does not fit its `[budget]`: exit 1.
    Budget(String),
    /// Something about the machine: a missing tool, no probe: exit 3.
    Env(String),
}

/// Finds `kiln.toml` in `start` or the nearest folder above it.
pub fn find(start: &Path) -> Result<Project, Failure> {
    let mut dir = Some(start);
    while let Some(d) = dir {
        let file = d.join("kiln.toml");
        if file.is_file() {
            let text = std::fs::read_to_string(&file)
                .map_err(|e| Failure::Env(format!("cannot read {}: {e}", file.display())))?;
            let manifest = kiln_manifest::parse(&text)
                .map_err(|e| Failure::Usage(format!("{}: {e}", file.display())))?;
            let board = match &manifest.target.board {
                Some(name) => Some(
                    crate::boards::load(name, Some(d))
                        .map_err(|e| Failure::Usage(format!("{}: {e}", file.display())))?,
                ),
                None => None,
            };
            let chip = match (&board, &manifest.target.chip) {
                (Some(b), _) => b.chip.clone(),
                (None, Some(c)) => c.clone(),
                (None, None) => String::new(),
            };
            return Ok(Project {
                root: d.to_path_buf(),
                manifest,
                chip,
                board,
            });
        }
        dir = d.parent();
    }
    Err(Failure::Usage(
        "no kiln.toml here or in any folder above; make a project with `kiln new <name>`".into(),
    ))
}

const GITIGNORE: &str = "target/\n";

/// `examples/blinky.kn` is the template, so the program that is tested for size and checksum is
/// the one a new project gets. Only the SVD path differs: a project uses the chip file that
/// ships with `kiln`.
const BLINKY_EXAMPLE: &str = include_str!("../../../examples/blinky.kn");

const HELLO: &str = "fun main() {\n    println(\"hello from kiln\")\n}\n";

/// The files of a new project: `(path, text)`.
pub fn scaffold(name: &str, board: &str) -> Result<Vec<(&'static str, String)>, String> {
    let (target, main) = match board {
        "rp2040" => (
            "board = \"rp2040-pico\"",
            BLINKY_EXAMPLE.replace("../chips/rp2040/RP2040.svd", "RP2040.svd"),
        ),
        "qemu" => ("chip = \"qemu-m0\"", HELLO.to_string()),
        other => {
            return Err(format!(
                "unknown board `{other}`; the boards are `rp2040` and `qemu`"
            ));
        }
    };
    let toml = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n\n[target]\n{target}\n"
    );
    // The same check `kiln build` applies, so a new project always loads.
    kiln_manifest::parse(&toml)?;
    Ok(vec![
        ("kiln.toml", toml),
        ("src/main.kn", main),
        (".gitignore", GITIGNORE.to_string()),
    ])
}

/// Creates the project folder `parent/name`. It must not exist yet.
pub fn create(parent: &Path, name: &str, board: &str) -> Result<PathBuf, String> {
    let files = scaffold(name, board)?;
    let root = parent.join(name);
    if root.exists() {
        return Err(format!(
            "{} already exists; choose another name",
            root.display()
        ));
    }
    for (rel, text) in files {
        let p = root.join(rel);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)
                .map_err(|e| format!("cannot create {}: {e}", d.display()))?;
        }
        std::fs::write(&p, text).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
    }
    Ok(root)
}

/// Project files as `/`-separated paths below the root, skipping `target/` and hidden folders.
fn list_files(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || (rel.is_empty() && name == "target") {
                continue;
            }
            let path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if e.path().is_dir() {
                walk(&e.path(), &path, out);
            } else {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, "", &mut out);
    out.sort();
    out
}

/// What `[c]` and the project layout add to the build.
pub fn c_build(p: &Project) -> Result<CBuild, Failure> {
    let files = list_files(&p.root);
    let mut sources = Vec::new();
    for pat in &p.manifest.c.sources {
        let hits = kiln_manifest::match_sources(pat, &files);
        if hits.is_empty() {
            return Err(Failure::Usage(format!(
                "kiln.toml: c.sources `{pat}` matches no files"
            )));
        }
        for h in hits {
            let path = p.root.join(&h);
            if !sources.contains(&path) {
                sources.push(path);
            }
        }
    }
    let mut includes = vec![p.root.join("src"), p.root.clone()];
    includes.extend(p.manifest.c.include.iter().map(|i| p.root.join(i)));
    Ok(CBuild {
        includes,
        sources,
        defines: p.manifest.c.define_list(),
        board: p.board.as_ref().map(|b| b.pins.clone()),
    })
}

/// What a project build produced.
pub struct Built {
    pub elf: PathBuf,
    pub uf2: Option<PathBuf>,
}

/// Where a project's build output goes.
pub fn out_dir(p: &Project) -> PathBuf {
    p.root.join("target").join("kiln").join("debug")
}

/// Compiles `src/main.kn` and the project's C files for the project's chip.
pub fn build(p: &Project, tools: &Tools) -> Result<Built, Failure> {
    let main = p.root.join("src").join("main.kn");
    if !main.is_file() {
        return Err(Failure::Usage(format!(
            "{} does not exist; a project's program starts in src/main.kn",
            main.display()
        )));
    }
    let shown = std::env::current_dir()
        .ok()
        .and_then(|cwd| main.strip_prefix(cwd).ok().map(Path::to_path_buf))
        .unwrap_or_else(|| main.clone());
    let text = read_source(&main.to_string_lossy())
        .map_err(Failure::Env)?
        .text;
    let shown = shown.to_string_lossy().into_owned();
    let file = SourceFile::new(shown.clone(), text.clone());
    let cb = c_build(p)?;
    let (c, exports) = crate::compile_exports(&file, &p.root.join("src"), &cb)
        .map_err(|d| Failure::Program(d, SourceFile::new(shown, text)))?;

    let out = out_dir(p);
    let work = out.join("build");
    let name = &p.manifest.package.name;
    let env = |e: String| Failure::Env(e);
    let (elf, uf2) = match p.chip.as_str() {
        "rp2040" => {
            let b = rp2040::build(tools, &c, &work, name, &cb).map_err(env)?;
            (b.elf, Some(b.uf2))
        }
        _ => (
            toolchain::build_elf_with(tools, &c, &work, name, &cb).map_err(env)?,
            None,
        ),
    };
    let publish = |from: &Path, ext: &str| -> Result<PathBuf, Failure> {
        let to = out.join(format!("{name}.{ext}"));
        std::fs::copy(from, &to)
            .map_err(|e| Failure::Env(format!("cannot write {}: {e}", to.display())))?;
        Ok(to)
    };
    check_budget(&p.manifest.budget, &elf)?;
    // A project with `@export` functions also gets the C header that declares them.
    if !exports.is_empty() {
        let header = out.join(format!("{name}.h"));
        std::fs::write(&header, crate::export_header(name, &exports))
            .map_err(|e| Failure::Env(format!("cannot write {}: {e}", header.display())))?;
    }
    let elf = publish(&elf, "elf")?;
    let uf2 = match uf2 {
        Some(u) => Some(publish(&u, "uf2")?),
        None => None,
    };
    Ok(Built { elf, uf2 })
}

fn kb(n: u64) -> String {
    if n >= 1024 {
        format!("{n} bytes ({:.1} KB)", n as f64 / 1024.0)
    } else {
        format!("{n} bytes")
    }
}

/// Fails the build if the program uses more flash or RAM than `[budget]` allows.
pub fn check_budget(b: &kiln_manifest::Budget, elf: &Path) -> Result<(), Failure> {
    if b.flash.is_none() && b.ram.is_none() {
        return Ok(());
    }
    let bytes = std::fs::read(elf)
        .map_err(|e| Failure::Env(format!("cannot read {}: {e}", elf.display())))?;
    let used = kiln_link::footprint(&bytes).map_err(Failure::Env)?;
    let mut over = Vec::new();
    for (what, used, limit) in [("flash", used.flash, b.flash), ("RAM", used.ram, b.ram)] {
        if let Some(limit) = limit
            && used > limit
        {
            over.push(format!(
                "the program uses {} of {what}, over the budget of {}",
                kb(used),
                kb(limit)
            ));
        }
    }
    if over.is_empty() {
        Ok(())
    } else {
        Err(Failure::Budget(over.join("\n")))
    }
}

/// Type checks the project's program without building it.
pub fn check(p: &Project) -> Result<(), Failure> {
    let main = p.root.join("src").join("main.kn");
    let text = read_source(&main.to_string_lossy())
        .map_err(Failure::Env)?
        .text;
    let file = SourceFile::new(main.to_string_lossy().into_owned(), text);
    let cb = c_build(p)?;
    compile_to_c_in(&file, &p.root.join("src"), &cb, true)
        .map(|_| ())
        .map_err(|d| Failure::Program(d, file))
}

/// The project's Kiln source files: every `.kn` file below `src/`, in path order.
pub fn source_files(p: &Project) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = list_files(&p.root)
        .into_iter()
        .filter(|f| f.starts_with("src/") && f.ends_with(".kn"))
        .map(|f| p.root.join(f))
        .collect();
    out.sort();
    out
}
