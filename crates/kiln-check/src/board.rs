//! The board layer: `import board.rp2040.Peripherals`, pins whose type is their mode, and the
//! rule that a pin is used once (ADR 0019).

use crate::*;

/// The pins of the RP2040: GP0 to GP29.
const PINS: u8 = 30;

impl Checker<'_> {
    /// Finds the names that `import board.…` brings in.
    pub(crate) fn collect_board(&mut self) {
        let ast = self.ast;
        for imp in &self.parsed.file.imports {
            let ImportKind::Kiln { path, set, alias } = &imp.kind else {
                continue;
            };
            if path.first().is_none_or(|p| p.name != "board") {
                continue;
            }
            // `import board.rp2040.Peripherals` names the chip; `import board.{Peripherals, LED}`
            // means whichever board `kiln.toml` selects. Other chips stay unchecked.
            let chip_form = path.get(1).is_some_and(|c| c.name == "rp2040");
            let board_form = !chip_form && self.board_pins.is_some();
            if !chip_form && !board_form {
                continue;
            }
            let rest = if chip_form { 2 } else { 1 };
            let mut names: Vec<(&Ident, Option<&Ident>)> = Vec::new();
            match (path.get(rest), set) {
                (Some(n), None) => names.push((n, alias.as_ref())),
                (None, Some(set)) => {
                    names.extend(set.iter().map(|i| (&i.name, i.alias.as_ref())));
                }
                _ => {
                    self.err_help(
                        "E0394",
                        path[0].span,
                        "name what to import from the board",
                        "write `import board.Peripherals` or `import board.{Peripherals, LED}`",
                    );
                    continue;
                }
            }
            for (n, a) in names {
                if n.name == "Peripherals" {
                    self.board_names
                        .insert(a.map_or_else(|| n.name.clone(), |a| a.name.clone()));
                } else if board_form && self.board_pins.as_ref().is_some_and(|p| p.contains_key(&n.name)) {
                    // A board's own name for a pin: `p.LED` is `p.GP25`.
                } else {
                    let msg = format!("the board has no `{}`", n.name);
                    let help = match &self.board_pins {
                        Some(p) if board_form => {
                            let names: Vec<&str> = p.keys().map(String::as_str).collect();
                            format!("this board has Peripherals and {}", names.join(", "))
                        }
                        _ => "v0 has `Peripherals`".to_string(),
                    };
                    self.err_help("E0394", n.span, msg, help);
                }
            }
        }
        let _ = ast;
    }

    /// `p.GP25`: the pin, taken from the peripherals. Each pin can be taken once per function.
    pub(crate) fn board_field(&mut self, name: &str, span: Span) -> Ty {
        // A board's name for a pin is a second name for the same field, so taking either
        // takes both: both end up as the same pin number.
        let n = self
            .board_pins
            .as_ref()
            .and_then(|b| b.get(name).copied())
            .or_else(|| {
                name.strip_prefix("GP")
                    .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|d| d.parse::<u8>().ok())
                    .filter(|n| *n < PINS)
            });
        let Some(n) = n else {
            let msg = format!("the board has no pin `{name}`");
            self.err_help("E0394", span, msg, "the pins are GP0 to GP29, and the board's own names for them");
            return Ty::Err;
        };
        if self.pin_uses.contains_key(&n) {
            let msg = format!("GP{n} is already used");
            self.err_help(
                "E0412",
                span,
                msg,
                "a pin can be taken once: pick a free pin, or hand the first one on instead of taking it again",
            );
            return Ty::Err;
        }
        self.pin_uses.insert(n, span);
        Ty::Pin(n, PinMode::Free)
    }

    /// `pin.into_output()`, `led.toggle()` and the rest.
    pub(crate) fn pin_member(&mut self, n: u8, mode: PinMode, name: &str, span: Span) -> Ty {
        use PinMethod::*;
        let m = match name {
            "into_output" => IntoOutput,
            "into_input" => IntoInput,
            "into_alt" => IntoAlt(0),
            "toggle" => Toggle,
            "set_high" => SetHigh,
            "set_low" => SetLow,
            "is_high" => IsHigh,
            "is_low" => IsLow,
            _ => {
                let msg = format!("a pin has no member `{name}`");
                self.err_help(
                    "E0394",
                    span,
                    msg,
                    "pins have into_output, into_input, into_alt, toggle, set_high, set_low, is_high and is_low",
                );
                return Ty::Err;
            }
        };
        let ok = match m {
            IntoOutput | IntoInput | IntoAlt(_) => true,
            Toggle | SetHigh | SetLow => mode == PinMode::Output,
            IsHigh | IsLow => mode == PinMode::Input,
        };
        if !ok {
            let need = if matches!(m, IsHigh | IsLow) {
                "an input"
            } else {
                "an output"
            };
            let msg = format!("`{name}` needs {need}, but GP{n} is {}", mode.name());
            let help = if matches!(m, IsHigh | IsLow) {
                "set the pin up first with `into_input()`"
            } else {
                "set the pin up first with `into_output()`"
            };
            self.err_help("E0395", span, msg, help);
            return Ty::Err;
        }
        Ty::PinFn(n, mode, m)
    }

    pub(crate) fn pin_call(
        &mut self,
        e: ExprId,
        n: u8,
        _mode: PinMode,
        m: PinMethod,
        args: &[Arg],
    ) -> Ty {
        let span = self.span_of(e);
        let mut m = m;
        if let PinMethod::IntoAlt(_) = m {
            // The function number is part of the pin's type, so it has to be written out.
            let f = match args {
                [a] => match &self.ast.expr(a.value).kind {
                    ExprKind::Int(v) if *v <= 9 => Some(*v as u8),
                    _ => None,
                },
                _ => None,
            };
            let Some(f) = f else {
                self.err_help(
                    "E0398",
                    span,
                    "`into_alt` takes one function number from 0 to 9, written as a number",
                    "for example `p.GP0.into_alt(2)`; the RP2040 functions are 1 SPI, 2 UART, 3 I2C, 4 PWM, 5 SIO, 6 PIO0, 7 PIO1, 8 clock, 9 USB",
                );
                return Ty::Err;
            };
            m = PinMethod::IntoAlt(f);
        } else if !args.is_empty() {
            self.err("E0364", span, "a pin method takes no arguments");
        }
        self.pin_ops.insert(e.0, (n, m));
        match m {
            PinMethod::IntoAlt(f) => Ty::Pin(n, PinMode::Alt(f)),
            PinMethod::IntoOutput => Ty::Pin(n, PinMode::Output),
            PinMethod::IntoInput => Ty::Pin(n, PinMode::Input),
            PinMethod::Toggle | PinMethod::SetHigh | PinMethod::SetLow => Ty::Void,
            PinMethod::IsHigh | PinMethod::IsLow => Ty::Bool,
        }
    }
}
