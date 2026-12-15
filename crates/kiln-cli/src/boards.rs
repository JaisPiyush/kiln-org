//! Boards as code (ADR 0025): `boards/<name>/board.kn` names the chip and gives the board's pins
//! their own names. A project's own `boards/` folder is searched before the boards that ship
//! with `kiln`.

use kiln_syntax::ast::{ExprKind, ImportKind, ItemKind, MemberKind};
use std::collections::BTreeMap;
use std::path::Path;

const PICO: &str = include_str!("../../../boards/rp2040-pico/board.kn");

/// The boards that ship with `kiln`.
pub const BUILTIN: &[(&str, &str)] = &[("rp2040-pico", PICO)];

/// What a board file says that the compiler uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub name: String,
    /// The chip the board is built on, such as `rp2040`.
    pub chip: String,
    /// The board's names for chip pins (`LED` is pin 25).
    pub pins: BTreeMap<String, u8>,
}

/// Finds and reads the board called `name`.
pub fn load(name: &str, project_root: Option<&Path>) -> Result<Board, String> {
    let own = project_root.map(|r| r.join("boards").join(name).join("board.kn"));
    let text = match own.as_ref().filter(|p| p.is_file()) {
        Some(p) => std::fs::read_to_string(p)
            .map_err(|e| format!("cannot read {}: {e}", p.display()))?,
        None => BUILTIN
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, t)| (*t).to_string())
            .ok_or_else(|| {
                let names: Vec<&str> = BUILTIN.iter().map(|(n, _)| *n).collect();
                format!(
                    "target.board `{name}` is not a board: `kiln` has {}, and a project can add boards/{name}/board.kn",
                    names.join(", ")
                )
            })?,
    };
    parse(name, &text).map_err(|e| format!("boards/{name}/board.kn: {e}"))
}

/// Reads a board file. Only what the compiler needs is read: the chip from the import and the
/// pin names from `val NAME = chip.GPn`. The clock plan and `boot2` members are the chip's.
pub fn parse(name: &str, text: &str) -> Result<Board, String> {
    let parsed = kiln_syntax::parse(text);
    if let Some(d) = parsed.diags.first() {
        return Err(d.message.clone());
    }
    // `import chips.rp2040 as chip` names the chip module.
    let chip = parsed
        .file
        .imports
        .iter()
        .find_map(|i| match &i.kind {
            ImportKind::Kiln { path, alias, .. }
                if path.first().is_some_and(|p| p.name == "chips")
                    && alias.as_ref().is_some_and(|a| a.name == "chip") =>
            {
                path.get(1).map(|c| c.name.clone())
            }
            _ => None,
        })
        .ok_or("a board imports its chip as `import chips.<chip> as chip`")?;
    if !kiln_manifest::CHIPS.contains(&chip.as_str()) || chip == "qemu-m0" {
        return Err(format!("`chips.{chip}` is not a chip `kiln` knows"));
    }
    let mut pins = BTreeMap::new();
    let mut found = false;
    for &id in &parsed.file.items {
        let item = parsed.ast.item(id);
        let ItemKind::Struct(s) = &item.kind else {
            continue;
        };
        if !item
            .decorators
            .iter()
            .any(|d| d.path.len() == 1 && d.path[0].name == "board")
        {
            continue;
        }
        found = true;
        for m in &s.members {
            let MemberKind::Item(mid) = &m.kind else {
                continue;
            };
            let ItemKind::Const { name, value, .. } = &parsed.ast.item(*mid).kind else {
                continue;
            };
            if name.name == "clocks" {
                check_clocks(&parsed, *value)?;
                continue;
            }
            let ExprKind::Field { base, name: pin, .. } = &parsed.ast.expr(*value).kind else {
                continue;
            };
            let on_chip = matches!(&parsed.ast.expr(*base).kind,
                ExprKind::Ident { name, .. } if name == "chip");
            let Some(n) = pin_number(&pin.name) else {
                continue;
            };
            if !on_chip {
                continue;
            }
            if pin_number(&name.name).is_some() {
                return Err(format!(
                    "`{}` is a chip pin's own name; give the board name another spelling",
                    name.name
                ));
            }
            if name.name == "Peripherals" || pins.insert(name.name.clone(), n).is_some() {
                return Err(format!("`{}` is defined twice or reserved", name.name));
            }
        }
    }
    if !found {
        return Err("it has no struct marked `@board`".into());
    }
    Ok(Board {
        name: name.to_string(),
        chip,
        pins,
    })
}

/// What the RP2040 can run at in v0 (the spec's clock table): everything from the 12 MHz crystal.
const CLOCK_SETTINGS: &str = "xosc = 12 MHz, sys = 12 MHz, peri = 12 MHz, ref = 12 MHz";

/// `val clocks = comptime chip.clocks.solve(.{ xosc: 12.MHz, sys: 12.MHz })`: v0 knows one
/// setting, and asking for any other frequency is an error that lists it.
fn check_clocks(parsed: &kiln_syntax::Parsed, value: kiln_syntax::ast::ExprId) -> Result<(), String> {
    let mut e = parsed.ast.expr(value);
    if let ExprKind::Comptime(inner) = &e.kind {
        e = parsed.ast.expr(*inner);
    }
    let ExprKind::Call { callee, args } = &e.kind else {
        return Ok(());
    };
    let solves = matches!(&parsed.ast.expr(*callee).kind, ExprKind::Field { name, .. } if name.name == "solve");
    let Some(ExprKind::AnonStruct(fields)) = args.first().map(|a| &parsed.ast.expr(a.value).kind)
    else {
        return Ok(());
    };
    if !solves {
        return Ok(());
    }
    for f in fields {
        let key = f.name.name.as_str();
        if !["xosc", "sys", "peri", "ref"].contains(&key) {
            return Err(format!(
                "the clock `{key}` cannot be asked for; the RP2040 setting in v0 is {CLOCK_SETTINGS}"
            ));
        }
        let hz = f.value.and_then(|v| match &parsed.ast.expr(v).kind {
            ExprKind::Field { base, name, .. } => match (&parsed.ast.expr(*base).kind, name.name.as_str()) {
                (ExprKind::Int(n), "MHz") => n.checked_mul(1_000_000),
                (ExprKind::Int(n), "kHz") => n.checked_mul(1_000),
                (ExprKind::Int(n), "Hz") => Some(*n),
                _ => None,
            },
            _ => None,
        });
        if hz != Some(12_000_000) {
            return Err(format!(
                "no clock plan gives {key} = {}; the RP2040 setting in v0 is {CLOCK_SETTINGS}",
                hz.map_or("that value".to_string(), |h| format!("{} MHz", h as f64 / 1e6))
            ));
        }
    }
    Ok(())
}

/// `GP25` is pin 25.
fn pin_number(name: &str) -> Option<u8> {
    name.strip_prefix("GP")
        .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|d| d.parse::<u8>().ok())
        .filter(|n| *n < 30)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_pico_board_names_its_pins() {
        let b = load("rp2040-pico", None).unwrap();
        assert_eq!(b.chip, "rp2040");
        assert_eq!(b.pins["LED"], 25);
        assert_eq!(b.pins["BUTTON"], 15);
        assert_eq!(b.pins["UART_TX"], 0);
        assert_eq!(b.pins.len(), 4);
    }

    #[test]
    fn an_unknown_board_lists_the_known_ones() {
        let e = load("nope", None).unwrap_err();
        assert!(e.contains("rp2040-pico"), "{e}");
    }

    #[test]
    fn a_board_needs_the_marker_and_a_chip() {
        let e = parse("x", "import chips.rp2040 as chip\nstruct S {\n}\n").unwrap_err();
        assert!(e.contains("@board"), "{e}");
        let e = parse("x", "@board\nstruct S {\n}\n").unwrap_err();
        assert!(e.contains("chips."), "{e}");
        let e = parse("x", "import chips.avr as chip\n@board\nstruct S {\n}\n").unwrap_err();
        assert!(e.contains("avr"), "{e}");
    }

    #[test]
    fn only_the_12_mhz_clock_setting_exists_in_v0() {
        let board = |clocks: &str| {
            format!("import chips.rp2040 as chip\n@board\nstruct S {{\n    val clocks = comptime chip.clocks.solve({clocks})\n}}\n")
        };
        assert!(parse("x", &board(".{ xosc: 12.MHz, sys: 12.MHz }")).is_ok());
        let e = parse("x", &board(".{ xosc: 12.MHz, sys: 125.MHz }")).unwrap_err();
        assert!(e.contains("sys = 125 MHz") && e.contains("12 MHz"), "{e}");
        let e = parse("x", &board(".{ usb: 48.MHz }")).unwrap_err();
        assert!(e.contains("`usb`"), "{e}");
    }

    #[test]
    fn a_pin_name_that_shadows_a_chip_pin_is_refused() {
        let src = "import chips.rp2040 as chip\n@board\nstruct S {\n    val GP3 = chip.GP4\n}\n";
        assert!(parse("x", src).unwrap_err().contains("GP3"));
    }
}
