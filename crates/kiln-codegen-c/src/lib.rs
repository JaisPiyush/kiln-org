//! The C backend: turns a checked Kiln program into one readable C11 file.
//!
//! The output is freestanding (the runtime supplies `memcpy`, printing and startup), warning-clean
//! at `-Wall -Wextra -Wconversion`, and carries `#line` directives so debuggers show Kiln source.
//! Every Kiln function becomes one C function named `kn_<name>`, or `kn_<Type>_<name>` for
//! methods. Errors are tagged return values, `defer` is run at every exit of its scope, and
//! integer arithmetic goes through checked helpers (see [`ints`]).
//!
//! By the time code reaches this crate every user mistake has been reported, so a failure here
//! means either a feature the backend does not support yet (E0260) or a bug.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod board;
mod comptime;
mod events;
mod exports;
mod exprs;
mod fmt;
mod ints;
mod regs;
mod stmts;
mod types;

use kiln_check::{Checked, Ty};
use kiln_diag::{Diagnostic, SourceFile, Span};
use kiln_syntax::Parsed;
use kiln_syntax::ast::*;
use std::collections::{BTreeMap, BTreeSet};

/// What to generate besides the program's own functions.
#[derive(Clone, Debug)]
pub struct Options {
    /// Also emit `kn_program_main`, which the runtime calls: it initialises statics and runs `main`.
    pub entry: bool,
    /// Build for the host's test runner: registers are a model, and the program is the `@test`
    /// functions instead of `main`.
    pub test: bool,
    /// With `test`: build for the emulator instead of the host. Registers are real memory, and
    /// the program runs every test in order and prints each name.
    pub sim: bool,
    /// The value of each `comptime` expression, by `ExprId` (from `kiln_comptime::evaluate`).
    pub comptime: BTreeMap<u32, kiln_comptime::Value>,
}

/// Generates the C file for a program that checked without errors.
pub fn generate(
    file: &SourceFile,
    parsed: &Parsed,
    checked: &Checked,
    opts: &Options,
) -> Result<String, Vec<Diagnostic>> {
    generate_with_exports(file, parsed, checked, opts).map(|(c, _)| c)
}

/// Like [`generate`], also returning the C prototype of each `@export` function, which
/// `kiln build --emit-header` writes into a header.
pub fn generate_with_exports(
    file: &SourceFile,
    parsed: &Parsed,
    checked: &Checked,
    opts: &Options,
) -> Result<(String, Vec<String>), Vec<Diagnostic>> {
    let mut g = Gen::new(file, parsed, checked, opts.clone());
    g.run();
    if g.diags.is_empty() {
        let exports = g.export_protos.clone();
        Ok((g.assemble(), exports))
    } else {
        let mut diags = g.diags;
        diags.sort_by_key(|d| d.span.start);
        diags.dedup();
        Err(diags)
    }
}

/// A name in scope inside a function.
#[derive(Clone, Debug)]
pub(crate) struct Local {
    /// The C name.
    pub c: String,
    pub ty: Ty,
    /// True if the C name is a pointer to the value.
    pub deref: bool,
}

impl Local {
    pub fn access(&self) -> String {
        if self.deref {
            format!("(*{})", self.c)
        } else {
            self.c.clone()
        }
    }
}

pub(crate) type Vars = BTreeMap<String, Local>;

pub(crate) struct DeferRec {
    pub body: ExprId,
    pub err_only: bool,
    /// The names visible where the `defer` was written, so a later shadowing name is not captured.
    pub vars: Vec<Vars>,
}

#[derive(Default)]
pub(crate) struct Scope {
    pub vars: Vars,
    pub defers: Vec<DeferRec>,
}

pub(crate) struct LoopRec {
    /// The index of the loop body's scope: `break` and `continue` run defers from here inwards.
    pub depth: usize,
    /// Where `break value` stores its value.
    pub dest: Option<(String, Ty)>,
}

pub(crate) struct FnState {
    pub ret: Ty,
    pub scopes: Vec<Scope>,
    pub loops: Vec<LoopRec>,
    pub used: BTreeMap<String, u32>,
    pub tmp: u32,
    /// True when control cannot reach the current point (after `return`, `break` and the like).
    pub dead: bool,
}

impl FnState {
    fn new(ret: Ty) -> FnState {
        FnState {
            ret,
            scopes: Vec::new(),
            loops: Vec::new(),
            used: BTreeMap::new(),
            tmp: 0,
            dead: false,
        }
    }
}

/// Where the value of an expression goes.
#[derive(Clone)]
pub(crate) enum Dest {
    Discard,
    /// Assign to this C lvalue, which has this type.
    Var(String, Ty),
}

pub(crate) enum Global {
    Fun,
    Const(ItemId),
    Static,
}

pub(crate) struct Gen<'a> {
    pub ast: &'a Ast,
    pub ck: &'a Checked,
    pub file: &'a SourceFile,
    pub parsed: &'a Parsed,
    pub opts: Options,
    pub diags: Vec<Diagnostic>,
    pub span: Span,

    pub types: String,
    pub helpers: String,
    pub protos: String,
    pub defs: String,
    pub globals_decl: String,
    pub init_body: String,
    pub type_done: BTreeSet<String>,
    /// The `comptime` tables already written out, by `ExprId`.
    pub ct_done: BTreeSet<u32>,
    pub helper_done: BTreeSet<String>,
    pub err_codes: BTreeMap<String, u16>,

    pub fun_names: BTreeMap<usize, String>,
    pub fun_decls: BTreeMap<usize, &'a FunDecl>,
    /// The tasks of the `app`, by function index, and the `every` blocks written beside them.
    pub task_decls: BTreeMap<usize, &'a TaskDecl>,
    pub app_events: Vec<&'a EventBlock>,
    /// True while generating the app's `main` task.
    pub in_main_task: bool,
    /// The C prototypes of the `@export` functions.
    pub export_protos: Vec<String>,
    pub globals: BTreeMap<String, Global>,
    pub main_fid: Option<usize>,

    pub f: FnState,
    pub out: String,
    pub indent: usize,
    pub last_line: u32,
}

const C_RESERVED: &[&str] = &[
    "auto", "break", "case", "char", "const", "continue", "default", "do", "double", "else",
    "enum", "extern", "float", "for", "goto", "if", "inline", "int", "long", "register",
    "restrict", "return", "short", "signed", "sizeof", "static", "struct", "switch", "typedef",
    "union", "unsigned", "void", "volatile", "while", "bool", "true", "false", "NULL", "main",
    "asm", "typeof", "errno",
];

/// A Kiln name made safe to use as a C identifier.
pub(crate) fn ident(name: &str) -> String {
    if C_RESERVED.contains(&name) || name.starts_with("kn_") || name.starts_with("KN_") {
        format!("{name}_")
    } else {
        name.to_string()
    }
}

impl<'a> Gen<'a> {
    fn new(file: &'a SourceFile, parsed: &'a Parsed, ck: &'a Checked, opts: Options) -> Gen<'a> {
        Gen {
            ast: &parsed.ast,
            ck,
            file,
            parsed,
            opts,
            diags: Vec::new(),
            ct_done: BTreeSet::new(),
            task_decls: BTreeMap::new(),
            app_events: Vec::new(),
            in_main_task: false,
            export_protos: Vec::new(),
            span: Span::default(),
            types: String::new(),
            helpers: String::new(),
            protos: String::new(),
            defs: String::new(),
            globals_decl: String::new(),
            init_body: String::new(),
            type_done: BTreeSet::new(),
            helper_done: BTreeSet::new(),
            err_codes: BTreeMap::new(),
            fun_names: BTreeMap::new(),
            fun_decls: BTreeMap::new(),
            globals: BTreeMap::new(),
            main_fid: None,
            f: FnState::new(Ty::Void),
            out: String::new(),
            indent: 0,
            last_line: 0,
        }
    }

    // ------------------------------------------------------------ diagnostics

    pub(crate) fn unsupported(&mut self, what: &str) {
        let span = self.span;
        self.diags.push(
            Diagnostic::error(
                "E0260",
                span,
                format!("the C backend does not support {what} yet"),
            )
            .with_help("this program type-checks, but the compiler cannot turn it into C yet (for floats: the Cortex-M0 has no FPU and the runtime has no soft-float)"),
        );
    }

    // ------------------------------------------------------------ output helpers

    pub(crate) fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    /// Points the C compiler's line tracking at a Kiln source line.
    pub(crate) fn mark(&mut self, span: Span) {
        self.span = span;
        let (line, _) = self.file.line_col(span.start);
        let line = line as u32;
        if line != self.last_line {
            self.last_line = line;
            let name = self.file.name.replace('\\', "/").replace('"', "");
            self.out.push_str(&format!("#line {line} \"{name}\"\n"));
        }
    }

    /// Runs `f`, returning what it wrote instead of appending it to the output.
    pub(crate) fn capture<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> (String, R) {
        let saved = std::mem::take(&mut self.out);
        let r = f(self);
        let text = std::mem::replace(&mut self.out, saved);
        (text, r)
    }

    pub(crate) fn new_tmp(&mut self) -> String {
        self.f.tmp += 1;
        format!("kn_t{}", self.f.tmp)
    }

    /// Declares a temporary holding `init`, returning its name.
    pub(crate) fn spill(&mut self, ty: &Ty, init: &str) -> String {
        // A temporary is never changed, so another name for it would add nothing.
        if init.starts_with("kn_t") && init.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return init.to_string();
        }
        let name = self.new_tmp();
        let c = self.ctype(ty);
        self.line(&format!("{c} {name} = {init};"));
        name
    }

    /// Declares an uninitialised temporary of this type.
    pub(crate) fn temp_of(&mut self, ty: &Ty) -> String {
        let name = self.new_tmp();
        let c = self.ctype(ty);
        let zero = self.zero(ty);
        self.line(&format!("{c} {name} = {zero};"));
        name
    }

    // ------------------------------------------------------------ names

    pub(crate) fn push_scope(&mut self) {
        self.f.scopes.push(Scope::default());
    }

    pub(crate) fn pop_scope(&mut self) {
        self.f.scopes.pop();
    }

    /// Declares a Kiln name in the innermost scope, returning the C name to use for it. C names
    /// are unique within a function, so a deferred body never sees a later variable by mistake.
    pub(crate) fn declare(&mut self, name: &str, ty: &Ty, deref: bool) -> String {
        let base = ident(name);
        let n = self.f.used.entry(base.clone()).or_insert(0);
        *n += 1;
        let c = if *n == 1 { base } else { format!("{base}_{n}") };
        if let Some(s) = self.f.scopes.last_mut() {
            s.vars.insert(
                name.to_string(),
                Local {
                    c: c.clone(),
                    ty: ty.clone(),
                    deref,
                },
            );
        }
        c
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<&Local> {
        self.f.scopes.iter().rev().find_map(|s| s.vars.get(name))
    }

    /// The type the checker gave an expression, with open literals settled.
    pub(crate) fn ty_of(&mut self, e: ExprId) -> Ty {
        let t = self.ck.expr_types[e.0 as usize].clone().defaulted();
        if matches!(t, Ty::Err | Ty::Unknown) {
            self.span = self.ast.expr(e).span;
        }
        t
    }

    // ------------------------------------------------------------ the program

    fn run(&mut self) {
        self.collect_names();
        self.assign_error_codes();
        let mut fids: Vec<usize> = self.fun_decls.keys().copied().collect();
        fids.extend(self.task_decls.keys().copied());
        if !self.opts.test {
            // Tests are only part of the program under `kiln test`.
            let tests = self.test_fids();
            fids.retain(|f| !tests.contains(f));
        }
        for fid in fids {
            self.gen_fun(fid);
        }
        self.gen_statics();
        self.gen_exports();
        if self.opts.test {
            self.gen_tests();
        } else {
            self.gen_entry();
        }
    }

    fn collect_names(&mut self) {
        let items = self.parsed.file.items.clone();
        for id in items {
            let item = self.ast.item(id);
            match &item.kind {
                ItemKind::Fun(f) => {
                    let Some(&fid) = self.ck.fun_of_item.get(&id) else {
                        continue;
                    };
                    let sig = &self.ck.funs[fid];
                    let self_ty = sig.self_ty.clone();
                    let prefix = self.method_prefix(self_ty.as_ref());
                    self.fun_names
                        .insert(fid, format!("kn_{prefix}{}", f.name.name));
                    self.fun_decls.insert(fid, f);
                    if self_ty.is_none() {
                        self.globals.insert(f.name.name.clone(), Global::Fun);
                        if f.name.name == "main" {
                            self.main_fid = Some(fid);
                        }
                    }
                }
                ItemKind::Struct(s) => self.collect_members(&s.members),
                ItemKind::Extension(x) => self.collect_members(&x.members),
                ItemKind::Const { name, .. } => {
                    self.globals.insert(name.name.clone(), Global::Const(id));
                }
                ItemKind::Static { name, .. } => {
                    self.globals.insert(name.name.clone(), Global::Static);
                }
                ItemKind::App(a) => self.collect_app(a, item.span),
                _ => {}
            }
        }
        match self.main_fid {
            Some(fid) if self.opts.entry && !self.opts.test => {
                let sig = &self.ck.funs[fid];
                let ok_ret = match &sig.ret {
                    Ty::Void => true,
                    Ty::ErrorUnion { ok, .. } => **ok == Ty::Void,
                    _ => false,
                };
                let board_task = self.task_decls.contains_key(&fid)
                    && sig.params.len() == 1
                    && sig.params[0].ty == Ty::Peripherals;
                if (!sig.params.is_empty() && !board_task) || !ok_ret {
                    if let Some(d) = self.fun_decls.get(&fid) {
                        self.span = d.name.span;
                    }
                    self.diags.push(
                        Diagnostic::error(
                            "E0261",
                            self.span,
                            "`main` must take no parameters and return nothing or `!void`",
                        )
                        .with_help("write `fun main() { … }`"),
                    );
                }
            }
            None if self.opts.entry && !self.opts.test && self.diags.is_empty() => {
                self.diags.push(
                    Diagnostic::error(
                        "E0261",
                        Span::default(),
                        "this program has no `main` function",
                    )
                    .with_help("add `fun main() { … }`"),
                );
            }
            _ => {}
        }
    }

    fn collect_app(&mut self, a: &'a AppDecl, span: Span) {
        for m in &a.members {
            match m {
                AppMember::Event(e) => self.app_events.push(e),
                AppMember::Item(id) => match &self.ast.item(*id).kind {
                    ItemKind::Task(t) => {
                        let Some(&fid) = self.ck.fun_of_item.get(id) else {
                            continue;
                        };
                        let sig = &self.ck.funs[fid];
                        if sig.params.len() > 1
                            || sig.params.iter().any(|p| p.ty != Ty::Peripherals)
                        {
                            self.span = t.name.span;
                            self.unsupported("task parameters other than `Peripherals`");
                            continue;
                        }
                        self.fun_names
                            .insert(fid, format!("kn_task_{}", t.name.name));
                        self.task_decls.insert(fid, t);
                        if t.name.name == "main" {
                            self.main_fid = Some(fid);
                        }
                    }
                    ItemKind::Fun(f) => {
                        let Some(&fid) = self.ck.fun_of_item.get(id) else {
                            continue;
                        };
                        self.fun_names.insert(fid, format!("kn_{}", f.name.name));
                        self.fun_decls.insert(fid, f);
                        self.globals.insert(f.name.name.clone(), Global::Fun);
                    }
                    _ => {}
                },
                AppMember::Shared { .. } => {}
            }
        }
        if self.main_fid.is_none() && !self.app_events.is_empty() {
            self.span = span;
            self.unsupported("`every` blocks in an `app` with no `main` task");
        }
    }

    fn collect_members(&mut self, members: &'a [Member]) {
        for m in members {
            if let MemberKind::Fun(f) = &m.kind
                && let Some(&fid) = self.ck.member_fun.get(&m.span.start)
            {
                let self_ty = self.ck.funs[fid].self_ty.clone();
                let prefix = self.method_prefix(self_ty.as_ref());
                self.fun_names
                    .insert(fid, format!("kn_{prefix}{}", f.name.name));
                self.fun_decls.insert(fid, f);
            }
        }
    }

    fn assign_error_codes(&mut self) {
        let mut next: u16 = 1;
        for set in &self.ck.errors {
            for v in &set.variants {
                if !self.err_codes.contains_key(&v.name) {
                    self.err_codes.insert(v.name.clone(), next);
                    next += 1;
                }
            }
        }
        // `!T` functions may raise errors that no declared set mentions.
        for e in &self.ast.exprs {
            if let ExprKind::ErrorLit(name) = &e.kind
                && !self.err_codes.contains_key(name)
            {
                self.err_codes.insert(name.clone(), next);
                next += 1;
            }
        }
    }

    // ------------------------------------------------------------ functions

    fn gen_fun(&mut self, fid: usize) {
        // A function, or a task, which is a function that is called once.
        let (name_span, ast_params, body): (Span, &[Param], &Block) =
            if let Some(decl) = self.fun_decls.get(&fid).copied() {
                let Some(body) = &decl.body else { return };
                (decl.name.span, &decl.params, body)
            } else if let Some(t) = self.task_decls.get(&fid).copied() {
                (t.name.span, &t.params, &t.body)
            } else {
                return;
            };
        self.in_main_task = self.task_decls.contains_key(&fid) && self.main_fid == Some(fid);
        let sig = self.ck.funs[fid].clone();
        let Some(name) = self.fun_names.get(&fid).cloned() else {
            return;
        };
        self.span = name_span;
        self.f = FnState::new(sig.ret.clone());
        self.out.clear();
        self.indent = 0;
        self.last_line = 0;
        self.push_scope();

        let mut params: Vec<String> = Vec::new();
        if let Some(self_ty) = &sig.self_ty {
            let c = self.ctype(self_ty);
            let by_ptr = sig.self_mode == SelfMode::Mut
                || (sig.self_mode == SelfMode::Plain && by_pointer(self_ty));
            if by_ptr {
                let q = if sig.self_mode == SelfMode::Mut {
                    ""
                } else {
                    "const "
                };
                params.push(format!("{q}{c} *self KN_UNUSED"));
                self.f.used.insert("self".into(), 1);
                if let Some(s) = self.f.scopes.last_mut() {
                    s.vars.insert(
                        "self".into(),
                        Local {
                            c: "self".into(),
                            ty: self_ty.clone(),
                            deref: true,
                        },
                    );
                }
            } else {
                params.push(format!("{c} self KN_UNUSED"));
                self.f.used.insert("self".into(), 1);
                if let Some(s) = self.f.scopes.last_mut() {
                    s.vars.insert(
                        "self".into(),
                        Local {
                            c: "self".into(),
                            ty: self_ty.clone(),
                            deref: false,
                        },
                    );
                }
            }
        }
        for (p, ps) in ast_params.iter().zip(&sig.params) {
            let c = self.ctype(&ps.ty);
            let by_ptr = ps.conv == Convention::Inout
                || (ps.conv == Convention::Borrowed && by_pointer(&ps.ty));
            let q = if ps.conv == Convention::Inout {
                ""
            } else {
                "const "
            };
            if by_ptr {
                let cname = self.declare(&p.name.name, &ps.ty, true);
                params.push(format!("{q}{c} *{cname} KN_UNUSED"));
            } else {
                let cname = self.declare(&p.name.name, &ps.ty, false);
                params.push(format!("{c} {cname} KN_UNUSED"));
            }
        }
        let ret = self.ctype(&sig.ret);
        let plist = if params.is_empty() {
            "void".to_string()
        } else {
            params.join(", ")
        };
        let head = format!("{ret} {name}({plist})");

        self.mark(name_span);
        self.line(&head);
        self.line("{");
        self.indent += 1;
        self.fn_body(body, &sig.ret);
        self.indent -= 1;
        self.line("}");
        self.pop_scope();

        self.protos.push_str(&format!("{head};\n"));
        let text = std::mem::take(&mut self.out);
        self.defs.push_str(&text);
        self.defs.push('\n');
    }

    /// Emits a function body: the statements, then the tail as the returned value.
    fn fn_body(&mut self, body: &Block, ret: &Ty) {
        self.f.dead = false;
        for (i, s) in body.stmts.iter().enumerate() {
            if matches!(s.kind, StmtKind::Event(_)) {
                self.scheduler(&body.stmts[i..]);
                break;
            }
            self.stmt(s);
        }
        if self.in_main_task && !self.f.dead && !self.app_events.is_empty() {
            self.scheduler(&[]);
        }
        if self.f.dead
            && let Some(t) = body.tail
            && body
                .stmts
                .iter()
                .any(|s| matches!(s.kind, StmtKind::Event(_)))
        {
            self.diags.push(
                Diagnostic::error(
                    "E0391",
                    self.ast.expr(t).span,
                    "nothing can follow an `every` block: the blocks run forever",
                )
                .with_help("move this statement above the first `every`"),
            );
            return;
        }
        if let Some(tail) = body.tail {
            self.mark(self.ast.expr(tail).span);
            if matches!(self.ty_of(tail), Ty::Void | Ty::Never) {
                self.lower_to(tail, &Dest::Discard);
            } else {
                self.do_return(Some(tail));
            }
        }
        if !self.f.dead {
            self.fall_off_end(ret);
        }
    }

    /// The end of a function body that did not return: run the cleanups, then return.
    fn fall_off_end(&mut self, ret: &Ty) {
        self.run_defers(0, Exit::Ok);
        match ret {
            Ty::Void => {}
            Ty::ErrorUnion { ok, .. } if **ok == Ty::Void => {
                let c = self.ctype(ret);
                self.line(&format!("return ({c}){{0}};"));
            }
            _ => self.line("kn_unreachable();"),
        }
        self.f.dead = true;
    }

    // ------------------------------------------------------------ statics and entry

    fn gen_statics(&mut self) {
        let items = self.parsed.file.items.clone();
        for id in items {
            let ItemKind::Static {
                name, ty, value, ..
            } = &self.ast.item(id).kind
            else {
                continue;
            };
            let t = self.ck.type_tys[ty.0 as usize].clone().unwrap_or(Ty::Err);
            self.span = self.ast.item(id).span;
            let c = self.ctype(&t);
            let cname = format!("kn_{}", name.name);
            let simple = value
                .and_then(|v| self.const_value(v))
                .filter(|_| matches!(t, Ty::Int { .. } | Ty::Enum(_)));
            match (value, simple) {
                (_, Some(v)) => {
                    let init = match &t {
                        Ty::Int { signed, bits } => ints::literal(*signed, *bits, v),
                        _ => v.to_string(),
                    };
                    self.globals_decl
                        .push_str(&format!("{c} {cname} = {init};\n"));
                }
                (Some(v), None) => {
                    self.globals_decl.push_str(&format!("{c} {cname};\n"));
                    self.f = FnState::new(Ty::Void);
                    self.out.clear();
                    self.indent = 1;
                    self.push_scope();
                    let val = self.rv_as(*v, &t);
                    self.line(&format!("{cname} = {val};"));
                    self.pop_scope();
                    let text = std::mem::take(&mut self.out);
                    self.init_body.push_str(&text);
                }
                (None, None) => {
                    let zero = self.zero(&t);
                    self.globals_decl
                        .push_str(&format!("{c} {cname} = {zero};\n"));
                }
            }
        }
    }

    /// The `@test` functions, by function index.
    fn test_fids(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for &id in &self.parsed.file.items {
            let item = self.ast.item(id);
            let is_test = item
                .decorators
                .iter()
                .any(|d| d.path.len() == 1 && d.path[0].name == "test");
            if is_test
                && matches!(item.kind, ItemKind::Fun(_))
                && let Some(&fid) = self.ck.fun_of_item.get(&id)
            {
                out.push(fid);
            }
        }
        out
    }

    /// The table the host runner reads: each `@test` function's name and a way to call it.
    /// Whether registers go to the host's model: only for host tests, not for `--sim`.
    pub(crate) fn mocked(&self) -> bool {
        self.opts.test && !self.opts.sim
    }

    fn gen_tests(&mut self) {
        let mut names = Vec::new();
        for &id in &self.parsed.file.items.clone() {
            let item = self.ast.item(id);
            let is_test = item
                .decorators
                .iter()
                .any(|d| d.path.len() == 1 && d.path[0].name == "test");
            if let ItemKind::Fun(f) = &item.kind
                && is_test
                && let Some(&fid) = self.ck.fun_of_item.get(&id)
                && let Some(c) = self.fun_names.get(&fid)
            {
                names.push((f.name.name.clone(), c.clone()));
            }
        }
        let mut t = String::new();
        t.push_str(&format!(
            "const uint32_t kn_test_count = {}u;\n",
            names.len()
        ));
        t.push_str("const char *const kn_test_names[] = {");
        for (n, _) in &names {
            t.push_str(&format!(" \"{n}\","));
        }
        t.push_str(" 0 };\n");
        t.push_str("void kn_test_run(uint32_t i)\n{\n    switch (i) {\n");
        for (i, (_, c)) in names.iter().enumerate() {
            t.push_str(&format!("    case {i}u:\n        {c}();\n        break;\n"));
        }
        t.push_str("    default:\n        break;\n    }\n}\n");
        if self.opts.sim {
            t.push_str("int kn_program_main(void)\n{\n");
            if !self.init_body.is_empty() {
                t.push_str("    kn_init_globals();\n");
            }
            t.push_str("    for (uint32_t i = 0; i < kn_test_count; i++) {\n");
            t.push_str("        kn_print_cstr(\"test \");\n        kn_print_cstr(kn_test_names[i]);\n        kn_print_nl();\n");
            t.push_str("        kn_test_run(i);\n    }\n    return 0;\n}\n");
        }
        self.defs.push_str(&t);
    }

    fn gen_entry(&mut self) {
        if !self.opts.entry {
            return;
        }
        let Some(fid) = self.main_fid else { return };
        let Some(name) = self.fun_names.get(&fid).cloned() else {
            return;
        };
        let ret = self.ck.funs[fid].ret.clone();
        let mut text = String::from("int kn_program_main(void)\n{\n");
        if !self.init_body.is_empty() {
            text.push_str("    kn_init_globals();\n");
        }
        // A task that takes `Peripherals` gets a value with nothing in it.
        let arg = if self.ck.funs[fid].params.is_empty() {
            ""
        } else {
            "0"
        };
        if ret == Ty::Void {
            text.push_str(&format!("    {name}({arg});\n    return 0;\n"));
        } else {
            let c = self.ctype(&ret);
            text.push_str(&format!(
                "    {c} r = {name}({arg});\n    if (r.err != 0) {{\n        kn_print_cstr(\"error: \");\n        kn_print_cstr(kn_err_name(r.err));\n        kn_print_nl();\n        return 1;\n    }}\n    return 0;\n"
            ));
        }
        text.push_str("}\n");
        self.defs.push_str(&text);
    }

    // ------------------------------------------------------------ assembling

    fn assemble(&self) -> String {
        let mut out = String::new();
        out.push_str("/* Generated by kiln. Do not edit. */\n");
        out.push_str(ints::PRELUDE);
        out.push('\n');
        // Headers come after the prelude. Warnings inside vendor headers are not the user's to fix.
        for imp in &self.parsed.file.imports {
            if let ImportKind::Foreign {
                lang: ForeignLang::C,
                file,
                ..
            } = &imp.kind
            {
                out.push_str(&format!(
                    "#pragma clang diagnostic push\n#pragma clang diagnostic ignored \"-Weverything\"\n#include \"{file}\"\n#pragma clang diagnostic pop\n"
                ));
            }
        }
        out.push('\n');
        if !self.err_codes.is_empty() {
            out.push_str("enum {\n");
            let mut codes: Vec<(&String, &u16)> = self.err_codes.iter().collect();
            codes.sort_by_key(|(_, c)| **c);
            for (name, code) in &codes {
                out.push_str(&format!("    KN_ERR_{name} = {code},\n"));
            }
            out.push_str("};\n\n");
        }
        out.push_str("KN_INLINE const char *kn_err_name(uint16_t code)\n{\n    switch (code) {\n");
        let mut codes: Vec<(&String, &u16)> = self.err_codes.iter().collect();
        codes.sort_by_key(|(_, c)| **c);
        for (name, _) in &codes {
            out.push_str(&format!(
                "    case KN_ERR_{name}:\n        return \"{name}\";\n"
            ));
        }
        out.push_str("    default:\n        return \"error\";\n    }\n}\n\n");
        out.push_str(&self.types);
        out.push_str(&self.helpers);
        out.push_str(&self.globals_decl);
        if !self.globals_decl.is_empty() {
            out.push('\n');
        }
        if !self.init_body.is_empty() {
            out.push_str("void kn_init_globals(void)\n{\n");
            out.push_str(&self.init_body);
            out.push_str("}\n\n");
        }
        out.push_str(&self.protos);
        out.push('\n');
        out.push_str(&self.defs);
        out
    }
}

/// True for types passed by pointer when borrowed, so large values are not copied.
pub(crate) fn by_pointer(t: &Ty) -> bool {
    matches!(t, Ty::Struct(_) | Ty::Array(..))
}

/// Why control leaves a scope, which decides whether `errdefer` runs.
#[derive(Clone)]
pub(crate) enum Exit {
    /// A normal exit, or a `return` of a value that is not an error.
    Ok,
    /// A `return` of an error.
    Error,
    /// A `return` of a value that may or may not be an error; the expression says which.
    Maybe(String),
}
