//! `println` and `log`: string interpolation turned into a run of print calls.

use crate::Gen;
use kiln_check::Ty;
use kiln_syntax::ast::*;

/// How an interpolated value is laid out: `{x:08x}` is zero-padded, 8 wide, in hex.
struct Spec {
    fill: char,
    width: u32,
    base: u32,
    upper: bool,
}

fn parse_spec(s: &str) -> Option<Spec> {
    let mut rest = s;
    let mut fill = ' ';
    if rest.starts_with('0') && rest.len() > 1 {
        fill = '0';
        rest = &rest[1..];
    }
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let width = if digits.is_empty() {
        0
    } else {
        digits.parse().ok()?
    };
    rest = &rest[digits.len()..];
    let (base, upper) = match rest {
        "" | "d" => (10, false),
        "x" => (16, false),
        "X" => (16, true),
        "b" => (2, false),
        "o" => (8, false),
        _ => return None,
    };
    Some(Spec {
        fill,
        width,
        base,
        upper,
    })
}

/// A Rust string as the inside of a C string literal.
pub(crate) fn c_escape(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            0x20..=0x7E if b != b'?' => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out
}

impl Gen<'_> {
    /// `println(x)` and `log.level(x)`.
    pub(crate) fn print_call(&mut self, args: &[Arg], level: Option<&str>) {
        if let Some(l) = level {
            self.line(&format!("kn_print_cstr(\"[{l}] \");"));
        }
        if let Some(a) = args.first() {
            self.print_expr(a.value);
        }
        self.line("kn_print_nl();");
    }

    fn print_expr(&mut self, e: ExprId) {
        let ast = self.ast;
        match &ast.expr(e).kind {
            ExprKind::Paren(x) => self.print_expr(*x),
            ExprKind::Str { parts, c: false } => {
                for p in parts {
                    match p {
                        StrPart::Lit(s) => self.print_text(s),
                        StrPart::Interp {
                            expr: ExprIdOrErr::Ok(x),
                            spec,
                        } => self.print_value(*x, spec.as_deref()),
                        StrPart::Interp { .. } => {}
                    }
                }
            }
            ExprKind::RawStr(s) => self.print_text(s),
            _ => self.print_value(e, None),
        }
    }

    fn print_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if s.contains('\0') {
            let lit = self.str_literal(s);
            self.line(&format!("kn_print_bytes({lit}.ptr, {lit}.len);"));
        } else {
            self.line(&format!("kn_print_cstr(\"{}\");", c_escape(s)));
        }
    }

    fn print_value(&mut self, e: ExprId, spec: Option<&str>) {
        self.span = self.ast.expr(e).span;
        let t = self.ty_of(e);
        let sp = match spec {
            None => Some(Spec {
                fill: ' ',
                width: 0,
                base: 10,
                upper: false,
            }),
            Some(s) => parse_spec(s),
        };
        let Some(sp) = sp else {
            self.unsupported("this format specifier");
            return;
        };
        let v = self.rv(e);
        let fill = if sp.fill == '0' { "'0'" } else { "' '" };
        match &t {
            Ty::Int { signed, bits } => {
                if *signed && sp.base == 10 {
                    self.line(&format!(
                        "kn_print_i64((int64_t){v}, {}u, {fill});",
                        sp.width
                    ));
                } else {
                    let arg = if *signed {
                        // Hex and binary show the bits of the value, not a minus sign.
                        let u = match crate::ints::container_bits(*bits) {
                            8 => "uint8_t",
                            16 => "uint16_t",
                            32 => "uint32_t",
                            _ => "uint64_t",
                        };
                        let mask = if *bits < 64 {
                            (1u128 << bits) - 1
                        } else {
                            u64::MAX as u128
                        };
                        format!("((uint64_t)({u}){v} & UINT64_C({mask}))")
                    } else {
                        format!("(uint64_t){v}")
                    };
                    self.line(&format!(
                        "kn_print_u64({arg}, {}u, {}u, {fill}, {});",
                        sp.base, sp.width, sp.upper
                    ));
                }
            }
            Ty::IntLit => self.line(&format!(
                "kn_print_i64((int64_t){v}, {}u, {fill});",
                sp.width
            )),
            Ty::Bool => self.line(&format!("kn_print_bool({v});")),
            Ty::ErrorSet(_) | Ty::ErrorLit(_) => {
                self.line(&format!("kn_print_cstr(kn_err_name({v}));"));
            }
            Ty::Enum(d) => {
                let name = self.enum_name_helper(*d);
                self.line(&format!("kn_print_cstr({name}({v}));"));
            }
            Ty::Slice(inner, _) if **inner == Ty::u8() => {
                let tmp = self.spill(&t, &v);
                self.line(&format!("kn_print_bytes({tmp}.ptr, {tmp}.len);"));
            }
            _ => self.unsupported("printing a value of this type"),
        }
    }

    /// A function that returns an enum variant's name.
    fn enum_name_helper(&mut self, d: usize) -> String {
        let def = self.ck.enums[d].clone();
        let name = format!("kn_name_{}", def.name);
        if self.helper_done.insert(name.clone()) {
            let c = self.ctype(&kiln_check::Ty::Enum(d));
            let mut text = format!("KN_INLINE const char *{name}({c} v)\n{{\n    switch (v) {{\n");
            for v in &def.variants {
                text.push_str(&format!(
                    "    case KN_{}_{v}:\n        return \"{v}\";\n",
                    def.name
                ));
            }
            text.push_str("    default:\n        return \"?\";\n    }\n}\n\n");
            self.helpers.push_str(&text);
        }
        name
    }
}
