//! Pin operations for the RP2040 board layer (ADR 0019). Each is a small C function that does
//! what the register code in `examples/blinky.kn` does, so a pin costs no more than by hand.

use crate::Gen;
use kiln_check::PinMethod;
use kiln_syntax::ast::{ExprId, ExprKind};

const RESETS: u32 = 0x4000_C000;
const IO_BANK0: u32 = 0x4001_4000;
const SIO: u32 = 0xD000_0000;

impl Gen<'_> {
    fn reg_macros(&mut self) {
        if !self.helper_done.insert("pin_regs".into()) {
            return;
        }
        // Under `kiln test` the registers are the host's model, and nothing resets.
        let (rd, wr) = if self.mocked() {
            (
                "kn_mock_read((uint32_t)(a), 32u, 0u)",
                "kn_mock_write((uint32_t)(a), 32u, (v))",
            )
        } else {
            (
                "(*(volatile uint32_t *)(uintptr_t)(a))",
                "(*(volatile uint32_t *)(uintptr_t)(a) = (v))",
            )
        };
        self.helpers.push_str(&format!(
            "#define KN_RD(a) {rd}\n#define KN_WR(a, v) {wr}\n"
        ));
    }

    fn pin_helper(&mut self, m: PinMethod) -> &'static str {
        self.reg_macros();
        let (name, body) = match m {
            PinMethod::IntoAlt(_) => {
                let wait = if self.mocked() {
                    String::new()
                } else {
                    format!(
                        "    while ((KN_RD(0x{:x}u) & 0x120u) != 0x120u) {{\n    }}\n",
                        RESETS + 8
                    )
                };
                (
                    "kn_pin_into_alt",
                    format!(
                        "    KN_WR(0x{r:x}u, KN_RD(0x{r:x}u) & ~0x120u);\n{wait}    KN_WR(0x{sio:x}u, 1u << n); /* stop driving from the SIO block */\n    KN_WR(0x{io:x}u + 8u * n + 4u, f); /* FUNCSEL: the peripheral's function */\n",
                        r = RESETS,
                        io = IO_BANK0,
                        sio = SIO + 0x28,
                    ),
                )
            }
            PinMethod::IntoOutput | PinMethod::IntoInput => {
                let oe = if m == PinMethod::IntoOutput {
                    0x24
                } else {
                    0x28
                };
                let name = if m == PinMethod::IntoOutput {
                    "kn_pin_into_output"
                } else {
                    "kn_pin_into_input"
                };
                let wait = if self.mocked() {
                    String::new()
                } else {
                    format!(
                        "    while ((KN_RD(0x{:x}u) & 0x120u) != 0x120u) {{\n    }}\n",
                        RESETS + 8
                    )
                };
                (
                    name,
                    format!(
                        "    /* Release IO_BANK0 (bit 5) and PADS_BANK0 (bit 8) from reset. */\n    KN_WR(0x{r:x}u, KN_RD(0x{r:x}u) & ~0x120u);\n{wait}    KN_WR(0x{io:x}u + 8u * n + 4u, 5u); /* FUNCSEL 5: driven by the SIO block */\n    KN_WR(0x{sio:x}u, 1u << n);\n",
                        r = RESETS,
                        io = IO_BANK0,
                        sio = SIO + oe,
                    ),
                )
            }
            PinMethod::Toggle => (
                "kn_pin_toggle",
                format!("    KN_WR(0x{:x}u, 1u << n);\n", SIO + 0x1c),
            ),
            PinMethod::SetHigh => (
                "kn_pin_set_high",
                format!("    KN_WR(0x{:x}u, 1u << n);\n", SIO + 0x14),
            ),
            PinMethod::SetLow => (
                "kn_pin_set_low",
                format!("    KN_WR(0x{:x}u, 1u << n);\n", SIO + 0x18),
            ),
            PinMethod::IsHigh | PinMethod::IsLow => {
                let name = if m == PinMethod::IsHigh {
                    "kn_pin_is_high"
                } else {
                    "kn_pin_is_low"
                };
                let neg = if m == PinMethod::IsHigh { "" } else { "!" };
                if self.helper_done.insert(name.into()) {
                    self.helpers.push_str(&format!(
                        "static bool {name}(uint8_t n)\n{{\n    return {neg}((KN_RD(0x{:x}u) >> n) & 1u);\n}}\n\n",
                        SIO + 4
                    ));
                }
                return name;
            }
        };
        if self.helper_done.insert(name.into()) {
            let ret = "void";
            let params = if name == "kn_pin_into_alt" {
                "uint8_t n, uint32_t f"
            } else {
                "uint8_t n"
            };
            self.helpers
                .push_str(&format!("static {ret} {name}({params})\n{{\n{body}}}\n\n"));
        }
        name
    }

    /// `pin.method()` where the receiver is a pin.
    pub(crate) fn pin_call(&mut self, e: ExprId, callee: ExprId, want: bool) -> String {
        let Some(&(_, m)) = self.ck.pin_ops.get(&e.0) else {
            self.unsupported("this pin operation");
            return "0".into();
        };
        let ExprKind::Field { base, .. } = &self.ast.expr(callee).kind else {
            self.unsupported("this pin operation");
            return "0".into();
        };
        let pin = self.rv(*base);
        let f = self.pin_helper(m);
        let call = match m {
            PinMethod::IntoAlt(func) => format!("{f}({pin}, {func}u)"),
            _ => format!("{f}({pin})"),
        };
        match m {
            PinMethod::IntoOutput
            | PinMethod::IntoInput
            | PinMethod::IntoAlt(_)
            | PinMethod::IsHigh
            | PinMethod::IsLow => {
                if want || matches!(m, PinMethod::IsHigh | PinMethod::IsLow) {
                    // The helper has a side effect for `into_*`, so write it as a statement and
                    // leave the pin's number behind.
                    if matches!(
                        m,
                        PinMethod::IntoOutput | PinMethod::IntoInput | PinMethod::IntoAlt(_)
                    ) {
                        self.line(&format!("{call};"));
                        return pin;
                    }
                    return call;
                }
                self.line(&format!("(void){call};"));
                String::new()
            }
            _ => {
                self.line(&format!("{call};"));
                String::new()
            }
        }
    }
}
