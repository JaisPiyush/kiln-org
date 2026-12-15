//! The Kiln type checker: integer widths, structs with methods, enums, optionals, error unions,
//! and parameter conventions.
//!
//! Each user mistake gets one error. A value that already produced an error gets the type
//! [`Ty::Err`], which matches everything, so nothing downstream repeats the complaint. Features
//! that arrive later (imports, units, generics) give [`Ty::Unknown`], which also matches
//! everything; the v0 pass reports the unsupported forms themselves.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod board;
mod cimp;
mod collect;
mod embed;
mod exprs;
pub mod hw;
mod stmts;
mod ty;
mod units;
pub mod v0;

use kiln_diag::{Diagnostic, Span};
use kiln_resolve::{Module, SymKind};
use kiln_syntax::Parsed;
use kiln_syntax::ast::*;
use std::collections::{BTreeMap, BTreeSet};

pub use cimp::c_ty;
pub use hw::{FieldWrite, Hardware, RegAccess, RegField, RegMethod, RegOp};
pub use ty::*;

/// The result of checking one file.
pub struct Checked {
    pub diags: Vec<Diagnostic>,
    /// The type of every expression, indexed by `ExprId`.
    pub expr_types: Vec<Ty>,
    pub structs: Vec<StructDef>,
    pub enums: Vec<EnumDef>,
    pub errors: Vec<ErrorDef>,
    pub funs: Vec<FunSig>,
    /// The meaning of every type written in the source, indexed by `TypeId`.
    pub type_tys: Vec<Option<Ty>>,
    /// The definition each struct, enum and error-set item declares.
    pub item_def: BTreeMap<ItemId, DefId>,
    /// The signature each function or task item has.
    pub fun_of_item: BTreeMap<ItemId, usize>,
    /// The signature of each method, by the start offset of its member in the source.
    pub member_fun: BTreeMap<u32, usize>,
    /// What each register call means, by the call's `ExprId`.
    pub reg_ops: BTreeMap<u32, RegAccess>,
    /// Where each field of a `read()` value sits, by the start offset of the field's name.
    pub reg_fields: BTreeMap<u32, RegField>,
    /// The C headers, by module index (`Ty::CMod`, `Ty::CFun`).
    pub cmods: Vec<kiln_cimport::CModule>,
    /// The value of each C constant used, by the start offset of its name.
    pub c_consts: BTreeMap<u32, i64>,
    /// The value of each quantity literal such as `500.ms`, by the start offset of its unit name.
    pub units: BTreeMap<u32, u32>,
    /// The bytes of each file `embed` reads, by the path as written.
    pub embeds: BTreeMap<String, Vec<u8>>,
    /// What each pin method call does, by the call's `ExprId`: the method and the receiver's pin.
    pub pin_ops: BTreeMap<u32, (u8, PinMethod)>,
}

/// Checks a parsed file that imports no hardware. Call only when parsing produced no errors.
pub fn check(parsed: &Parsed) -> Checked {
    check_with(parsed, &Hardware::default())
}

/// Checks a parsed file against the SVD files it imports, which the caller has loaded.
pub fn check_with(parsed: &Parsed, hw: &Hardware) -> Checked {
    let (module, mut diags) = kiln_resolve::resolve(parsed);
    diags.extend(v0::check(parsed));
    let mut c = Checker::new(parsed, module);
    c.embeds = hw.embeds.clone();
    c.embed_errors = hw.embed_errors.clone();
    c.board_pins = hw.board.clone();
    c.collect_board();
    c.collect_chips(hw);
    c.collect_cmods(hw);
    c.collect();
    c.check_items();
    // Literals nothing pinned take their default type.
    for t in &mut c.expr_types {
        *t = std::mem::replace(t, Ty::Err).defaulted();
    }
    diags.append(&mut c.diags);
    diags.sort_by_key(|d| d.span.start);
    diags.dedup();
    Checked {
        diags,
        expr_types: c.expr_types,
        structs: c.structs,
        enums: c.enums,
        errors: c.errors,
        funs: c.funs,
        type_tys: c.type_tys,
        item_def: c.item_def,
        fun_of_item: c.fun_of_item,
        member_fun: c.member_fun,
        reg_ops: c.reg_ops,
        reg_fields: c.reg_fields,
        cmods: c.cmods,
        c_consts: c.c_consts,
        units: c.units,
        embeds: c.embeds,
        pin_ops: c.pin_ops,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LocalKind {
    Val,
    Var,
    ParamBorrowed,
    ParamInout,
    ParamOwned,
}

#[derive(Clone, Debug)]
pub(crate) struct Local {
    pub ty: Ty,
    pub kind: LocalKind,
    /// For a local initialised from a bare literal: its entry in `open_lits`, until a use pins its type.
    pub open: Option<usize>,
}

/// A literal-initialised local whose integer or float type is not decided yet.
pub(crate) struct OpenLit {
    pub ty: Ty,
    pub init: Option<ExprId>,
    /// Every expression that read the local, so they can be retyped when it is pinned.
    pub uses: Vec<ExprId>,
}

pub(crate) struct LoopCtx {
    pub is_loop: bool,
    pub has_break: bool,
    pub break_ty: Option<Ty>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CtxKind {
    Fun,
    /// An `every` block: nowhere to send an error, and `return` ends the tick.
    Event,
}

pub(crate) struct FnCtx {
    pub kind: CtxKind,
    pub ret: Ty,
    pub self_ty: Option<Ty>,
    pub self_mode: SelfMode,
    pub loops: Vec<LoopCtx>,
}

pub(crate) struct Checker<'a> {
    pub ast: &'a Ast,
    pub parsed: &'a Parsed,
    pub module: Module,
    pub diags: Vec<Diagnostic>,
    pub structs: Vec<StructDef>,
    pub enums: Vec<EnumDef>,
    pub errors: Vec<ErrorDef>,
    pub funs: Vec<FunSig>,
    pub item_def: BTreeMap<ItemId, DefId>,
    pub fun_of_item: BTreeMap<ItemId, usize>,
    pub builtins: BTreeMap<&'static str, usize>,
    /// Methods by receiver type key, then name.
    pub methods: BTreeMap<String, BTreeMap<String, usize>>,
    /// Signatures of methods declared in struct and extension bodies, by the member's start offset.
    pub member_fun: BTreeMap<u32, usize>,
    /// Types of top-level `val` and `static` items; `None` while being computed.
    pub item_tys: BTreeMap<ItemId, Option<Ty>>,
    pub expr_types: Vec<Ty>,
    pub type_tys: Vec<Option<Ty>>,
    pub open_lits: Vec<OpenLit>,
    pub scopes: Vec<BTreeMap<String, Local>>,
    pub ctx: Vec<FnCtx>,
    pub chips: Vec<kiln_svd::Device>,
    pub chip_alias: BTreeMap<String, usize>,
    pub embeds: BTreeMap<String, Vec<u8>>,
    pub embed_errors: BTreeMap<String, String>,
    pub pin_ops: BTreeMap<u32, (u8, PinMethod)>,
    /// Names that mean `board.rp2040.Peripherals` in this file.
    pub board_names: BTreeSet<String>,
    /// The selected board's own names for pins (ADR 0025); `None` without a board.
    pub board_pins: Option<BTreeMap<String, u8>>,
    /// Pins already taken in the function being checked, and where.
    pub pin_uses: BTreeMap<u8, Span>,
    /// True while checking a `@test` function.
    pub in_test: bool,
    pub reg_ops: BTreeMap<u32, RegAccess>,
    pub reg_fields: BTreeMap<u32, RegField>,
    pub cmods: Vec<kiln_cimport::CModule>,
    pub cmod_alias: BTreeMap<String, usize>,
    pub units: BTreeMap<u32, u32>,
    pub c_consts: BTreeMap<u32, i64>,
}

impl<'a> Checker<'a> {
    fn new(parsed: &'a Parsed, module: Module) -> Checker<'a> {
        Checker {
            ast: &parsed.ast,
            parsed,
            module,
            diags: Vec::new(),
            structs: Vec::new(),
            enums: Vec::new(),
            errors: Vec::new(),
            funs: Vec::new(),
            item_def: BTreeMap::new(),
            fun_of_item: BTreeMap::new(),
            builtins: BTreeMap::new(),
            methods: BTreeMap::new(),
            member_fun: BTreeMap::new(),
            item_tys: BTreeMap::new(),
            expr_types: vec![Ty::Err; parsed.ast.exprs.len()],
            type_tys: vec![None; parsed.ast.types.len()],
            open_lits: Vec::new(),
            scopes: Vec::new(),
            ctx: Vec::new(),
            chips: Vec::new(),
            chip_alias: BTreeMap::new(),
            embeds: BTreeMap::new(),
            embed_errors: BTreeMap::new(),
            pin_ops: BTreeMap::new(),
            board_names: BTreeSet::new(),
            board_pins: None,
            pin_uses: BTreeMap::new(),
            in_test: false,
            reg_ops: BTreeMap::new(),
            reg_fields: BTreeMap::new(),
            cmods: Vec::new(),
            cmod_alias: BTreeMap::new(),
            c_consts: BTreeMap::new(),
            units: BTreeMap::new(),
        }
    }

    // ------------------------------------------------------------ diagnostics

    pub(crate) fn err(&mut self, code: &'static str, span: Span, msg: impl Into<String>) {
        self.diags.push(Diagnostic::error(code, span, msg));
    }

    pub(crate) fn err_help(
        &mut self,
        code: &'static str,
        span: Span,
        msg: impl Into<String>,
        help: impl Into<String>,
    ) {
        self.diags
            .push(Diagnostic::error(code, span, msg).with_help(help));
    }

    /// Renders a type the way the user wrote it.
    pub(crate) fn show(&self, ty: &Ty) -> String {
        match ty {
            Ty::Void => "void".into(),
            Ty::Never => "never".into(),
            Ty::Bool => "bool".into(),
            Ty::Int { signed, bits } => format!("{}{bits}", if *signed { 'i' } else { 'u' }),
            Ty::Float(b) => format!("f{b}"),
            Ty::IntLit => "an integer".into(),
            Ty::FloatLit => "a float".into(),
            Ty::Null => "null".into(),
            Ty::Peripherals => "Peripherals".into(),
            Ty::TakeFn => "`Peripherals.take`".into(),
            Ty::Pin(n, m) => format!("the pin GP{n}, {}", m.name()),
            Ty::PinFn(n, ..) => format!("a method of the pin GP{n}"),
            Ty::Qty(d) => d.name().into(),
            Ty::Array(t, n) => format!("Array<{}, {n}>", self.show(t)),
            Ty::Slice(t, m) => format!(
                "{}<{}>",
                if *m { "MutSlice" } else { "Slice" },
                self.show(t)
            ),
            Ty::Ptr(t, m) => format!("{}<{}>", if *m { "MutPtr" } else { "Ptr" }, self.show(t)),
            Ty::Struct(d) => self.structs[*d].name.clone(),
            Ty::Enum(d) => self.enums[*d].name.clone(),
            Ty::ErrorSet(d) => self.errors[*d].name.clone(),
            Ty::Optional(t) => format!("{}?", self.show(t)),
            Ty::ErrorUnion { set, ok } => {
                format!(
                    "{}!{}",
                    set.map_or(String::new(), |s| self.errors[s].name.clone()),
                    self.show(ok)
                )
            }
            Ty::ErrorLit(n) => format!("error.{n}"),
            Ty::Range(t) => format!("a range of {}", self.show(t)),
            Ty::TypeVal(t) => format!("the type {}", self.show(t)),
            Ty::FunItem(f) | Ty::Method(f) => format!("function `{}`", self.funs[*f].name),
            Ty::Chip(c) => format!("the chip `{}`", self.chips[*c].name),
            Ty::Periph(c, p) => format!("peripheral `{}`", self.chips[*c].peripherals[*p].name),
            Ty::Reg(c, p, r) => format!(
                "register `{}`",
                self.chips[*c].peripherals[*p].registers[*r].name
            ),
            Ty::RegFn(c, p, r, _) => format!(
                "a method of register `{}`",
                self.chips[*c].peripherals[*p].registers[*r].name
            ),
            Ty::RegVal { chip, periph, reg } => {
                format!(
                    "the value of register `{}`",
                    self.chips[*chip].peripherals[*periph].registers[*reg].name
                )
            }
            Ty::CMod(m) => format!("a C header (module {m})"),
            Ty::CFun(m, f) => format!("C function `{}`", self.cmods[*m].functions[*f].name),
            Ty::COpaque(n) => n.clone(),
            Ty::Unknown | Ty::Err => "an unknown type".into(),
        }
    }

    /// A key that identifies a receiver type in the method table.
    pub(crate) fn type_key(&self, ty: &Ty) -> String {
        format!("{ty:?}")
    }

    // ------------------------------------------------------------ type relations

    /// True if `set` can produce the error `name`, directly or through an included set.
    pub(crate) fn set_has(&self, set: DefId, name: &str) -> bool {
        let d = &self.errors[set];
        d.variants.iter().any(|v| v.name == name)
            || d.includes.iter().any(|&i| self.set_has(i, name))
    }

    /// True if an error from set `a` can be returned from a function whose set is `b`.
    pub(crate) fn set_compatible(&self, a: DefId, b: DefId) -> bool {
        if a == b {
            return true;
        }
        let d = &self.errors[b];
        d.includes.iter().any(|&i| self.set_compatible(a, i))
            || d.variants
                .iter()
                .any(|v| matches!(&v.wraps, Some(Ty::ErrorSet(w)) if self.set_compatible(a, *w)))
    }

    /// True if a value of type `found` may be used where `expected` is required.
    pub(crate) fn assignable(&self, found: &Ty, expected: &Ty) -> bool {
        if found.is_poison() || expected.is_poison() || found == expected {
            return true;
        }
        match (found, expected) {
            (Ty::Never, _) => true,
            (Ty::IntLit, Ty::Int { .. }) | (Ty::FloatLit, Ty::Float(_)) => true,
            (Ty::Null, Ty::Optional(_)) => true,
            (Ty::Optional(a), Ty::Optional(b)) => self.assignable(a, b),
            (_, Ty::Optional(inner)) => self.assignable(found, inner),
            (Ty::ErrorLit(n), Ty::ErrorUnion { set, .. }) => set.is_none_or(|s| self.set_has(s, n)),
            (Ty::ErrorLit(n), Ty::ErrorSet(d)) => self.set_has(*d, n),
            (Ty::ErrorSet(a), Ty::ErrorUnion { set, .. }) => {
                set.is_none_or(|s| self.set_compatible(*a, s))
            }
            (Ty::ErrorUnion { set: a, ok: x }, Ty::ErrorUnion { set: b, ok: y }) => {
                self.assignable(x, y)
                    && (b.is_none()
                        || a.is_none_or(|a| b.is_some_and(|b| self.set_compatible(a, b))))
            }
            (_, Ty::ErrorUnion { ok, .. }) => self.assignable(found, ok),
            (Ty::Array(a, n), Ty::Array(b, m)) => n == m && self.assignable(a, b),
            (Ty::Array(a, _), Ty::Slice(b, false)) => a == b,
            (Ty::Slice(a, _), Ty::Slice(b, false)) => a == b,
            _ => false,
        }
    }

    /// Reports a mismatch unless `found` fits `expected`.
    pub(crate) fn coerce(&mut self, span: Span, found: &Ty, expected: &Ty) {
        if self.assignable(found, expected) {
            return;
        }
        if let (Ty::ErrorLit(n), Ty::ErrorUnion { set: Some(s), .. } | Ty::ErrorSet(s)) =
            (found, expected)
        {
            let msg = format!("error set `{}` has no variant `{n}`", self.errors[*s].name);
            self.err_help(
                "E0308",
                span,
                msg,
                "add the variant to the error set, or use one that exists",
            );
            return;
        }
        let msg = format!(
            "expected {}, found {}",
            self.show(expected),
            self.show(found)
        );
        let help = match (found, expected) {
            (Ty::Int { .. }, Ty::Int { .. }) => Some("convert it explicitly with `as`"),
            (Ty::Void, _) => Some("this call or block does not produce a value"),
            (_, Ty::Optional(_)) | (Ty::Optional(_), _) => {
                Some("unwrap an optional with `?:` or `if val`")
            }
            (Ty::ErrorUnion { .. }, _) => {
                Some("use `try` to pass the error up, or `catch` to handle it")
            }
            _ => None,
        };
        match help {
            Some(h) => self.err_help("E0302", span, msg, h),
            None => self.err("E0302", span, msg),
        }
    }

    // ------------------------------------------------------------ scopes

    pub(crate) fn push_scope(&mut self) {
        self.scopes.push(BTreeMap::new());
    }

    pub(crate) fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    pub(crate) fn lookup_local(&self, name: &str) -> Option<&Local> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    /// The fields in scope inside a method, as `(name, type)`.
    pub(crate) fn self_field(&self, name: &str) -> Option<Ty> {
        let ctx = self.ctx.last()?;
        if let Some(Ty::Struct(d)) = &ctx.self_ty {
            return self.structs[*d]
                .fields
                .iter()
                .find(|f| f.name == name)
                .map(|f| f.ty.clone());
        }
        None
    }

    /// Declares a local, rejecting a repeat in the same scope and any name that hides a field.
    pub(crate) fn declare(&mut self, name: &Ident, ty: Ty, kind: LocalKind) {
        if self.self_field(&name.name).is_some() {
            self.err_help(
                "E0320",
                name.span,
                format!("`{}` has the same name as a field of this type", name.name),
                "rename it, or write `self.name` to mean the field",
            );
        }
        let Some(scope) = self.scopes.last_mut() else {
            return;
        };
        if scope.contains_key(&name.name) {
            let n = name.name.clone();
            self.err_help(
                "E0201",
                name.span,
                format!("`{n}` is already declared in this scope"),
                "use a different name",
            );
            return;
        }
        scope.insert(
            name.name.clone(),
            Local {
                ty,
                kind,
                open: None,
            },
        );
    }

    /// Declares a local whose literal initialiser leaves its type open.
    pub(crate) fn declare_open(&mut self, name: &Ident, ty: Ty, kind: LocalKind, init: ExprId) {
        self.declare(name, ty.clone(), kind);
        self.open_lits.push(OpenLit {
            ty,
            init: Some(init),
            uses: Vec::new(),
        });
        let idx = self.open_lits.len() - 1;
        if let Some(l) = self.scopes.last_mut().and_then(|s| s.get_mut(&name.name)) {
            l.open = Some(idx);
        }
    }

    /// If `e` reads a literal-initialised local that is still open, decides its type as `ty`.
    pub(crate) fn fix_open(&mut self, e: ExprId, ty: &Ty) {
        let name = match &self.ast.expr(e).kind {
            ExprKind::Ident { name, .. } => name.clone(),
            ExprKind::Paren(x) => return self.fix_open(*x, ty),
            _ => return,
        };
        // The local may already be out of scope (a block's value is coerced after the block ends),
        // so fall back to finding it by the expression that used it.
        let Some(idx) = self
            .scopes
            .iter()
            .rev()
            .find_map(|s| s.get(&name))
            .and_then(|l| l.open)
            .or_else(|| self.open_lits.iter().position(|o| o.uses.contains(&e)))
        else {
            return;
        };
        let compatible = matches!(
            (&self.open_lits[idx].ty, ty),
            (Ty::IntLit, Ty::Int { .. }) | (Ty::FloatLit, Ty::Float(_))
        );
        if !compatible {
            return;
        }
        if let Some(init) = self.open_lits[idx].init {
            self.lit_fits(init, ty);
            self.retype(init, ty);
        }
        self.open_lits[idx].ty = ty.clone();
        for u in self.open_lits[idx].uses.clone() {
            self.expr_types[u.0 as usize] = ty.clone();
        }
        if let Some(l) = self.scopes.iter_mut().rev().find_map(|s| s.get_mut(&name)) {
            l.ty = ty.clone();
            l.open = None;
        }
    }

    /// Like [`Checker::coerce`], for a value that has an expression: an open local takes the expected type.
    pub(crate) fn coerce_expr(&mut self, e: ExprId, found: &Ty, expected: &Ty) {
        if matches!(found, Ty::IntLit | Ty::FloatLit) {
            self.fix_open(e, expected);
            self.retype(e, expected);
        }
        let span = self.ast.expr(e).span;
        self.coerce(span, found, expected);
    }

    /// Gives an expression whose type is an open literal type its final type, all the way down:
    /// `inner + 1` becoming a `u8` makes `inner` and `1` `u8` too.
    pub(crate) fn retype(&mut self, e: ExprId, ty: &Ty) {
        if !matches!(self.expr_types[e.0 as usize], Ty::IntLit | Ty::FloatLit) {
            return;
        }
        let compatible = matches!(
            (&self.expr_types[e.0 as usize], ty),
            (Ty::IntLit, Ty::Int { .. }) | (Ty::FloatLit, Ty::Float(_))
        );
        if !compatible {
            return;
        }
        let ast = self.ast;
        self.expr_types[e.0 as usize] = ty.clone();
        match &ast.expr(e).kind {
            ExprKind::Paren(x) => self.retype(*x, ty),
            ExprKind::Unary {
                op: UnOp::Neg | UnOp::BitNot,
                expr,
            } => self.retype(*expr, ty),
            ExprKind::Binary { op, lhs, rhs } => {
                use BinOp::*;
                match op {
                    Shl | Shr => self.retype(*lhs, ty),
                    Mul | Div | Rem | MulSat | Add | Sub | AddSat | SubSat | BitAnd | BitXor
                    | BitOr => {
                        self.retype(*lhs, ty);
                        self.retype(*rhs, ty);
                    }
                    _ => {}
                }
            }
            ExprKind::Block(b) | ExprKind::Unsafe(b) => {
                if let Some(t) = b.tail {
                    self.retype(t, ty);
                }
            }
            ExprKind::If { then, els, .. } => {
                if let Some(t) = then.tail {
                    self.retype(t, ty);
                }
                if let Some(x) = els {
                    self.retype(*x, ty);
                }
            }
            ExprKind::When { arms, .. } => {
                for a in arms {
                    self.retype(a.body, ty);
                }
            }
            ExprKind::Ident { .. } => self.fix_open(e, ty),
            _ => {}
        }
    }

    pub(crate) fn module_kind(&self, name: &str) -> Option<SymKind> {
        self.module.get(name).map(|s| s.kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_src(src: &str) -> Vec<(&'static str, usize)> {
        let parsed = kiln_syntax::parse(src);
        assert!(parsed.diags.is_empty(), "{:?}", parsed.diags);
        let file = kiln_diag::SourceFile::new("t.kn", src);
        check(&parsed)
            .diags
            .iter()
            .map(|d| (d.code, file.line_col(d.span.start).0))
            .collect()
    }

    #[test]
    fn empty_file_is_fine() {
        assert!(check_src("").is_empty());
    }

    #[test]
    fn integer_literal_range() {
        assert_eq!(
            check_src("val a: u8 = 255\nval b: u8 = 256\nval c: i8 = -128\nval d: i8 = -129\n"),
            [("E0304", 2), ("E0304", 4)]
        );
    }

    #[test]
    fn mismatched_widths_need_a_cast() {
        assert_eq!(
            check_src("fun f(a: u8, b: u16): u16 { return a + b }\n"),
            [("E0309", 1)]
        );
        assert!(check_src("fun f(a: u8, b: u16): u16 { return a as u16 + b }\n").is_empty());
    }
}
