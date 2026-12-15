//! Semantic types and the definitions they point at.

use kiln_syntax::ast::{Convention, ExprId, ItemId, SelfMode};

/// An index into one of the checker's definition tables.
pub type DefId = usize;

/// A Kiln type as the checker sees it.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Void,
    /// The type of `return`, `break` and friends: it never produces a value.
    Never,
    Bool,
    Int {
        signed: bool,
        bits: u8,
    },
    Float(u8),
    /// An integer literal whose type is still open; it becomes whatever integer type it meets.
    IntLit,
    FloatLit,
    /// The type of `null` before it meets an optional.
    Null,
    Array(Box<Ty>, u64),
    /// A borrowed view; the flag says whether it is writable (`MutSlice`).
    Slice(Box<Ty>, bool),
    /// A raw pointer; the flag says whether it is writable (`MutPtr`).
    Ptr(Box<Ty>, bool),
    Struct(DefId),
    Enum(DefId),
    ErrorSet(DefId),
    Optional(Box<Ty>),
    /// `E!T`; `set` is `None` for `!T`, whose error set is inferred.
    ErrorUnion {
        set: Option<DefId>,
        ok: Box<Ty>,
    },
    /// The type of `error.Name` before it meets an error union.
    ErrorLit(String),
    Range(Box<Ty>),
    /// A type used as a value, as in `Mode.Idle` or `Bmp280(bus: b)`.
    TypeVal(Box<Ty>),
    FunItem(usize),
    /// A method with its receiver already attached; it can only be called.
    Method(usize),
    /// An `import svd` alias, a peripheral, a register and its methods, and the value `read()`
    /// returns, all as indexes into the loaded chips (see `hw.rs`).
    Chip(usize),
    Periph(usize, usize),
    Reg(usize, usize, usize),
    RegFn(usize, usize, usize, crate::hw::RegMethod),
    RegVal {
        chip: usize,
        periph: usize,
        reg: usize,
    },
    /// An `import c` alias, and one of its functions (module index, function index).
    CMod(usize),
    CFun(usize, usize),
    /// A C struct or union known by name only, as in `Ptr<struct foo>`.
    COpaque(String),
    /// `board.rp2040.Peripherals`: the pins of the chip, handed to `task main`.
    Peripherals,
    /// `Peripherals.take()`, which only tests may call.
    TakeFn,
    /// A pin and what it is set up as, such as `GP25` as an output.
    Pin(u8, PinMode),
    /// A method of a pin, with the pin attached.
    PinFn(u8, PinMode, PinMethod),
    /// A dimensioned quantity such as `500.ms`: a `u32` at run time, in the dimension's base unit.
    Qty(Dim),
    /// Something from a feature that is not implemented yet. It matches anything.
    Unknown,
    /// Something that already produced an error; it matches anything so errors do not cascade.
    Err,
}

/// What a pin is set up as; changing it uses up the old value (ADR 0019).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PinMode {
    Free,
    Output,
    Input,
    /// Handed to a peripheral function (`FUNCSEL` 0 to 9 on the RP2040).
    Alt(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PinMethod {
    /// `into_alt(n)`; the number is filled in from the call's argument.
    IntoAlt(u8),
    IntoOutput,
    IntoInput,
    Toggle,
    SetHigh,
    SetLow,
    IsHigh,
    IsLow,
}

impl PinMode {
    pub fn name(self) -> String {
        match self {
            PinMode::Free => "unconfigured".into(),
            PinMode::Output => "an output".into(),
            PinMode::Input => "an input".into(),
            PinMode::Alt(f) => format!("set to function {f}"),
        }
    }
}

/// What a quantity measures. At run time each is a `u32` counting the base unit in brackets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Dim {
    /// Microseconds.
    Time,
    /// Hertz.
    Freq,
    /// Ohms.
    Resistance,
    /// Millivolts.
    Voltage,
    /// Microamperes.
    Current,
    /// Bytes.
    Size,
    /// Symbols per second.
    Baud,
}

impl Dim {
    pub fn name(self) -> &'static str {
        match self {
            Dim::Time => "Duration",
            Dim::Freq => "Frequency",
            Dim::Resistance => "Resistance",
            Dim::Voltage => "Voltage",
            Dim::Current => "Current",
            Dim::Size => "DataSize",
            Dim::Baud => "Baud",
        }
    }

    /// The dimension a unit name measures and how many base units one of it is, as `(mul, div)`.
    pub fn of_unit(unit: &str) -> Option<(Dim, u64, u64)> {
        Some(match unit {
            "ns" => (Dim::Time, 1, 1000),
            "us" => (Dim::Time, 1, 1),
            "ms" => (Dim::Time, 1_000, 1),
            "s" => (Dim::Time, 1_000_000, 1),
            "min" => (Dim::Time, 60_000_000, 1),
            "Hz" => (Dim::Freq, 1, 1),
            "kHz" => (Dim::Freq, 1_000, 1),
            "MHz" => (Dim::Freq, 1_000_000, 1),
            "GHz" => (Dim::Freq, 1_000_000_000, 1),
            "Ohm" => (Dim::Resistance, 1, 1),
            "kOhm" => (Dim::Resistance, 1_000, 1),
            "MOhm" => (Dim::Resistance, 1_000_000, 1),
            "mV" => (Dim::Voltage, 1, 1),
            "V" => (Dim::Voltage, 1_000, 1),
            "uA" => (Dim::Current, 1, 1),
            "mA" => (Dim::Current, 1_000, 1),
            "A" => (Dim::Current, 1_000_000, 1),
            "B" => (Dim::Size, 1, 1),
            "KB" => (Dim::Size, 1_024, 1),
            "MB" => (Dim::Size, 1_048_576, 1),
            "baud" => (Dim::Baud, 1, 1),
            _ => return None,
        })
    }
}

impl Ty {
    pub fn int(signed: bool, bits: u8) -> Ty {
        Ty::Int { signed, bits }
    }

    pub fn i32() -> Ty {
        Ty::int(true, 32)
    }

    pub fn u8() -> Ty {
        Ty::int(false, 8)
    }

    pub fn u32() -> Ty {
        Ty::int(false, 32)
    }

    /// True for types that suppress further errors.
    pub fn is_poison(&self) -> bool {
        matches!(self, Ty::Err | Ty::Unknown)
    }

    pub fn is_int(&self) -> bool {
        matches!(self, Ty::Int { .. } | Ty::IntLit)
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Ty::Float(_) | Ty::FloatLit)
    }

    pub fn is_numeric(&self) -> bool {
        self.is_int() || self.is_float()
    }

    /// Replaces an open literal type with its default, for `val x = 5`.
    pub fn defaulted(self) -> Ty {
        match self {
            Ty::IntLit => Ty::i32(),
            Ty::FloatLit => Ty::Float(32),
            other => other,
        }
    }
}

/// The smallest and largest value of an integer type.
pub fn int_range(signed: bool, bits: u8) -> (i128, i128) {
    if signed {
        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
    } else {
        (0, (1i128 << bits) - 1)
    }
}

/// A struct field.
#[derive(Clone, Debug)]
pub struct FieldDef {
    pub name: String,
    pub ty: Ty,
    pub default: Option<ExprId>,
}

/// A struct declaration.
#[derive(Clone, Debug)]
pub struct StructDef {
    pub name: String,
    pub item: ItemId,
    pub fields: Vec<FieldDef>,
}

/// An enum declaration without payloads.
#[derive(Clone, Debug)]
pub struct EnumDef {
    pub name: String,
    pub item: ItemId,
    pub variants: Vec<String>,
    pub backing: Ty,
}

/// An error set: its own variants, and the sets it includes (`error A = B + C`).
#[derive(Clone, Debug)]
pub struct ErrorDef {
    pub name: String,
    pub item: ItemId,
    pub variants: Vec<ErrorVariant>,
    pub includes: Vec<DefId>,
}

/// A variant of an error set; `wraps` is the error set it converts from, as in `Bus(I2cError)`.
#[derive(Clone, Debug)]
pub struct ErrorVariant {
    pub name: String,
    pub wraps: Option<Ty>,
}

/// One parameter of a function.
#[derive(Clone, Debug)]
pub struct ParamSig {
    pub name: String,
    pub ty: Ty,
    pub conv: Convention,
    pub has_default: bool,
}

/// A function or method signature.
#[derive(Clone, Debug)]
pub struct FunSig {
    pub name: String,
    pub self_mode: SelfMode,
    /// The type `self` has, for methods and extension functions.
    pub self_ty: Option<Ty>,
    pub params: Vec<ParamSig>,
    pub ret: Ty,
}
