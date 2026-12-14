//! Imports and declarations (Grammar tab, sections 2 and 3).

use super::{PResult, Parser};
use crate::ast::*;
use crate::token::{Kw, StrPartTok, TokenKind};
use kiln_diag::Span;

impl Parser<'_> {
    // ------------------------------------------------------------ imports

    pub(crate) fn parse_import(&mut self) -> PResult<Import> {
        let start = self.expect_kw(Kw::Import)?.start;
        let foreign = match self.kind() {
            TokenKind::Ident(w) if matches!(w.as_str(), "c" | "cpp" | "svd") => {
                matches!(self.peek_kind(1), TokenKind::Str { .. })
            }
            _ => false,
        };
        let kind = if foreign {
            self.parse_foreign_import()?
        } else {
            self.parse_kiln_import()?
        };
        Ok(Import {
            kind,
            span: self.span_from(start),
        })
    }

    fn parse_kiln_import(&mut self) -> PResult<ImportKind> {
        let mut path = vec![self.expect_ident()?];
        let mut set = None;
        while self.at(&TokenKind::Dot) {
            self.bump();
            if self.at(&TokenKind::LBrace) {
                self.bump();
                let mut names = Vec::new();
                loop {
                    self.skip_semis();
                    if self.at(&TokenKind::RBrace) {
                        break;
                    }
                    let name = self.expect_ident()?;
                    let alias = if self.eat_kw(Kw::As) {
                        Some(self.expect_ident()?)
                    } else {
                        None
                    };
                    names.push(ImportName { name, alias });
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.skip_semis();
                self.expect(&TokenKind::RBrace)?;
                set = Some(names);
                break;
            }
            path.push(self.expect_ident()?);
        }
        let alias = if self.eat_kw(Kw::As) {
            Some(self.expect_ident()?)
        } else {
            None
        };
        Ok(ImportKind::Kiln { path, set, alias })
    }

    fn parse_foreign_import(&mut self) -> PResult<ImportKind> {
        let lang = match self.expect_ident()?.name.as_str() {
            "c" => ForeignLang::C,
            "cpp" => ForeignLang::Cpp,
            _ => ForeignLang::Svd,
        };
        let file = self.parse_plain_string()?;
        self.expect_kw(Kw::As)?;
        let alias = self.expect_ident()?;
        let mut directives = Vec::new();
        if self.eat(&TokenKind::LBrace) {
            loop {
                self.skip_semis();
                if self.at(&TokenKind::RBrace) {
                    break;
                }
                directives.push(self.parse_foreign_directive()?);
            }
            self.expect(&TokenKind::RBrace)?;
        }
        Ok(ImportKind::Foreign {
            lang,
            file,
            alias,
            directives,
        })
    }

    fn parse_foreign_directive(&mut self) -> PResult<ForeignDirective> {
        let word = match self.kind() {
            TokenKind::Ident(w) => w.clone(),
            _ => return Err(self.unexpected("`define`, `include`, `wrap` or `patch`")),
        };
        match word.as_str() {
            "define" => {
                self.bump();
                let name = self.expect_ident()?;
                let value = if self.eat(&TokenKind::Eq) {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                Ok(ForeignDirective::Define { name, value })
            }
            "include" => {
                self.bump();
                Ok(ForeignDirective::Include(self.parse_plain_string()?))
            }
            "patch" => {
                self.bump();
                Ok(ForeignDirective::Patch(self.parse_plain_string()?))
            }
            "wrap" => {
                self.bump();
                let func = self.expect_ident()?;
                self.expect(&TokenKind::Arrow)?;
                let error = self.parse_type()?;
                let mut map = Vec::new();
                if self.eat(&TokenKind::LBrace) {
                    loop {
                        self.skip_semis();
                        if self.at(&TokenKind::RBrace) {
                            break;
                        }
                        let from = self.parse_expr()?;
                        self.expect(&TokenKind::Arrow)?;
                        let to = self.parse_expr()?;
                        map.push((from, to));
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.skip_semis();
                    self.expect(&TokenKind::RBrace)?;
                }
                Ok(ForeignDirective::Wrap { func, error, map })
            }
            _ => Err(self.unexpected("`define`, `include`, `wrap` or `patch`")),
        }
    }

    /// A string literal with no interpolation, such as a file name.
    fn parse_plain_string(&mut self) -> PResult<String> {
        if let TokenKind::Str { parts, c: false } = self.kind() {
            let mut out = String::new();
            let mut plain = true;
            for p in parts {
                match p {
                    StrPartTok::Lit(s) => out += s,
                    StrPartTok::Interp { .. } => plain = false,
                }
            }
            let span = self.bump();
            if !plain {
                return Err(self.error_at(
                    "E0101",
                    span,
                    "a file name cannot contain `{…}`; write `{{` for a literal brace",
                ));
            }
            return Ok(out);
        }
        Err(self.unexpected("a string"))
    }

    // ------------------------------------------------------------ decorators

    pub(crate) fn parse_decorators(&mut self) -> PResult<Vec<Decorator>> {
        let mut out = Vec::new();
        while self.at(&TokenKind::At) {
            let start = self.bump().start;
            let path = self.parse_path()?;
            let args = if self.at(&TokenKind::LParen) {
                self.parse_call_args()?
            } else {
                Vec::new()
            };
            out.push(Decorator {
                path,
                args,
                span: self.span_from(start),
            });
            // A decorator on its own line ends in `)` or a name, so the lexer inserted a `;`.
            while self.kind() == &TokenKind::AutoSemi {
                self.bump();
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------ items

    /// `{Decorator} ["private"] ItemKind`
    pub(crate) fn parse_item(&mut self) -> PResult<ItemId> {
        let decorators = self.parse_decorators()?;
        self.parse_item_with(decorators)
    }

    pub(crate) fn parse_item_with(&mut self, decorators: Vec<Decorator>) -> PResult<ItemId> {
        self.enter()?;
        let r = self.parse_item_inner(decorators);
        self.leave();
        r
    }

    fn parse_item_inner(&mut self, decorators: Vec<Decorator>) -> PResult<ItemId> {
        let start = decorators
            .first()
            .map_or(self.span().start, |d| d.span.start);
        let private = self.eat_kw(Kw::Private);
        let kind = match self.kind() {
            TokenKind::Kw(Kw::Fun | Kw::Mut | Kw::Consuming) => {
                ItemKind::Fun(self.parse_fun_decl()?)
            }
            TokenKind::Kw(Kw::Struct) => ItemKind::Struct(self.parse_struct_decl()?),
            TokenKind::Kw(Kw::Union) => ItemKind::Union(self.parse_union_decl()?),
            TokenKind::Kw(Kw::Enum) => ItemKind::Enum(self.parse_enum_decl()?),
            TokenKind::Kw(Kw::Error) => ItemKind::Error(self.parse_error_decl()?),
            TokenKind::Kw(Kw::Interface) => ItemKind::Interface(self.parse_interface_decl()?),
            TokenKind::Kw(Kw::Extension) => ItemKind::Extension(self.parse_extension_decl()?),
            TokenKind::Kw(Kw::Val) => {
                self.bump();
                let name = self.expect_ident()?;
                let ty = if self.eat(&TokenKind::Colon) {
                    Some(self.parse_type()?)
                } else {
                    None
                };
                self.expect(&TokenKind::Eq)?;
                let value = self.parse_expr()?;
                ItemKind::Const { name, ty, value }
            }
            TokenKind::Kw(Kw::Static) => {
                self.bump();
                let mutable = self.eat_kw(Kw::Mut);
                let name = self.expect_ident()?;
                self.expect(&TokenKind::Colon)?;
                let ty = self.parse_type()?;
                let value = if self.eat(&TokenKind::Eq) {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                ItemKind::Static {
                    mutable,
                    name,
                    ty,
                    value,
                }
            }
            TokenKind::Kw(Kw::Type) => {
                self.bump();
                let name = self.expect_ident()?;
                let generics = self.parse_generic_params_opt()?;
                self.expect(&TokenKind::Eq)?;
                let ty = self.parse_type()?;
                ItemKind::TypeAlias { name, generics, ty }
            }
            TokenKind::Kw(Kw::App) => ItemKind::App(self.parse_app_decl()?),
            TokenKind::Kw(Kw::Task) => ItemKind::Task(self.parse_task_decl()?),
            TokenKind::Kw(Kw::Comptime) => {
                self.bump();
                ItemKind::Comptime(self.parse_block()?)
            }
            _ => return Err(self.unexpected("a declaration such as `fun`, `struct` or `val`")),
        };
        let span = self.span_from(start);
        Ok(self.alloc_item(Item {
            decorators,
            private,
            kind,
            span,
        }))
    }

    // ------------------------------------------------------------ functions

    pub(crate) fn parse_fun_decl(&mut self) -> PResult<FunDecl> {
        let self_mode = if self.eat_kw(Kw::Mut) {
            SelfMode::Mut
        } else if self.eat_kw(Kw::Consuming) {
            SelfMode::Consuming
        } else {
            SelfMode::Plain
        };
        self.expect_kw(Kw::Fun)?;
        let mut names = vec![self.expect_ident()?];
        while self.eat(&TokenKind::Dot) {
            names.push(self.expect_ident()?);
        }
        let name = names.pop().unwrap_or_else(|| Ident {
            name: String::new(),
            span: Span::default(),
        });
        let generics = self.parse_generic_params_opt()?;
        let params = self.parse_param_list()?;
        let ret = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let wheres = self.parse_where_opt()?;
        let body = if self.at(&TokenKind::LBrace) {
            Some(self.parse_block()?)
        } else if self.at_semi() || self.at(&TokenKind::RBrace) || self.at_eof() {
            None
        } else {
            return Err(self.unexpected("`{` or `;`"));
        };
        Ok(FunDecl {
            self_mode,
            receiver: names,
            name,
            generics,
            params,
            ret,
            wheres,
            body,
        })
    }

    /// `(` params `)`
    pub(crate) fn parse_param_list(&mut self) -> PResult<Vec<Param>> {
        self.expect(&TokenKind::LParen)?;
        let mut params = Vec::new();
        while !self.at(&TokenKind::RParen) {
            let decorators = self.parse_decorators()?;
            let comptime = self.eat_kw(Kw::Comptime);
            let name = self.expect_ident()?;
            self.expect(&TokenKind::Colon)?;
            let convention = if self.eat_kw(Kw::Inout) {
                Convention::Inout
            } else if self.eat_kw(Kw::Consuming) {
                Convention::Consuming
            } else {
                Convention::Borrowed
            };
            let ty = self.parse_type()?;
            let default = if self.eat(&TokenKind::Eq) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            params.push(Param {
                decorators,
                comptime,
                name,
                convention,
                ty,
                default,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen)?;
        Ok(params)
    }

    fn parse_generic_params_opt(&mut self) -> PResult<Vec<GenericParam>> {
        if !self.at(&TokenKind::Lt) {
            return Ok(Vec::new());
        }
        self.bump();
        let mut out = Vec::new();
        loop {
            if matches!(self.kind(), TokenKind::Gt | TokenKind::Shr) {
                break;
            }
            if self.eat_kw(Kw::Comptime) {
                let name = self.expect_ident()?;
                self.expect(&TokenKind::Colon)?;
                let ty = self.parse_type()?;
                out.push(GenericParam::Comptime { name, ty });
            } else {
                let name = self.expect_ident()?;
                let bounds = if self.eat(&TokenKind::Colon) {
                    self.parse_bounds()?
                } else {
                    Vec::new()
                };
                out.push(GenericParam::Type { name, bounds });
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect_gt()?;
        Ok(out)
    }

    /// `A + B.C`
    fn parse_bounds(&mut self) -> PResult<Vec<Vec<Ident>>> {
        let mut out = vec![self.parse_path()?];
        while self.eat(&TokenKind::Plus) {
            out.push(self.parse_path()?);
        }
        Ok(out)
    }

    fn parse_where_opt(&mut self) -> PResult<Vec<WhereClause>> {
        let mut out = Vec::new();
        if self.at_word("where") {
            self.bump();
            loop {
                let name = self.expect_ident()?;
                self.expect(&TokenKind::Colon)?;
                let bounds = self.parse_bounds()?;
                out.push(WhereClause { name, bounds });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------ structs, enums, errors

    fn parse_bounds_opt(&mut self) -> PResult<Vec<Vec<Ident>>> {
        if self.eat(&TokenKind::Colon) {
            self.parse_bounds()
        } else {
            Ok(Vec::new())
        }
    }

    fn parse_struct_decl(&mut self) -> PResult<StructDecl> {
        self.expect_kw(Kw::Struct)?;
        let name = self.expect_ident()?;
        let generics = self.parse_generic_params_opt()?;
        let bounds = self.parse_bounds_opt()?;
        let members = self.parse_struct_body()?;
        Ok(StructDecl {
            name,
            generics,
            bounds,
            members,
        })
    }

    fn parse_union_decl(&mut self) -> PResult<StructDecl> {
        self.expect_kw(Kw::Union)?;
        let name = self.expect_ident()?;
        let generics = self.parse_generic_params_opt()?;
        let members = self.parse_struct_body()?;
        Ok(StructDecl {
            name,
            generics,
            bounds: Vec::new(),
            members,
        })
    }

    /// `{ members }`, used by structs, unions, extensions and anonymous struct types.
    pub(crate) fn parse_struct_body(&mut self) -> PResult<Vec<Member>> {
        self.expect(&TokenKind::LBrace)?;
        let mut members = Vec::new();
        loop {
            while self.at_semi() || self.at(&TokenKind::Comma) {
                self.bump();
            }
            if self.at(&TokenKind::RBrace) {
                break;
            }
            if self.at_eof() {
                return Err(self.unexpected("`}`"));
            }
            let before = self.pos;
            match self.parse_member() {
                Ok(m) => members.push(m),
                Err(_) => self.sync_stmt(),
            }
            if self.pos == before {
                self.bump();
            }
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(members)
    }

    fn parse_member(&mut self) -> PResult<Member> {
        let decorators = self.parse_decorators()?;
        let start = decorators
            .first()
            .map_or(self.span().start, |d| d.span.start);
        let private = self.eat_kw(Kw::Private);
        let kind = match self.kind() {
            TokenKind::Kw(Kw::Fun | Kw::Mut | Kw::Consuming) => {
                MemberKind::Fun(self.parse_fun_decl()?)
            }
            TokenKind::Kw(Kw::Struct | Kw::Enum | Kw::Val | Kw::Type | Kw::Union | Kw::Error) => {
                MemberKind::Item(self.parse_item_with(Vec::new())?)
            }
            TokenKind::Ident(_) => {
                let name = self.expect_ident()?;
                self.expect(&TokenKind::Colon)?;
                let ty = self.parse_type()?;
                let default = if self.eat(&TokenKind::Eq) {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                if !(self.at_semi() || self.at(&TokenKind::Comma) || self.at(&TokenKind::RBrace)) {
                    return Err(self.unexpected("`;`, `,` or a new line after this field"));
                }
                MemberKind::Field { name, ty, default }
            }
            _ => return Err(self.unexpected("a field or method")),
        };
        Ok(Member {
            decorators,
            private,
            kind,
            span: self.span_from(start),
        })
    }

    fn parse_enum_decl(&mut self) -> PResult<EnumDecl> {
        self.expect_kw(Kw::Enum)?;
        let name = self.expect_ident()?;
        let backing = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let variants = self.parse_variants()?;
        Ok(EnumDecl {
            name,
            backing,
            variants,
        })
    }

    fn parse_error_decl(&mut self) -> PResult<ErrorDecl> {
        self.expect_kw(Kw::Error)?;
        let name = self.expect_ident()?;
        if self.eat(&TokenKind::Eq) {
            let mut parts = vec![self.parse_path()?];
            while self.eat(&TokenKind::Plus) {
                parts.push(self.parse_path()?);
            }
            return Ok(ErrorDecl::Union { name, parts });
        }
        let variants = self.parse_variants()?;
        Ok(ErrorDecl::Set { name, variants })
    }

    fn parse_variants(&mut self) -> PResult<Vec<Variant>> {
        self.expect(&TokenKind::LBrace)?;
        let mut out = Vec::new();
        loop {
            self.skip_semis();
            if self.at(&TokenKind::RBrace) {
                break;
            }
            let decorators = self.parse_decorators()?;
            let name = self.expect_ident()?;
            let mut payload = Vec::new();
            if self.eat(&TokenKind::LParen) {
                while !self.at(&TokenKind::RParen) {
                    payload.push(self.parse_type()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen)?;
            }
            let value = if self.eat(&TokenKind::Eq) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            out.push(Variant {
                decorators,
                name,
                payload,
                value,
            });
            if !self.eat(&TokenKind::Comma) {
                self.skip_semis();
                break;
            }
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(out)
    }

    // ------------------------------------------------------------ interfaces and extensions

    fn parse_interface_decl(&mut self) -> PResult<InterfaceDecl> {
        self.expect_kw(Kw::Interface)?;
        let name = self.expect_ident()?;
        let generics = self.parse_generic_params_opt()?;
        let bounds = self.parse_bounds_opt()?;
        self.expect(&TokenKind::LBrace)?;
        let mut methods = Vec::new();
        loop {
            self.skip_semis();
            if self.at(&TokenKind::RBrace) {
                break;
            }
            let decorators = self.parse_decorators()?;
            let fun = self.parse_fun_decl()?;
            methods.push(InterfaceMethod { decorators, fun });
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(InterfaceDecl {
            name,
            generics,
            bounds,
            methods,
        })
    }

    fn parse_extension_decl(&mut self) -> PResult<ExtensionDecl> {
        self.expect_kw(Kw::Extension)?;
        let target = self.parse_path()?;
        let generics = self.parse_generic_params_opt()?;
        let bounds = self.parse_bounds_opt()?;
        let members = self.parse_struct_body()?;
        Ok(ExtensionDecl {
            target,
            generics,
            bounds,
            members,
        })
    }

    // ------------------------------------------------------------ app, tasks, events

    fn parse_app_decl(&mut self) -> PResult<AppDecl> {
        self.expect_kw(Kw::App)?;
        let name = self.expect_ident()?;
        self.expect(&TokenKind::LBrace)?;
        let mut members = Vec::new();
        loop {
            while self.at_semi() {
                self.bump();
            }
            if self.at(&TokenKind::RBrace) {
                break;
            }
            if self.at_eof() {
                return Err(self.unexpected("`}`"));
            }
            let before = self.pos;
            match self.parse_app_member() {
                Ok(m) => members.push(m),
                Err(_) => self.sync_stmt(),
            }
            if self.pos == before {
                self.bump();
            }
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(AppDecl { name, members })
    }

    fn parse_app_member(&mut self) -> PResult<AppMember> {
        let decorators = self.parse_decorators()?;
        match self.kind() {
            TokenKind::Kw(Kw::Shared) => {
                let start = self.bump().start;
                self.expect_kw(Kw::Var)?;
                let name = self.expect_ident()?;
                self.expect(&TokenKind::Colon)?;
                let ty = self.parse_type()?;
                let value = if self.eat(&TokenKind::Eq) {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                Ok(AppMember::Shared {
                    name,
                    ty,
                    value,
                    span: self.span_from(start),
                })
            }
            TokenKind::Kw(Kw::On | Kw::Every | Kw::After) => {
                Ok(AppMember::Event(self.parse_event_block(decorators)?))
            }
            _ => Ok(AppMember::Item(self.parse_item_with(decorators)?)),
        }
    }

    fn parse_task_decl(&mut self) -> PResult<TaskDecl> {
        self.expect_kw(Kw::Task)?;
        let name = self.expect_ident()?;
        let params = self.parse_param_list()?;
        let ret = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.parse_block()?;
        Ok(TaskDecl {
            name,
            params,
            ret,
            body,
        })
    }

    /// `on X { }`, `every X { }` or `after X { }`.
    pub(crate) fn parse_event_block(&mut self, decorators: Vec<Decorator>) -> PResult<EventBlock> {
        let start = decorators
            .first()
            .map_or(self.span().start, |d| d.span.start);
        let head = match self.kind() {
            TokenKind::Kw(Kw::On) => {
                self.bump();
                EventHead::On(self.parse_postfix()?)
            }
            TokenKind::Kw(Kw::Every) => {
                self.bump();
                EventHead::Every(self.parse_expr()?)
            }
            TokenKind::Kw(Kw::After) => {
                self.bump();
                EventHead::After(self.parse_expr()?)
            }
            _ => return Err(self.unexpected("`on`, `every` or `after`")),
        };
        let body = self.parse_block()?;
        Ok(EventBlock {
            decorators,
            head,
            body,
            span: self.span_from(start),
        })
    }
}
