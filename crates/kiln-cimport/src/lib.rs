//! C headers as Kiln declarations (`import c`), read through libclang (ADR 0012).
//!
//! The result is plain data: functions, integer constants, and a list of what was skipped and
//! why. libclang is loaded when [`import`] is first called, so a machine without it can still
//! build everything that does not import C.

#![allow(non_upper_case_globals)]

use clang_sys::*;
use std::ffi::{CStr, CString, c_char, c_uint, c_void};
use std::path::{Path, PathBuf};

/// A C type, reduced to what Kiln can pass to and from a C function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CType {
    Void,
    Bool,
    Int {
        signed: bool,
        bits: u8,
    },
    /// A pointer; `mutable` is false when the pointee is `const`.
    Ptr {
        to: Box<CType>,
        mutable: bool,
    },
    /// A struct or union known by name only, always behind a pointer.
    Opaque(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CParam {
    pub name: String,
    pub ty: CType,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CFun {
    pub name: String,
    pub params: Vec<CParam>,
    pub ret: CType,
}

/// An integer constant from an `enum` or an object-like `#define`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CConst {
    pub name: String,
    pub value: i64,
    /// The enum's underlying type, for enum constants.
    pub ty: Option<CType>,
}

/// What a header offers, sorted by name so output is deterministic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CModule {
    pub functions: Vec<CFun>,
    pub consts: Vec<CConst>,
    /// Declarations Kiln cannot use, with the reason: `(name, reason)`.
    pub skipped: Vec<(String, String)>,
}

impl CModule {
    pub fn function(&self, name: &str) -> Option<&CFun> {
        self.functions.iter().find(|f| f.name == name)
    }
    pub fn constant(&self, name: &str) -> Option<&CConst> {
        self.consts.iter().find(|c| c.name == name)
    }
}

/// How to read a header.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub include_dirs: Vec<PathBuf>,
    /// `define NAME` or `define NAME = value`.
    pub defines: Vec<(String, Option<String>)>,
    /// Extra compiler arguments, such as `-resource-dir` so libclang finds `stdint.h`.
    pub extra_args: Vec<String>,
}

struct Ctx {
    tu: CXTranslationUnit,
    out: CModule,
}

unsafe fn text(s: CXString) -> String {
    unsafe {
        let p = clang_getCString(s);
        let r = if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        };
        clang_disposeString(s);
        r
    }
}

/// Maps a canonical C type to a [`CType`], or says why it cannot be used.
unsafe fn map_type(t: CXType) -> Result<CType, String> {
    unsafe {
        let t = clang_getCanonicalType(t);
        let bits = || {
            let n = clang_Type_getSizeOf(t);
            u8::try_from(n.saturating_mul(8)).unwrap_or(0)
        };
        Ok(match t.kind {
            CXType_Void => CType::Void,
            CXType_Bool => CType::Bool,
            CXType_Char_S | CXType_SChar | CXType_Short | CXType_Int | CXType_Long
            | CXType_LongLong => CType::Int {
                signed: true,
                bits: bits(),
            },
            CXType_Char_U | CXType_UChar | CXType_UShort | CXType_UInt | CXType_ULong
            | CXType_ULongLong => CType::Int {
                signed: false,
                bits: bits(),
            },
            CXType_Enum => {
                let decl = clang_getTypeDeclaration(t);
                map_type(clang_getEnumDeclIntegerType(decl))?
            }
            CXType_Pointer => {
                let pointee = clang_getPointeeType(t);
                let mutable = clang_isConstQualifiedType(pointee) == 0;
                let canon = clang_getCanonicalType(pointee);
                let to = match canon.kind {
                    CXType_Record => {
                        let name = text(clang_getTypeSpelling(canon));
                        CType::Opaque(
                            name.trim_start_matches("const ")
                                .trim_start_matches("struct ")
                                .trim_start_matches("union ")
                                .to_string(),
                        )
                    }
                    CXType_FunctionProto | CXType_FunctionNoProto => {
                        return Err("function pointer".into());
                    }
                    _ => map_type(pointee)?,
                };
                CType::Ptr {
                    to: Box::new(to),
                    mutable,
                }
            }
            CXType_ConstantArray | CXType_IncompleteArray => {
                let elem = clang_getArrayElementType(t);
                let mutable = clang_isConstQualifiedType(elem) == 0;
                CType::Ptr {
                    to: Box::new(map_type(elem)?),
                    mutable,
                }
            }
            CXType_Record => return Err("struct or union passed by value".into()),
            CXType_Float | CXType_Double | CXType_LongDouble => {
                return Err("floating-point type".into());
            }
            _ => {
                return Err(format!(
                    "type `{}` is not supported",
                    text(clang_getTypeSpelling(t))
                ));
            }
        })
    }
}

fn parse_int_literal(s: &str) -> Option<i64> {
    let s = s.trim_end_matches(['u', 'U', 'l', 'L']);
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        i64::from_str_radix(h, 16).ok()
    } else if let Some(b) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        i64::from_str_radix(b, 2).ok()
    } else if s.len() > 1 && s.starts_with('0') {
        i64::from_str_radix(&s[1..], 8).ok()
    } else {
        s.parse().ok()
    }
}

/// The value of an object-like macro whose body is an integer literal, optionally negated and
/// parenthesised. `Ok(None)` means the macro is empty (an include guard or a flag).
unsafe fn macro_value(ctx: &Ctx, cursor: CXCursor) -> Result<Option<i64>, String> {
    unsafe {
        let range = clang_getCursorExtent(cursor);
        let mut toks: *mut CXToken = std::ptr::null_mut();
        let mut n: c_uint = 0;
        clang_tokenize(ctx.tu, range, &mut toks, &mut n);
        let spell: Vec<String> = (0..n as usize)
            .map(|i| text(clang_getTokenSpelling(ctx.tu, *toks.add(i))))
            .collect();
        if !toks.is_null() {
            clang_disposeTokens(ctx.tu, toks, n);
        }
        // spell[0] is the macro name. A `(` right after it would make a function-like macro, but
        // libclang reports those with the same cursor kind, so look at the cursor too.
        if clang_Cursor_isMacroFunctionLike(cursor) != 0 {
            return Err("function-like macro".into());
        }
        let mut body: Vec<&str> = spell.iter().skip(1).map(String::as_str).collect();
        if body.is_empty() {
            return Ok(None);
        }
        while body.len() >= 2 && body[0] == "(" && body[body.len() - 1] == ")" {
            body = body[1..body.len() - 1].to_vec();
        }
        let (neg, lit) = match body.as_slice() {
            ["-", l] => (true, *l),
            [l] => (false, *l),
            _ => return Err("not a single integer literal".into()),
        };
        match parse_int_literal(lit) {
            Some(v) => Ok(Some(if neg { -v } else { v })),
            None => Err("not an integer constant".into()),
        }
    }
}

extern "C" fn visit(cursor: CXCursor, _parent: CXCursor, data: CXClientData) -> CXChildVisitResult {
    // SAFETY: `data` is the `Ctx` that `import` passed to `clang_visitChildren`, alive for the
    // whole visit; libclang calls this on the same thread.
    unsafe {
        let ctx = &mut *(data as *mut Ctx);
        if clang_Location_isInSystemHeader(clang_getCursorLocation(cursor)) != 0 {
            return CXChildVisit_Continue;
        }
        let name = text(clang_getCursorSpelling(cursor));
        match clang_getCursorKind(cursor) {
            CXCursor_FunctionDecl => {
                let fty = clang_getCursorType(cursor);
                if clang_isFunctionTypeVariadic(fty) != 0 {
                    ctx.out.skipped.push((name, "variadic function".into()));
                    return CXChildVisit_Continue;
                }
                let mut params = Vec::new();
                let mut bad = None;
                for i in 0..clang_Cursor_getNumArguments(cursor).max(0) as c_uint {
                    let a = clang_Cursor_getArgument(cursor, i);
                    let pname = text(clang_getCursorSpelling(a));
                    match map_type(clang_getCursorType(a)) {
                        Ok(ty) => params.push(CParam {
                            name: if pname.is_empty() {
                                format!("arg{i}")
                            } else {
                                pname
                            },
                            ty,
                        }),
                        Err(e) => {
                            bad = Some(format!("parameter {}: {e}", i + 1));
                            break;
                        }
                    }
                }
                let ret = match bad {
                    Some(_) => Err(String::new()),
                    None => map_type(clang_getResultType(fty)),
                };
                match (bad, ret) {
                    (Some(e), _) => ctx.out.skipped.push((name, e)),
                    (None, Err(e)) => ctx.out.skipped.push((name, format!("return type: {e}"))),
                    (None, Ok(ret)) => {
                        // A header may declare a function more than once.
                        if ctx.out.function(&name).is_none() {
                            ctx.out.functions.push(CFun { name, params, ret });
                        }
                    }
                }
            }
            CXCursor_EnumDecl => {
                clang_visitChildren(cursor, visit_enum, data);
            }
            CXCursor_MacroDefinition if !name.is_empty() => match macro_value(ctx, cursor) {
                Ok(Some(value)) => ctx.out.consts.push(CConst {
                    name,
                    value,
                    ty: None,
                }),
                Ok(None) => {}
                Err(why) => ctx.out.skipped.push((name, why)),
            },
            _ => {}
        }
        CXChildVisit_Continue
    }
}

extern "C" fn visit_enum(cursor: CXCursor, _p: CXCursor, data: CXClientData) -> CXChildVisitResult {
    // SAFETY: as in `visit`.
    unsafe {
        let ctx = &mut *(data as *mut Ctx);
        if clang_getCursorKind(cursor) == CXCursor_EnumConstantDecl {
            let ty = clang_getEnumDeclIntegerType(clang_getCursorSemanticParent(cursor));
            ctx.out.consts.push(CConst {
                name: text(clang_getCursorSpelling(cursor)),
                value: clang_getEnumConstantDeclValue(cursor),
                ty: map_type(ty).ok(),
            });
        }
        CXChildVisit_Continue
    }
}

/// Reads `header` and returns what Kiln can use from it.
pub fn import(header: &Path, opts: &Options) -> Result<CModule, String> {
    if !is_loaded() {
        load().map_err(|e| {
            format!(
                "cannot load libclang: {e}. Install LLVM, or set LIBCLANG_PATH to the folder holding it"
            )
        })?;
    }
    let mut args: Vec<String> = vec![
        "--target=thumbv6m-none-eabi".into(),
        "-mcpu=cortex-m0plus".into(),
        "-ffreestanding".into(),
        "-std=c11".into(),
    ];
    for d in &opts.include_dirs {
        args.push(format!("-I{}", d.display()));
    }
    for (n, v) in &opts.defines {
        args.push(match v {
            Some(v) => format!("-D{n}={v}"),
            None => format!("-D{n}"),
        });
    }
    args.extend(opts.extra_args.iter().cloned());
    let c_args: Vec<CString> = args
        .iter()
        .map(|a| {
            CString::new(a.as_str()).map_err(|_| "an argument contains a NUL byte".to_string())
        })
        .collect::<Result<_, _>>()?;
    let argv: Vec<*const c_char> = c_args.iter().map(|a| a.as_ptr()).collect();
    let path = CString::new(header.to_string_lossy().as_bytes())
        .map_err(|_| "the header path contains a NUL byte".to_string())?;

    // SAFETY: every pointer passed below outlives the call it is passed to, and the index and
    // translation unit are disposed before returning.
    unsafe {
        let index = clang_createIndex(0, 0);
        let tu = clang_parseTranslationUnit(
            index,
            path.as_ptr(),
            argv.as_ptr(),
            argv.len() as i32,
            std::ptr::null_mut(),
            0,
            CXTranslationUnit_DetailedPreprocessingRecord | CXTranslationUnit_SkipFunctionBodies,
        );
        if tu.is_null() {
            clang_disposeIndex(index);
            return Err(format!("libclang could not read {}", header.display()));
        }
        let mut errors = Vec::new();
        for i in 0..clang_getNumDiagnostics(tu) {
            let d = clang_getDiagnostic(tu, i);
            if clang_getDiagnosticSeverity(d) >= CXDiagnostic_Error {
                errors.push(text(clang_formatDiagnostic(
                    d,
                    clang_defaultDiagnosticDisplayOptions(),
                )));
            }
            clang_disposeDiagnostic(d);
        }
        if !errors.is_empty() {
            clang_disposeTranslationUnit(tu);
            clang_disposeIndex(index);
            return Err(errors.join("\n"));
        }
        let mut ctx = Ctx {
            tu,
            out: CModule::default(),
        };
        clang_visitChildren(
            clang_getTranslationUnitCursor(tu),
            visit,
            &mut ctx as *mut Ctx as *mut c_void,
        );
        clang_disposeTranslationUnit(tu);
        clang_disposeIndex(index);
        let mut out = ctx.out;
        out.functions.sort_by(|a, b| a.name.cmp(&b.name));
        out.consts.sort_by(|a, b| a.name.cmp(&b.name));
        out.consts.dedup_by(|a, b| a.name == b.name);
        out.skipped.sort();
        Ok(out)
    }
}
