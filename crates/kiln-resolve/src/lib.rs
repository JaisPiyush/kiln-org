//! Module-level name resolution: which names a file defines or imports.
//!
//! Local variables are resolved by the checker, because they depend on scopes and types.
//! Imported names are recorded but not looked into yet: multi-file modules, `import c` and
//! `import svd` arrive with their own stages.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use kiln_diag::{Diagnostic, Span};
use kiln_syntax::Parsed;
use kiln_syntax::ast::*;
use std::collections::BTreeMap;

/// What a module-level name refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymKind {
    Fun(ItemId),
    Struct(ItemId),
    Enum(ItemId),
    ErrorSet(ItemId),
    Const(ItemId),
    Static(ItemId),
    App(ItemId),
    /// A name brought in by `import`; its meaning is unknown until modules are resolved.
    Import,
}

/// One module-level name.
#[derive(Clone, Copy, Debug)]
pub struct Symbol {
    pub kind: SymKind,
    pub span: Span,
}

/// All names defined or imported at the top level of one file.
#[derive(Debug, Default)]
pub struct Module {
    pub symbols: BTreeMap<String, Symbol>,
}

impl Module {
    /// Looks up a module-level name.
    pub fn get(&self, name: &str) -> Option<&Symbol> {
        self.symbols.get(name)
    }
}

/// Collects the module-level names of a parsed file, reporting duplicates.
pub fn resolve(parsed: &Parsed) -> (Module, Vec<Diagnostic>) {
    let mut module = Module::default();
    let mut diags = Vec::new();
    let mut define = |name: &Ident, kind: SymKind, module: &mut Module| {
        if let Some(prev) = module.symbols.get(&name.name) {
            let _ = prev;
            diags.push(
                Diagnostic::error(
                    "E0201",
                    name.span,
                    format!("`{}` is already defined in this module", name.name),
                )
                .with_help("rename one of them"),
            );
        } else {
            module.symbols.insert(
                name.name.clone(),
                Symbol {
                    kind,
                    span: name.span,
                },
            );
        }
    };
    for imp in &parsed.file.imports {
        match &imp.kind {
            ImportKind::Kiln { path, set, alias } => match (set, alias) {
                (Some(names), _) => {
                    for n in names {
                        define(
                            n.alias.as_ref().unwrap_or(&n.name),
                            SymKind::Import,
                            &mut module,
                        );
                    }
                }
                (None, Some(a)) => define(a, SymKind::Import, &mut module),
                (None, None) => {
                    if let Some(last) = path.last() {
                        define(last, SymKind::Import, &mut module);
                    }
                }
            },
            ImportKind::Foreign { alias, .. } => define(alias, SymKind::Import, &mut module),
        }
    }
    for &id in &parsed.file.items {
        match &parsed.ast.item(id).kind {
            ItemKind::Fun(f) if f.receiver.is_empty() => {
                define(&f.name, SymKind::Fun(id), &mut module)
            }
            ItemKind::Struct(s) => define(&s.name, SymKind::Struct(id), &mut module),
            ItemKind::Enum(e) => define(&e.name, SymKind::Enum(id), &mut module),
            ItemKind::Error(ErrorDecl::Set { name, .. } | ErrorDecl::Union { name, .. }) => {
                define(name, SymKind::ErrorSet(id), &mut module)
            }
            ItemKind::Const { name, .. } => define(name, SymKind::Const(id), &mut module),
            ItemKind::Static { name, .. } => define(name, SymKind::Static(id), &mut module),
            ItemKind::App(a) => define(&a.name, SymKind::App(id), &mut module),
            _ => {}
        }
    }
    (module, diags)
}
