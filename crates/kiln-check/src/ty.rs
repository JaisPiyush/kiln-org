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
    /// Something from a feature that is not implemented yet (imports, units). It matches anything.
    Unknown,
    /// Something that already produced an error; it matches anything so errors do not cascade.
    Err,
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
