//! Type checking. Each function instance is checked with concrete types, which
//! keeps inference local and makes every generic call monomorphic.
use crate::{ast::*, diag::*, program::*, tast::*, types::*};
use std::rc::Rc;

/// What the surrounding code wants from an expression.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ex { Any, Ty(Ty), Discard }
impl Ex { fn ty(self) -> Option<Ty> { if let Ex::Ty(t) = self { Some(t) } else { None } } }

fn ex(kind: EK, span: Span) -> Expr { Expr { kind, span } }
fn id(n: &str, span: Span) -> Expr { ex(EK::Ident(n.into()), span) }
fn arg(e: Expr) -> Arg { Arg { mutable: false, name: None, e } }
fn literal(e: &Expr) -> bool { match &e.kind { EK::Int(_) | EK::Float(_) | EK::Char(_) | EK::None | EK::DotVariant(_) => true, EK::Neg(e) | EK::BitNot(e) => literal(e), EK::Bin(_, a, b) => literal(a) && literal(b), EK::List(v) => v.is_empty() || v.iter().all(literal), EK::Map(v) => v.is_empty(), EK::Call(f, _) => matches!(f.kind, EK::DotVariant(_)), _ => false } }

impl Ck {
    fn e(&mut self, d: Diag) -> TE { let s = d.span; self.err(d); TE::new(TK::Err, ERR, s) }
    fn mismatch(&mut self, want: Ty, got: &TE) -> TE {
        let mut d = Diag::new("E0202", got.span, "the types do not match").types(self.ty_s(want), self.ty_s(got.ty));
        if want.is_num() && got.ty.is_num() { let n = self.ty_s(want); d = d.fix(format!("convert with `as {n}`"), self.wrap(got.span, &format!(" as {n}"))) }
        else if want == self.str_() && !matches!(&*got.ty.k(), TyK::Unit | TyK::Closure(_)) { let t = self.src.text(got.span).to_string(); if !t.contains(['"', '\n']) { d = d.fix("convert to text", vec![(got.span, format!("\"{{{t}}}\""))]) } }
        else if self.as_opt(got.ty) == Some(want) || self.as_res(got.ty) == Some(want) { d = d.note("unwrap it with `?` (pass the failure to the caller), `?? default`, or `!` (stop the program if it is missing)") }
        self.e(d)
    }
    /// Append a suffix, adding parentheses when the expression needs them.
    fn wrap(&self, s: Span, suffix: &str) -> Vec<(Span, String)> {
        let t = self.src.text(s);
        let simple = { let mut d = 0; t.chars().all(|c| { match c { '(' | '[' => d += 1, ')' | ']' => d -= 1, _ => {} } d > 0 || !" +-*/%<>=&|^".contains(c) }) };
        if simple { vec![(s.tail(), suffix.into())] } else { vec![(s.head(), "(".into()), (s.tail(), format!("){suffix}"))] }
    }

    // ---- scopes and locals ----
    pub fn local(&mut self, name: &str, ty: Ty, mutable: bool, kind: LK, span: Span) -> LocalId {
        let closure = self.cx.closures.last().map_or(0, |c| c + 1);
        self.cx.locals.push(Local { name: name.into(), ty, mutable, kind, span, param: false, closure });
        let id = self.cx.locals.len() as u32 - 1;
        self.cx.scopes.last_mut().unwrap().push((name.into(), id));
        if self.record { self.types_at.push((span, ty)) }
        id
    }
    fn find(&self, n: &str) -> Option<LocalId> { self.cx.scopes.iter().rev().flat_map(|s| s.iter().rev()).find(|x| x.0 == n).map(|x| x.1) }
    fn is_std(&self) -> bool { self.mods[self.cx.module as usize].is_std }
    fn need_unsafe(&mut self, span: Span, what: &str) { if self.cx.unsafe_ == 0 && !self.is_std() { self.err(Diag::new("E0210", span, format!("{what} is only allowed inside `unsafe {{ }}`"))) } }

    // ---- ownership categories ----
    /// True for values whose storage belongs to somebody else.
    pub fn borrowed(&self, e: &TE) -> bool {
        if e.ty.has_ref() { return true }
        if self.is_copy(e.ty) { return false }
        match &e.k {
            TK::Slice(..) | TK::Const(_) => true,
            TK::Call(_, _, v) => *v,
            TK::Unwrap(x) | TK::Try(x) | TK::Coalesce(x, _) => x.is_place() || self.borrowed(x),
            TK::Field(b, _) | TK::Index(b, _) => !b.is_place(),
            TK::Intrin("view", ..) => true,
            _ => false,
        }
    }
    /// Use an expression where its value must be owned.
    pub fn own(&mut self, mut e: TE) -> TE {
        if let TyK::Ref(t) = *e.ty.k() {
            let s = e.span; e = TE::new(TK::Deref(Box::new(e)), t, s);
            if self.is_copy(t) { return e }
        }
        if matches!(&*e.ty.k(), TyK::Closure(_)) { return self.e(Diag::new("E0211", e.span, "a closure can be called or passed to a function, but not stored or returned").note("declare a named `fn` instead")) }
        if !e.ty.has_ref() && self.is_copy(e.ty) { return e }
        if let TK::Local(l) = e.k {
            let lo = &self.cx.locals[l as usize];
            let cur = self.cx.closures.last().map_or(0, |c| c + 1);
            if matches!(lo.kind, LK::Owned | LK::OwnedRef) && !e.ty.has_ref() {
                if lo.closure == cur { e.k = TK::Move(l); return e }
                let n = lo.name.clone();
                return self.e(Diag::new("E0302", e.span, format!("a closure cannot move `{n}` out of the surrounding function")).fix("copy it", self.wrap(e.span, ".copy()")));
            }
            let (n, k, sp, param) = (lo.name.clone(), lo.kind, lo.span, lo.param);
            let mut d = Diag::new("E0302", e.span, format!("`{n}` is borrowed, but this position needs to own the value")).fix("copy it", self.wrap(e.span, ".copy()"));
            if param && k == LK::Alias && n != "self" { d = d.note_at(sp, format!("or take ownership with `own {n}`")) }
            return self.e(d);
        }
        if let TK::Unwrap(x) | TK::Try(x) | TK::Coalesce(x, _) = &mut e.k {
            if let TK::Local(l) = x.k { let lo = &self.cx.locals[l as usize]; if matches!(lo.kind, LK::Owned | LK::OwnedRef) && lo.closure == self.cx.closures.last().map_or(0, |c| c + 1) && !x.ty.has_ref() { x.k = TK::Move(l); return e } }
        }
        if e.is_place() || self.borrowed(&e) {
            let what = match &e.k { TK::Field(_, _) => "a field", TK::Index(..) | TK::MapAt { .. } => "an element", TK::Slice(..) => "a slice", TK::Const(_) => "a constant", _ => "a view" };
            let t = self.ty_s(e.ty.strip());
            return self.e(Diag::new("E0302", e.span, format!("{what} of type `{t}` is borrowed, but this position needs to own the value")).fix("copy it", self.wrap(e.span, ".copy()")));
        }
        e
    }
    /// Check that a place may be changed.
    pub fn make_mut(&mut self, mut e: TE) -> TE {
        if let TyK::Ref(t) = *e.ty.k() { let s = e.span; e = TE::new(TK::Deref(Box::new(e)), t, s) }
        let span = e.span;
        self.mut_walk(&mut e, span);
        e
    }
    fn mut_walk(&mut self, e: &mut TE, span: Span) {
        let std = self.is_std();
        match &mut e.k {
            TK::Local(l) => {
                let lo = self.cx.locals[*l as usize].clone();
                if lo.closure != self.cx.closures.last().map_or(0, |c| c + 1) {
                    if let Some(c) = self.cx.closures.iter().rev().take_while(|c| **c + 1 != lo.closure).find(|c| self.closures[**c as usize].sync) { let _ = c; self.err(Diag::new("E0307", span, format!("this closure may only read its surroundings, so it cannot change `{}`", lo.name))); return }
                }
                if lo.kind == LK::MutRef || lo.mutable && matches!(lo.kind, LK::Owned | LK::OwnedRef) { return }
                let n = &lo.name;
                let mut d = Diag::new("E0303", span, format!("`{n}` cannot be changed"));
                d = match lo.kind {
                    LK::Alias | LK::OwnedRef if lo.param && n == "self" => d.note("declare the method with `mut self`"),
                    LK::Alias if lo.param => { let sp = lo.span.head(); d.note_at(lo.span, "parameters are read-only by default").fix(format!("take `mut {n}`"), vec![(sp, "mut ".into())]) }
                    LK::Owned | LK::OwnedRef if !lo.param && self.src.text(Span { start: lo.span.start.saturating_sub(4), end: lo.span.start, ..lo.span }) == "let " => d.fix(format!("declare `var {n}`"), vec![(Span { start: lo.span.start - 4, end: lo.span.start - 1, ..lo.span }, "var".into())]),
                    LK::Alias | LK::View => d.note_at(lo.span, format!("`{n}` is a view of another value; change the original, bind it with `mut`, or start from a `.copy()`")),
                    _ => d.note_at(lo.span, "it is declared without `var`"),
                };
                self.err(d)
            }
            TK::Field(b, _) | TK::Index(b, _) => {
                if matches!(e.k, TK::Field(..)) { let TK::Field(b, i) = &e.k else { unreachable!() }; if let Some((a, _)) = b.ty.adt() { if self.mods[self.adts[a as usize].module as usize].is_std && !std { let n = self.field_name(b.ty, *i); let t = self.ty_s(b.ty); self.err(Diag::new("E0303", span, format!("`{n}` of `{t}` is read-only; use the methods of `{t}`"))); return } } }
                let (TK::Field(b, _) | TK::Index(b, _)) = &mut e.k else { unreachable!() };
                if b.is_place() { self.mut_walk(b, span) } else if self.borrowed(b) { self.err(Diag::new("E0303", span, "a view cannot be changed")) }
            }
            TK::MapAt { base, conv, .. } => { *conv = Conv::Mut; if base.is_place() { self.mut_walk(base, span) } }
            TK::Deref(_) => self.err(Diag::new("E0303", span, "a view cannot be changed; use a method that gives changeable access, or index the collection directly")),
            TK::Unwrap(b) if b.is_place() => self.mut_walk(b, span),
            TK::Static(_) | TK::PtrAt(..) | TK::Err => {}
            _ => if self.borrowed(e) { self.err(Diag::new("E0303", span, "a view cannot be changed")) },
        }
    }
    fn field_name(&self, t: Ty, i: u32) -> String { match t.adt() { Some((a, _)) => if let AdtKind::Struct(f) = &self.adts[a as usize].kind { f[i as usize].name.clone() } else { i.to_string() }, None => i.to_string() } }

    // ---- conversions ----
    fn unref(&self, e: TE) -> TE { if let TyK::Ref(t) = *e.ty.k() { let s = e.span; TE::new(TK::Deref(Box::new(e)), t, s) } else { e } }
    pub fn coerce(&mut self, e: TE, want: Ty) -> TE {
        let got = e.ty;
        if got == want || got == ERR || want == ERR || got == NEVER { return e }
        let s = e.span;
        if let TyK::Ref(t) = *got.k() { if !matches!(*want.k(), TyK::Ref(_)) { let _ = t; let d = self.unref(e); return self.coerce(d, want) } }
        if let (Some((a, sa)), Some((b, sb))) = (got.int(), want.int()) { if (sa == sb && a < b) || (!sa && sb && a < b) { return TE::new(TK::Cast(Box::new(e)), want, s) } }
        if got == F32 && want == F64 { return TE::new(TK::Cast(Box::new(e)), want, s) }
        if let Some(x) = self.as_opt(want) { if self.as_opt(got).is_none() { let v = self.coerce(e, x); if v.ty == ERR { return v } let v = self.own(v); return TE::new(TK::Variant(1, vec![v]), want, s) } }
        if let Some(x) = self.as_res(want) { if self.as_res(got).is_none() { let v = self.coerce(e, x); if v.ty == ERR { return v } let v = self.own(v); return TE::new(TK::Variant(0, vec![v]), want, s) } }
        self.mismatch(want, &e)
    }
    /// Convert a returned expression to the representation of a view.
    fn coerce_view(&mut self, e: TE, want: Ty) -> TE {
        let s = e.span;
        if e.ty == ERR || e.ty == NEVER || e.ty == want && (e.ty.has_ref() || self.is_copy(want) || self.borrowed(&e) || matches!(e.k, TK::Str(_) | TK::Variant(..))) { return e }
        if let TyK::Ref(t) = *want.k() {
            if e.ty != t { return self.mismatch(t, &e) }
            if e.is_place() || self.borrowed(&e) { return TE::new(TK::Intrin("addr", vec![e], t), want, s) }
            return self.e(Diag::new("E0305", s, "this value is created here, so the function cannot return a view of it").note("return it by value: remove `view` from the signature"));
        }
        if e.ty == want { if e.is_place() { return TE::new(TK::Intrin("view", vec![e], want), want, s) } return self.e(Diag::new("E0305", s, "this value is created here, so the function cannot return a view of it").note("return it by value: remove `view` from the signature")) }
        if let Some(x) = self.as_opt(want) { if self.as_opt(e.ty).is_none() { let v = self.coerce_view(e, x); return TE::new(TK::Variant(1, vec![v]), want, s) } }
        if let Some(x) = self.as_res(want) { if self.as_res(e.ty).is_none() { let v = self.coerce_view(e, x); return TE::new(TK::Variant(0, vec![v]), want, s) } }
        self.coerce(e, want)
    }

    // ---- functions ----
    pub fn inst(&mut self, f: u32, subst: Subst, fnargs: Vec<Ty>) -> u32 {
        let info = &self.fns[f as usize];
        let tys: Vec<Ty> = info.tparams.iter().map(|p| subst.get(*p).unwrap_or(ERR)).collect();
        let key = (f, tys.clone(), fnargs.clone());
        if let Some(&i) = self.inst_map.get(&key) { return i }
        let subst = Subst(info.tparams.iter().copied().zip(tys).collect());
        let sig = info.sig.clone();
        let mut fa = fnargs.iter();
        let params = sig.params.iter().map(|(c, t)| if matches!(&*t.k(), TyK::Fn { .. }) { (*c, *fa.next().unwrap_or(&ERR)) } else { (*c, t.subst(&subst)) }).collect();
        let r = sig.ret.subst(&subst);
        let ret = if sig.ret_view { self.view_ty(r) } else { r };
        // A view of something freely copyable is just the value.
        let ret_view = sig.ret_view && (ret.has_ref() || !self.is_copy(ret));
        self.insts.push(Inst { f, subst, fnargs, params, ret, ret_view });
        self.bodies.push(None);
        let id = self.insts.len() as u32 - 1;
        self.inst_map.insert(key, id);
        id
    }
    /// Type-check the body of an instance (once).
    pub fn body(&mut self, i: u32) -> Rc<TFn> {
        if let Some(b) = &self.bodies[i as usize] { return b.clone() }
        let it = self.insts[i as usize].clone();
        let (decl, module, self_ty) = { let f = &self.fns[it.f as usize]; (f.decl.clone(), f.module, f.self_ty) };
        let self_ty = self_ty.map(|t| t.subst(&it.subst));
        let save = std::mem::replace(&mut self.cx, Cx { module, f: it.f, inst: i, subst: it.subst.clone(), scopes: vec![vec![]], ret: Some(it.ret), ret_view: it.ret_view, unsafe_: decl.is_unsafe as u32, self_ty, ensures: decl.ensures.clone(), ..Default::default() });
        let mut params = vec![];
        let mut names: Vec<(String, Span)> = vec![];
        if decl.self_conv.is_some() { names.push(("self".into(), decl.name_span)) }
        names.extend(decl.params.iter().map(|p| (p.name.clone(), p.span)));
        for ((n, s), (c, t)) in names.iter().zip(&it.params) {
            let kind = self.param_kind(*c, *t);
            let l = self.local(n, *t, *c != Conv::Borrow, kind, *s);
            self.cx.locals[l as usize].param = true;
            params.push(l);
        }
        let mut pre = vec![];
        for r in &decl.requires { let t = self.check_assert(r, "requires"); pre.push(t) }
        let b = decl.body.clone().unwrap_or(Block { stmts: vec![], span: decl.span });
        let b = if it.ret_view { push_return_block(b) } else { b };
        let end = Span { start: b.span.end.saturating_sub(1), ..b.span };
        let want = if it.ret == UNIT { Ex::Discard } else if it.ret_view { Ex::Any } else { Ex::Ty(it.ret) };
        // `()!` functions may simply end.
        let want = if self.as_res(it.ret) == Some(UNIT) { Ex::Any } else { want };
        let tail = if it.ret_view { self.block(&b, want) } else { self.value_block(&b, want) };
        let body = self.finish_return(tail, end);
        let body = TE::new(TK::Block(pre, Some(Box::new(body))), NEVER, b.span);
        let cx = std::mem::replace(&mut self.cx, save);
        let t = Rc::new(TFn { params, locals: cx.locals, body, ret: it.ret, ret_view: it.ret_view, span: decl.span });
        self.bodies[i as usize] = Some(t.clone());
        crate::own::check(self, i, &t);
        t
    }
    fn param_kind(&self, c: Conv, t: Ty) -> LK {
        match c { Conv::Mut => LK::MutRef, _ if self.is_copy(t) && t.k().as_ref() != &TyK::Err && self.scalar_like(t) => LK::Owned, Conv::Borrow => LK::Alias, Conv::Own => LK::OwnedRef }
    }
    /// Types passed in a register.
    pub fn scalar_like(&self, t: Ty) -> bool { self.layout(t).s.is_some() }
    fn finish_return(&mut self, e: TE, end: Span) -> TE {
        let s = e.span;
        if e.ty == NEVER { return e }
        let Some(ret) = self.cx.ret else { return e };
        let v = if ret == UNIT {
            return TE::new(TK::Block(vec![TS::Expr(e)], Some(Box::new(TE::new(TK::Return(None), NEVER, end)))), NEVER, s);
        } else if self.as_res(ret) == Some(UNIT) && e.ty == UNIT {
            let u = TE::new(TK::Unit, UNIT, end);
            let ok = TE::new(TK::Variant(0, vec![u]), ret, end);
            return TE::new(TK::Block(vec![TS::Expr(e)], Some(Box::new(TE::new(TK::Return(Some(Box::new(ok))), NEVER, end)))), NEVER, s);
        } else if e.ty == UNIT {
            let t = self.ty_s(ret);
            return self.e(Diag::new("E0202", end, format!("this function must return `{t}`, but its last statement has no value")).types(t, "()"));
        } else if self.cx.ret_view && self.cx.closures.is_empty() { self.coerce_view(e, ret) } else { let v = self.coerce(e, ret); self.own(v) };
        self.returning(v)
    }
    fn returning(&mut self, v: TE) -> TE {
        let s = v.span;
        if !self.cx.closures.is_empty() || self.cx.ensures.is_empty() || v.ty == ERR { return TE::new(TK::Return(Some(Box::new(v))), NEVER, s) }
        let ens = self.cx.ensures.clone();
        self.cx.scopes.push(vec![]);
        let (ty, kind) = (v.ty, if self.borrowed(&v) { LK::View } else { LK::Owned });
        let l = self.local("result", ty, false, kind, s);
        let mut st = vec![TS::Let(l, v)];
        for e in &ens { let t = self.check_assert(e, "ensures"); st.push(t) }
        self.cx.scopes.pop();
        let r = TE::new(if self.is_copy(ty) || kind == LK::View { TK::Local(l) } else { TK::Move(l) }, ty, s);
        TE::new(TK::Block(st, Some(Box::new(TE::new(TK::Return(Some(Box::new(r))), NEVER, s)))), NEVER, s)
    }
    fn check_assert(&mut self, e: &Expr, what: &str) -> TS {
        let s = e.span;
        let text = self.src.text(s).to_string();
        // Comparisons report both sides.
        if let EK::Bin(op @ (BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge), a, b) = &e.kind {
            self.cx.scopes.push(vec![]);
            let (ta, tb) = self.pair(a, b, Ex::Any);
            let (sa, sb) = (ta.span, tb.span);
            let (tya, tyb) = (ta.ty.strip(), tb.ty.strip());
            let st = vec![self.bind_ref("$l", ta), self.bind_ref("$r", tb)];
            let (la, lb) = (self.find("$l").unwrap(), self.find("$r").unwrap());
            let (ea, eb) = (TE::new(TK::Local(la), tya, sa), TE::new(TK::Local(lb), tyb, sb));
            let c = self.compare(*op, ea.clone(), eb.clone(), s);
            let show = |e: TE| IP::E(e, Spec::default());
            let msg = vec![IP::Lit(format!("{what} failed: {text}\n  left:  ").into()), show(ea), IP::Lit("\n  right: ".into()), show(eb)];
            let p = TE::new(TK::Panic(msg), NEVER, s);
            self.cx.scopes.pop();
            let mut st = st;
            st.push(TS::Expr(TE::new(TK::If(Box::new(TCond::E(TE::new(TK::Not(Box::new(c)), BOOL, s))), Box::new(p), None), UNIT, s)));
            return TS::Expr(TE::new(TK::Block(st, None), UNIT, s));
        }
        let c = self.check(e, Ex::Ty(BOOL));
        let c = self.coerce(c, BOOL);
        let p = TE::new(TK::Panic(vec![IP::Lit(format!("{what} failed: {text}").into())]), NEVER, s);
        TS::Expr(TE::new(TK::If(Box::new(TCond::E(TE::new(TK::Not(Box::new(c)), BOOL, s))), Box::new(p), None), UNIT, s))
    }
    /// Bind without moving: places become aliases, temporaries are kept.
    fn bind_ref(&mut self, n: &str, e: TE) -> TS {
        let e = self.unref(e);
        let s = e.span;
        let kind = self.bind_kind(&e, Conv::Borrow);
        let l = self.local(n, e.ty, false, kind, s);
        TS::Let(l, e)
    }
    fn bind_kind(&self, e: &TE, c: Conv) -> LK {
        if c == Conv::Mut { return LK::MutRef }
        if e.ty.has_ref() { return LK::View }
        if self.is_copy(e.ty) { return LK::Owned }
        if e.is_place() || matches!(e.k, TK::Unwrap(_) | TK::Coalesce(..) | TK::Field(..) | TK::Index(..)) && self.borrowed(e) { return if self.is_header(e.ty) { LK::View } else { LK::Alias } }
        if self.borrowed(e) { LK::View } else { LK::Owned }
    }

    // ---- statements ----
    pub fn block(&mut self, b: &Block, want: Ex) -> TE {
        self.cx.scopes.push(vec![]);
        let mut st = vec![];
        let mut tail = None;
        let mut never = false;
        let n = b.stmts.len();
        for (i, s) in b.stmts.iter().enumerate() {
            if let (SK::Expr(e), true) = (&s.kind, i + 1 == n && want != Ex::Discard) {
                let t = self.check(e, want);
                let t = if let Ex::Ty(w) = want { self.coerce(t, w) } else { t };
                never |= t.ty == NEVER;
                tail = Some(Box::new(t));
                break;
            }
            if let Some(t) = self.stmt(s) { if let TS::Expr(e) = &t { never |= e.ty == NEVER } st.push(t) }
        }
        self.cx.scopes.pop();
        let ty = if never { NEVER } else { tail.as_ref().map_or(UNIT, |t| t.ty) };
        TE::new(TK::Block(st, tail), ty, b.span)
    }
    /// A block whose tail may not refer to the block's own locals, so it is owned.
    fn value_block(&mut self, b: &Block, want: Ex) -> TE {
        let mut t = self.block(b, want);
        if want != Ex::Discard { if let TK::Block(_, Some(x)) = &mut t.k { let v = std::mem::replace(&mut **x, TE::new(TK::Unit, UNIT, b.span)); **x = self.tail(v) } }
        t
    }
    fn tail(&mut self, e: TE) -> TE { if e.ty.has_ref() && !matches!(*e.ty.k(), TyK::Ref(t) if self.is_copy(t)) { e } else { self.own(e) } }

    fn stmt(&mut self, s: &Stmt) -> Option<TS> {
        Some(match &s.kind {
            SK::Expr(e) => {
                let t = self.check(e, Ex::Discard);
                if let Some(x) = self.as_res(t.ty) { if x != ERR && !matches!(t.k, TK::If(..) | TK::Match(..) | TK::Block(..)) {
                    self.err(Diag::new("E0207", e.span, "this call can fail, and the error is ignored").fix("pass the error to the caller", vec![(e.span.tail(), "?".into())]).note("or handle it: `!` stops the program, `match` decides, `let _ = ...` ignores it on purpose"))
                } }
                TS::Expr(t)
            }
            SK::Assert(e) => self.check_assert(e, "assertion"),
            SK::Let { mutable, pat, ty, init, els } => self.let_(*mutable, pat, ty.as_ref(), init, els.as_ref(), s.span),
            SK::Assign(Expr { kind: EK::Tuple(ls), span: ts }, None, r) => {
                // `(a, b) = (b, a)`: evaluate everything first, then assign one by one.
                let n = self.cx.locals.len();
                let names: Vec<String> = (0..ls.len()).map(|i| format!("$a{n}_{i}")).collect();
                let pat = Pat { kind: PK::Tuple(names.iter().map(|n| Pat { kind: PK::Bind(n.clone()), span: *ts }).collect()), span: *ts };
                let mut v = vec![Stmt { kind: SK::Let { mutable: false, pat, ty: None, init: r.clone(), els: None }, span: s.span }];
                for (l, n) in ls.iter().zip(&names) { v.push(Stmt { kind: SK::Assign(l.clone(), None, Expr { kind: EK::Ident(n.clone()), span: l.span }), span: l.span }) }
                TS::Expr(self.block(&Block { stmts: v, span: s.span }, Ex::Discard))
            }
            SK::Assign(l, op, r) => self.assign(l, *op, r, s.span),
            SK::While(c, b) => {
                self.cx.scopes.push(vec![]);
                let c = self.cond(c);
                self.cx.loops += 1;
                let b = self.block(b, Ex::Discard);
                self.cx.loops -= 1;
                self.cx.scopes.pop();
                TS::While(c, b)
            }
            SK::For { index, conv, pat, iter, body } => return self.for_(index, *conv, pat, iter, body, s.span),
        })
    }
    fn let_(&mut self, mutable: bool, pat: &Pat, ty: Option<&TypeExpr>, init: &Expr, els: Option<&Block>, span: Span) -> TS {
        let want = ty.map(|t| self.ty(t));
        if let Some(b) = els {
            let t = self.check(init, Ex::Any);
            let pat2 = if matches!(pat.kind, PK::Variant(..)) { pat.clone() } else { Pat { span: pat.span, kind: PK::Variant("some".into(), vec![pat.clone()]) } };
            let eb = self.block(b, Ex::Discard);
            if eb.ty != NEVER && eb.ty != ERR { self.err(Diag::new("E0211", b.span, "the `else` block of a `let` must leave the scope with return, break, continue or fail")) }
            let (t, c) = self.scrutinee(t, Conv::Borrow);
            let p = self.pat(&pat2, t.ty, c, &t);
            if mutable { self.pat_var(&p) }
            return TS::LetPat(p, c, t, Some(eb));
        }
        let t = self.check(init, want.map_or(Ex::Any, Ex::Ty));
        let t = match want { Some(w) => self.coerce(t, w), None => t };
        match &pat.kind {
            PK::Bind(n) => {
                if t.ty == UNIT && !n.starts_with('_') && self.cx.subst.0.is_empty() { self.err(Diag::new("E0202", init.span, "this expression has no value to bind")) }
                if t.ty == NEVER { return TS::Expr(t) }
                if matches!(&*t.ty.k(), TyK::Closure(_)) {
                    if mutable { self.err(Diag::new("E0211", init.span, "a variable that holds a closure cannot change; use `let`")) }
                    let l = self.local(n, t.ty, false, LK::Owned, pat.span);
                    return TS::Let(l, t);
                }
                // Binding a whole variable moves it; binding a part of one, or a view, borrows it.
                let t = if matches!(t.k, TK::Local(_)) && !n.starts_with("$b") && !t.ty.has_ref() { match self.cx.locals[if let TK::Local(l) = t.k { l as usize } else { 0 }].kind { LK::Owned | LK::OwnedRef => self.own(t), _ => t } } else { t };
                let t = if self.borrowed(&t) && !self.is_copy(t.ty) || t.is_place() && !self.is_copy(t.ty) { t } else if t.ty.has_ref() { t } else { self.own(t) };
                let t = if let TyK::Ref(x) = *t.ty.k() { if self.is_copy(x) { self.own(t) } else { t } } else { t };
                let kind = self.bind_kind(&t, Conv::Borrow);
                let l = self.local(n, t.ty, mutable, kind, pat.span);
                TS::Let(l, t)
            }
            _ => {
                let (t, c) = self.scrutinee(t, Conv::Borrow);
                let p = self.pat(pat, t.ty, c, &t);
                if !self.irrefutable(&p) { self.err(Diag::new("E0206", pat.span, "this pattern may not match; add `else { ... }` or use `match`")) }
                if mutable { self.pat_var(&p) }
                let _ = span;
                TS::LetPat(p, c, t, None)
            }
        }
    }
    fn pat_var(&mut self, p: &TPat) { match p { TPat::Bind(l) => self.cx.locals[*l as usize].mutable = true, TPat::Variant(_, v, _) | TPat::Tuple(v, _) => v.iter().for_each(|p| self.pat_var(p)), _ => {} } }
    fn assign(&mut self, l: &Expr, op: Option<BinOp>, r: &Expr, span: Span) -> TS {
        if let (EK::Ident(n), None) = (&l.kind, op) { if n == "_" { let t = self.check(r, Ex::Any); return TS::Expr(t) } }
        // `m[k] = v` inserts.
        if let (EK::Index(b, k), None) = (&l.kind, op) {
            let tb = self.check(b, Ex::Any);
            if self.as_map(tb.ty.strip()).is_some() { let f = ex(EK::Field(b.clone(), "set".into(), l.span), l.span); let t = self.check(&ex(EK::Call(Box::new(f), vec![arg((**k).clone()), arg(r.clone())]), span), Ex::Discard); return TS::Expr(t) }
        }
        let p = self.check(l, Ex::Any);
        if p.ty == ERR { self.check(r, Ex::Any); return TS::Expr(p) }
        if !p.is_place() && !matches!(p.k, TK::Unwrap(_)) { return TS::Expr(self.e(Diag::new("E0211", l.span, "this expression cannot be assigned to"))) }
        if op == Some(BinOp::Add) && p.ty == self.str_() {
            let f = ex(EK::Field(Box::new(l.clone()), "append".into(), l.span), l.span);
            let rt = self.check(r, Ex::Any);
            let a = if rt.ty == CHAR || rt.ty == U8 { ex(EK::Str(vec![SP::E(r.clone(), String::new())]), r.span) } else { r.clone() };
            return TS::Expr(self.check(&ex(EK::Call(Box::new(f), vec![arg(a)]), span), Ex::Discard));
        }
        // Re-pointing a view variable.
        if let TK::Local(lid) = p.k { let lo = &self.cx.locals[lid as usize]; if op.is_none() && lo.mutable && !lo.param && matches!(lo.kind, LK::Alias | LK::View) {
            let (kind, n) = (lo.kind, lo.name.clone());
            let t = self.check(r, Ex::Ty(p.ty));
            let t = self.coerce(t, p.ty);
            if t.ty == ERR || t.ty == NEVER { return TS::Expr(t) }
            if self.bind_kind(&t, Conv::Borrow) != kind && !(kind == LK::View && matches!(t.k, TK::Str(_))) { let d = Diag::new("E0302", r.span, format!("`{n}` is a view, so it can only point at existing values")).note("to hold a new value, start with an owned one: add `.copy()` where the variable is declared"); return TS::Expr(self.e(d)) }
            return TS::Assign(p, t);
        } }
        let p = self.make_mut(p);
        let want = p.ty;
        match op {
            None => { let t = self.check(r, Ex::Ty(want)); let t = self.coerce(t, want); TS::Assign(p, self.own(t)) }
            Some(op) => {
                if !want.is_num() { let t = self.ty_s(want); return TS::Expr(self.e(Diag::new("E0202", l.span, format!("`{t}` does not support this operator")))) }
                let shift = matches!(op, BinOp::Shl | BinOp::Shr);
                let t = self.check(r, Ex::Ty(want));
                let t = if shift && t.ty.is_int() { TE { span: t.span, ty: want, k: TK::Cast(Box::new(t)) } } else { self.coerce(t, want) };
                TS::AssignOp(p, op, self.own(t))
            }
        }
    }
    fn for_(&mut self, index: &Option<(String, Span)>, conv: Conv, pat: &Pat, iter: &Expr, body: &Block, span: Span) -> Option<TS> {
        if let EK::Range(a, b, inc) = &iter.kind {
            if index.is_some() { return Some(TS::Expr(self.e(Diag::new("E0211", pat.span, "a range has one loop variable")))) }
            let (from, to) = self.pair(a, b, Ex::Any);
            let ty = from.ty;
            if !ty.is_int() && ty != ERR { let t = self.ty_s(ty); return Some(TS::Expr(self.e(Diag::new("E0202", iter.span, "ranges need integers").types("int", t)))) }
            self.cx.scopes.push(vec![]);
            let var = match &pat.kind { PK::Bind(n) => Some(self.local(n, ty, false, LK::Owned, pat.span)), PK::Wild => None, _ => { self.err(Diag::new("E0211", pat.span, "expected a variable name")); None } };
            self.cx.loops += 1;
            let body = self.block(body, Ex::Discard);
            self.cx.loops -= 1;
            self.cx.scopes.pop();
            return Some(TS::ForRange { var, from, to, inc: *inc, body });
        }
        let t = self.check(iter, Ex::Any);
        let t = self.unref(t);
        if t.ty == ERR { return None }
        self.cx.scopes.push(vec![]);
        let mut pre = vec![];
        // Keep temporaries alive for the whole loop.
        let mut list = if t.is_place() { t } else { let ty = t.ty; let s = t.span; let st = self.bind_ref("$it", t); pre.push(st); let l = self.find("$it").unwrap(); if conv != Conv::Borrow { self.cx.locals[l as usize].mutable = true } TE::new(TK::Local(l), ty, s) };
        let lty = list.ty;
        let field = |list: &TE, i: u32, ty: Ty| TE::new(TK::Field(Box::new(list.clone()), i), ty, list.span);
        let r = if self.as_list(lty).is_some() || matches!(&*lty.k(), TyK::Array(..)) || lty.adt().is_some_and(|a| a.0 == self.l_set) {
            if lty.adt().is_some_and(|a| a.0 == self.l_set) { let m = self.fields(lty, 0)[0]; let k = self.fields(m, 0)[0]; list = field(&field(&list, 0, m), 0, k) }
            let el = self.as_list(list.ty).unwrap_or_else(|| if let TyK::Array(t, _) = &*list.ty.k() { *t } else { ERR });
            if conv == Conv::Mut { list = self.make_mut(list) }
            if conv == Conv::Own { self.err(Diag::new("E0211", span, "`for` borrows the elements; use `while let x = list.pop()` to take them out")) }
            let index = index.as_ref().map(|(n, s)| self.local(n, INT, false, LK::Owned, *s));
            let fake = TE::new(TK::Index(Box::new(list.clone()), Box::new(TE::new(TK::Int(0), INT, span))), el, span);
            let pat = self.pat(pat, el, conv, &fake);
            if !self.irrefutable(&pat) { self.err(Diag::new("E0206", span, "the loop pattern may not match every element")) }
            self.cx.loops += 1;
            let body = self.block(body, Ex::Discard);
            self.cx.loops -= 1;
            TS::ForList { index, conv, pat, list, second: None, body }
        } else if let Some((k, v)) = self.as_map(lty) {
            let (fk, fv) = (field(&list, 0, self.list(k)), field(&list, 1, self.list(v)));
            let fake = |l: &TE, t: Ty| TE::new(TK::Index(Box::new(l.clone()), Box::new(TE::new(TK::Int(0), INT, span))), t, span);
            if conv == Conv::Mut { self.make_mut(list.clone()); }
            let (a, second) = match index {
                Some((n, s)) => { let kp = self.pat(&Pat { kind: if n == "_" { PK::Wild } else { PK::Bind(n.clone()) }, span: *s }, k, Conv::Borrow, &fake(&fk, k)); let vp = self.pat(pat, v, conv, &fake(&fv, v)); (kp, Some((vp, fv))) }
                None => (self.pat(pat, k, Conv::Borrow, &fake(&fk, k)), None),
            };
            self.cx.loops += 1;
            let body = self.block(body, Ex::Discard);
            self.cx.loops -= 1;
            TS::ForList { index: None, conv, pat: a, list: fk, second, body }
        } else {
            // Text yields characters; anything with `next(mut self) -> T?` is an iterator.
            let s = iter.span;
            let (TK::Local(_) | _) = &list.k;
            let src = if let TK::Local(l) = list.k { self.cx.locals[l as usize].name.clone() } else { pre.push(self.bind_ref("$it", list)); "$it".into() };
            let src = if src == "$it" { let l = self.find("$it").unwrap(); let n = format!("$it{l}"); let sc = self.cx.scopes.last_mut().unwrap(); sc.iter_mut().find(|x| x.1 == l).unwrap().0 = n.clone(); self.cx.locals[l as usize].name = n.clone(); self.cx.locals[l as usize].mutable = true; n } else { src };
            let call = |o: &str, m: &str, a: Vec<Arg>| ex(EK::Call(Box::new(ex(EK::Field(Box::new(id(o, s)), m.into(), s), s)), a), s);
            let st = |k| Stmt { kind: k, span: s };
            let (kind, step): (Cond, Vec<Stmt>) = if lty == self.str_() {
                let n = self.cx.locals.len(); let iv = format!("$p{n}");
                let z = self.check(&ex(EK::Int(0), s), Ex::Ty(INT));
                let l = self.local(&iv, INT, true, LK::Owned, s);
                pre.push(TS::Let(l, z));
                let c = format!("$c{n}");
                let at = index.as_ref().map(|(n, sp)| st(SK::Let { mutable: false, pat: Pat { kind: PK::Bind(n.clone()), span: *sp }, ty: None, init: id(&iv, s), els: None }));
                (Cond::E(ex(EK::Bin(BinOp::Lt, Box::new(id(&iv, s)), Box::new(ex(EK::Field(Box::new(id(&src, s)), "len".into(), s), s))), s)),
                 at.into_iter().chain([st(SK::Let { mutable: false, pat: Pat { kind: PK::Bind(c.clone()), span: s }, ty: None, init: call(&src, "char_at", vec![arg(id(&iv, s))]), els: None }),
                      st(SK::Assign(id(&iv, s), Some(BinOp::Add), call(&c, "utf8_len", vec![]))),
                      st(SK::Let { mutable: false, pat: pat.clone(), ty: None, init: id(&c, s), els: None })]).collect())
            } else if self.find_method(lty, "next").is_some() {
                (Cond::Let(Pat { span: pat.span, kind: PK::Variant("some".into(), vec![pat.clone()]) }, Conv::Borrow, call(&src, "next", vec![])), vec![])
            } else { let t = self.ty_s(lty); self.cx.scopes.pop(); return Some(TS::Expr(self.e(Diag::new("E0202", s, format!("`{t}` cannot be iterated")).note("loops accept ranges, List, Array, Map, Set, str, and types with a method `next(mut self) -> T?`")))) };
            let mut b = step; 
            // For text, the index is the byte position of the character, so `text[i..]` works.
            if let (Some((n, sp)), true) = (index, lty != self.str_()) {
                let z = self.check(&ex(EK::Int(0), s), Ex::Ty(INT));
                let cn = format!("$n{}", self.cx.locals.len());
                let l = self.local(&cn, INT, true, LK::Owned, s);
                pre.push(TS::Let(l, z));
                b.push(st(SK::Let { mutable: false, pat: Pat { kind: PK::Bind(n.clone()), span: *sp }, ty: None, init: id(&cn, s), els: None }));
                b.push(st(SK::Assign(id(&cn, s), Some(BinOp::Add), ex(EK::Int(1), s))));
            }
            b.push(st(SK::Expr(ex(EK::Block(body.clone()), body.span))));
            self.stmt(&Stmt { kind: SK::While(kind, Block { stmts: b, span: body.span }), span })?
        };
        self.cx.scopes.pop();
        if pre.is_empty() { return Some(r) }
        pre.push(r);
        Some(TS::Expr(TE::new(TK::Block(pre, None), UNIT, span)))
    }
    fn cond(&mut self, c: &Cond) -> TCond {
        match c {
            Cond::E(e) => { let t = self.check(e, Ex::Ty(BOOL)); if self.as_opt(t.ty).is_some() { let s = self.src.text(e.span).to_string(); self.err(Diag::new("E0202", e.span, "an optional is not a condition").types("bool", self.ty_s(t.ty)).fix("compare with `none`", vec![(e.span, format!("{s} != none"))])); return TCond::E(t) } TCond::E(self.coerce(t, BOOL)) }
            Cond::Let(p, c, e) => { let t = self.check(e, Ex::Any); let (t, c) = self.scrutinee(t, *c); let p = self.pat(p, t.ty, c, &t); TCond::Let(p, c, t) }
        }
    }

    // ---- patterns ----
    /// Decide how a matched value is accessed: borrowed, changed in place, or taken apart.
    fn scrutinee(&mut self, t: TE, c: Conv) -> (TE, Conv) {
        let t = self.unref(t);
        match c {
            Conv::Mut => (self.make_mut(t), c),
            Conv::Own => (self.own(t), c),
            Conv::Borrow if t.is_place() || self.borrowed(&t) || self.is_copy(t.ty) => (t, c),
            Conv::Borrow => (t, Conv::Own),
        }
    }
    fn pat(&mut self, p: &Pat, ty: Ty, c: Conv, scrut: &TE) -> TPat {
        if ty == ERR { self.bind_all(p); return TPat::Wild }
        match &p.kind {
            PK::Wild => TPat::Wild,
            PK::Bind(n) => {
                let kind = match c { Conv::Mut => LK::MutRef, Conv::Own => LK::Owned, Conv::Borrow if ty.has_ref() => LK::View, _ if self.is_copy(ty) => LK::Owned, _ if self.is_header(ty) => LK::View, _ => LK::Alias };
                let _ = scrut;
                TPat::Bind(self.local(n, ty, false, kind, p.span))
            }
            PK::Lit(e) => { let t = self.check(e, Ex::Ty(ty.strip())); let t = self.coerce(t, ty.strip()); TPat::Lit(t) }
            PK::Range(a, b, inc) => { let a = self.check(a, Ex::Ty(ty)); let a = self.coerce(a, ty); let b = self.check(b, Ex::Ty(ty)); let b = self.coerce(b, ty); TPat::Range(a, b, *inc) }
            PK::Tuple(v) => {
                let fs = self.fields(ty, 0);
                if !matches!(&*ty.k(), TyK::Tuple(_)) || fs.len() != v.len() { let t = self.ty_s(ty); self.err(Diag::new("E0202", p.span, "this tuple pattern does not fit the value").types(format!("a tuple of {} values", v.len()), t)); self.bind_all(p); return TPat::Wild }
                TPat::Tuple(v.iter().zip(fs).map(|(p, t)| self.pat(p, t, c, scrut)).collect(), ty)
            }
            PK::Variant(n, v) => {
                let st = ty.strip();
                let n = if n == "some" && self.as_res(st).is_some() { "ok" } else { n };
                let Some(vs) = self.variants(st) else { let t = self.ty_s(ty); let mut d = Diag::new("E0202", p.span, format!("`{t}` has no variants to match")); if n == "some" { d = d.note("`if let` needs an optional or a result") } self.err(d); self.bind_all(p); return TPat::Wild };
                let Some(i) = vs.iter().position(|x| x.name == n) else {
                    let names = vs.iter().map(|x| format!(".{}", x.name)).collect::<Vec<_>>().join(", ");
                    let c = closest(n, vs.iter().map(|x| x.name.as_str()));
                    let t = self.ty_s(st); let mut d = Diag::new("E0203", p.span, format!("`{t}` has no variant `.{n}`")).note(format!("the variants are {names}"));
                    if let Some(c) = c { let t = self.src.text(p.span).replacen(n, &c, 1); d = d.fix(format!("use `.{c}`"), vec![(p.span, t)]) }
                    self.err(d); self.bind_all(p); return TPat::Wild
                };
                let fs = self.fields(st, i);
                if fs.len() != v.len() { let cnt = fs.len(); let w = vec!["_"; cnt].join(", "); self.err(Diag::new("E0204", p.span, format!("`.{n}` holds {cnt} value{}, but the pattern has {}", if cnt == 1 { "" } else { "s" }, v.len())).note(if cnt == 0 { format!("write `.{n}`") } else { format!("write `.{n}({w})`") })); v.iter().for_each(|p| self.bind_all(p)); return TPat::Wild }
                TPat::Variant(i as u32, v.iter().zip(fs).map(|(p, t)| self.pat(p, t, c, scrut)).collect(), st)
            }
        }
    }
    fn bind_all(&mut self, p: &Pat) { match &p.kind { PK::Bind(n) => { self.local(n, ERR, false, LK::Owned, p.span); } PK::Variant(_, v) | PK::Tuple(v) => v.iter().for_each(|p| self.bind_all(p)), _ => {} } }
    fn irrefutable(&self, p: &TPat) -> bool { match p { TPat::Wild | TPat::Bind(_) => true, TPat::Tuple(v, _) => v.iter().all(|p| self.irrefutable(p)), TPat::Variant(_, v, t) => self.variants(*t).is_some_and(|x| x.len() == 1) && v.iter().all(|p| self.irrefutable(p)), _ => false } }
    /// Cases not covered by the patterns (a witness), or none.
    fn missing(&self, rows: &[Vec<&TPat>], tys: &[Ty]) -> Option<Vec<String>> {
        let Some((&t, rest)) = tys.split_first() else { return if rows.is_empty() { Some(vec![]) } else { None } };
        let wild: Vec<Vec<&TPat>> = rows.iter().filter(|r| matches!(r[0], TPat::Wild | TPat::Bind(_))).map(|r| r[1..].to_vec()).collect();
        let st = t.strip();
        let join = |n: String, k: usize, w: Vec<String>| { let (a, b) = w.split_at(k); let mut o = vec![if k == 0 { n } else { format!("{n}({})", a.join(", ")) }]; o.extend_from_slice(b); o };
        if let Some(vs) = self.variants(st) {
            if rows.iter().any(|r| matches!(r[0], TPat::Variant(..))) {
                let names: Vec<String> = vs.iter().map(|v| format!(".{}", v.name)).collect();
                for (i, n) in names.into_iter().enumerate() {
                    let fs = self.fields(st, i);
                    let sub: Vec<Vec<&TPat>> = rows.iter().filter_map(|r| match r[0] { TPat::Variant(j, v, _) if *j as usize == i => Some(v.iter().chain(r[1..].iter().copied()).collect()), TPat::Wild | TPat::Bind(_) => Some(fs.iter().map(|_| &TPat::Wild).chain(r[1..].iter().copied()).collect()), _ => None }).collect();
                    let mut ts = fs.clone(); ts.extend_from_slice(rest);
                    if let Some(w) = self.missing(&sub, &ts) { return Some(join(n, fs.len(), w)) }
                }
                return None;
            }
        }
        if let TyK::Tuple(fs) = &*st.k() {
            let sub: Vec<Vec<&TPat>> = rows.iter().map(|r| match r[0] { TPat::Tuple(v, _) => v.iter().chain(r[1..].iter().copied()).collect(), _ => fs.iter().map(|_| &TPat::Wild).chain(r[1..].iter().copied()).collect() }).collect();
            let mut ts = fs.clone(); ts.extend_from_slice(rest);
            return self.missing(&sub, &ts).map(|w| join(String::new(), fs.len(), w));
        }
        if st == BOOL {
            for b in [true, false] {
                let sub: Vec<Vec<&TPat>> = rows.iter().filter(|r| match r[0] { TPat::Lit(TE { k: TK::Bool(x), .. }) => *x == b, TPat::Wild | TPat::Bind(_) => true, _ => false }).map(|r| r[1..].to_vec()).collect();
                if let Some(mut w) = self.missing(&sub, rest) { w.insert(0, b.to_string()); return Some(w) }
            }
            return None;
        }
        self.missing(&wild, rest).map(|mut w| { w.insert(0, "_".into()); w })
    }

    // ---- types in bodies ----
    pub fn ty(&mut self, t: &TypeExpr) -> Ty {
        let (m, s) = (self.cx.module, self.cx.self_ty);
        let ty = self.sig_ty(t, m, s).subst(&self.cx.subst);
        if ty.has_param() { let n = self.ty_s(ty); return self.e(Diag::new("E0201", t.span, format!("type parameter in `{n}` does not appear in the function signature"))).ty }
        ty
    }

    // ---- expressions ----
    pub fn check(&mut self, e: &Expr, want: Ex) -> TE {
        let t = self.check_(e, want);
        if self.record { self.types_at.push((e.span, t.ty)) }
        t
    }
    fn pair(&mut self, a: &Expr, b: &Expr, want: Ex) -> (TE, TE) {
        let (a, b) = if literal(a) && !literal(b) { let b = self.check(b, want); let b = self.unref(b); (self.check(a, Ex::Ty(b.ty)), b) } else { let a = self.check(a, want); let a = self.unref(a); return self.pair_with(a, b) };
        self.same_type(a, b)
    }
    fn pair_with(&mut self, a: TE, b: &Expr) -> (TE, TE) { let b = self.check(b, Ex::Ty(a.ty)); let b = self.unref(b); self.same_type(a, b) }
    fn same_type(&mut self, a: TE, b: TE) -> (TE, TE) {
        if a.ty == b.ty || a.ty == ERR || b.ty == ERR { return (a, b) }
        // Widen whichever side can be widened without loss.
        let fits = |x: Ty, y: Ty| match (x.int(), y.int()) { (Some((p, s)), Some((q, t))) => (s == t && p < q) || (!s && t && p < q), _ => x == F32 && y == F64 };
        if fits(a.ty, b.ty) { let t = b.ty; return (self.coerce(a, t), b) }
        let t = a.ty;
        let b = if self.as_opt(b.ty) == Some(t) { let w = b.ty; return (self.coerce(a, w), b) } else { self.coerce(b, t) };
        (a, b)
    }
    pub fn compare(&mut self, op: BinOp, a: TE, b: TE, s: Span) -> TE {
        if matches!(op, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) && a.ty != ERR && !self.ordered(a.ty) { let t = self.ty_s(a.ty); return self.e(Diag::new("E0202", s, format!("`{t}` has no order")).note(format!("add a method `fn less(self, other: {t}) -> bool`"))) }
        TE::new(TK::Bin(op, Box::new(a), Box::new(b)), BOOL, s)
    }
    fn ordered(&self, t: Ty) -> bool { t.is_num() || t == CHAR || t == BOOL || t == ERR || self.find_method(t, "less").is_some() || matches!(&*t.k(), TyK::Tuple(v) if v.iter().all(|t| self.ordered(*t))) || matches!(&*t.k(), TyK::Ptr(_)) }

    fn check_(&mut self, e: &Expr, want: Ex) -> TE {
        let s = e.span;
        let hint = want.ty().map(|t| { let t = t.strip(); self.as_opt(t).or(self.as_res(t)).unwrap_or(t) });
        let te = |k, t| TE::new(k, t, s);
        match &e.kind {
            EK::Int(n) => {
                let t = match hint { Some(t) if t.is_num() => t, _ => INT };
                if t.is_float() { return te(TK::Float(*n as f64), t) }
                if let Some((b, sg)) = t.int() { let max = if b == 64 && !sg { u64::MAX } else { (1u64 << (b as u32 - sg as u32)) - 1 }; if *n > max { let t = self.ty_s(t); return self.e(Diag::new("E0202", s, format!("{n} does not fit in `{t}`"))) } }
                te(TK::Int(*n as i64), t)
            }
            EK::Float(f) => te(TK::Float(*f), match hint { Some(t) if t.is_float() => t, _ => F64 }),
            EK::Char(c) => { let t = match hint { Some(t) if t.is_int() => t, _ => CHAR }; if t == U8 && *c > 255 { return self.e(Diag::new("E0202", s, "this character does not fit in a byte")) } te(TK::Int(*c as i64), t) }
            EK::Bool(b) => te(TK::Bool(*b), BOOL),
            EK::None => match want.ty().map(|t| t.strip()) {
                Some(t) if self.as_opt(t).is_some() => te(TK::Variant(0, vec![]), t),
                Some(t) if matches!(&*t.k(), TyK::Ptr(_)) => te(TK::Null, t),
                Some(t) if self.as_res(t).and_then(|x| self.as_opt(x)).is_some() => { let o = self.as_res(t).unwrap(); te(TK::Variant(0, vec![]), o) }
                Some(t) if t != ERR => { let n = self.ty_s(t); self.e(Diag::new("E0202", s, "`none` needs an optional type").types(n.clone(), "none").note(format!("write the type as `{n}?` if the value can be missing"))) }
                Some(_) => te(TK::Err, ERR),
                None => self.e(Diag::new("E0205", s, "the type of `none` is not known here").note("annotate it: `var x: int? = none`")),
            },
            EK::Str(parts) => {
                if let [SP::Lit(l)] = &parts[..] { return te(TK::Str(l.as_str().into()), self.str_()) }
                let p = self.parts(parts);
                te(TK::Interp(p), self.str_())
            }
            EK::SelfRef => match self.find("self") { Some(l) => te(TK::Local(l), self.cx.locals[l as usize].ty), None => self.e(Diag::new("E0201", s, "`self` is only available in methods")) },
            EK::Ident(n) => self.ident(n, want, s),
            EK::Type(t) => self.e(Diag::new("E0211", t.span, "a type is not a value").note("create a value with `Name(field: value)`")),
            EK::Field(b, n, fs) => self.field(b, n, *fs, s, want),
            EK::DotVariant(n) => self.variant(n, &[], want, s),
            EK::Call(f, a) => self.call(f, a, want, s),
            EK::Index(b, i) => {
                let b = self.check(b, Ex::Any);
                let b = self.unref(b);
                if b.ty == ERR { self.check(i, Ex::Any); return b }
                if let Some((k, v)) = self.as_map(b.ty) {
                    let key = self.check(i, Ex::Ty(k)); let key = self.coerce(key, k);
                    let sub = Subst(vec![(b'K', k), (b'V', v)]);
                    let (r, _) = self.find_method(b.ty, "at").unwrap(); let (w, _) = self.find_method(b.ty, "slot").unwrap();
                    let (read, slot) = (self.inst(r, sub.clone(), vec![]), self.inst(w, sub, vec![]));
                    return te(TK::MapAt { base: Box::new(b), key: Box::new(key), read, slot, conv: Conv::Borrow }, v);
                }
                let el = self.as_list(b.ty).or(if let TyK::Array(t, _) = &*b.ty.k() { Some(*t) } else if b.ty == self.str_() { Some(U8) } else { None });
                let Some(el) = el else { let t = self.ty_s(b.ty); return self.e(Diag::new("E0202", s, format!("`{t}` cannot be indexed"))) };
                let i = self.check(i, Ex::Ty(INT));
                let i = self.unref(i);
                let i = if i.ty.is_int() && i.ty != INT { let sp = i.span; TE::new(TK::Cast(Box::new(i)), INT, sp) } else { self.coerce(i, INT) };
                te(TK::Index(Box::new(b), Box::new(i)), el)
            }
            EK::Slice(b, f, t, inc) => {
                let b = self.check(b, Ex::Any);
                let b = self.unref(b);
                if b.ty != ERR && !self.is_header(b.ty) { let t = self.ty_s(b.ty); return self.e(Diag::new("E0202", s, format!("`{t}` cannot be sliced"))) }
                let mut ix = |e: &Option<BE>| e.as_ref().map(|e| { let t = self.check(e, Ex::Ty(INT)); Box::new(self.coerce(t, INT)) });
                let (f, t) = (ix(f), ix(t));
                let ty = b.ty;
                te(TK::Slice(Box::new(b), f, t, *inc), ty)
            }
            EK::List(v) => {
                let (el, arr) = match hint.map(|t| t.k()) { Some(k) => match &*k { TyK::Array(t, n) => (Some(*t), Some(*n)), _ => (self.as_list(hint.unwrap()), None) }, None => (None, None) };
                let mut el = el;
                let mut out = vec![];
                for x in v { let t = self.check(x, el.map_or(Ex::Any, Ex::Ty)); let t = match el { Some(w) => self.coerce(t, w), None => self.unref(t) }; let t = self.own(t); if el.is_none() && t.ty != ERR { el = Some(t.ty) } out.push(t) }
                let Some(el) = el else { if !v.is_empty() { return te(TK::Err, ERR) } return self.e(Diag::new("E0205", s, "the element type of this empty list is not known").note("annotate it: `var items: List[int] = []`")) };
                if let Some(n) = arr { if n != v.len() as u64 { return self.e(Diag::new("E0202", s, format!("expected {n} elements, found {}", v.len())).note("fill an array with `[value repeat count]`")) } return te(TK::List(out), hint.unwrap()) }
                te(TK::List(out), self.list(el))
            }
            EK::Repeat(v, n) => {
                let (el, arr) = match hint.map(|t| t.k()) { Some(k) => match &*k { TyK::Array(t, n) => (Some(*t), Some(*n)), _ => (self.as_list(hint.unwrap()), None) }, None => (None, None) };
                let t = self.check(v, el.map_or(Ex::Any, Ex::Ty));
                let t = match el { Some(w) => self.coerce(t, w), None => t };
                let t = self.own(t);
                let n = self.check(n, Ex::Ty(INT)); let n = self.coerce(n, INT);
                let ty = if arr.is_some() { hint.unwrap() } else { self.list(t.ty) };
                te(TK::Repeat(Box::new(t), Box::new(n)), ty)
            }
            EK::Map(v) => {
                let m = hint.and_then(|t| self.as_map(t));
                let (mut k, mut val) = (m.map(|m| m.0), m.map(|m| m.1));
                let mut out = vec![];
                for (a, b) in v {
                    let a = self.check(a, k.map_or(Ex::Any, Ex::Ty)); let a = match k { Some(w) => self.coerce(a, w), None => a }; let a = self.own(a); k = Some(k.unwrap_or(a.ty));
                    let b = self.check(b, val.map_or(Ex::Any, Ex::Ty)); let b = match val { Some(w) => self.coerce(b, w), None => b }; let b = self.own(b); val = Some(val.unwrap_or(b.ty));
                    out.push((a, b));
                }
                let (Some(k), Some(val)) = (k, val) else { return self.e(Diag::new("E0205", s, "the type of this empty map is not known").note("annotate it: `var m: Map[str, int] = [:]`")) };
                let ty = mk(TyK::Adt(self.l_map, vec![k, val]));
                let init = self.construct(ty, &[], s);
                if out.is_empty() { return init }
                self.cx.scopes.push(vec![]);
                let l = self.local("$m", ty, true, LK::Owned, s);
                let mut st = vec![TS::Let(l, init)];
                let (f, sub) = self.find_method(ty, "set").unwrap();
                let i = self.inst(f, sub, vec![]);
                for (a, b) in out { st.push(TS::Expr(te(TK::Call(Callee::Inst(i), vec![TArg { conv: Conv::Mut, e: te(TK::Local(l), ty) }, TArg { conv: Conv::Own, e: a }, TArg { conv: Conv::Own, e: b }], false), UNIT))) }
                self.cx.scopes.pop();
                te(TK::Block(st, Some(Box::new(te(TK::Move(l), ty)))), ty)
            }
            EK::Tuple(v) => {
                if v.is_empty() { return te(TK::Unit, UNIT) }
                let w = match hint.map(|t| t.k()) { Some(k) => if let TyK::Tuple(x) = &*k { x.clone() } else { vec![] }, None => vec![] };
                let mut out = vec![];
                for (i, x) in v.iter().enumerate() { let t = self.check(x, w.get(i).map_or(Ex::Any, |t| Ex::Ty(*t))); let t = match w.get(i) { Some(w) => self.coerce(t, *w), None => t }; out.push(self.own(t)) }
                if out.iter().any(|t| t.ty == ERR) { return te(TK::Err, ERR) }
                let ty = mk(TyK::Tuple(out.iter().map(|t| t.ty).collect()));
                te(TK::Struct(out), ty)
            }
            EK::Neg(x) => {
                let t = self.check(x, want); let t = self.unref(t);
                if t.ty != ERR && (!t.ty.is_num() || t.ty.int().is_some_and(|i| !i.1)) { let n = self.ty_s(t.ty); return self.e(Diag::new("E0202", s, format!("`{n}` cannot be negative"))) }
                let ty = t.ty;
                match t.k { TK::Int(n) => te(TK::Int(n.wrapping_neg()), ty), TK::Float(f) => te(TK::Float(-f), ty), _ => te(TK::Neg(Box::new(t)), ty) }
            }
            EK::BitNot(x) => { let t = self.check(x, want); let t = self.unref(t); let ty = t.ty; if !ty.is_int() && ty != ERR { let n = self.ty_s(ty); return self.e(Diag::new("E0202", s, "`~` needs an integer").types("an integer", n)) } te(TK::BitNot(Box::new(t)), ty) }
            EK::Not(x) => { let t = self.check(x, Ex::Ty(BOOL)); let t = self.coerce(t, BOOL); te(TK::Not(Box::new(t)), BOOL) }
            EK::And(a, b) | EK::Or(a, b) => {
                let a = self.check(a, Ex::Ty(BOOL)); let a = self.coerce(a, BOOL); let b = self.check(b, Ex::Ty(BOOL)); let b = self.coerce(b, BOOL);
                te(if matches!(e.kind, EK::And(..)) { TK::And(Box::new(a), Box::new(b)) } else { TK::Or(Box::new(a), Box::new(b)) }, BOOL)
            }
            EK::Bin(op, a, b) => self.bin(*op, a, b, want, s),
            EK::Coalesce(a, b) => {
                let a = self.check(a, Ex::Any);
                let a = self.unref(a);
                let Some(x) = self.as_opt(a.ty).or(self.as_res(a.ty)) else { self.check(b, Ex::Any); if a.ty == ERR { return a } let t = self.ty_s(a.ty); return self.e(Diag::new("E0202", a.span, "`??` needs an optional or a result on its left").types("T? or T!", t)) };
                let b = self.check(b, Ex::Ty(x.strip()));
                if b.ty == NEVER { let bor = a.is_place() || self.borrowed(&a); let _ = bor; return te(TK::Coalesce(Box::new(a), Box::new(b)), x) }
                // A missing value may fall through to another optional.
                if self.as_opt(b.ty) == Some(x) && x != b.ty { let b = self.own(b); let a = self.own(a); let bt = b.ty; self.cx.scopes.push(vec![]); let l = self.local("$v", x, false, LK::Owned, s); self.cx.scopes.pop(); let some = te(TK::Variant(1, vec![te(if self.is_copy(x) { TK::Local(l) } else { TK::Move(l) }, x)]), bt); let at = a.ty; let arm = |p, body| TArm { pats: vec![p], guard: None, body }; let vi = if self.as_opt(at).is_some() { 1 } else { 0 }; return te(TK::Match(Box::new(a), Conv::Own, vec![arm(TPat::Variant(vi, vec![TPat::Bind(l)], at), some), arm(TPat::Wild, b)]), bt) }
                let b = self.coerce(b, x.strip());
                let b = self.unref_keep(b, x);
                if (a.is_place() || self.borrowed(&a)) && !self.is_copy(x) || x.has_ref() {
                    if !(b.is_place() || self.borrowed(&b) || matches!(b.k, TK::Str(_)) || b.ty == ERR) {
                        if let TK::List(v) = &b.k { if v.is_empty() { return te(TK::Coalesce(Box::new(a), Box::new(b)), x) } }
                        return self.e(Diag::new("E0302", b.span, "the left side is a view, so the default must be an existing value too").note("copy the left side first: `x.copy() ?? default`"))
                    }
                    return te(TK::Coalesce(Box::new(a), Box::new(b)), x);
                }
                let b = self.own(b);
                te(TK::Coalesce(Box::new(a), Box::new(b)), x)
            }
            EK::Try(x) => {
                let t = self.check(x, Ex::Any);
                let t = self.unref(t);
                if t.ty == ERR { return t }
                let Some(ret) = self.cx.ret else { return self.e(Diag::new("E0211", s, "`?` cannot be used in a closure whose return type is inferred")) };
                if let Some(v) = self.as_opt(t.ty) { if self.as_opt(ret).is_none() && self.as_res(ret).is_none() { let r = self.ty_s(ret); return self.e(Diag::new("E0202", s, "`?` passes a missing value to the caller, but this function cannot return one").types("a return type `T?` or `T!`", r).note("use `??` for a default, or `!` if it can never be missing")) } return te(TK::Try(Box::new(t)), v) }
                if let Some(v) = self.as_res(t.ty) { if self.as_res(ret).is_none() { let r = self.ty_s(ret); return self.e(Diag::new("E0202", s, "`?` passes the error to the caller, but this function cannot return an error").types("a return type `T!`", r).note("declare the function as `-> T!`, or `-> ()!` if it returns nothing")) } return te(TK::Try(Box::new(t)), v) }
                let n = self.ty_s(t.ty);
                self.e(Diag::new("E0202", s, "`?` needs an optional or a result").types("T? or T!", n).fix("remove `?`", vec![(Span { start: s.end - 1, ..s }, String::new())]))
            }
            EK::Unwrap(x) => {
                let t = self.check(x, Ex::Any); let t = self.unref(t);
                if t.ty == ERR { return t }
                let Some(v) = self.as_opt(t.ty).or(self.as_res(t.ty)) else { let n = self.ty_s(t.ty); return self.e(Diag::new("E0202", s, "`!` needs an optional or a result").types("T? or T!", n).fix("remove `!`", vec![(Span { start: s.end - 1, ..s }, String::new())])) };
                te(TK::Unwrap(Box::new(t)), v)
            }
            EK::Cast(x, t) => {
                let ty = self.ty(t);
                let x = self.check(x, if ty.is_num() && matches!(x.kind, EK::Int(_) | EK::Float(_)) && !(ty.is_int() && matches!(x.kind, EK::Float(_))) { Ex::Any } else { Ex::Any });
                let x = self.unref(x);
                if x.ty == ERR || ty == ERR { return te(TK::Err, ERR) }
                let c_enum = self.variants(x.ty).is_some_and(|v| v.iter().all(|x| x.fields.is_empty()));
                let num = |t: Ty| t.is_num() || t == CHAR;
                let ok = num(x.ty) && num(ty) && !(x.ty.is_float() && ty == CHAR || x.ty == CHAR && ty.is_float()) || (x.ty == BOOL || c_enum) && ty.is_int() || matches!(&*x.ty.k(), TyK::Ptr(_)) && (ty == INT || matches!(&*ty.k(), TyK::Ptr(_))) || x.ty == INT && matches!(&*ty.k(), TyK::Ptr(_));
                if !ok { let (a, b) = (self.ty_s(x.ty), self.ty_s(ty)); let mut d = Diag::new("E0202", s, format!("`{a}` cannot be converted to `{b}` with `as`")); if x.ty == self.str_() { d = d.note(format!("parse text with `{b}.parse(text)`")) } return self.e(d) }
                if matches!(&*ty.k(), TyK::Ptr(_)) && x.ty == INT { self.need_unsafe(s, "making a pointer from a number") }
                te(TK::Cast(Box::new(x)), ty)
            }
            // Outside loops and slices, a range is a list of numbers.
            EK::Range(a, b, inc) => {
                let Some(Def::Fn(f)) = self.prelude.get("rt_range").copied() else { return te(TK::Err, ERR) };
                let arg = |e: Expr| Arg { name: None, mutable: false, e };
                let b = if *inc { Expr { span: b.span, kind: EK::Bin(BinOp::Add, b.clone(), Box::new(Expr { span: b.span, kind: EK::Int(1) })) } } else { (**b).clone() };
                self.call_fn(f, None, &[arg((**a).clone()), arg(b)], want, s, s, Subst::default())
            }
            EK::If(c, a, b) => {
                self.cx.scopes.push(vec![]);
                let c = self.cond(c);
                // Library code can choose by type; the other branch may not even be valid for it.
                if let (TCond::E(TE { k: TK::Bool(v), .. }), Some(el), true) = (&c, b, self.src.files[s.file as usize].is_std) {
                    let r = if *v { self.value_block(a, want) } else if let EK::Block(b) = &el.kind { self.value_block(b, want) } else { self.check(el, want) };
                    self.cx.scopes.pop();
                    return r;
                }
                if b.is_none() {
                    let a = self.block(a, Ex::Discard);
                    self.cx.scopes.pop();
                    if let Ex::Ty(w) = want { if w != UNIT && w != ERR && self.as_res(w) != Some(UNIT) && a.ty != NEVER { return self.e(Diag::new("E0202", s, "this `if` is used as a value, so it needs an `else`")) } }
                    return te(TK::If(Box::new(c), Box::new(a), None), UNIT);
                }
                let a = self.value_block(a, want);
                self.cx.scopes.pop();
                let want2 = if want == Ex::Any && a.ty != NEVER && a.ty != ERR { Ex::Ty(a.ty) } else { want };
                let b = match &b.as_ref().unwrap().kind { EK::Block(b) => self.value_block(b, want2), _ => { let t = self.check(b.as_ref().unwrap(), want2); if let (Ex::Ty(w), true) = (want2, t.ty != NEVER) { self.coerce(t, w) } else { t } } };
                let ty = if want == Ex::Discard { if a.ty == NEVER && b.ty == NEVER { NEVER } else { UNIT } } else if a.ty == NEVER { b.ty } else { a.ty };
                te(TK::If(Box::new(c), Box::new(a), Some(Box::new(b))), ty)
            }
            EK::Match(c, x, arms) => {
                let x = self.check(x, Ex::Any);
                let (x, c) = self.scrutinee(x, *c);
                let mut out: Vec<TArm> = vec![];
                let mut ty = None;
                for a in arms {
                    self.cx.scopes.push(vec![]);
                    let pats: Vec<TPat> = a.pats.iter().map(|p| self.pat(p, x.ty, c, &x)).collect();
                    if pats.len() > 1 { fn binds(p: &TPat) -> bool { match p { TPat::Bind(_) => true, TPat::Variant(_, v, _) | TPat::Tuple(v, _) => v.iter().any(binds), _ => false } } if pats.iter().any(binds) { self.err(Diag::new("E0211", a.pats[0].span, "patterns joined with `|` cannot bind names")) } }
                    let guard = a.guard.as_ref().map(|g| { let t = self.check(g, Ex::Ty(BOOL)); self.coerce(t, BOOL) });
                    let w = match (want, ty) { (Ex::Any, Some(t)) => Ex::Ty(t), _ => want };
                    let b = self.check(&a.body, w);
                    let b = if let Ex::Ty(w) = w { self.coerce(b, w) } else { b };
                    let b = if want == Ex::Discard { b } else { self.tail(b) };
                    if ty.is_none() && b.ty != NEVER && b.ty != ERR { ty = Some(b.ty) }
                    self.cx.scopes.pop();
                    out.push(TArm { pats, guard, body: b });
                }
                if x.ty != ERR {
                    let rows: Vec<Vec<&TPat>> = out.iter().filter(|a| a.guard.is_none()).flat_map(|a| a.pats.iter().map(|p| vec![p])).collect();
                    if let Some(w) = self.missing(&rows, &[x.ty]) {
                        let end = Span { start: s.end - 1, end: s.end - 1, ..s };
                        self.err(Diag::new("E0206", Span { end: s.start + 5, ..s }, format!("the match does not cover `{}`", w[0])).fix("add the missing arm", vec![(end, format!("    {} => panic(\"not handled\")\n", w[0]))]));
                    }
                }
                let all_never = out.iter().all(|a| a.body.ty == NEVER);
                let ty = if all_never { NEVER } else if want == Ex::Discard { UNIT } else { ty.unwrap_or(UNIT) };
                te(TK::Match(Box::new(x), c, out), ty)
            }
            EK::Block(b) => self.value_block(b, want),
            EK::Unsafe(b) => { self.cx.unsafe_ += 1; let r = self.value_block(b, want); self.cx.unsafe_ -= 1; r }
            EK::Closure(ps, b) => self.closure(ps, b, want, s),
            EK::Return(x) => {
                let ret = self.cx.ret;
                let Some(x) = x else {
                    return match ret { Some(r) if r != UNIT => { if self.as_res(r) == Some(UNIT) { let u = te(TK::Unit, UNIT); return te(TK::Return(Some(Box::new(te(TK::Variant(0, vec![u]), r)))), NEVER) } let n = self.ty_s(r); self.e(Diag::new("E0202", s, format!("this function must return `{n}`"))) } _ => te(TK::Return(None), NEVER) }
                };
                if self.cx.ret_view && self.cx.closures.is_empty() && matches!(x.kind, EK::If(_, _, Some(_)) | EK::Match(..) | EK::Block(_) | EK::Unsafe(_)) { let y = push_return((**x).clone()); return self.check(&y, Ex::Any) }
                let t = self.check(x, ret.map_or(Ex::Any, Ex::Ty));
                if t.ty == NEVER || t.ty == ERR { return t }
                match ret {
                    None => { let t = self.own(t); self.cx.ret = Some(t.ty); te(TK::Return(Some(Box::new(t))), NEVER) }
                    Some(UNIT) if t.ty != UNIT => self.e(Diag::new("E0202", x.span, "this function does not return a value").note("declare the return type with `-> T`")),
                    Some(UNIT) => te(TK::Block(vec![TS::Expr(t)], Some(Box::new(te(TK::Return(None), NEVER)))), NEVER),
                    Some(r) => { let v = if self.cx.ret_view && self.cx.closures.is_empty() { self.coerce_view(t, r) } else { let v = self.coerce(t, r); self.own(v) }; self.returning(v) }
                }
            }
            EK::Break | EK::Continue => { if self.cx.loops == 0 { return self.e(Diag::new("E0211", s, "this is only allowed inside a loop")) } te(if matches!(e.kind, EK::Break) { TK::Break } else { TK::Continue }, NEVER) }
            EK::Fail(x) => {
                let (str_, err) = (self.str_(), self.error());
                let t = self.check(x, Ex::Any);
                let Some(r) = self.cx.ret.filter(|r| self.as_res(*r).is_some()) else { return self.e(Diag::new("E0202", s, "`fail` needs a function that can return an error").note("declare the function as `-> T!`")) };
                let v = if t.ty.strip() == str_ { let t = if matches!(t.k, TK::Str(_) | TK::Interp(_)) { t } else { let t = self.unref(t); let sp = t.span; TE::new(TK::Copy(Box::new(t)), str_, sp) }; te(TK::Struct(vec![t, te(TK::Int(0), INT)]), err) } else { let t = self.coerce(t, err); self.own(t) };
                te(TK::Return(Some(Box::new(te(TK::Variant(1, vec![v]), r)))), NEVER)
            }
        }
    }
    fn unref_keep(&mut self, e: TE, x: Ty) -> TE { if let TyK::Ref(t) = *x.k() { if e.ty == t && e.is_place() { let s = e.span; return TE::new(TK::Intrin("addr", vec![e], t), x, s) } } e }
    fn bin(&mut self, op: BinOp, a: &Expr, b: &Expr, want: Ex, s: Span) -> TE {
        let cmp = matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge);
        let w = if cmp { Ex::Any } else { match want.ty().map(|t| { let t = t.strip(); self.as_opt(t).or(self.as_res(t)).unwrap_or(t) }) { Some(t) if t.is_num() => Ex::Ty(t), _ => Ex::Any } };
        if matches!(op, BinOp::Shl | BinOp::Shr) {
            let l = self.check(a, w); let l = self.unref(l); let r = self.check(b, Ex::Any); let r = self.unref(r);
            if l.ty == ERR || r.ty == ERR { return TE::new(TK::Err, ERR, s) }
            if !l.ty.is_int() || !r.ty.is_int() { return self.e(Diag::new("E0202", s, "shifts need integers")) }
            let ty = l.ty; let rs = r.span;
            let r = if r.ty == ty { r } else { TE::new(TK::Cast(Box::new(r)), ty, rs) };
            return TE::new(TK::Bin(op, Box::new(l), Box::new(r)), ty, s);
        }
        // Operators on user types call a method of the matching name, which decides the right-hand type.
        let m = match op { BinOp::Add => "add", BinOp::Sub => "sub", BinOp::Mul => "mul", BinOp::Div => "div", BinOp::Rem => "rem", _ => "" };
        let (l, r) = if m != "" && !literal(a) {
            let l = self.check(a, w); let l = self.unref(l);
            if l.ty != self.str_() && !l.ty.is_num() && self.find_method(l.ty, m).is_some() { return self.method(l, m, &[arg(b.clone())], want, s, s) }
            self.pair_with(l, b)
        } else { self.pair(a, b, w) };
        if l.ty == ERR || r.ty == ERR { return TE::new(TK::Err, ERR, s) }
        if cmp { return self.compare(op, l, r, s) }
        let ty = l.ty;
        if op == BinOp::Add && ty == self.str_() { return TE::new(TK::Interp(vec![IP::E(l, Spec::default()), IP::E(r, Spec::default())]), ty, s) }
        let bits = matches!(op, BinOp::And | BinOp::Or | BinOp::Xor | BinOp::WAdd | BinOp::WSub | BinOp::WMul);
        if !ty.is_num() || bits && !ty.is_int() {
            if m != "" && self.find_method(ty, m).is_some() { return self.check(&ex(EK::Call(Box::new(ex(EK::Field(Box::new(a.clone()), m.into(), s), s)), vec![arg(b.clone())]), s), want) }
            let t = self.ty_s(ty); return self.e(Diag::new("E0202", s, format!("`{t}` does not support this operator")))
        }
        TE::new(TK::Bin(op, Box::new(l), Box::new(r)), ty, s)
    }
    fn parts(&mut self, parts: &[SP]) -> Vec<IP> {
        parts.iter().map(|p| match p {
            SP::Lit(l) => IP::Lit(l.as_str().into()),
            SP::E(e, spec) => { let t = self.check(e, Ex::Any); let t = self.unref(t); let sp = self.spec(spec, e.span); if t.ty == UNIT || matches!(&*t.ty.k(), TyK::Closure(_)) { self.err(Diag::new("E0202", e.span, "this expression has no value to print")) } IP::E(t, sp) }
        }).collect()
    }
    /// `{x:>8.2}`: optional `<` `>` `^`, optional `0`, width, `.precision`, `x` for hexadecimal.
    fn spec(&mut self, s: &str, span: Span) -> Spec {
        let mut r = Spec::default();
        let b = s.trim().as_bytes();
        let mut i = 0;
        if let Some(c @ (b'<' | b'>' | b'^')) = b.first() { r.align = *c; i = 1 }
        if b.get(i) == Some(&b'0') && b.len() > i + 1 { r.zero = true; i += 1 }
        let num = |i: &mut usize| { let mut n = 0u32; while let Some(c @ b'0'..=b'9') = b.get(*i) { n = n * 10 + (*c - b'0') as u32; *i += 1 } n };
        r.width = num(&mut i);
        if b.get(i) == Some(&b'.') { i += 1; r.prec = Some(num(&mut i)) }
        if b.get(i) == Some(&b'x') { r.hex = true; i += 1 }
        if i != b.len() { self.err(Diag::new("E0102", span, format!("unknown format `{s}`")).note("formats look like `{x:.2}`, `{x:>8}`, `{x:<8}`, `{x:04}` or `{x:x}`")) }
        r
    }
    fn ident(&mut self, n: &str, want: Ex, s: Span) -> TE {
        if let Some(l) = self.find(n) { return TE::new(TK::Local(l), self.cx.locals[l as usize].ty, s) }
        match self.lookup(n, self.cx.module) {
            Some(Def::Const(c)) => { self.note_ref(s, Def::Const(c)); self.const_(c, s) }
            Some(Def::Fn(f)) => {
                self.note_ref(s, Def::Fn(f));
                let mut sub = Subst::default();
                if let Some(TyK::Fn { params, .. }) = want.ty().map(|t| (*t.k()).clone()) { let sg = self.fns[f as usize].sig.clone(); for (a, b) in sg.params.iter().zip(&params) { sub.unify(a.1, b.1); } }
                if self.fns[f as usize].tparams.iter().any(|p| sub.get(*p).is_none()) { return self.e(Diag::new("E0205", s, format!("the type parameters of `{n}` are not known here"))) }
                let i = self.inst(f, sub, vec![]);
                TE::new(TK::FnItem(i), mk(TyK::FnItem(i)), s)
            }
            Some(Def::Mod(_)) => self.e(Diag::new("E0211", s, format!("`{n}` is a module; write `{n}.name`"))),
            _ => {
                let c = self.suggest(n, self.cx.module, false);
                let mut d = Diag::new("E0201", s, format!("`{n}` is not defined"));
                let word = match n { "null" | "nil" | "None" | "NULL" => Some("none"), "True" => Some("true"), "False" => Some("false"), "println" | "console" | "printf" => Some("print"), "this" => Some("self"), _ => None };
                if let Some(c) = word.map(String::from).or(c) { d = d.fix(format!("use `{c}`"), vec![(s, c)]) }
                else if let Some(m) = self.mods.iter().find(|m| m.is_std && m.name.rsplit('.').next() == Some(n)) { let t = format!("import {}\n", m.name); d = d.fix(format!("add `{}`", t.trim()), vec![(Span { file: s.file, start: 0, end: 0 }, t)]) }
                self.e(d)
            }
        }
    }
    pub fn const_(&mut self, c: u32, s: Span) -> TE {
        if self.consts[c as usize].busy { return self.e(Diag::new("E0211", s, "this constant depends on itself")) }
        if self.consts[c as usize].te.is_none() {
            let (d, module) = (self.consts[c as usize].decl.clone(), self.consts[c as usize].module);
            self.consts[c as usize].busy = true;
            let f = self.cx.f;
            let save = std::mem::replace(&mut self.cx, Cx { module, f, scopes: vec![vec![]], ..Default::default() });
            let w = d.ty.as_ref().map(|t| self.ty(t));
            let t = self.check(&d.value, w.map_or(Ex::Any, Ex::Ty));
            let t = match w { Some(w) => self.coerce(t, w), None => t };
            self.cx = save;
            self.consts[c as usize].busy = false;
            self.consts[c as usize].te = Some(Rc::new(t));
        }
        let t = self.consts[c as usize].te.clone().unwrap();
        if self.consts[c as usize].decl.is_static { self.need_unsafe(s, "using a `static`"); return TE::new(TK::Static(c), t.ty, s) }
        match &t.k { TK::Str(_) | TK::Int(_) | TK::Float(_) | TK::Bool(_) => TE::new(t.k.clone(), t.ty, s), _ => TE::new(TK::Const(c), t.ty, s) }
    }
    fn field(&mut self, b: &Expr, n: &str, fs: Span, s: Span, want: Ex) -> TE {
        if let EK::Type(t) = &b.kind {
            if self.find(n).is_none() || true { if let Some(r) = self.type_member(t, n, None, want, s, fs) { return r } }
            let t = self.ty(t); let t = self.ty_s(t); return self.e(Diag::new("E0203", fs, format!("`{t}` has no member `{n}`")));
        }
        if let EK::Ident(m) = &b.kind { if self.find(m).is_none() {
            if let Some(Def::Mod(x)) = self.lookup(m, self.cx.module) {
                let save = self.cx.module;
                let d = self.mods[x as usize].defs.get(n).copied();
                if d.is_none() { let c = closest(n, self.mods[x as usize].defs.keys().map(|k| k.as_str())); let mut d = Diag::new("E0203", fs, format!("module `{m}` has no `{n}`")); if let Some(c) = c { d = d.fix(format!("use `{c}`"), vec![(fs, c)]) } return self.e(d) }
                let scopes = std::mem::take(&mut self.cx.scopes);
                self.cx.module = x;
                let r = self.ident(n, want, s);
                self.cx.module = save; self.cx.scopes = scopes;
                return r;
            }
            if let Some(p) = PRIMS.iter().find(|p| p.0 == m) { // int.max
                let (ty, k) = (p.1, n);
                if let Some((b, sg)) = ty.int() { let (lo, hi) = if sg { (i64::MIN >> (64 - b as u32), i64::MAX >> (64 - b as u32)) } else { (0, if b == 64 { -1 } else { (1i64 << b) - 1 }) }; match k { "max" => return TE::new(TK::Int(hi), ty, s), "min" => return TE::new(TK::Int(lo), ty, s), _ => {} } }
                if ty.is_float() { match k { "max" => return TE::new(TK::Float(if ty == F32 { f32::MAX as f64 } else { f64::MAX }), ty, s), "min" => return TE::new(TK::Float(if ty == F32 { f32::MIN as f64 } else { f64::MIN }), ty, s), "infinity" => return TE::new(TK::Float(f64::INFINITY), ty, s), "nan" => return TE::new(TK::Float(f64::NAN), ty, s), _ => {} } }
            }
        } }
        let b = self.check(b, Ex::Any);
        let b = self.unref(b);
        if b.ty == ERR { return b }
        let found = match &*b.ty.k() {
            TyK::Adt(a, _) => if let AdtKind::Struct(f) = &self.adts[*a as usize].kind { f.iter().position(|f| f.name == n) } else { None },
            TyK::Tuple(v) => n.parse::<usize>().ok().filter(|i| *i < v.len()),
            TyK::Array(_, c) if n == "len" => return TE::new(TK::Int(*c as i64), INT, s),
            _ => None,
        };
        if let Some(i) = found { let ty = self.fields(b.ty, 0)[i]; return TE::new(TK::Field(Box::new(b), i as u32), ty, s) }
        let t = self.ty_s(b.ty);
        if self.find_method(b.ty, n).is_some() { return self.e(Diag::new("E0203", fs, format!("`{n}` is a method; call it with `()`")).fix("call it", vec![(fs.tail(), "()".into())])) }
        let mut d = Diag::new("E0203", fs, format!("`{t}` has no field `{n}`"));
        if self.as_opt(b.ty).is_some() || self.as_res(b.ty).is_some() { d = d.note("unwrap it first with `?`, `??`, `!` or `if let`") }
        else if matches!(n, "length" | "lenght" | "size" | "count") { d = d.fix("use `len`", vec![(fs, "len".into())]) }
        else if let Some((a, _)) = b.ty.adt() { if let AdtKind::Struct(f) = &self.adts[a as usize].kind { let c = closest(n, f.iter().map(|f| f.name.as_str())); let l = f.iter().map(|f| f.name.clone()).collect::<Vec<_>>().join(", "); d = match c { Some(c) => d.fix(format!("use `{c}`"), vec![(fs, c)]), None => d.note(format!("the fields are {l}")) } } }
        self.e(d)
    }
    fn closure(&mut self, ps: &[(String, Span, Option<TypeExpr>)], b: &Expr, want: Ex, s: Span) -> TE {
        let (sync, params, ret) = match want.ty().map(|t| (*t.k()).clone()) {
            Some(TyK::Fn { sync, params, ret }) => (sync, params, ret),
            // `let f = |x: int| ...`: a local helper. It may read its surroundings but not change them.
            None => {
                let mut v = vec![];
                for (n, sp, t) in ps { match t { Some(t) => v.push((Conv::Borrow, self.ty(t))), None => return self.e(Diag::new("E0205", *sp, format!("the type of `{n}` is not known here")).fix(format!("write `{n}: int`, or the type you need"), vec![])) } }
                (true, v, mk(TyK::Param(0)))
            }
            _ => return self.e(Diag::new("E0205", s, "a closure can only be written where a function is expected")),
        };
        if params.len() != ps.len() { return self.e(Diag::new("E0204", s, format!("this closure takes {} parameter{}, but {} are expected", ps.len(), if ps.len() == 1 { "" } else { "s" }, params.len()))) }
        let cid = self.closures.len() as u32;
        self.closures.push(ClosureInfo { owner: self.cx.inst, params: vec![], body: None, ret: UNIT, sync, convs: params.iter().map(|p| p.0).collect(), tys: vec![], span: s });
        let (sr, sl) = (self.cx.ret, std::mem::take(&mut self.cx.loops));
        self.cx.ret = if ret.has_param() { None } else { Some(ret) };
        self.cx.closures.push(cid);
        self.cx.scopes.push(vec![]);
        let mut pl = vec![];
        for ((n, sp, t), (c, ty)) in ps.iter().zip(&params) {
            let mut ty = *ty;
            if let Some(t) = t { let w = self.ty(t); if ty.has_param() { ty = w } else if w != ty { let (a, b) = (self.ty_s(ty), self.ty_s(w)); self.err(Diag::new("E0202", *sp, "the parameter type does not match").types(a, b)) } }
            if ty.has_param() { self.err(Diag::new("E0205", *sp, format!("the type of `{n}` is not known")).note(format!("annotate it: `|{n}: int|`"))); ty = ERR }
            let k = self.param_kind(*c, ty);
            let l = self.local(n, ty, *c != Conv::Borrow, k, *sp);
            self.cx.locals[l as usize].param = true;
            pl.push(l);
        }
        let w = match self.cx.ret { None => Ex::Any, Some(UNIT) => Ex::Discard, Some(t) => Ex::Ty(t) };
        let v = self.check(b, w);
        let (sp, unit) = (v.span, self.cx.ret == Some(UNIT));
        let body = if v.ty == NEVER { v } else if unit || v.ty == UNIT {
            if self.cx.ret.is_none() { self.cx.ret = Some(UNIT) }
            TE::new(TK::Block(vec![TS::Expr(v)], Some(Box::new(TE::new(TK::Return(None), NEVER, sp)))), NEVER, sp)
        } else {
            let v = match self.cx.ret { Some(r) => self.coerce(v, r), None => v };
            let v = self.own(v);
            if self.cx.ret.is_none() { self.cx.ret = Some(v.ty) }
            TE::new(TK::Return(Some(Box::new(v))), NEVER, sp)
        };
        self.cx.scopes.pop();
        self.cx.closures.pop();
        let ret = std::mem::replace(&mut self.cx.ret, sr).unwrap_or(UNIT);
        self.cx.loops = sl;
        let tys = pl.iter().map(|l| self.cx.locals[*l as usize].ty).collect();
        let c = &mut self.closures[cid as usize];
        c.tys = tys;
        c.params = pl; c.body = Some(Rc::new(body)); c.ret = ret;
        TE::new(TK::Closure(cid), mk(TyK::Closure(cid)), s)
    }
    /// The parameter and result types of anything callable.
    pub fn callable(&self, t: Ty) -> Option<(Vec<(Conv, Ty)>, Ty)> {
        match &*t.k() {
            TyK::Closure(c) => { let c = &self.closures[*c as usize]; Some((c.convs.iter().copied().zip(c.tys.iter().copied()).collect(), c.ret)) }
            TyK::FnItem(i) => { let i = &self.insts[*i as usize]; Some((i.params.clone(), i.ret)) }
            _ => None,
        }
    }
}

/// Views cannot be stored in a temporary owner, so `if` and `match` in tail
/// position of a function that returns a view return from each branch.
fn push_return(e: Expr) -> Expr {
    let span = e.span;
    let kind = match e.kind {
        EK::If(c, a, Some(b)) => EK::If(c, push_return_block(a), Some(Box::new(push_return(*b)))),
        EK::Match(c, x, arms) => EK::Match(c, x, arms.into_iter().map(|mut a| { a.body = push_return(a.body); a }).collect()),
        EK::Block(b) => EK::Block(push_return_block(b)),
        EK::Unsafe(b) => EK::Unsafe(push_return_block(b)),
        k @ (EK::Return(_) | EK::Fail(_) | EK::Break | EK::Continue) => k,
        k => EK::Return(Some(Box::new(Expr { kind: k, span }))),
    };
    Expr { kind, span }
}
fn push_return_block(mut b: Block) -> Block {
    if let Some(Stmt { kind: SK::Expr(e), .. }) = b.stmts.last_mut() { let x = std::mem::replace(e, Expr { kind: EK::None, span: e.span }); *e = push_return(x) }
    b
}
