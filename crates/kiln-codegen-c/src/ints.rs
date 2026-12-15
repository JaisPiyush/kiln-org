//! Integer semantics in C.
//!
//! Every integer type Kiln has (`u1` to `u64`, `i1` to `i64`) lives in the next C type up and
//! keeps its value inside its own range. Arithmetic that leaves the range panics. Nothing here
//! relies on undefined behaviour: signed values are widened before they are added, and the
//! Cortex-M0 has no 64-bit multiply or divide, so those go through the runtime.
//!
//! The helpers are generated on demand, one family per integer type the program uses.

/// The fixed text that starts every generated file.
pub const PRELUDE: &str = r#"#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define KN_UNUSED __attribute__((unused))
#define KN_INLINE static inline __attribute__((unused))
#define kn_unreachable() __builtin_unreachable()

/* Provided by the runtime. */
extern void kn_panic(const char *msg) __attribute__((noreturn));
extern void kn_panic_bytes(const uint8_t *p, uint32_t n) __attribute__((noreturn));
extern void kn_print_bytes(const uint8_t *p, uint32_t n);
extern void kn_print_cstr(const char *s);
extern void kn_print_nl(void);
extern uint32_t kn_mock_read(uint32_t addr, uint32_t bits, uint32_t reset);
extern uint32_t kn_mock_peek(uint32_t addr, uint32_t bits, uint32_t reset);
extern uint32_t kn_mock_reads(uint32_t addr);
extern uint32_t kn_mock_writes(uint32_t addr);
extern uint32_t kn_mock_last_write(uint32_t addr);
extern void kn_mock_write(uint32_t addr, uint32_t bits, uint32_t value);
extern void kn_rt_timer_start(void);
extern uint32_t kn_rt_millis(void);
extern void kn_rt_wfi(void);
extern void kn_rt_delay_us(uint32_t us);
extern void kn_print_u64(uint64_t v, uint32_t base, uint32_t width, char fill, bool upper);
extern void kn_print_i64(int64_t v, uint32_t width, char fill);
extern void kn_print_bool(bool b);
extern uint64_t kn_udiv64(uint64_t n, uint64_t d);
extern uint64_t kn_urem64(uint64_t n, uint64_t d);
extern int64_t kn_sdiv64(int64_t a, int64_t b);
extern int64_t kn_srem64(int64_t a, int64_t b);
extern bool kn_umul64(uint64_t a, uint64_t b, uint64_t *out);

/* Checked indexing and shifting. */
KN_INLINE uint32_t kn_idx_u(uint64_t i, uint32_t len)
{
    if (i >= len) {
        kn_panic("index out of bounds");
    }
    return (uint32_t)i;
}

KN_INLINE uint32_t kn_idx_s(int64_t i, uint32_t len)
{
    if (i < 0 || (uint64_t)i >= len) {
        kn_panic("index out of bounds");
    }
    return (uint32_t)i;
}

KN_INLINE void kn_check_range(uint32_t lo, uint32_t hi, uint32_t len)
{
    if (lo > hi || hi > len) {
        kn_panic("slice range out of bounds");
    }
}

KN_INLINE uint32_t kn_shamt_u(uint64_t n, uint32_t bits)
{
    if (n >= bits) {
        kn_panic("shift amount too large");
    }
    return (uint32_t)n;
}

KN_INLINE uint32_t kn_shamt_s(int64_t n, uint32_t bits)
{
    if (n < 0 || (uint64_t)n >= bits) {
        kn_panic("shift amount out of range");
    }
    return (uint32_t)n;
}

/* Sign extension from an odd width. */
KN_INLINE int32_t kn_sext32(uint32_t x, uint32_t bits)
{
    if (bits >= 32) {
        return (int32_t)x;
    }
    uint32_t m = (uint32_t)1 << (bits - 1);
    x &= (m << 1) - 1;
    return (int32_t)((x ^ m) - m);
}

KN_INLINE int64_t kn_sext64(uint64_t x, uint32_t bits)
{
    if (bits >= 64) {
        return (int64_t)x;
    }
    uint64_t m = (uint64_t)1 << (bits - 1);
    x &= (m << 1) - 1;
    return (int64_t)((x ^ m) - m);
}

/* Multiplication with overflow detection, in 32-bit pieces. */
KN_INLINE bool kn_umul32(uint32_t a, uint32_t b, uint32_t *out)
{
    uint32_t al = a & 0xFFFFu, ah = a >> 16;
    uint32_t bl = b & 0xFFFFu, bh = b >> 16;
    if (ah != 0 && bh != 0) {
        *out = 0;
        return true;
    }
    uint32_t cross = ah * bl + al * bh; /* one term is zero */
    uint32_t low = al * bl;
    bool overflow = cross > 0xFFFFu;
    uint32_t sum = (cross << 16) + low;
    if (sum < low) {
        overflow = true;
    }
    *out = sum;
    return overflow;
}

KN_INLINE bool kn_smul32(int32_t a, int32_t b, int32_t *out)
{
    uint32_t ua = a < 0 ? 0u - (uint32_t)a : (uint32_t)a;
    uint32_t ub = b < 0 ? 0u - (uint32_t)b : (uint32_t)b;
    uint32_t p;
    bool overflow = kn_umul32(ua, ub, &p);
    bool neg = (a < 0) != (b < 0);
    if (overflow || p > (neg ? 0x80000000u : 0x7FFFFFFFu)) {
        *out = 0;
        return true;
    }
    *out = neg ? (int32_t)(0u - p) : (int32_t)p;
    return false;
}

KN_INLINE bool kn_smul64(int64_t a, int64_t b, int64_t *out)
{
    uint64_t ua = a < 0 ? 0 - (uint64_t)a : (uint64_t)a;
    uint64_t ub = b < 0 ? 0 - (uint64_t)b : (uint64_t)b;
    uint64_t p;
    bool overflow = kn_umul64(ua, ub, &p);
    bool neg = (a < 0) != (b < 0);
    if (overflow || p > (neg ? (uint64_t)INT64_MAX + 1 : (uint64_t)INT64_MAX)) {
        *out = 0;
        return true;
    }
    *out = neg ? (int64_t)(0 - p) : (int64_t)p;
    return false;
}
"#;

/// The C type that stores an integer of this width.
pub fn container(signed: bool, bits: u8) -> &'static str {
    match (signed, bits) {
        (false, 0..=8) => "uint8_t",
        (false, 9..=16) => "uint16_t",
        (false, 17..=32) => "uint32_t",
        (false, _) => "uint64_t",
        (true, 0..=8) => "int8_t",
        (true, 9..=16) => "int16_t",
        (true, 17..=32) => "int32_t",
        (true, _) => "int64_t",
    }
}

/// The width in bits of the C container, which differs from `bits` for odd widths.
pub fn container_bits(bits: u8) -> u32 {
    match bits {
        0..=8 => 8,
        9..=16 => 16,
        17..=32 => 32,
        _ => 64,
    }
}

/// A short name for helpers: `u8`, `i12`.
pub fn tag(signed: bool, bits: u8) -> String {
    format!("{}{}", if signed { 'i' } else { 'u' }, bits)
}

/// The smallest and largest value of an integer type.
pub fn range(signed: bool, bits: u8) -> (i128, i128) {
    kiln_check::int_range(signed, bits)
}

/// An integer constant of exactly the given type.
pub fn literal(signed: bool, bits: u8, v: i128) -> String {
    let c = container(signed, bits);
    let body = c_number(signed, container_bits(bits), v);
    format!("(({c}){body})")
}

/// A C integer constant for `v` that has the type of an integer `cbits` wide.
fn c_number(signed: bool, cbits: u32, v: i128) -> String {
    if cbits == 64 {
        if signed {
            if v == i64::MIN as i128 {
                return "(-INT64_C(9223372036854775807) - 1)".into();
            }
            return if v < 0 {
                format!("(-INT64_C({}))", -v)
            } else {
                format!("INT64_C({v})")
            };
        }
        return format!("UINT64_C({v})");
    }
    if signed {
        if v == i32::MIN as i128 {
            return "(-2147483647 - 1)".into();
        }
        if v < 0 {
            format!("({v})")
        } else {
            format!("{v}")
        }
    } else {
        format!("{v}u")
    }
}

/// Which arithmetic strategy a width needs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    /// Up to 16 bits: everything is exact in 32-bit arithmetic.
    Small,
    /// 17 to 31 bits: add and subtract are exact in 32 bits, multiply needs the 32-bit helper.
    Mid,
    /// Exactly 32 or 64 bits: use the compiler's overflow builtins.
    Native,
    /// 33 to 63 bits: exact in 64-bit add and subtract, multiply goes through the runtime.
    Wide,
}

fn class(bits: u8) -> Class {
    match bits {
        0..=16 => Class::Small,
        17..=31 => Class::Mid,
        32 | 64 => Class::Native,
        _ => Class::Wide,
    }
}

/// The wide type used for exact intermediate arithmetic.
fn wide(signed: bool, bits: u8) -> &'static str {
    match (signed, bits <= 31) {
        (true, true) => "int32_t",
        (false, true) => "uint32_t",
        (true, false) => "int64_t",
        (false, false) => "uint64_t",
    }
}

/// The C definition of helper `op` for the given integer type; the helper's name is
/// `kn_<op>_<tag>`. `op` is one of: addtry subtry multry add sub mul div rem neg addsat subsat
/// mulsat shl shr.
pub fn helper(op: &str, signed: bool, bits: u8) -> Option<String> {
    let t = container(signed, bits);
    let g = tag(signed, bits);
    let (lo, hi) = range(signed, bits);
    let cb = container_bits(bits);
    let w = wide(signed, bits);
    let wb = if bits <= 31 { 32 } else { 64 };
    let min = c_number(signed, wb, lo);
    let max = c_number(signed, wb, hi);
    let cls = class(bits);
    let panic_ovf = "kn_panic(\"integer overflow\");";
    let text = match op {
        "addtry" | "subtry" => {
            let (builtin, sym, unsigned_check) = if op == "addtry" {
                ("__builtin_add_overflow", "+", "w > MAX")
            } else {
                ("__builtin_sub_overflow", "-", "a < b")
            };
            if cls == Class::Native {
                format!(
                    "KN_INLINE bool kn_{op}_{g}({t} a, {t} b, {t} *r)\n{{\n    return {builtin}(a, b, r);\n}}\n"
                )
            } else if signed {
                format!(
                    "KN_INLINE bool kn_{op}_{g}({t} a, {t} b, {t} *r)\n{{\n    {w} w = ({w})a {sym} ({w})b;\n    *r = ({t})w;\n    return w < {min} || w > {max};\n}}\n"
                )
            } else if op == "addtry" {
                let check = unsigned_check.replace("MAX", &max);
                format!(
                    "KN_INLINE bool kn_{op}_{g}({t} a, {t} b, {t} *r)\n{{\n    {w} w = ({w})a + ({w})b;\n    *r = ({t})w;\n    return {check};\n}}\n"
                )
            } else {
                format!(
                    "KN_INLINE bool kn_{op}_{g}({t} a, {t} b, {t} *r)\n{{\n    *r = ({t})(({w})a - ({w})b);\n    return a < b;\n}}\n"
                )
            }
        }
        "multry" => {
            let body = match (cls, signed) {
                (Class::Small, true) => format!(
                    "    int32_t w = (int32_t)a * (int32_t)b;\n    *r = ({t})w;\n    return w < {min} || w > {max};"
                ),
                (Class::Small, false) => format!(
                    "    uint32_t w = (uint32_t)a * (uint32_t)b;\n    *r = ({t})w;\n    return w > {max};"
                ),
                (Class::Mid | Class::Native, true) if bits <= 32 => format!(
                    "    int32_t w;\n    bool o = kn_smul32((int32_t)a, (int32_t)b, &w);\n    *r = ({t})w;\n    return o || w < {min} || w > {max};"
                ),
                (Class::Mid | Class::Native, false) if bits <= 32 => format!(
                    "    uint32_t w;\n    bool o = kn_umul32((uint32_t)a, (uint32_t)b, &w);\n    *r = ({t})w;\n    return o || w > {max};"
                ),
                (_, true) => format!(
                    "    int64_t w;\n    bool o = kn_smul64((int64_t)a, (int64_t)b, &w);\n    *r = ({t})w;\n    return o || w < {min} || w > {max};"
                ),
                (_, false) => format!(
                    "    uint64_t w;\n    bool o = kn_umul64((uint64_t)a, (uint64_t)b, &w);\n    *r = ({t})w;\n    return o || w > {max};"
                ),
            };
            format!("KN_INLINE bool kn_multry_{g}({t} a, {t} b, {t} *r)\n{{\n{body}\n}}\n")
        }
        "add" | "sub" | "mul" => format!(
            "KN_INLINE {t} kn_{op}_{g}({t} a, {t} b)\n{{\n    {t} r;\n    if (kn_{op}try_{g}(a, b, &r)) {{\n        {panic_ovf}\n    }}\n    return r;\n}}\n"
        ),
        "neg" => {
            if !signed {
                return None;
            }
            format!(
                "KN_INLINE {t} kn_neg_{g}({t} a)\n{{\n    if (a == ({t}){}) {{\n        {panic_ovf}\n    }}\n    return ({t})-a;\n}}\n",
                c_number(true, wb, lo)
            )
        }
        "div" | "rem" => {
            let is_div = op == "div";
            let zero = "kn_panic(\"division by zero\");";
            let body = match (cb, signed) {
                (8..=32, false) => {
                    let sym = if is_div { "/" } else { "%" };
                    format!("    return ({t})((uint32_t)a {sym} (uint32_t)b);")
                }
                (8..=32, true) => {
                    let sym = if is_div { "/" } else { "%" };
                    let minus_one = if is_div {
                        format!("return kn_neg_{g}(a);")
                    } else {
                        format!("return ({t})0;")
                    };
                    format!(
                        "    if (b == -1) {{\n        {minus_one}\n    }}\n    return ({t})((int32_t)a {sym} (int32_t)b);"
                    )
                }
                (_, false) => {
                    let f = if is_div { "kn_udiv64" } else { "kn_urem64" };
                    format!("    return ({t}){f}(a, b);")
                }
                (_, true) => {
                    let f = if is_div { "kn_sdiv64" } else { "kn_srem64" };
                    let minus_one = if is_div {
                        format!("return kn_neg_{g}(a);")
                    } else {
                        format!("return ({t})0;")
                    };
                    format!(
                        "    if (b == -1) {{\n        {minus_one}\n    }}\n    return ({t}){f}(a, b);"
                    )
                }
            };
            format!(
                "KN_INLINE {t} kn_{op}_{g}({t} a, {t} b)\n{{\n    if (b == 0) {{\n        {zero}\n    }}\n{body}\n}}\n"
            )
        }
        "addsat" | "subsat" | "mulsat" => {
            let base = &op[..3];
            let limit = match (base, signed) {
                ("add", true) => format!("(b < 0) ? ({t}){min} : ({t}){max}"),
                ("sub", true) => format!("(b > 0) ? ({t}){min} : ({t}){max}"),
                ("mul", true) => format!("((a < 0) != (b < 0)) ? ({t}){min} : ({t}){max}"),
                ("sub", false) => format!("({t})0"),
                _ => format!("({t}){max}"),
            };
            format!(
                "KN_INLINE {t} kn_{op}_{g}({t} a, {t} b)\n{{\n    {t} r;\n    if (kn_{base}try_{g}(a, b, &r)) {{\n        return {limit};\n    }}\n    return r;\n}}\n"
            )
        }
        "shl" => {
            let mask = (1i128 << bits.min(64)) - 1;
            let body = match (cb, signed) {
                (8..=32, false) => format!(
                    "    return ({t})(((uint32_t)a << n) & {});",
                    c_number(false, 32, mask)
                ),
                (8..=32, true) => {
                    format!("    return ({t})kn_sext32((uint32_t)(int32_t)a << n, {bits});")
                }
                (_, false) => {
                    if bits == 64 {
                        format!("    return ({t})((uint64_t)a << n);")
                    } else {
                        format!(
                            "    return ({t})(((uint64_t)a << n) & {});",
                            c_number(false, 64, mask)
                        )
                    }
                }
                (_, true) => format!("    return ({t})kn_sext64((uint64_t)a << n, {bits});"),
            };
            format!("KN_INLINE {t} kn_shl_{g}({t} a, uint32_t n)\n{{\n{body}\n}}\n")
        }
        "shr" => format!(
            "KN_INLINE {t} kn_shr_{g}({t} a, uint32_t n)\n{{\n    return ({t})(a >> n);\n}}\n"
        ),
        "not" => {
            let body = if !signed && u32::from(bits) != cb {
                let u = if cb == 64 { "uint64_t" } else { "uint32_t" };
                format!(
                    "    return ({t})(~({u})a & {});",
                    c_number(false, 32.max(cb), (1i128 << bits) - 1)
                )
            } else {
                format!("    return ({t})~a;")
            };
            format!("KN_INLINE {t} kn_not_{g}({t} a)\n{{\n{body}\n}}\n")
        }
        _ => return None,
    };
    Some(text)
}

/// The helpers an operation needs defined before it, in order.
pub fn dependencies(op: &str) -> &'static [&'static str] {
    match op {
        "add" => &["addtry"],
        "sub" => &["subtry"],
        "mul" => &["multry"],
        "addsat" => &["addtry"],
        "subsat" => &["subtry"],
        "mulsat" => &["multry"],
        "div" | "rem" => &["neg"],
        _ => &[],
    }
}
