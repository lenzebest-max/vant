//! Recursive-descent parser. One token of lookahead decides every production.
use crate::{ast::*, diag::*, lexer::*};
use std::rc::Rc;

pub struct Parser { t: Vec<Token>, i: usize, pub diags: Vec<Diag>, no_brace: bool, ext: bool }
type R<X> = Result<X, ()>;

pub fn parse(src: &str, file: u32) -> (Vec<Item>, Vec<Diag>) {
    let (t, d) = lex(src, file);
    let mut p = Parser { t, i: 0, diags: d, no_brace: false, ext: false };
    let mut items = vec![];
    loop {
        let doc = p.docs();
        if p.cur() == &T::Eof { break }
        match p.item(doc) {
            Ok(i) => items.push(i),
            Err(()) => { // Recover at the next line that starts an item.
                p.i += 1;
                while p.cur() != &T::Eof {
                    let col0 = p.t[p.i - 1].t == T::Nl && { let s = p.span(); s.start == 0 || src.as_bytes()[s.start as usize - 1] == b'\n' };
                    if col0 && matches!(p.cur(), T::K("fn" | "struct" | "enum" | "trait" | "impl" | "const" | "static" | "test" | "import" | "extern" | "export" | "private") | T::Doc(_)) { break }
                    p.i += 1;
                }
            }
        }
    }
    (items, p.diags)
}

fn describe(t: &T) -> String {
    match t {
        T::Ident(s) | T::Upper(s) => format!("`{s}`"), T::P(p) => format!("`{p}`"), T::K(k) => format!("keyword `{k}`"),
        T::Int(_) | T::Float(_) => "a number".into(), T::Str(_) => "a string".into(), T::Char(_) => "a character".into(),
        T::Doc(_) => "a doc comment".into(), T::Nl => "the end of the line".into(), T::Eof => "the end of the file".into(),
    }
}

impl Parser {
    fn cur(&self) -> &T { &self.t[self.i.min(self.t.len() - 1)].t }
    fn peek(&self, n: usize) -> &T { &self.t[(self.i + n).min(self.t.len() - 1)].t }
    fn span(&self) -> Span { self.t[self.i.min(self.t.len() - 1)].span }
    fn prev(&self) -> Span { self.t[self.i.saturating_sub(1)].span }
    fn bump(&mut self) -> T { let t = self.cur().clone(); self.i += 1; t }
    fn is(&self, p: &str) -> bool { matches!(self.cur(), T::P(x) if *x == p) }
    fn isk(&self, k: &str) -> bool { matches!(self.cur(), T::K(x) if *x == k) }
    fn eat(&mut self, p: &str) -> bool { let r = self.is(p); if r { self.i += 1 } r }
    fn eatk(&mut self, k: &str) -> bool { let r = self.isk(k); if r { self.i += 1 } r }
    fn nl(&mut self) { while matches!(self.cur(), T::Nl) { self.i += 1 } }
    fn err<X>(&mut self, m: impl Into<String>) -> R<X> { let s = self.span(); self.diags.push(Diag::new("E0102", s, m)); Err(()) }
    fn want(&mut self, p: &str) -> R<()> { if self.eat(p) { Ok(()) } else { let m = format!("expected `{p}`, found {}", describe(self.cur())); self.err(m) } }
    fn wantk(&mut self, p: &str) -> R<()> { if self.eatk(p) { Ok(()) } else { let m = format!("expected `{p}`, found {}", describe(self.cur())); self.err(m) } }
    fn docs(&mut self) -> String {
        let mut d = vec![];
        loop { match self.cur() { T::Nl => { self.i += 1; } T::Doc(s) => { d.push(s.clone()); self.i += 1; } _ => break } }
        d.join("\n")
    }
    fn lower(&mut self, what: &str) -> R<(String, Span)> {
        let s = self.span();
        match self.cur().clone() {
            T::Ident(n) => { self.i += 1; Ok((n, s)) }
            T::Upper(n) if what == "function" && self.ext => { self.i += 1; Ok((n, s)) }
            T::Upper(n) => { self.i += 1; self.diags.push(Diag::new("E0103", s, format!("{what} names are lower_snake")).fix(format!("rename to `{}`", snake(&n)), vec![(s, snake(&n))])); Ok((n, s)) }
            t => { let hint = if matches!(t, T::K(_)) { " (a reserved word)" } else { "" }; self.err(format!("expected a {what} name, found {}{hint}", describe(&t))) }
        }
    }
    fn upper(&mut self, what: &str) -> R<(String, Span)> {
        let s = self.span();
        match self.cur().clone() {
            T::Upper(n) if n.len() > 1 => { self.i += 1; Ok((n, s)) }
            T::Ident(n) | T::Upper(n) => { self.i += 1; self.diags.push(Diag::new("E0103", s, format!("{what} names are UpperCamel with at least two characters"))); Ok((n, s)) }
            t => self.err(format!("expected a {what} name, found {}", describe(&t))),
        }
    }
    fn end_stmt(&mut self) -> R<()> {
        if matches!(self.cur(), T::Nl) { self.nl(); return Ok(()) }
        if self.is("}") || self.cur() == &T::Eof { return Ok(()) }
        let m = format!("expected the end of the statement, found {}", describe(self.cur()));
        self.err(m)
    }

    // ---- items ----
    fn item(&mut self, doc: String) -> R<Item> {
        let start = self.span();
        let private = self.eatk("private");
        let export = self.eatk("export");
        let t = self.cur().clone();
        match t {
            T::K("fn") => Ok(Item::Fn(Rc::new(self.func(doc, export, private)?))),
            T::K("unsafe") => { self.i += 1; let mut f = self.func(doc, export, private)?; f.is_unsafe = true; Ok(Item::Fn(Rc::new(f))) }
            T::K("import") => {
                self.i += 1;
                let mut path = vec![self.lower("module")?.0];
                while self.eat(".") { path.push(self.lower("module")?.0) }
                let mut names = vec![];
                if self.eat("{") {
                    loop {
                        self.nl();
                        if self.eat("}") { break }
                        let s = self.span();
                        match self.bump() { T::Ident(n) | T::Upper(n) => names.push((n, s)), _ => { self.i -= 1; return self.err("expected a name to import") } }
                        self.nl();
                        if !self.eat(",") { self.nl(); self.want("}")?; break }
                    }
                }
                let sp = start.to(self.prev());
                self.end_stmt()?;
                Ok(Item::Import(ImportDecl { path, names, span: sp }))
            }
            T::K("struct") => {
                self.i += 1;
                let (name, name_span) = self.upper("type")?;
                let params = self.type_params()?;
                self.want("{")?;
                let mut f = vec![];
                loop {
                    let doc = self.docs();
                    if self.eat("}") { break }
                    if self.isk("fn") { return self.err(format!("methods go in an `impl {name} {{ }}` block")) }
                    let (n, s) = self.lower("field")?;
                    self.want(":")?;
                    let ty = self.ty()?;
                    let default = if self.eat("=") { Some(self.expr()?) } else { None };
                    f.push(FieldDecl { name: n, span: s, ty, default, doc });
                    if !self.eat(",") { self.end_stmt()? }
                }
                Ok(Item::Type(Rc::new(TypeDecl { name, name_span, span: start.to(self.prev()), doc, params, body: TypeBody::Struct(f), private })))
            }
            T::K("enum") => {
                self.i += 1;
                let (name, name_span) = self.upper("type")?;
                let params = self.type_params()?;
                self.want("{")?;
                let mut v = vec![];
                loop {
                    let doc = self.docs();
                    if self.eat("}") { break }
                    let s = self.span();
                    let n = if self.eatk("none") { "none".to_string() } else { self.lower("variant")?.0 };
                    let mut fields = vec![];
                    if self.eat("(") {
                        while !self.eat(")") {
                            let nm = if matches!(self.cur(), T::Ident(_)) && matches!(self.peek(1), T::P(":")) { let n = self.lower("field")?.0; self.i += 1; Some(n) } else { None };
                            fields.push((nm, self.ty()?));
                            if !self.eat(",") { self.want(")")?; break }
                        }
                    }
                    v.push(VariantDecl { name: n, span: s, fields, doc });
                    if !self.eat(",") { self.end_stmt()? }
                }
                Ok(Item::Type(Rc::new(TypeDecl { name, name_span, span: start.to(self.prev()), doc, params, body: TypeBody::Enum(v), private })))
            }
            T::K("trait") => {
                self.i += 1;
                let (name, name_span) = self.upper("trait")?;
                let fns = self.fn_block()?;
                Ok(Item::Trait(Rc::new(TraitDecl { name, name_span, span: start.to(self.prev()), doc, fns })))
            }
            T::K("impl") => {
                self.i += 1;
                let bounds = self.bounds()?;
                let mut ty = self.ty()?;
                let mut trait_ = None;
                if self.eatk("for") {
                    if let TyKind::Name(None, n, _) = &ty.kind { trait_ = Some((n.clone(), ty.span)) }
                    ty = self.ty()?;
                }
                let fns = self.fn_block()?;
                Ok(Item::Impl(Rc::new(ImplDecl { trait_, ty, span: start.to(self.prev()), bounds, fns })))
            }
            T::K(k @ ("const" | "static")) => {
                self.i += 1;
                let (name, name_span) = self.lower(k)?;
                let ty = if self.eat(":") { Some(self.ty()?) } else { None };
                self.want("=")?;
                let value = self.expr()?;
                let span = start.to(self.prev());
                self.end_stmt()?;
                Ok(Item::Const(Rc::new(ConstDecl { name, name_span, span, doc, ty, value, is_static: k == "static" })))
            }
            T::K("test") => {
                self.i += 1;
                let T::Str(p) = self.bump() else { self.i -= 1; return self.err("expected the test name as a string") };
                let n = p.iter().map(|p| if let Part::Lit(s) = p { s.as_str() } else { "{}" }).collect::<String>();
                let name_span = self.prev();
                let body = self.block()?;
                Ok(Item::Test(n.clone(), Rc::new(FnDecl { name: n, name_span, span: start.to(self.prev()), doc, bounds: vec![], self_conv: None, params: vec![], ret_view: false, ret: None, requires: vec![], ensures: vec![], body: Some(body), export: false, is_unsafe: false, private: true })))
            }
            T::K("extern") => {
                self.i += 1;
                let T::Str(p) = self.bump() else { self.i -= 1; return self.err("expected the library name as a string") };
                let lib = if let Some(Part::Lit(s)) = p.first() { s.clone() } else { String::new() };
                self.ext = true;
                let b = self.fn_block();
                self.ext = false;
                Ok(Item::Extern(lib, b?))
            }
            T::K("let" | "var") => self.err("top-level values are declared with `const NAME = ...`"),
            t => { let m = format!("expected a declaration (fn, struct, enum, trait, impl, const, import, test), found {}", describe(&t)); self.err(m) }
        }
    }
    fn fn_block(&mut self) -> R<Vec<Rc<FnDecl>>> {
        self.want("{")?;
        let mut fns = vec![];
        loop {
            let doc = self.docs();
            if self.eat("}") { break }
            let private = self.eatk("private");
            let us = self.eatk("unsafe");
            let mut f = self.func(doc, false, private)?;
            f.is_unsafe = us;
            fns.push(Rc::new(f));
        }
        Ok(fns)
    }
    /// `[T, U]` after a type name.
    fn type_params(&mut self) -> R<Vec<String>> {
        let mut v = vec![];
        if self.eat("[") {
            while !self.eat("]") {
                match self.bump() { T::Upper(n) if n.len() == 1 => v.push(n), _ => { self.i -= 1; return self.err("type parameters are single uppercase letters") } }
                if !self.eat(",") { self.want("]")?; break }
            }
        }
        Ok(v)
    }
    /// `[T: Trait, U: A + B]`: only parameters with bounds need to be declared.
    fn bounds(&mut self) -> R<Vec<(String, Vec<String>)>> {
        let mut v = vec![];
        if self.eat("[") {
            while !self.eat("]") {
                let T::Upper(n) = self.bump() else { self.i -= 1; return self.err("type parameters are single uppercase letters") };
                let mut b = vec![];
                if self.eat(":") { b.push(self.upper("trait")?.0); while self.eat("+") { b.push(self.upper("trait")?.0) } }
                v.push((n, b));
                if !self.eat(",") { self.want("]")?; break }
            }
        }
        Ok(v)
    }
    fn conv(&mut self) -> Conv { if self.eatk("mut") { Conv::Mut } else if self.eatk("own") || self.eatk("move") { Conv::Own } else { Conv::Borrow } }
    fn func(&mut self, doc: String, export: bool, private: bool) -> R<FnDecl> {
        let start = self.span();
        self.wantk("fn")?;
        let (name, name_span) = self.lower("function")?;
        let bounds = self.bounds()?;
        self.want("(")?;
        let mut self_conv = None;
        let mut params = vec![];
        while !self.eat(")") {
            let c = self.conv();
            if self.eatk("self") { self_conv = Some(c) }
            else {
                let (n, s) = self.lower("parameter")?;
                if !self.is(":") { return self.err(format!("parameter `{n}` needs a type: `{n}: int`")) }
                self.i += 1;
                let c = if c == Conv::Borrow { self.conv() } else { c };
                let ty = self.ty()?;
                let default = if self.eat("=") { Some(self.expr()?) } else { None };
                params.push(Param { name: n, span: s, conv: c, ty, default });
            }
            if !self.eat(",") { self.want(")")?; break }
        }
        let (mut ret, mut ret_view) = (None, false);
        if self.eat("->") { ret_view = self.eatk("view"); ret = Some(self.ty()?) }
        let (mut requires, mut ensures) = (vec![], vec![]);
        loop {
            let save = self.i;
            self.nl();
            if self.eatk("requires") { requires.push(self.expr_nb()?) }
            else if self.eatk("ensures") { ensures.push(self.expr_nb()?) }
            else { if !self.is("{") && !self.is("=") { self.i = save } break }
        }
        let body = if self.is("{") { Some(self.block()?) }
            else if self.eat("=") { self.nl(); let e = self.expr()?; let s = e.span; self.end_stmt()?; Some(Block { stmts: vec![Stmt { kind: SK::Expr(e), span: s }], span: s }) }
            else { self.end_stmt()?; None };
        Ok(FnDecl { name, name_span, span: start.to(self.prev()), doc, bounds, self_conv, params, ret_view, ret, requires, ensures, body, export, is_unsafe: false, private })
    }

    // ---- types ----
    pub fn ty(&mut self) -> R<TypeExpr> {
        let s = self.span();
        let mut t = match self.cur().clone() {
            T::Int(n) => { self.i += 1; TypeExpr { kind: TyKind::Int(n), span: s } }
            T::K(k @ ("fn" | "sync")) => {
                self.i += 1;
                if k == "sync" { self.wantk("fn")? }
                self.want("(")?;
                let mut params = vec![];
                while !self.eat(")") { let c = self.conv(); params.push((c, self.ty()?)); if !self.eat(",") { self.want(")")?; break } }
                let ret = if self.eat("->") { Some(Box::new(self.ty()?)) } else { None };
                return Ok(TypeExpr { kind: TyKind::Fn { sync: k == "sync", params, ret }, span: s.to(self.prev()) });
            }
            T::P("(") => {
                self.i += 1;
                let mut v = vec![];
                while !self.eat(")") { v.push(self.ty()?); if !self.eat(",") { self.want(")")?; break } }
                if v.len() == 1 { v.pop().unwrap() } else { TypeExpr { kind: TyKind::Tuple(v), span: s.to(self.prev()) } }
            }
            T::P("[") => {
                self.i += 1;
                let e = self.ty()?;
                self.want("]")?;
                let sp = s.to(self.prev());
                let inner = self.diags.len();
                let _ = inner;
                self.diags.push(Diag::new("E0102", sp, "list types are written `List[T]`"));
                e
            }
            T::P("&") => { self.i += 1; if self.eatk("mut") {} self.diags.push(Diag::new("E0102", s, "parameters are borrowed by default; remove `&`").fix("remove `&`", vec![(s, String::new())])); self.ty()? }
            T::Ident(n) | T::Upper(n) => {
                self.i += 1;
                let (mut m, mut n) = (None, n);
                if self.is(".") && matches!(self.peek(1), T::Upper(_)) { self.i += 1; m = Some(n); let T::Upper(x) = self.bump() else { unreachable!() }; n = x }
                let mut args = vec![];
                if self.eat("[") { while !self.eat("]") { args.push(self.ty()?); if !self.eat(",") { self.want("]")?; break } } }
                TypeExpr { kind: TyKind::Name(m, n, args), span: s.to(self.prev()) }
            }
            t => { let m = format!("expected a type, found {}", describe(&t)); return self.err(m) }
        };
        loop {
            if self.eat("?") { t = TypeExpr { span: s.to(self.prev()), kind: TyKind::Opt(Box::new(t)) } }
            else if self.eat("!") { t = TypeExpr { span: s.to(self.prev()), kind: TyKind::Res(Box::new(t)) } }
            else if self.is("??") { self.i += 1; self.diags.push(Diag::new("E0102", s.to(self.prev()), "an optional of an optional is not useful")); }
            else { return Ok(t) }
        }
    }

    // ---- statements ----
    fn block(&mut self) -> R<Block> {
        let s = self.span();
        self.want("{")?;
        let save = std::mem::replace(&mut self.no_brace, false);
        let mut stmts = vec![];
        loop {
            self.nl();
            while matches!(self.cur(), T::Doc(_)) { self.i += 1; self.nl() }
            if self.eat("}") { break }
            if self.cur() == &T::Eof { self.no_brace = save; return self.err("expected `}`, found the end of the file") }
            match self.stmt().and_then(|x| { self.end_stmt()?; Ok(x) }) {
                Ok(x) => stmts.push(x),
                Err(()) => { // Skip to the end of this line, keeping braces balanced.
                    let mut d = 0;
                    loop {
                        match self.cur() {
                            T::Eof => { self.no_brace = save; return Err(()) }
                            T::Nl if d <= 0 => break,
                            T::P("{") => d += 1,
                            T::P("}") => { if d == 0 { break } d -= 1 }
                            _ => {}
                        }
                        self.i += 1;
                    }
                }
            }
        }
        self.no_brace = save;
        Ok(Block { stmts, span: s.to(self.prev()) })
    }
    fn stmt(&mut self) -> R<Stmt> {
        let s = self.span();
        let kind = match self.cur().clone() {
            T::K(k @ ("let" | "var")) => {
                self.i += 1;
                if self.isk("mut") { let m = self.span(); self.diags.push(Diag::new("E0102", s.to(m), "mutable variables are declared with `var`").fix("use `var`", vec![(s.to(m), "var".into())])); self.i += 1 }
                let pat = self.pat_one()?;
                let ty = if self.eat(":") { Some(self.ty()?) } else { None };
                if !self.is("=") { return self.err("variables are always initialized: expected `=`") }
                self.i += 1;
                let init = self.expr()?;
                let els = if self.eatk("else") { Some(self.block()?) } else { None };
                SK::Let { mutable: k == "var", pat, ty, init, els }
            }
            T::K("while") => { self.i += 1; let c = self.cond()?; SK::While(c, self.block()?) }
            T::Ident(w) if w == "loop" && matches!(self.peek(1), T::P("{")) => { self.i += 1; self.diags.push(Diag::new("E0102", s, "endless loops are written `while true { }`").fix("use `while true`", vec![(s, "while true".into())])); SK::While(Cond::E(Expr { kind: EK::Bool(true), span: s }), self.block()?) }
            T::K("for") => {
                self.i += 1;
                let mut conv = self.conv();
                let mut pat = self.pat_one()?;
                let mut index = None;
                if self.eat(",") {
                    let n = match &pat.kind { PK::Bind(n) => n.clone(), PK::Wild => "_".into(), _ => return self.err("expected a name for the index") };
                    index = Some((n, pat.span));
                    if conv == Conv::Borrow { conv = self.conv() }
                    pat = self.pat_one()?;
                }
                self.wantk("in")?;
                let iter = self.range_nb()?;
                SK::For { index, conv, pat, iter, body: self.block()? }
            }
            T::K("assert") => { self.i += 1; SK::Assert(self.expr()?) }
            _ => {
                let e = self.expr()?;
                let op = match self.cur() {
                    T::P("=") => Some(None),
                    T::P("+=") => Some(Some(BinOp::Add)), T::P("-=") => Some(Some(BinOp::Sub)), T::P("*=") => Some(Some(BinOp::Mul)), T::P("/=") => Some(Some(BinOp::Div)),
                    T::P("%=") => Some(Some(BinOp::Rem)), T::P("&=") => Some(Some(BinOp::And)), T::P("|=") => Some(Some(BinOp::Or)), T::P("^=") => Some(Some(BinOp::Xor)),
                    T::P("<<=") => Some(Some(BinOp::Shl)), T::P(">>=") => Some(Some(BinOp::Shr)),
                    _ => None,
                };
                match op { Some(op) => { self.i += 1; let r = self.expr()?; SK::Assign(e, op, r) } None => SK::Expr(e) }
            }
        };
        Ok(Stmt { kind, span: s.to(self.prev()) })
    }
    fn expr_nb(&mut self) -> R<Expr> { let s = std::mem::replace(&mut self.no_brace, true); let r = self.expr(); self.no_brace = s; r }
    fn range_nb(&mut self) -> R<Expr> {
        let s = std::mem::replace(&mut self.no_brace, true);
        let r = (|| {
            let a = self.expr()?;
            if self.is("..") || self.is("..=") { let inc = self.is("..="); self.i += 1; let b = self.expr()?; return Ok(Expr { span: a.span.to(b.span), kind: EK::Range(Box::new(a), Box::new(b), inc) }) }
            Ok(a)
        })();
        self.no_brace = s; r
    }
    fn cond(&mut self) -> R<Cond> {
        if self.eatk("let") {
            let conv0 = self.conv();
            let mut p = self.pat_one()?;
            // `if let x = optional` is short for `if let .some(x) = optional`.
            if matches!(p.kind, PK::Bind(_) | PK::Tuple(_) | PK::Wild) { p = Pat { span: p.span, kind: PK::Variant("some".into(), vec![p]) } }
            self.want("=")?;
            let c = self.conv();
            let e = self.expr_nb()?;
            return Ok(Cond::Let(p, if c == Conv::Borrow { conv0 } else { c }, e));
        }
        Ok(Cond::E(self.expr_nb()?))
    }

    // ---- patterns ----
    fn pat_one(&mut self) -> R<Pat> {
        let s = self.span();
        let kind = match self.cur().clone() {
            T::Ident(n) if n == "_" => { self.i += 1; PK::Wild }
            T::Ident(n) => { self.i += 1; if n.bytes().all(|b| !b.is_ascii_lowercase()) { PK::Lit(Box::new(Expr { kind: EK::Ident(n), span: s })) } else { PK::Bind(n) } }
            T::K("none") => { self.i += 1; PK::Variant("none".into(), vec![]) }
            T::Upper(_) if matches!(self.peek(1), T::P(".")) => { self.i += 1; return self.pat_one() }
            T::P(".") => {
                self.i += 1;
                let n = if self.eatk("none") { "none".to_string() } else { self.lower("variant")?.0 };
                let mut v = vec![];
                if self.eat("(") { while !self.eat(")") { v.push(self.pat_one()?); if !self.eat(",") { self.want(")")?; break } } }
                PK::Variant(n, v)
            }
            T::P("(") => { self.i += 1; let mut v = vec![]; while !self.eat(")") { v.push(self.pat_one()?); if !self.eat(",") { self.want(")")?; break } } PK::Tuple(v) }
            T::Int(_) | T::Float(_) | T::Char(_) | T::Str(_) | T::K("true" | "false") | T::P("-") => {
                let e = self.unary()?;
                if self.is("..") || self.is("..=") { let inc = self.is("..="); self.i += 1; let b = self.unary()?; PK::Range(Box::new(e), Box::new(b), inc) } else { PK::Lit(Box::new(e)) }
            }
            t => { let m = format!("expected a pattern, found {}", describe(&t)); return self.err(m) }
        };
        Ok(Pat { kind, span: s.to(self.prev()) })
    }

    // ---- expressions ----
    pub fn expr(&mut self) -> R<Expr> { self.coalesce() }
    fn coalesce(&mut self) -> R<Expr> {
        let a = self.or()?;
        if self.eat("??") { let b = self.coalesce()?; return Ok(Expr { span: a.span.to(b.span), kind: EK::Coalesce(Box::new(a), Box::new(b)) }) }
        Ok(a)
    }
    fn or(&mut self) -> R<Expr> {
        let mut a = self.and()?;
        loop {
            if self.is("|") && matches!(self.peek(1), T::P("|")) { let s = self.span(); self.i += 1; let s = s.to(self.span()); self.diags.push(Diag::new("E0102", s, "logical or is written `or`").fix("use `or`", vec![(s, "or".into())])); self.i += 1 }
            else if !self.eatk("or") { return Ok(a) }
            let b = self.and()?; a = Expr { span: a.span.to(b.span), kind: EK::Or(Box::new(a), Box::new(b)) }
        }
    }
    fn and(&mut self) -> R<Expr> {
        let mut a = self.not()?;
        loop {
            if self.is("&") && matches!(self.peek(1), T::P("&")) { let s = self.span(); self.i += 1; let s = s.to(self.span()); self.diags.push(Diag::new("E0102", s, "logical and is written `and`").fix("use `and`", vec![(s, "and".into())])); self.i += 1 }
            else if !self.eatk("and") { return Ok(a) }
            let b = self.not()?; a = Expr { span: a.span.to(b.span), kind: EK::And(Box::new(a), Box::new(b)) }
        }
    }
    fn not(&mut self) -> R<Expr> {
        let s = self.span();
        if self.eatk("not") { let e = self.not()?; return Ok(Expr { span: s.to(e.span), kind: EK::Not(Box::new(e)) }) }
        self.cmp()
    }
    fn cmp(&mut self) -> R<Expr> {
        let a = self.bin(0)?;
        let op = match self.cur() { T::P("==") => BinOp::Eq, T::P("!=") => BinOp::Ne, T::P("<") => BinOp::Lt, T::P("<=") => BinOp::Le, T::P(">") => BinOp::Gt, T::P(">=") => BinOp::Ge, _ => return Ok(a) };
        self.i += 1;
        let b = self.bin(0)?;
        if matches!(self.cur(), T::P("==" | "!=" | "<" | "<=" | ">" | ">=")) { return self.err("comparisons cannot be chained; join them with `and`") }
        Ok(Expr { span: a.span.to(b.span), kind: EK::Bin(op, Box::new(a), Box::new(b)) })
    }
    fn bin(&mut self, min: u8) -> R<Expr> {
        let mut a = self.cast()?;
        loop {
            let (p, op) = match self.cur() {
                T::P("|") if !matches!(self.peek(1), T::P("|")) => (1, BinOp::Or), T::P("^") => (2, BinOp::Xor), T::P("&") if !matches!(self.peek(1), T::P("&")) => (3, BinOp::And),
                T::P("<<") => (4, BinOp::Shl), T::P(">>") => (4, BinOp::Shr),
                T::P("+") => (5, BinOp::Add), T::P("-") => (5, BinOp::Sub), T::P("+%") => (5, BinOp::WAdd), T::P("-%") => (5, BinOp::WSub),
                T::P("*") => (6, BinOp::Mul), T::P("/") => (6, BinOp::Div), T::P("%") => (6, BinOp::Rem), T::P("*%") => (6, BinOp::WMul),
                _ => return Ok(a),
            };
            if p <= min { return Ok(a) }
            self.i += 1;
            let b = self.bin(p)?;
            a = Expr { span: a.span.to(b.span), kind: EK::Bin(op, Box::new(a), Box::new(b)) };
        }
    }
    fn cast(&mut self) -> R<Expr> {
        let mut a = self.unary()?;
        while self.eatk("as") { let t = self.ty()?; a = Expr { span: a.span.to(t.span), kind: EK::Cast(Box::new(a), t) } }
        Ok(a)
    }
    fn unary(&mut self) -> R<Expr> {
        let s = self.span();
        if self.eat("-") { let e = self.unary()?; return Ok(Expr { span: s.to(e.span), kind: EK::Neg(Box::new(e)) }) }
        if self.eat("~") { let e = self.unary()?; return Ok(Expr { span: s.to(e.span), kind: EK::BitNot(Box::new(e)) }) }
        if self.is("!") { self.diags.push(Diag::new("E0102", s, "logical not is written `not`").fix("use `not`", vec![(s, "not ".into())])); self.i += 1; let e = self.unary()?; return Ok(Expr { span: s.to(e.span), kind: EK::Not(Box::new(e)) }) }
        if self.is("&") { self.diags.push(Diag::new("E0102", s, "arguments are borrowed by default; remove `&`, or write `mut x` to let the function change it").fix("remove `&`", vec![(s, String::new())])); self.i += 1; self.eatk("mut"); return self.unary() }
        self.postfix()
    }
    fn args(&mut self) -> R<Vec<Arg>> {
        let save = std::mem::replace(&mut self.no_brace, false);
        let mut v = vec![];
        while !self.eat(")") {
            let name = if matches!(self.cur(), T::Ident(_)) && matches!(self.peek(1), T::P(":")) { let n = self.lower("argument")?; self.i += 1; Some(n) } else { None };
            let mutable = self.eatk("mut");
            self.eatk("own"); self.eatk("move");
            v.push(Arg { mutable, name, e: self.expr()? });
            if !self.eat(",") { self.want(")")?; break }
        }
        self.no_brace = save;
        Ok(v)
    }
    fn postfix(&mut self) -> R<Expr> {
        let mut e = self.primary()?;
        loop {
            let s = e.span;
            match self.cur() {
                T::P(".") => {
                    self.i += 1;
                    let fs = self.span();
                    let n = match self.bump() {
                        T::Ident(n) => n, T::Int(n) => n.to_string(), T::K("none") => "none".into(), T::K("copy") => "copy".into(),
                        // `t.0.1` lexes as a float.
                        T::Float(f) => { let t = format!("{f}"); let (a, b) = t.split_once('.').unwrap_or((&t, "0")); e = Expr { span: s.to(fs), kind: EK::Field(Box::new(e), a.into(), fs) }; b.to_string() }
                        T::Upper(n) => { // module.Type
                            self.i -= 1;
                            let EK::Ident(m) = &e.kind else { return self.err("expected a field or method name") };
                            let m = m.clone();
                            let _ = n;
                            let mut t = self.ty_name_only()?;
                            if let TyKind::Name(mm, _, _) = &mut t.kind { *mm = Some(m) }
                            e = Expr { span: s.to(t.span), kind: EK::Type(t) }; continue
                        }
                        _ => { self.i -= 1; return self.err("expected a field or method name after `.`") }
                    };
                    e = Expr { span: s.to(fs), kind: EK::Field(Box::new(e), n, fs) };
                }
                T::P("(") => { self.i += 1; let a = self.args()?; e = Expr { span: s.to(self.prev()), kind: EK::Call(Box::new(e), a) } }
                T::P("[") => {
                    self.i += 1;
                    let save = std::mem::replace(&mut self.no_brace, false);
                    let from = if self.is("..") || self.is("..=") { None } else { Some(Box::new(self.expr()?)) };
                    let k = if self.is("..") || self.is("..=") {
                        let inc = self.is("..="); self.i += 1;
                        let to = if self.is("]") { None } else { Some(Box::new(self.expr()?)) };
                        EK::Slice(Box::new(e), from, to, inc)
                    } else { EK::Index(Box::new(e), from.unwrap()) };
                    self.want("]")?;
                    self.no_brace = save;
                    e = Expr { span: s.to(self.prev()), kind: k };
                }
                T::P("?") => { self.i += 1; e = Expr { span: s.to(self.prev()), kind: EK::Try(Box::new(e)) } }
                T::P("!") => { self.i += 1; e = Expr { span: s.to(self.prev()), kind: EK::Unwrap(Box::new(e)) } }
                _ => return Ok(e),
            }
        }
    }
    fn ty_name_only(&mut self) -> R<TypeExpr> {
        let s = self.span();
        let T::Upper(n) = self.bump() else { self.i -= 1; return self.err("expected a type name") };
        let mut args = vec![];
        if self.eat("[") { while !self.eat("]") { args.push(self.ty()?); if !self.eat(",") { self.want("]")?; break } } }
        Ok(TypeExpr { kind: TyKind::Name(None, n, args), span: s.to(self.prev()) })
    }
    fn primary(&mut self) -> R<Expr> {
        let s = self.span();
        let kind = match self.cur().clone() {
            T::Int(n) => { self.i += 1; EK::Int(n) }
            T::Float(n) => { self.i += 1; EK::Float(n) }
            T::Char(n) => { self.i += 1; EK::Char(n) }
            T::K("true") => { self.i += 1; EK::Bool(true) }
            T::K("false") => { self.i += 1; EK::Bool(false) }
            T::K("none") => { self.i += 1; EK::None }
            T::K("self") => { self.i += 1; EK::SelfRef }
            T::Str(parts) => {
                self.i += 1;
                let mut v = vec![];
                for p in parts {
                    match p {
                        Part::Lit(s) => v.push(SP::Lit(s)),
                        Part::Expr(mut toks, spec) => {
                            if toks.first().map(|t| &t.t) == Some(&T::Eof) || toks.is_empty() { self.diags.push(Diag::new("E0102", s, "empty `{}` in string; write `\\{\\}` for literal braces")); return Err(()) }
                            if !matches!(toks.last(), Some(Token { t: T::Eof, .. })) { toks.push(Token { t: T::Eof, span: s }) }
                            let mut sub = Parser { t: toks, i: 0, diags: vec![], no_brace: false, ext: false };
                            let e = sub.expr();
                            if e.is_ok() && sub.cur() != &T::Eof { let _: R<()> = sub.err("unexpected text in string interpolation"); }
                            self.diags.append(&mut sub.diags);
                            v.push(SP::E(e?, spec));
                        }
                    }
                }
                EK::Str(v)
            }
            T::Ident(n) => { self.i += 1; EK::Ident(n) }
            T::Upper(_) => { let t = self.ty_name_only()?; EK::Type(t) }
            T::P(".") => { self.i += 1; if self.eatk("none") { EK::None } else { EK::DotVariant(self.lower("variant")?.0) } }
            T::P("(") => {
                self.i += 1;
                let save = std::mem::replace(&mut self.no_brace, false);
                let mut v = vec![]; let mut comma = false;
                while !self.eat(")") {
                    let a = self.expr()?;
                    v.push(if self.is("..") || self.is("..=") { let inc = self.is("..="); self.i += 1; let b = self.expr()?; Expr { span: a.span.to(b.span), kind: EK::Range(Box::new(a), Box::new(b), inc) } } else { a });
                    if !self.eat(",") { self.want(")")?; break } comma = true
                }
                self.no_brace = save;
                if v.len() == 1 && !comma { let mut e = v.pop().unwrap(); e.span = s.to(self.prev()); return Ok(e) }
                EK::Tuple(v)
            }
            T::P("[") => {
                self.i += 1;
                let save = std::mem::replace(&mut self.no_brace, false);
                let mut v = vec![]; let mut m = vec![]; let mut k = None;
                if self.eat(":") { self.want("]")?; self.no_brace = save; return Ok(Expr { kind: EK::Map(vec![]), span: s.to(self.prev()) }) }
                while !self.eat("]") {
                    let e = self.expr()?;
                    if self.eat(":") { let x = self.expr()?; m.push((e, x)) }
                    else if v.is_empty() && matches!(self.cur(), T::Ident(x) if x == "repeat") { self.i += 1; let n = self.expr()?; self.want("]")?; k = Some(EK::Repeat(Box::new(e), Box::new(n))); break }
                    else { v.push(e) }
                    if !self.eat(",") { self.want("]")?; break }
                }
                self.no_brace = save;
                k.unwrap_or(if m.is_empty() { EK::List(v) } else { EK::Map(m) })
            }
            T::P("|") => {
                self.i += 1;
                let mut ps = vec![];
                while !self.eat("|") {
                    self.eatk("mut");
                    let (n, sp) = self.lower("parameter")?;
                    let t = if self.eat(":") { Some(self.ty()?) } else { None };
                    ps.push((n, sp, t));
                    if !self.eat(",") { self.want("|")?; break }
                }
                let b = if self.is("{") { self.block_expr()? } else { self.expr()? };
                EK::Closure(ps, Box::new(b))
            }
            T::P("{") if !self.no_brace => return self.block_expr(),
            T::K("unsafe") => { self.i += 1; EK::Unsafe(self.block()?) }
            T::K("if") => return self.if_expr(),
            T::K("match") => {
                self.i += 1;
                let c = self.conv();
                let e = self.expr_nb()?;
                self.want("{")?;
                let save = std::mem::replace(&mut self.no_brace, false);
                let mut arms = vec![];
                loop {
                    self.nl();
                    if self.eat("}") { break }
                    self.eat("|");
                    let mut pats = vec![self.pat_one()?];
                    while self.eat("|") || { let n = self.i; self.nl(); let r = self.eat("|"); if !r { self.i = n } r } { pats.push(self.pat_one()?) }
                    let guard = if self.eatk("if") { Some(self.expr()?) } else { None };
                    self.want("=>")?;
                    let body = self.arm_body()?;
                    arms.push(Arm { pats, guard, body });
                    if !self.eat(",") && !self.is("}") { self.end_stmt()? }
                }
                self.no_brace = save;
                EK::Match(c, Box::new(e), arms)
            }
            T::K("return") => { self.i += 1; EK::Return(if matches!(self.cur(), T::Nl | T::P("}" | ",") | T::Eof) { None } else { Some(Box::new(self.expr()?)) }) }
            T::K("break") => { self.i += 1; EK::Break }
            T::K("continue") => { self.i += 1; EK::Continue }
            T::K("fail") => { self.i += 1; EK::Fail(Box::new(self.expr()?)) }
            t => { let m = format!("expected an expression, found {}", describe(&t)); return self.err(m) }
        };
        Ok(Expr { kind, span: s.to(self.prev()) })
    }
    /// An arm body is an expression or a single simple statement such as `x = 1`.
    fn arm_body(&mut self) -> R<Expr> {
        let s = self.stmt()?;
        Ok(match s.kind { SK::Expr(e) => e, _ => Expr { span: s.span, kind: EK::Block(Block { span: s.span, stmts: vec![s] }) } })
    }
    fn block_expr(&mut self) -> R<Expr> { let b = self.block()?; Ok(Expr { span: b.span, kind: EK::Block(b) }) }
    fn if_expr(&mut self) -> R<Expr> {
        let s = self.span();
        self.wantk("if")?;
        let c = self.cond()?;
        let b = self.block()?;
        let save = self.i;
        self.nl();
        let els = if self.eatk("else") { Some(Box::new(if self.isk("if") { self.if_expr()? } else { self.block_expr()? })) } else { self.i = save; None };
        Ok(Expr { span: s.to(self.prev()), kind: EK::If(Box::new(c), b, els) })
    }
}

pub fn snake(n: &str) -> String {
    let mut o = String::new();
    for (i, c) in n.chars().enumerate() { if c.is_uppercase() { if i > 0 { o.push('_') } o.extend(c.to_lowercase()) } else { o.push(c) } }
    o
}
