//! Calls: functions, methods, constructors, variants and built-ins.
use crate::{ast::*, check::Ex, diag::*, program::*, tast::*, types::*};

pub enum Src<'a> { Done(TE), Arg(&'a Arg), Default(Expr, u32) }

impl Ck {
    fn fail(&mut self, d: Diag) -> TE { let s = d.span; self.err(d); TE::new(TK::Err, ERR, s) }
    fn drain(&mut self, args: &[Arg]) { for a in args { if !matches!(a.e.kind, EK::Closure(..) | EK::DotVariant(_) | EK::None) { self.check(&a.e, Ex::Any); } } }

    pub fn call(&mut self, f: &Expr, args: &[Arg], want: Ex, s: Span) -> TE {
        match &f.kind {
            EK::DotVariant(n) => self.variant(n, args, want, s),
            EK::Type(t) => {
                // Foreign functions keep their original names, such as `GetStdHandle`.
                let nm = self.src.text(t.span).to_string();
                if let Some(Def::Fn(x)) = self.lookup(&nm, self.cx.module) { return self.call_fn(x, None, args, want, s, t.span, Subst::default()) }
                let Some((a, sub)) = self.open_ty(t) else { self.drain(args); return TE::new(TK::Err, ERR, s) };
                self.construct_adt(a, sub, args, want, s)
            }
            EK::Field(b, n, fs) => {
                if let EK::Type(t) = &b.kind { return match self.type_member(t, n, Some(args), want, s, *fs) { Some(r) => r, None => { self.drain(args); let nm = self.src.text(t.span).to_string(); self.fail(Diag::new("E0203", *fs, format!("`{nm}` has no variant or function `{n}`"))) } } }
                if let EK::Ident(m) = &b.kind { if !self.cx.scopes.iter().flatten().any(|x| &x.0 == m) {
                    let prim = PRIMS.iter().find(|p| p.0 == m).map(|p| p.1).or(if m == "str" { Some(self.str_()) } else { None });
                    if let Some(t) = prim { return match self.static_fn(t, n) { Some((f, sub)) => self.call_fn(f, None, args, want, s, *fs, sub), None => self.fail(Diag::new("E0203", *fs, format!("`{m}` has no function `{n}`"))) } }
                    if let Some(Def::Mod(x)) = self.lookup(m, self.cx.module) {
                        return match self.mods[x as usize].defs.get(n).copied() {
                            Some(Def::Fn(f)) => self.call_fn(f, None, args, want, s, *fs, Subst::default()),
                            _ => { let c = closest(n, self.mods[x as usize].defs.keys().map(|k| k.as_str())); self.drain(args); let mut d = Diag::new("E0203", *fs, format!("module `{m}` has no function `{n}`")); if let Some(c) = c { d = d.fix(format!("use `{c}`"), vec![(*fs, c)]) } self.fail(d) }
                        };
                    }
                } }
                let r = self.check(b, Ex::Any);
                self.method(r, n, args, want, s, *fs)
            }
            EK::Ident(n) => {
                if let Some(l) = self.cx.scopes.iter().rev().flat_map(|s| s.iter().rev()).find(|x| &x.0 == n).map(|x| x.1) {
                    let ty = self.cx.locals[l as usize].ty;
                    let Some((params, ret)) = self.callable(ty) else { self.drain(args); if ty == ERR { return TE::new(TK::Err, ERR, s) } return self.fail(Diag::new("E0202", f.span, format!("`{n}` is not a function"))) };
                    if params.len() != args.len() { self.drain(args); return self.fail(Diag::new("E0204", s, format!("`{n}` takes {} argument{}, found {}", params.len(), if params.len() == 1 { "" } else { "s" }, args.len()))) }
                    let a = self.infer(&params, args.iter().map(Src::Arg).collect(), &mut Subst::default(), ret, want, &mut vec![]);
                    let from = self.cx.locals[l as usize].closure;
                    if matches!(&*ty.k(), TyK::Closure(c) if !self.closures[*c as usize].sync) && self.cx.closures.iter().rev().take_while(|c| **c + 1 != from).any(|c| self.closures[*c as usize].sync) {
                        self.err(Diag::new("E0307", f.span, "this function may change things, so it cannot be called from a closure that only reads").note("declare the parameter as `sync fn(...)`"));
                    }
                    return TE::new(TK::Call(Callee::Value(Box::new(TE::new(TK::Local(l), ty, f.span))), a, false), ret, s);
                }
                if let Some(Def::Fn(f2)) = self.lookup(n, self.cx.module) { return self.call_fn(f2, None, args, want, s, f.span, Subst::default()) }
                if let Some(r) = self.builtin(n, args, want, s) { return r }
                self.drain(args);
                self.check(f, Ex::Any)
            }
            _ => { self.drain(args); let t = self.check(f, Ex::Any); if t.ty == ERR { return t } self.fail(Diag::new("E0202", f.span, "this is not a function")) }
        }
    }

    pub fn method(&mut self, recv: TE, n: &str, args: &[Arg], want: Ex, s: Span, fs: Span) -> TE {
        if recv.ty == ERR || recv.ty == NEVER { self.drain(args); return recv }
        let mut r = if let TyK::Ref(t) = *recv.ty.k() { let sp = recv.span; TE::new(TK::Deref(Box::new(recv)), t, sp) } else { recv };
        let ty = r.ty;
        if let TyK::Ptr(t) = *ty.k() {
            let std = self.mods[self.cx.module as usize].is_std;
            if self.cx.unsafe_ == 0 && !std && n != "offset" { self.err(Diag::new("E0210", s, "reading or writing through a pointer is only allowed inside `unsafe { }`")) }
            let a: Vec<TE> = args.iter().enumerate().map(|(i, a)| { let w = if i == 0 { INT } else { t }; let x = self.check(&a.e, Ex::Ty(w)); let x = self.coerce(x, w); self.own(x) }).collect();
            let k = match (n, a.len()) { ("at" | "load", 1) => { let mut a = a; return TE::new(TK::PtrAt(Box::new(r), Box::new(a.pop().unwrap())), t, s) } ("store", 2) => ("store", UNIT), ("take", 1) => ("ptake", t), ("offset", 1) => ("offset", ty), _ => return self.fail(Diag::new("E0203", fs, "pointers have the methods at(i), load(i), store(i, value), take(i) and offset(i)")) };
            let mut v = vec![r]; v.extend(a);
            return TE::new(TK::Intrin(k.0, v, t), k.1, s);
        }
        match n {
            "copy" if args.is_empty() => { if self.is_copy(ty) { return r } return TE::new(TK::Copy(Box::new(r)), ty, s) }
            "hash" if args.is_empty() => return TE::new(TK::Hash(Box::new(r)), INT, s),
            "to_str" if args.is_empty() => { let t = self.str_(); return TE::new(TK::Interp(vec![IP::E(r, Spec::default())]), t, s) }
            _ => {}
        }
        let mut m = self.find_method(ty, n).filter(|m| self.fns[m.0 as usize].decl.self_conv.is_some());
        if m.is_none() && ty.is_int() && ty != INT && ty != U64 { m = self.find_method(INT, n); if m.is_some() { let sp = r.span; r = TE::new(TK::Cast(Box::new(r)), INT, sp) } }
        if let Some((f, sub)) = m { return self.call_fn(f, Some(r), args, want, s, fs, sub) }
        self.drain(args);
        let t = self.ty_s(ty);
        let mut d = Diag::new("E0203", fs, format!("`{t}` has no method `{n}`"));
        let is_field = ty.adt().is_some_and(|(a, _)| matches!(&self.adts[a as usize].kind, AdtKind::Struct(f) if f.iter().any(|f| f.name == n)));
        if is_field { d = d.note(format!("`{n}` is a field")).fix("remove the parentheses", vec![(Span { start: fs.end, end: s.end, ..s }, String::new())]) }
        else if self.as_opt(ty).is_some() || self.as_res(ty).is_some() { d = d.note("unwrap it first with `?`, `??`, `!` or `if let`") }
        else {
            let word = match n { "length" | "size" | "count" => Some("len"), "push_back" | "add" | "append" if self.as_list(ty).is_some() => Some("push"), "push_str" | "push" | "concat" if ty == self.str_() => Some("append"), "clone" | "to_owned" | "dup" => Some("copy"), "to_string" | "toString" | "str" | "string" => Some("to_str"), "contains_key" | "has_key" | "contains" => Some("has"), "insert" | "put" | "add" => Some("set"), "includes" | "has" => Some("contains"), "to_uppercase" | "to_upper" | "toUpperCase" => Some("upper"), "to_lowercase" | "to_lower" | "toLowerCase" => Some("lower"), "strip" => Some("trim"), _ => None };
            let names: Vec<String> = self.methods.iter().filter(|(_, v)| v.iter().any(|f| Subst::default().unify(self.fns[*f as usize].self_ty.unwrap_or(ERR), ty))).map(|x| x.0.clone()).collect();
            let c = word.filter(|w| *w == "len" || *w == "copy" || *w == "to_str" || names.iter().any(|n| n == w)).map(String::from).or_else(|| closest(n, names.iter().map(|s| s.as_str())));
            match c { Some(c) if c == "len" => d = d.fix("use the field `len`", vec![(Span { start: fs.start, end: s.end, ..s }, c)]), Some(c) => d = d.fix(format!("use `{c}`"), vec![(fs, c)]), None => {} }
        }
        self.fail(d)
    }

    fn static_fn(&self, t: Ty, n: &str) -> Option<(u32, Subst)> { self.find_method(t, n) }
    /// Resolve a type name whose arguments may be left out for inference.
    fn open_ty(&mut self, t: &TypeExpr) -> Option<(u32, Subst)> {
        let TyKind::Name(m, n, args) = &t.kind else { self.err(Diag::new("E0211", t.span, "expected a type name")); return None };
        if args.is_empty() && n.len() > 1 {
            let md = self.cx.module;
            let d = match m { None => self.lookup(n, md), Some(x) => match self.lookup(x, md) { Some(Def::Mod(x)) => self.mods[x as usize].defs.get(n).copied(), _ => None } };
            if let Some(Def::Adt(a)) = d { self.note_ref(t.span, d.unwrap()); return Some((a, Subst::default())) }
        }
        let ty = self.ty(t);
        let (a, v) = ty.adt()?;
        Some((a, Subst(self.adts[a as usize].params.iter().copied().zip(v).collect())))
    }
    pub fn type_member(&mut self, t: &TypeExpr, n: &str, args: Option<&[Arg]>, want: Ex, s: Span, fs: Span) -> Option<TE> {
        let Some((a, sub)) = self.open_ty(t) else { self.drain(args.unwrap_or(&[])); return Some(TE::new(TK::Err, ERR, s)) };
        if let AdtKind::Enum(v) = &self.adts[a as usize].kind {
            if let Some(i) = v.iter().position(|v| v.name == n) { return Some(self.build_variant(a, i, sub, args.unwrap_or(&[]), want, s)) }
            if let Some(c) = closest(n, v.iter().map(|v| v.name.as_str())) { self.drain(args.unwrap_or(&[])); let nm = self.adts[a as usize].name.clone(); return Some(self.fail(Diag::new("E0203", fs, format!("`{nm}` has no variant `{n}`")).fix(format!("use `{c}`"), vec![(fs, c)]))) }
        }
        let f = self.methods.get(n)?.iter().copied().find(|f| { let f = &self.fns[*f as usize]; f.decl.self_conv.is_none() && f.self_ty.and_then(|t| t.adt()).is_some_and(|x| x.0 == a) })?;
        let mut s0 = Subst::default();
        if sub.0.len() == self.adts[a as usize].params.len() { let c = mk(TyK::Adt(a, sub.0.iter().map(|x| x.1).collect())); s0.unify(self.fns[f as usize].self_ty.unwrap(), c); }
        Some(self.call_fn(f, None, args?, want, s, fs, s0))
    }
    pub fn variant(&mut self, n: &str, args: &[Arg], want: Ex, s: Span) -> TE {
        let t = match want { Ex::Ty(t) if t != ERR => t.strip(), Ex::Ty(_) => { self.drain(args); return TE::new(TK::Err, ERR, s) } _ => { self.drain(args); return self.fail(Diag::new("E0205", s, format!("the type of `.{n}` is not known here")).note(format!("write `TypeName.{n}`"))) } };
        for c in [Some(t), self.as_opt(t), self.as_res(t), self.as_res(t).and_then(|t| self.as_opt(t))].into_iter().flatten() {
            if let Some(i) = self.variants(c).and_then(|v| v.iter().position(|v| v.name == n)) {
                let (a, v) = c.adt().unwrap();
                let sub = Subst(self.adts[a as usize].params.iter().copied().zip(v).collect());
                return self.build_variant(a, i, sub, args, want, s);
            }
        }
        self.drain(args);
        let ts = self.ty_s(t);
        let mut d = Diag::new("E0203", s, format!("`{ts}` has no variant `.{n}`"));
        if let Some(v) = self.variants(t) { d = d.note(format!("the variants are {}", v.iter().map(|v| format!(".{}", v.name)).collect::<Vec<_>>().join(", "))) }
        self.fail(d)
    }
    fn build_variant(&mut self, a: u32, i: usize, mut sub: Subst, args: &[Arg], want: Ex, s: Span) -> TE {
        let d = &self.adts[a as usize];
        let AdtKind::Enum(v) = &d.kind else { unreachable!() };
        let (name, fields) = (v[i].name.clone(), v[i].fields.clone());
        let ret = mk(TyK::Adt(a, d.params.iter().map(|p| mk(TyK::Param(*p))).collect()));
        let Some(srcs) = self.arrange(&name, &fields.iter().map(|f| (f.0.clone().unwrap_or_default(), None, 0)).collect::<Vec<_>>(), args, s) else { return TE::new(TK::Err, ERR, s) };
        let ps: Vec<_> = fields.iter().map(|f| (Conv::Own, f.1)).collect();
        // A view may be wrapped: `.some(self.items[i])` in a function that returns `view T?`.
        if let (Ex::Ty(w), true) = (want, a == self.l_opt) { if w.has_ref() || self.cx.ret_view { if let [Src::Arg(x)] = &srcs[..] { if let Some(inner) = self.as_opt(w) { let e = self.check(&x.e, Ex::Ty(inner.strip())); if let TyK::Ref(t) = *inner.k() { if e.is_place() && e.ty == t { let sp = e.span; let r = TE::new(TK::Intrin("addr", vec![e], t), inner, sp); return TE::new(TK::Variant(1, vec![r]), w, s) } } if e.ty == inner && e.is_place() && !self.is_copy(inner) { let sp = e.span; let r = TE::new(TK::Intrin("view", vec![e], inner), inner, sp); return TE::new(TK::Variant(1, vec![r]), w, s) } let e = self.coerce(e, inner); if e.ty == ERR { return e } let e = if self.borrowed(&e) { e } else { self.own(e) }; return TE::new(TK::Variant(1, vec![e]), w, s) } } } }
        let out = self.infer(&ps, srcs, &mut sub, ret, want, &mut vec![]);
        let ty = ret.subst(&sub);
        if out.iter().any(|a| a.e.ty == ERR) { return TE::new(TK::Err, ERR, s) }
        if ty.has_param() { let n = self.adts[a as usize].name.clone(); return self.fail(Diag::new("E0205", s, format!("the type arguments of `{n}` are not known here")).note("annotate the variable")) }
        TE::new(TK::Variant(i as u32, out.into_iter().map(|a| a.e).collect()), ty, s)
    }
    pub fn construct(&mut self, ty: Ty, args: &[Arg], s: Span) -> TE {
        let (a, v) = ty.adt().unwrap();
        let sub = Subst(self.adts[a as usize].params.iter().copied().zip(v).collect());
        self.construct_adt(a, sub, args, Ex::Ty(ty), s)
    }
    fn construct_adt(&mut self, a: u32, mut sub: Subst, args: &[Arg], want: Ex, s: Span) -> TE {
        let d = &self.adts[a as usize];
        let m = d.module;
        let name = d.name.clone();
        let AdtKind::Struct(f) = &d.kind else { self.drain(args); return self.fail(Diag::new("E0211", s, format!("`{name}` is an enum; name a variant: `{name}.variant(...)`"))) };
        let ps: Vec<_> = f.iter().map(|f| (Conv::Own, f.ty)).collect();
        let names: Vec<_> = f.iter().map(|f| (f.name.clone(), f.default.clone(), m)).collect();
        if !args.is_empty() && self.mods[m as usize].is_std && !self.mods[self.cx.module as usize].is_std && ps.iter().any(|p| matches!(&*p.1.k(), TyK::Ptr(_) | TyK::Adt(..)) && a != self.l_err) && matches!(name.as_str(), "List" | "Str" | "Map" | "Set" | "Shared") { self.drain(args); return self.fail(Diag::new("E0204", s, format!("`{name}()` creates an empty value and takes no arguments"))) }
        let ret = mk(TyK::Adt(a, d.params.iter().map(|p| mk(TyK::Param(*p))).collect()));
        let Some(srcs) = self.arrange(&name, &names, args, s) else { return TE::new(TK::Err, ERR, s) };
        let out = self.infer(&ps, srcs, &mut sub, ret, want, &mut vec![]);
        let ty = ret.subst(&sub);
        if out.iter().any(|a| a.e.ty == ERR) { return TE::new(TK::Err, ERR, s) }
        if ty.has_param() { return self.fail(Diag::new("E0205", s, format!("the type arguments of `{name}` are not known here")).note(format!("write them: `{name}[int](...)`"))) }
        TE::new(TK::Struct(out.into_iter().map(|a| a.e).collect()), ty, s)
    }
    /// Match positional and named arguments to parameters, filling in defaults.
    fn arrange<'a>(&mut self, what: &str, ps: &[(String, Option<Expr>, u32)], args: &'a [Arg], s: Span) -> Option<Vec<Src<'a>>> {
        let mut v: Vec<Option<Src<'a>>> = ps.iter().map(|_| None).collect();
        let mut pos = 0;
        let mut bad = None;
        for a in args {
            match &a.name {
                Some((n, sp)) => match ps.iter().position(|p| &p.0 == n) {
                    Some(i) if v[i].is_none() => v[i] = Some(Src::Arg(a)),
                    Some(_) => bad = Some(Diag::new("E0204", *sp, format!("`{n}` is given twice"))),
                    None => { let c = closest(n, ps.iter().map(|p| p.0.as_str())); let mut d = Diag::new("E0204", *sp, format!("`{what}` has no parameter `{n}`")).note(format!("the parameters are {}", ps.iter().map(|p| p.0.clone()).collect::<Vec<_>>().join(", "))); if let Some(c) = c { d = d.fix(format!("use `{c}`"), vec![(*sp, c)]) } bad = Some(d) }
                },
                None => { if pos >= ps.len() { bad = Some(Diag::new("E0204", a.e.span, format!("`{what}` takes {} argument{}, found {}", ps.len(), if ps.len() == 1 { "" } else { "s" }, args.len()))) } else { v[pos] = Some(Src::Arg(a)) } pos += 1; }
            }
        }
        if bad.is_none() {
            let miss: Vec<_> = ps.iter().zip(&v).filter(|(p, v)| v.is_none() && p.1.is_none()).map(|(p, _)| format!("`{}`", if p.0.is_empty() { "value" } else { &p.0 })).collect();
            if !miss.is_empty() { bad = Some(Diag::new("E0204", s, format!("`{what}` is missing {}", miss.join(", ")))) }
        }
        if let Some(d) = bad { self.drain(args); self.err(d); return None }
        Some(v.into_iter().zip(ps).map(|(v, p)| v.unwrap_or_else(|| Src::Default(p.1.clone().unwrap(), p.2))).collect())
    }
    /// Check arguments against parameter types while solving type parameters.
    fn infer(&mut self, ps: &[(Conv, Ty)], srcs: Vec<Src>, sub: &mut Subst, ret: Ty, want: Ex, fnargs: &mut Vec<Ty>) -> Vec<TArg> {
        let mut out: Vec<Option<TE>> = srcs.iter().map(|_| None).collect();
        let is_fn = |t: Ty| matches!(&*t.k(), TyK::Fn { .. });
        for phase in 0..3 {
            if phase == 1 && (ret.subst(sub).has_param() || ps.iter().any(|p| p.1.subst(sub).has_param())) {
                if let Ex::Ty(w) = want { let w = w.strip(); for c in [Some(w), self.as_opt(w), self.as_res(w)].into_iter().flatten() { let mut t = sub.clone(); if t.unify(ret, c) { *sub = t; break } } }
            }
            for (i, src) in srcs.iter().enumerate() {
                if out[i].is_some() { continue }
                let (conv, pt) = ps[i];
                let want_t = pt.subst(sub);
                let ready = match src { Src::Done(_) => true, Src::Default(..) => !want_t.has_param() || phase == 2, Src::Arg(a) => match &a.e.kind { EK::Closure(..) => phase == 2, _ if is_fn(pt) => phase == 2, EK::List(_) | EK::Int(_) | EK::Float(_) | EK::None | EK::Map(_) | EK::DotVariant(_) | EK::Call(..) | EK::Neg(_) | EK::Char(_) => !want_t.has_param() || phase >= 1 && matches!(ret.k().as_ref(), TyK::Param(_)) || phase == 2 || phase == 0 && matches!(a.e.kind, EK::Call(..)) && !matches!(&a.e.kind, EK::Call(f, _) if matches!(f.kind, EK::DotVariant(_))), _ => true } };
                if !ready { continue }
                let hint = if is_fn(pt) { Ex::Ty(want_t) } else if want_t.has_param() { Ex::Any } else { Ex::Ty(want_t) };
                let (mut e, marked, recv) = match src {
                    Src::Done(e) => (e.clone(), true, true),
                    Src::Arg(a) => (self.check(&a.e, hint), a.mutable, false),
                    Src::Default(x, m) => { let save = std::mem::replace(&mut self.cx.module, *m); let sc = std::mem::take(&mut self.cx.scopes); self.cx.scopes.push(vec![]); let e = self.check(x, hint); self.cx.module = save; self.cx.scopes = sc; (e, false, false) }
                };
                if let TyK::Fn { params, ret: fr, sync } = &*pt.k() {
                    if e.ty != ERR {
                        match self.callable(e.ty) {
                            Some((ap, ar)) => {
                                let ok = ap.len() == params.len() && ap.iter().zip(params).all(|(a, p)| a.0 == p.0 && sub.unify(p.1, a.1)) && sub.unify(*fr, ar);
                                if !ok { let (w, g) = (self.ty_s(pt.subst(sub)), format!("fn({}) -> {}", ap.iter().map(|a| self.ty_s(a.1)).collect::<Vec<_>>().join(", "), self.ty_s(ar))); e = self.fail(Diag::new("E0202", e.span, "the function has a different signature").types(w, g)) }
                                if let (true, TyK::Closure(c)) = (*sync, &*e.ty.k()) { if !self.closures[*c as usize].sync { e = self.fail(Diag::new("E0307", e.span, "this function runs on several threads, so its parameter must be declared `sync fn(...)`")) } }
                            }
                            None => { let (w, g) = (self.ty_s(pt.subst(sub)), self.ty_s(e.ty)); e = self.fail(Diag::new("E0202", e.span, "expected a function").types(w, g)) }
                        }
                    }
                    fnargs.push(e.ty);
                    out[i] = Some(e);
                    continue;
                }
                if let TyK::Ref(t) = *e.ty.k() { let sp = e.span; e = TE::new(TK::Deref(Box::new(e)), t, sp) }
                sub.unify(pt, e.ty);
                let t = pt.subst(sub);
                if !t.has_param() { e = self.coerce(e, t) }
                if e.ty != ERR && e.ty != NEVER { match conv {
                    Conv::Own => e = self.own(e),
                    Conv::Mut => {
                        if !marked { let sp = e.span; self.err(Diag::new("E0303", sp, "this argument is changed by the function, so the call must say `mut`").fix("add `mut`", vec![(sp.head(), "mut ".into())])) }
                        if !recv && !e.is_place() && !matches!(e.k, TK::Unwrap(_)) { e = self.fail(Diag::new("E0303", e.span, "a `mut` argument must be a variable, field or element")) } else { e = self.make_mut(e) }
                    }
                    Conv::Borrow => if marked && !recv { let sp = e.span; self.err(Diag::new("E0303", sp, "this parameter is not `mut`, so the argument is not changed").fix("remove `mut`", vec![(Span { start: sp.start.saturating_sub(4), end: sp.start, ..sp }, String::new())])) },
                } }
                out[i] = Some(e);
            }
        }
        out.into_iter().zip(ps).map(|(e, p)| TArg { conv: p.0, e: e.unwrap() }).collect()
    }
    fn satisfies(&self, t: Ty, tr: &str) -> bool {
        match tr { "Show" | "Eq" | "Hash" | "Drop" => true, "Copy" => self.is_copy(t), "Num" => t.is_num(), "Ord" => t.is_num() || t == CHAR || t == BOOL || self.find_method(t, "less").is_some() || matches!(&*t.k(), TyK::Tuple(v) if v.iter().all(|t| self.satisfies(*t, tr))),
            _ => self.impls.iter().any(|(n, s)| n == tr && Subst::default().unify(*s, t)) }
    }
    pub fn call_fn(&mut self, f: u32, recv: Option<TE>, args: &[Arg], want: Ex, s: Span, ns: Span, mut sub: Subst) -> TE {
        let info = &self.fns[f as usize];
        let (d, sig, m, ext) = (info.decl.clone(), info.sig.clone(), info.module, info.ext.is_some());
        let std = self.mods[self.cx.module as usize].is_std;
        if d.private && m != self.cx.module { let mm = self.mods[m as usize].name.clone(); self.err(Diag::new("E0211", ns, format!("`{}` is private to module `{mm}`", d.name))) }
        if (d.is_unsafe || ext) && self.cx.unsafe_ == 0 && !std { self.err(Diag::new("E0210", s, format!("calling the {} function `{}` is only allowed inside `unsafe {{ }}`", if ext { "external" } else { "unsafe" }, d.name))) }
        self.note_ref(ns, Def::Fn(f));
        if recv.is_some() && d.self_conv.is_none() { self.drain(args); return self.fail(Diag::new("E0211", ns, format!("`{}` is called on the type, not on a value", d.name))) }
        if recv.is_none() && d.self_conv.is_some() { self.drain(args); return self.fail(Diag::new("E0211", ns, format!("`{}` is a method; call it on a value", d.name))) }
        let names: Vec<_> = d.params.iter().map(|p| (p.name.clone(), p.default.clone(), m)).collect();
        let Some(mut srcs) = self.arrange(&d.name, &names, args, s) else { return TE::new(TK::Err, ERR, s) };
        if let Some(r) = recv { srcs.insert(0, Src::Done(r)) }
        let mut fnargs = vec![];
        let n0 = self.diags.len();
        let out = self.infer(&sig.params, srcs, &mut sub, sig.ret, if sig.ret == UNIT { Ex::Any } else { want }, &mut fnargs);
        let failed = self.diags.len() > n0 && self.diags[n0..].iter().any(|d| !d.warning);
        for p in self.fns[f as usize].tparams.clone() { if sub.get(p).is_none() { if failed { return TE::new(TK::Err, ERR, s) } return self.fail(Diag::new("E0205", s, format!("the type `{}` of `{}` is not known here", p as char, d.name)).note("annotate the variable that receives the result")) } }
        for (c, tr) in self.fns[f as usize].bounds.clone() {
            let Some(t) = sub.get(c) else { continue };
            if t != ERR && !self.satisfies(t, &tr) { let n = self.ty_s(t); let mut e = Diag::new("E0208", s, format!("`{n}` does not implement `{tr}`, which `{}` requires", d.name)); if tr == "Ord" { e = e.note(format!("add `impl {n} {{ fn less(self, other: {n}) -> bool {{ ... }} }}`")) } return self.fail(e) }
        }
        if out.iter().any(|a| a.e.ty == ERR) { let r = sig.ret.subst(&sub); return if sig.ret_view { TE::new(TK::Err, ERR, s) } else { TE::new(TK::Err, if r == UNIT { ERR } else { r }, s) } }
        if ext { return TE::new(TK::Call(Callee::Extern(f), out, false), sig.ret, s) }
        let i = self.inst(f, sub, fnargs);
        let it = &self.insts[i as usize];
        TE::new(TK::Call(Callee::Inst(i), out, it.ret_view), it.ret, s)
    }

    fn builtin(&mut self, n: &str, args: &[Arg], want: Ex, s: Span) -> Option<TE> {
        let std = self.mods[self.cx.module as usize].is_std;
        let any = |c: &mut Ck, a: &Arg, w: Ty| { let t = c.check(&a.e, Ex::Ty(w)); let t = c.coerce(t, w); c.own(t) };
        Some(match n {
            "print" | "eprint" | "write" | "panic" => {
                let mut v: Vec<IP> = vec![];
                for (i, a) in args.iter().enumerate() {
                    if i > 0 { v.push(IP::Lit(" ".into())) }
                    let t = self.check(&a.e, Ex::Any);
                    match t.k { TK::Interp(p) => v.extend(p), TK::Str(l) => v.push(IP::Lit(l)), _ => { if t.ty == UNIT || matches!(&*t.ty.k(), TyK::Closure(_)) { self.err(Diag::new("E0202", a.e.span, "this expression has no value to print")) } if t.ty == NEVER { return Some(t) } let t = if let TyK::Ref(x) = *t.ty.k() { let sp = t.span; TE::new(TK::Deref(Box::new(t)), x, sp) } else { t }; v.push(IP::E(t, Spec::default())) } }
                }
                if n == "panic" { return Some(TE::new(TK::Panic(v), NEVER, s)) }
                if n != "write" { v.push(IP::Lit("\n".into())) }
                TE::new(TK::Print(n == "eprint", v), UNIT, s)
            }
            "__profiling" if args.is_empty() => TE::new(TK::Intrin("profiling", vec![], UNIT), BOOL, s),
            "size_of" | "__is_num" | "__needs_drop" | "__has_zero" | "__zero" if args.len() == 1 => {
                let t = match &args[0].e.kind { EK::Type(t) => self.ty(t), EK::Ident(x) => { let t = TypeExpr { kind: TyKind::Name(None, x.clone(), vec![]), span: args[0].e.span }; self.ty(&t) } _ => return Some(self.fail(Diag::new("E0211", args[0].e.span, "expected a type"))) };
                match n { "__is_num" => TE::new(TK::Bool(t.is_num()), BOOL, s), "__needs_drop" => TE::new(TK::Bool(!self.is_copy(t)), BOOL, s), "__has_zero" => TE::new(TK::Bool(self.has_zero(t)), BOOL, s), "__zero" => TE::new(TK::Intrin("zero", vec![], t), t, s), _ => TE::new(TK::Intrin("size_of", vec![], t), INT, s) }
            }
            "take" if args.len() == 1 => {
                let t = self.check(&args[0].e, Ex::Any);
                if t.ty == ERR { return Some(t) }
                if !args[0].mutable { self.err(Diag::new("E0303", args[0].e.span, "`take` empties its argument, so the call must say `mut`").fix("add `mut`", vec![(args[0].e.span.head(), "mut ".into())])) }
                if !t.is_place() { return Some(self.fail(Diag::new("E0303", t.span, "`take` needs a variable, field or element"))) }
                let t = self.make_mut(t);
                if !self.has_zero(t.ty) { let n = self.ty_s(t.ty); return Some(self.fail(Diag::new("E0202", s, format!("`{n}` has no empty value to leave behind")).note("use an optional, or replace the value instead"))) }
                let ty = t.ty;
                TE::new(TK::Intrin("take", vec![t], ty), ty, s)
            }
            _ if n.starts_with("__") && std => {
                let (ps, r, k): (&[Ty], Ty, &'static str) = match n {
                    "__sqrt" => (&[F64], F64, "sqrt"), "__floor" => (&[F64], F64, "floor"), "__ceil" => (&[F64], F64, "ceil"), "__trunc" => (&[F64], F64, "trunc"), "__fabs" => (&[F64], F64, "fabs"), "__sqrtf" => (&[F32], F32, "sqrt"), "__fabsf" => (&[F32], F32, "fabs"),
                    "__clz" => (&[INT], INT, "clz"), "__ctz" => (&[INT], INT, "ctz"), "__load64" => (&[INT], INT, "load64"), "__popcnt" => (&[INT], INT, "popcnt"),
                    "__bits" => (&[F64], INT, "bits"), "__from_bits" => (&[INT], F64, "from_bits"), "__mulhi" => (&[U64, U64], U64, "mulhi"),
                    "__udiv" => (&[INT, INT], INT, "udiv"), "__urem" => (&[INT, INT], INT, "urem"), "__ult" => (&[INT, INT], BOOL, "ult"),
                    "__atomic_add" => (&[INT, INT], INT, "atomic_add"), "__atomic_load" => (&[INT], INT, "atomic_load"), "__atomic_store" => (&[INT, INT], UNIT, "atomic_store"), "__atomic_cas" => (&[INT, INT, INT], INT, "atomic_cas"),
                    "__mem_copy" => (&[INT, INT, INT], UNIT, "mem_copy"), "__mem_move" => (&[INT, INT, INT], UNIT, "mem_move"), "__mem_zero" => (&[INT, INT], UNIT, "mem_zero"),
                    "__call_env" => (&[INT, INT, INT], UNIT, "call_env"), "__call_code" => (&[INT, INT], INT, "call_code"),
                    "__pages" => (&[], INT, "pages"), "__grow" => (&[INT], INT, "grow"), "__heap_base" => (&[], INT, "heap_base"), "__trap" => (&[], NEVER, "trap"),
                    "__drop_at" | "__closure_env" | "__closure_code" | "__addr" | "__compare" | "__equals" | "__syscall" | "__show_inner" => {
                        let mut v = vec![];
                        for a in args { let t = self.check(&a.e, Ex::Any); v.push(t) }
                        let (k, r, t) = match n { "__drop_at" => ("drop_at", UNIT, if let TyK::Ptr(t) = *v[0].ty.k() { t } else { ERR }), "__closure_env" => ("closure_env", INT, v[0].ty), "__closure_code" => ("closure_code", INT, v[0].ty), "__addr" => ("addr_int", INT, v[0].ty), "__syscall" => ("syscall", INT, INT), "__equals" => ("equals", BOOL, v[0].ty), "__show_inner" => ("show_inner", UNIT, v[0].ty), _ => ("compare", INT, v[0].ty) };
                        return Some(TE::new(TK::Intrin(k, v, t), r, s));
                    }
                    _ => return None,
                };
                if args.len() != ps.len() { return Some(self.fail(Diag::new("E0204", s, "wrong number of arguments to an intrinsic"))) }
                let v = args.iter().zip(ps).map(|(a, w)| any(self, a, *w)).collect();
                TE::new(TK::Intrin(k, v, r), r, s)
            }
            _ => { let _ = want; return None }
        })
    }
    /// True when a value of all zero bits is a valid empty value.
    pub fn has_zero(&self, t: Ty) -> bool {
        match &*t.k() {
            TyK::Ref(_) | TyK::Closure(_) | TyK::FnItem(_) => false,
            TyK::Adt(..) => match self.variants(t) { Some(v) => v[0].fields.is_empty(), None => self.fields(t, 0).iter().all(|t| self.has_zero(*t)) },
            TyK::Tuple(v) => v.iter().all(|t| self.has_zero(*t)), TyK::Array(t, _) => self.has_zero(*t),
            _ => true,
        }
    }
}
