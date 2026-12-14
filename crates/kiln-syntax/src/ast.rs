//! The syntax tree. Nodes live in arenas inside [`Ast`] and refer to each other by typed IDs.

use kiln_diag::Span;

macro_rules! id_type {
    ($name:ident) => {
        /// A typed index into an [`Ast`] arena.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u32);
    };
}
id_type!(ExprId);
id_type!(TypeId);
id_type!(PatId);
id_type!(ItemId);

/// The arenas that own every node of one parsed file.
#[derive(Debug, Default)]
pub struct Ast {
    pub exprs: Vec<Expr>,
    pub types: Vec<TypeNode>,
    pub pats: Vec<Pattern>,
    pub items: Vec<Item>,
}

impl Ast {
    pub fn expr(&self, id: ExprId) -> &Expr {
        &self.exprs[id.0 as usize]
    }
    pub fn ty(&self, id: TypeId) -> &TypeNode {
        &self.types[id.0 as usize]
    }
    pub fn pat(&self, id: PatId) -> &Pattern {
        &self.pats[id.0 as usize]
    }
    pub fn item(&self, id: ItemId) -> &Item {
        &self.items[id.0 as usize]
    }
}

/// A parsed `.kn` file.
#[derive(Debug, Default)]
pub struct File {
    pub imports: Vec<Import>,
    pub items: Vec<ItemId>,
}

/// An identifier with its position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

// ---------------------------------------------------------------- imports

#[derive(Debug)]
pub struct Import {
    pub kind: ImportKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum ImportKind {
    /// `import hal.i2c.{I2c, I2cError as BusError}` or `import a.b as c`.
    Kiln {
        path: Vec<Ident>,
        set: Option<Vec<ImportName>>,
        alias: Option<Ident>,
    },
    /// `import c "ff.h" as fatfs { … }`, `import cpp …`, `import svd …`.
    Foreign {
        lang: ForeignLang,
        file: String,
        alias: Ident,
        directives: Vec<ForeignDirective>,
    },
}

#[derive(Debug)]
pub struct ImportName {
    pub name: Ident,
    pub alias: Option<Ident>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForeignLang {
    C,
    Cpp,
    Svd,
}

#[derive(Debug)]
pub enum ForeignDirective {
    Define {
        name: Ident,
        value: Option<ExprId>,
    },
    Include(String),
    Wrap {
        func: Ident,
        error: TypeId,
        map: Vec<(ExprId, ExprId)>,
    },
    Patch(String),
}

// ---------------------------------------------------------------- items

#[derive(Debug)]
pub struct Decorator {
    pub path: Vec<Ident>,
    pub args: Vec<Arg>,
    pub span: Span,
}

#[derive(Debug)]
pub struct Item {
    pub decorators: Vec<Decorator>,
    pub private: bool,
    pub kind: ItemKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum ItemKind {
    Fun(FunDecl),
    Struct(StructDecl),
    Union(StructDecl),
    Enum(EnumDecl),
    Error(ErrorDecl),
    Interface(InterfaceDecl),
    Extension(ExtensionDecl),
    Const {
        name: Ident,
        ty: Option<TypeId>,
        value: ExprId,
    },
    Static {
        mutable: bool,
        name: Ident,
        ty: TypeId,
        value: Option<ExprId>,
    },
    TypeAlias {
        name: Ident,
        generics: Vec<GenericParam>,
        ty: TypeId,
    },
    App(AppDecl),
    Task(TaskDecl),
    Comptime(Block),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelfMode {
    /// A plain function or method that only reads fields.
    Plain,
    /// `mut fun`
    Mut,
    /// `consuming fun`
    Consuming,
}

#[derive(Debug)]
pub struct FunDecl {
    pub self_mode: SelfMode,
    /// For `fun u32.bit(…)`, the receiver type path.
    pub receiver: Vec<Ident>,
    pub name: Ident,
    pub generics: Vec<GenericParam>,
    pub params: Vec<Param>,
    pub ret: Option<TypeId>,
    pub wheres: Vec<WhereClause>,
    /// `None` for a declaration ending in `;`.
    pub body: Option<Block>,
}

#[derive(Debug)]
pub struct Param {
    pub decorators: Vec<Decorator>,
    pub comptime: bool,
    pub name: Ident,
    pub convention: Convention,
    pub ty: TypeId,
    pub default: Option<ExprId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Convention {
    Borrowed,
    Inout,
    Consuming,
}

#[derive(Debug)]
pub enum GenericParam {
    Type {
        name: Ident,
        bounds: Vec<Vec<Ident>>,
    },
    Comptime {
        name: Ident,
        ty: TypeId,
    },
}

#[derive(Debug)]
pub struct WhereClause {
    pub name: Ident,
    pub bounds: Vec<Vec<Ident>>,
}

#[derive(Debug)]
pub struct StructDecl {
    pub name: Ident,
    pub generics: Vec<GenericParam>,
    pub bounds: Vec<Vec<Ident>>,
    pub members: Vec<Member>,
}

#[derive(Debug)]
pub struct Member {
    pub decorators: Vec<Decorator>,
    pub private: bool,
    pub kind: MemberKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum MemberKind {
    Field {
        name: Ident,
        ty: TypeId,
        default: Option<ExprId>,
    },
    Fun(FunDecl),
    Item(ItemId),
}

#[derive(Debug)]
pub struct EnumDecl {
    pub name: Ident,
    pub backing: Option<TypeId>,
    pub variants: Vec<Variant>,
}

#[derive(Debug)]
pub struct Variant {
    pub decorators: Vec<Decorator>,
    pub name: Ident,
    pub payload: Vec<TypeId>,
    pub value: Option<ExprId>,
}

#[derive(Debug)]
pub enum ErrorDecl {
    Set {
        name: Ident,
        variants: Vec<Variant>,
    },
    /// `error AppError = SensorError + FsError`
    Union {
        name: Ident,
        parts: Vec<Vec<Ident>>,
    },
}

#[derive(Debug)]
pub struct InterfaceDecl {
    pub name: Ident,
    pub generics: Vec<GenericParam>,
    pub bounds: Vec<Vec<Ident>>,
    pub methods: Vec<InterfaceMethod>,
}

#[derive(Debug)]
pub struct InterfaceMethod {
    pub decorators: Vec<Decorator>,
    pub fun: FunDecl,
}

#[derive(Debug)]
pub struct ExtensionDecl {
    pub target: Vec<Ident>,
    pub generics: Vec<GenericParam>,
    pub bounds: Vec<Vec<Ident>>,
    pub members: Vec<Member>,
}

#[derive(Debug)]
pub struct AppDecl {
    pub name: Ident,
    pub members: Vec<AppMember>,
}

#[derive(Debug)]
pub enum AppMember {
    Shared {
        name: Ident,
        ty: TypeId,
        value: Option<ExprId>,
        span: Span,
    },
    Event(EventBlock),
    Item(ItemId),
}

#[derive(Debug)]
pub struct TaskDecl {
    pub name: Ident,
    pub params: Vec<Param>,
    pub ret: Option<TypeId>,
    pub body: Block,
}

#[derive(Debug)]
pub struct EventBlock {
    pub decorators: Vec<Decorator>,
    pub head: EventHead,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug)]
pub enum EventHead {
    On(ExprId),
    Every(ExprId),
    After(ExprId),
}

// ---------------------------------------------------------------- types

#[derive(Debug)]
pub struct TypeNode {
    pub kind: TypeKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum TypeKind {
    /// `u8`, `Array<u8, 64>`, `hal.i2c.I2c`
    Path {
        path: Vec<Ident>,
        generics: Vec<GenericArg>,
    },
    /// A comptime call used as a type: `RingBuffer(u16, 64)`.
    Call {
        path: Vec<Ident>,
        args: Vec<Arg>,
    },
    Optional(TypeId),
    /// `SensorError!u16`, or `!u16` when `set` is `None`.
    ErrorUnion {
        set: Option<Vec<Ident>>,
        ok: TypeId,
    },
    Any(Vec<Ident>),
    Fun {
        params: Vec<TypeId>,
        ret: TypeId,
    },
    Paren(TypeId),
    Struct(Vec<Member>),
    /// The type of types.
    TypeKw,
}

#[derive(Debug)]
pub enum GenericArg {
    Type(TypeId),
    Expr(ExprId),
}

// ---------------------------------------------------------------- statements

#[derive(Debug)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    /// The trailing expression, which is the block's value.
    pub tail: Option<ExprId>,
    pub span: Span,
}

#[derive(Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum StmtKind {
    Local(LocalDecl),
    Assign {
        target: ExprId,
        op: AssignOp,
        value: ExprId,
    },
    Expr(ExprId),
    Defer {
        on_error_only: bool,
        body: ExprId,
    },
    Event(EventBlock),
    Item(ItemId),
}

#[derive(Debug)]
pub struct LocalDecl {
    pub mutable: bool,
    pub binding: Vec<Ident>,
    /// True for `val (a, b) = …`.
    pub is_tuple: bool,
    pub ty: Option<TypeId>,
    pub value: Option<ExprId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    AddSat,
    SubSat,
}

// ---------------------------------------------------------------- expressions

#[derive(Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StrPart {
    Lit(String),
    Interp {
        expr: ExprIdOrErr,
        spec: Option<String>,
    },
}

/// An interpolation whose expression failed to parse keeps its place so later parts stay aligned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExprIdOrErr {
    Ok(ExprId),
    Err,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
    BitNot,
    Try,
    Await,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Mul,
    Div,
    Rem,
    MulSat,
    Add,
    Sub,
    AddSat,
    SubSat,
    Shl,
    Shr,
    BitAnd,
    BitXor,
    BitOr,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    And,
    Or,
}

#[derive(Debug)]
pub struct Arg {
    pub name: Option<Ident>,
    /// `&x`: an `inout` borrow, or a pointer lent to C.
    pub borrow: bool,
    pub value: ExprId,
}

#[derive(Debug)]
pub struct FieldInit {
    pub name: Ident,
    /// `None` is the shorthand `.{ x }`.
    pub value: Option<ExprId>,
}

#[derive(Debug)]
pub struct Label(pub Ident);

#[derive(Debug)]
pub enum Condition {
    /// `if val v = opt { … }`
    Unwrap {
        name: Ident,
        value: ExprId,
    },
    Expr(ExprId),
}

#[derive(Debug)]
pub struct WhenArm {
    /// Empty for `else`, and for every arm of a `when` without a subject.
    pub patterns: Vec<PatId>,
    /// The `if` guard after the patterns. In a `when` without a subject it is the arm's condition.
    pub guard: Option<ExprId>,
    pub is_else: bool,
    pub body: ExprId,
    pub span: Span,
}

#[derive(Debug)]
pub struct SelectArm {
    pub source: ExprId,
    pub body: ExprId,
}

#[derive(Debug)]
pub struct CatchHandler {
    pub binding: Option<Ident>,
    pub body: ExprId,
}

#[derive(Debug)]
pub enum ForBinding {
    One(Ident),
    Pair(Ident, Ident),
}

#[derive(Debug)]
pub struct FunExpr {
    pub params: Vec<Param>,
    pub ret: Option<TypeId>,
    pub body: Block,
}

#[derive(Debug)]
pub enum ExprKind {
    Int(u64),
    Float(String),
    Str {
        parts: Vec<StrPart>,
        c: bool,
    },
    RawStr(String),
    Char(u32),
    Bool(bool),
    Null,
    Ident {
        name: String,
        generics: Vec<GenericArg>,
    },
    SelfValue,
    Paren(ExprId),
    Tuple(Vec<ExprId>),
    /// `.UIF`
    EnumShorthand(String),
    /// `.{ baud: 9600 }`
    AnonStruct(Vec<FieldInit>),
    Array(Vec<ExprId>),
    /// `error.NotFound`
    ErrorLit(String),
    Fun(Box<FunExpr>),
    /// A struct type used as a value in comptime code.
    StructType(Vec<Member>),
    Return(Option<ExprId>),
    Break {
        label: Option<Ident>,
        value: Option<ExprId>,
    },
    Continue {
        label: Option<Ident>,
    },
    Unsafe(Block),
    Comptime(ExprId),
    Block(Block),
    If {
        cond: Condition,
        then: Block,
        els: Option<ExprId>,
    },
    When {
        subject: Option<ExprId>,
        arms: Vec<WhenArm>,
    },
    Loop {
        label: Option<Label>,
        max: Option<ExprId>,
        body: Block,
    },
    While {
        label: Option<Label>,
        cond: Condition,
        body: Block,
    },
    For {
        label: Option<Label>,
        binding: ForBinding,
        iter: ExprId,
        body: Block,
    },
    Select(Vec<SelectArm>),
    Lock {
        target: ExprId,
        body: Option<Block>,
    },

    Unary {
        op: UnOp,
        expr: ExprId,
    },
    Binary {
        op: BinOp,
        lhs: ExprId,
        rhs: ExprId,
    },
    Cast {
        expr: ExprId,
        ty: TypeId,
    },
    /// `a..b` or `a..<b`; either bound may be missing inside `[ ]`.
    Range {
        lo: Option<ExprId>,
        hi: Option<ExprId>,
        inclusive: bool,
    },
    Fallback {
        lhs: ExprId,
        rhs: ExprId,
    },
    Catch {
        lhs: ExprId,
        handler: CatchHandler,
    },
    Call {
        callee: ExprId,
        args: Vec<Arg>,
    },
    Index {
        base: ExprId,
        index: ExprId,
    },
    /// `buf[2..<8]`
    Slice {
        base: ExprId,
        lo: Option<ExprId>,
        hi: Option<ExprId>,
        inclusive: bool,
    },
    Field {
        base: ExprId,
        name: Ident,
        generics: Vec<GenericArg>,
    },
    OptField {
        base: ExprId,
        name: Ident,
    },
}

impl ExprKind {
    /// True for control-flow expressions that end at their closing `}` and take no postfix operators.
    pub fn is_block_like(&self) -> bool {
        matches!(
            self,
            ExprKind::Block(_)
                | ExprKind::If { .. }
                | ExprKind::When { .. }
                | ExprKind::Loop { .. }
                | ExprKind::While { .. }
                | ExprKind::For { .. }
                | ExprKind::Select(_)
                | ExprKind::Unsafe(_)
        ) || matches!(self, ExprKind::Lock { body: Some(_), .. })
    }
}

// ---------------------------------------------------------------- patterns

#[derive(Debug)]
pub struct Pattern {
    pub kind: PatKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum PatKind {
    Wildcard,
    /// A literal, or a range `0x00..0x7F` (both ends included) / `0..<8`.
    Literal {
        lo: ExprId,
        hi: Option<ExprId>,
        inclusive: bool,
    },
    /// `.Bus(e)`, `Mode.Idle`, `error.NotFound`; `path` is empty for the `.Variant` shorthand.
    Variant {
        path: Vec<Ident>,
        name: Ident,
        fields: Vec<PatId>,
    },
    Null,
    Bind(Ident),
    Tuple(Vec<PatId>),
}
