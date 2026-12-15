//! Typed access to registers from `import svd` (ADR 0011).
//!
//! `chip.PERIPHERAL.REGISTER.read()`, `.write(.{ FIELD: v })`, `.modify(.{ FIELD: v })` and
//! `.clear(.FIELD)` are checked against the SVD: a field that cannot be read or written, a name
//! the chip does not have, or a constant that does not fit gives an error. The checker also
//! records what each access means (address, masks, value expressions) in [`RegAccess`], so the
//! backend never needs the SVD.

use crate::{Checker, Ty};
use kiln_diag::Span;
use kiln_svd::{Access, Device, Field, Register};
use kiln_syntax::ast::*;
use std::collections::{BTreeMap, BTreeSet};

/// The SVD files a program imports, loaded by the caller and keyed by the file name as written
/// in `import svd "…"`. The checker does no file I/O.
#[derive(Debug, Default)]
pub struct Hardware {
    pub svd: BTreeMap<String, Device>,
    /// The C headers a program imports, by the alias in `import c "…" as alias`.
    pub c: BTreeMap<String, kiln_cimport::CModule>,
    /// Why a header could not be read, by alias, for the error message.
    pub c_errors: BTreeMap<String, String>,
    /// The files `embed("…")` names, by the path as written, and why any could not be read.
    pub embeds: BTreeMap<String, Vec<u8>>,
    pub embed_errors: BTreeMap<String, String>,
    /// The selected board's names for chip pins, by name; `None` when no board is selected.
    pub board: Option<BTreeMap<String, u8>>,
}

/// The four things a register can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegMethod {
    Read,
    Write,
    Modify,
    Clear,
    /// The register's whole value as the test model holds it; only `kiln test` can run it.
    Peek,
    /// How many times the program read the register (`peek` does not count).
    Reads,
    /// How many times a test wrote the register.
    Writes,
    /// The place of the register's last write among all writes in the test; 0 if none.
    LastWrite,
}

/// One field a `write` or `modify` sets.
#[derive(Clone, Debug)]
pub struct FieldWrite {
    pub shift: u32,
    /// The mask of the field's width, not shifted.
    pub mask: u64,
    pub value: ExprId,
}

#[derive(Clone, Debug)]
pub enum RegOp {
    Read,
    Peek,
    Reads,
    Writes,
    LastWrite,
    /// Writes `base | fields`: `base` is the register's reset value with the given fields cleared.
    Write {
        base: u64,
        fields: Vec<FieldWrite>,
    },
    /// Reads, keeps the bits in `keep`, and ors in the fields. Write-one-to-clear bits are not kept,
    /// so a modify never clears a flag by accident.
    Modify {
        keep: u64,
        fields: Vec<FieldWrite>,
    },
    /// Writes ones to the given bits.
    Clear {
        mask: u64,
    },
}

/// A fully checked register access.
#[derive(Clone, Debug)]
pub struct RegAccess {
    pub addr: u64,
    pub bits: u32,
    /// The value the register has after reset, which the host test model starts from.
    pub reset: u64,
    pub op: RegOp,
}

/// Where a field of a value returned by `read()` sits.
#[derive(Clone, Copy, Debug)]
pub struct RegField {
    pub shift: u32,
    pub mask: u64,
    /// A one-bit field reads as `bool`.
    pub is_bool: bool,
}

fn name_of(m: RegMethod) -> &'static str {
    match m {
        RegMethod::Reads => "reads",
        RegMethod::Writes => "writes",
        _ => "last_write",
    }
}

impl Checker<'_> {
    /// The index of the loaded chip an `import svd` alias names.
    pub(crate) fn svd_chip(&self, name: &str) -> Option<usize> {
        self.chip_alias.get(name).copied()
    }

    /// Loads every `import svd` of the file, reporting one that was not provided.
    pub(crate) fn collect_chips(&mut self, hw: &Hardware) {
        for imp in &self.parsed.file.imports {
            let ImportKind::Foreign {
                lang: ForeignLang::Svd,
                file,
                alias,
                ..
            } = &imp.kind
            else {
                continue;
            };
            match hw.svd.get(file) {
                Some(dev) => {
                    self.chip_alias.insert(alias.name.clone(), self.chips.len());
                    self.chips.push(dev.clone());
                }
                None => self.diags.push(
                    kiln_diag::Diagnostic::error(
                        "E0202",
                        imp.span,
                        format!("cannot load the SVD file `{file}`"),
                    )
                    .with_help("the path is relative to the file that imports it"),
                ),
            }
        }
    }

    fn periph_name(&self, c: usize, p: usize) -> &str {
        &self.chips[c].peripherals[p].name
    }

    fn reg(&self, c: usize, p: usize, r: usize) -> &Register {
        &self.chips[c].peripherals[p].registers[r]
    }

    /// `chip.NAME`, `chip.PERIPH.NAME`, `reg.read()` and `value.FIELD`.
    pub(crate) fn hw_field(&mut self, base: &Ty, name: &str, span: Span) -> Ty {
        match *base {
            Ty::Chip(c) => match self.chips[c]
                .peripherals
                .iter()
                .position(|p| p.name == name)
            {
                Some(p) => Ty::Periph(c, p),
                None => {
                    let msg = format!(
                        "the chip `{}` has no peripheral `{name}`",
                        self.chips[c].name
                    );
                    self.err("E0360", span, msg);
                    Ty::Err
                }
            },
            Ty::Periph(c, p) => {
                match self.chips[c].peripherals[p]
                    .registers
                    .iter()
                    .position(|r| r.name == name)
                {
                    Some(r) => Ty::Reg(c, p, r),
                    None => {
                        let msg = format!("`{}` has no register `{name}`", self.periph_name(c, p));
                        self.err("E0360", span, msg);
                        Ty::Err
                    }
                }
            }
            Ty::Reg(c, p, r) => {
                let m = match name {
                    "read" => RegMethod::Read,
                    "write" => RegMethod::Write,
                    "modify" => RegMethod::Modify,
                    "clear" => RegMethod::Clear,
                    "peek" => RegMethod::Peek,
                    "reads" => RegMethod::Reads,
                    "writes" => RegMethod::Writes,
                    "last_write" => RegMethod::LastWrite,
                    _ => {
                        let msg = format!(
                            "register `{}` has no member `{name}`",
                            self.reg(c, p, r).name
                        );
                        self.err_help(
                            "E0360",
                            span,
                            msg,
                            "a register has `read`, `write`, `modify` and `clear`, and `peek`, `reads`, `writes` and `last_write` in tests",
                        );
                        return Ty::Err;
                    }
                };
                Ty::RegFn(c, p, r, m)
            }
            Ty::RegVal { chip, periph, reg } => {
                let Some(f) = self
                    .reg(chip, periph, reg)
                    .fields
                    .iter()
                    .find(|f| f.name == name)
                    .cloned()
                else {
                    let msg = format!(
                        "register `{}` has no field `{name}`",
                        self.reg(chip, periph, reg).name
                    );
                    self.err("E0360", span, msg);
                    return Ty::Err;
                };
                if !f.access.can_read() {
                    let msg = format!("field `{name}` is write-only and cannot be read");
                    self.err("E0361", span, msg);
                    return Ty::Err;
                }
                self.reg_fields.insert(
                    span.start,
                    RegField {
                        shift: f.bit_offset,
                        mask: width_mask(f.bit_width),
                        is_bool: f.bit_width == 1,
                    },
                );
                field_ty(&f)
            }
            _ => Ty::Err,
        }
    }

    /// The result type of calling a register method, after checking its argument.
    pub(crate) fn hw_call(
        &mut self,
        e: ExprId,
        c: usize,
        p: usize,
        r: usize,
        m: RegMethod,
        args: &[Arg],
    ) -> Ty {
        let span = self.ast.expr(e).span;
        let reg = self.reg(c, p, r).clone();
        let name = reg.name.clone();
        let bits = reg.size;
        let reset = reg.reset_value;
        let addr = self.chips[c].peripherals[p].base + reg.offset;
        let ret = |t: Ty, s: &mut Self, op: RegOp| {
            s.reg_ops.insert(
                e.0,
                RegAccess {
                    addr,
                    bits,
                    reset,
                    op,
                },
            );
            t
        };
        match m {
            RegMethod::Read
            | RegMethod::Write
            | RegMethod::Modify
            | RegMethod::Clear
            | RegMethod::Peek
            | RegMethod::Reads
            | RegMethod::Writes
            | RegMethod::LastWrite => {}
        }
        let readable = reg.fields.iter().any(|f| f.access.can_read());
        match m {
            RegMethod::Reads | RegMethod::Writes | RegMethod::LastWrite => {
                self.no_args(args, span, name_of(m));
                let op = match m {
                    RegMethod::Reads => RegOp::Reads,
                    RegMethod::Writes => RegOp::Writes,
                    _ => RegOp::LastWrite,
                };
                ret(Ty::u32(), self, op)
            }
            RegMethod::Peek => {
                self.no_args(args, span, "peek");
                ret(Ty::u32(), self, RegOp::Peek)
            }
            RegMethod::Read => {
                self.no_args(args, span, "read");
                if !readable {
                    let msg = format!("register `{name}` is write-only and cannot be read");
                    self.err("E0361", span, msg);
                    return Ty::Err;
                }
                ret(
                    Ty::RegVal {
                        chip: c,
                        periph: p,
                        reg: r,
                    },
                    self,
                    RegOp::Read,
                )
            }
            RegMethod::Write | RegMethod::Modify => {
                let what = if m == RegMethod::Write {
                    "write"
                } else {
                    "modify"
                };
                if m == RegMethod::Modify && !readable {
                    let msg = format!(
                        "register `{name}` is write-only, so `modify` cannot read it first"
                    );
                    self.err_help(
                        "E0361",
                        span,
                        msg,
                        "use `write` and give every field you need",
                    );
                    self.skip_args(args);
                    return Ty::Err;
                }
                let Some(fields) = self.reg_struct_arg(args, span, what) else {
                    return Ty::Err;
                };
                let mut writes = Vec::new();
                let mut seen = BTreeSet::new();
                let mut spec_mask = 0u64;
                let mut bad = false;
                for (fname, fspan, value) in fields {
                    let Some(f) = reg
                        .fields
                        .iter()
                        .find(|f| f.name == fname.as_str())
                        .cloned()
                    else {
                        let msg = format!("register `{name}` has no field `{fname}`");
                        self.err("E0360", fspan, msg);
                        self.check_expr(value, None);
                        bad = true;
                        continue;
                    };
                    if !seen.insert(fname.clone()) {
                        self.err("E0364", fspan, format!("field `{fname}` is given twice"));
                        bad = true;
                    }
                    if !f.access.can_write() {
                        let msg = format!("field `{fname}` is read-only and cannot be written");
                        self.err("E0362", fspan, msg);
                        bad = true;
                    }
                    self.check_field_value(value, &f);
                    spec_mask |= width_mask(f.bit_width) << f.bit_offset;
                    writes.push(FieldWrite {
                        shift: f.bit_offset,
                        mask: width_mask(f.bit_width),
                        value,
                    });
                }
                if bad {
                    return Ty::Err;
                }
                let reg_mask = width_mask(bits);
                let op = if m == RegMethod::Write {
                    RegOp::Write {
                        base: reg.reset_value & reg_mask & !spec_mask,
                        fields: writes,
                    }
                } else {
                    let w1c = reg
                        .fields
                        .iter()
                        .filter(|f| f.access == Access::WriteOneToClear)
                        .fold(0u64, |a, f| a | (width_mask(f.bit_width) << f.bit_offset));
                    RegOp::Modify {
                        keep: reg_mask & !spec_mask & !w1c,
                        fields: writes,
                    }
                };
                ret(Ty::Void, self, op)
            }
            RegMethod::Clear => {
                let [a] = args else {
                    self.err_help(
                        "E0364",
                        span,
                        "`clear` takes the flag to clear, such as `.UIF`",
                        "write `reg.clear(.FLAG)`",
                    );
                    self.skip_args(args);
                    return Ty::Err;
                };
                let ExprKind::EnumShorthand(fname) = &self.ast.expr(a.value).kind else {
                    self.err_help(
                        "E0364",
                        self.ast.expr(a.value).span,
                        "`clear` takes the flag to clear, such as `.UIF`",
                        "write `reg.clear(.FLAG)`",
                    );
                    self.check_expr(a.value, None);
                    return Ty::Err;
                };
                let fspan = self.ast.expr(a.value).span;
                let Some(f) = reg.fields.iter().find(|f| f.name == fname.as_str()) else {
                    let msg = format!("register `{name}` has no field `{fname}`");
                    self.err("E0360", fspan, msg);
                    return Ty::Err;
                };
                if f.access != Access::WriteOneToClear {
                    let msg = format!("field `{fname}` is not a write-one-to-clear flag");
                    self.err_help(
                        "E0362",
                        fspan,
                        msg,
                        "only `w1c` fields have `clear`; use `write` or `modify`",
                    );
                    return Ty::Err;
                }
                let mask = width_mask(f.bit_width) << f.bit_offset;
                ret(Ty::Void, self, RegOp::Clear { mask })
            }
        }
    }

    fn no_args(&mut self, args: &[Arg], span: Span, what: &str) {
        if !args.is_empty() {
            self.err("E0364", span, format!("`{what}` takes no arguments"));
            self.skip_args(args);
        }
    }

    fn skip_args(&mut self, args: &[Arg]) {
        for a in args {
            if !matches!(
                self.ast.expr(a.value).kind,
                ExprKind::AnonStruct(_) | ExprKind::EnumShorthand(_)
            ) {
                self.check_expr(a.value, None);
            }
        }
    }

    /// The `.{ FIELD: value }` argument of `write` and `modify`.
    fn reg_struct_arg(
        &mut self,
        args: &[Arg],
        span: Span,
        what: &str,
    ) -> Option<Vec<(String, Span, ExprId)>> {
        let help = format!("write `reg.{what}(.{{ FIELD: value }})`");
        let [a] = args else {
            self.err_help(
                "E0364",
                span,
                format!("`{what}` takes one `.{{ FIELD: value }}` argument"),
                help,
            );
            self.skip_args(args);
            return None;
        };
        let ExprKind::AnonStruct(fields) = &self.ast.expr(a.value).kind else {
            let sp = self.ast.expr(a.value).span;
            self.err_help(
                "E0364",
                sp,
                format!("`{what}` takes one `.{{ FIELD: value }}` argument"),
                help,
            );
            self.check_expr(a.value, None);
            return None;
        };
        let mut out = Vec::new();
        for f in fields {
            match f.value {
                Some(v) => out.push((f.name.name.clone(), f.name.span, v)),
                None => {
                    self.err_help(
                        "E0364",
                        f.name.span,
                        "give each field a value",
                        help.clone(),
                    );
                    return None;
                }
            }
        }
        Some(out)
    }

    /// Checks a value written to a field: an integer that fits its width, or a `bool` for one bit.
    fn check_field_value(&mut self, value: ExprId, f: &Field) {
        let want = Ty::int(false, f.bit_width.min(64) as u8);
        let t = self.check_expr(value, Some(&want));
        if f.bit_width == 1 && t == Ty::Bool {
            return;
        }
        self.coerce_expr(value, &t, &want);
    }
}

/// The type a field has when read: `bool` for one bit, otherwise an unsigned integer of its width.
pub(crate) fn field_ty(f: &Field) -> Ty {
    if f.bit_width == 1 {
        Ty::Bool
    } else {
        Ty::int(false, f.bit_width.min(64) as u8)
    }
}

pub(crate) fn width_mask(bits: u32) -> u64 {
    if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    }
}
