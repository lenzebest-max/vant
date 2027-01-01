//! Ownership analysis.
//!
//! Moves are tracked with a forward dataflow over the structured tree. Views
//! need no lifetime annotations: every view remembers the places it may point
//! into, and changing such a place while the view is still used is an error.
use crate::{ast::Conv, diag::*, program::*, tast::*};
use std::{collections::HashMap, rc::Rc};

#[derive(Clone, Debug, PartialEq)]
struct Path { root: LocalId, fields: Vec<u32>, exact: bool }
fn overlap(a: &Path, b: &Path) -> bool { a.root == b.root && a.fields.iter().zip(&b.fields).all(|(x, y)| x == y) }
#[derive(Clone, Copy, PartialEq, Debug)]
enum St { Live, Moved(Span), Maybe(Span) }
#[derive(Clone)]
struct State { v: Vec<St>, dead: bool }
struct Event { paths: Vec<Path>, pos: u32, span: Span, what: &'static str }

struct Own<'a> {
    ck: &'a mut Ck, locals: &'a [Local], inst: u32,
    pos: u32, uses: HashMap<LocalId, Vec<u32>>, decl: HashMap<LocalId, u32>, srcs: HashMap<LocalId, Vec<Path>>,
    events: Vec<Event>, loops: Vec<(u32, u32)>, groups: Vec<Vec<(u32, u32)>>,
    held: Vec<(Vec<Path>, Span, Option<u32>)>, st: State, breaks: Vec<Vec<State>>, conts: Vec<Vec<State>>, quiet: bool, in_closure: u32, sib: HashMap<LocalId, u32>,
}

pub fn check(ck: &mut Ck, inst: u32, f: &Rc<TFn>) {
    let n = f.locals.len();
    let mut o = Own { ck, locals: &f.locals, inst, pos: 0, uses: HashMap::new(), decl: HashMap::new(), srcs: HashMap::new(), events: vec![], loops: vec![], groups: vec![], held: vec![], st: State { v: vec![St::Live; n], dead: false }, breaks: vec![], conts: vec![], quiet: false, in_closure: 0, sib: HashMap::new() };
    for p in &f.params { o.decl.insert(*p, 0); }
    o.ex(&f.body);
    o.conflicts();
}

impl<'a> Own<'a> {
    fn err(&mut self, d: Diag) { self.ck.err(d) }
    fn join(&mut self, a: State, b: State) -> State {
        if a.dead { return b }
        if b.dead { return a }
        State { dead: false, v: a.v.iter().zip(&b.v).map(|(x, y)| match (x, y) { (St::Live, St::Live) => St::Live, (St::Moved(s), St::Moved(_)) => St::Moved(*s), (St::Moved(s) | St::Maybe(s), _) | (_, St::Moved(s) | St::Maybe(s)) => St::Maybe(*s) }).collect() }
    }

    /// The places an expression points into.
    fn paths(&self, e: &TE) -> Vec<Path> {
        match &e.k {
            TK::Local(l) | TK::Move(l) => self.local_paths(*l),
            TK::Field(b, i) => { let mut p = self.paths(b); for p in &mut p { if p.exact { p.fields.push(*i) } } p }
            TK::Index(b, _) | TK::Slice(b, ..) | TK::Unwrap(b) | TK::Try(b) | TK::MapAt { base: b, .. } => { let mut p = self.paths(b); for p in &mut p { p.exact = false } p }
            TK::Deref(b) => { let mut p = self.paths(b); if !matches!(b.k, TK::Intrin(..)) { for p in &mut p { p.exact = false } } p }
            TK::Intrin("addr" | "view", v, _) => self.paths(&v[0]),
            TK::Coalesce(a, b) => { let mut p = self.paths(a); for p in &mut p { p.exact = false } p.extend(self.paths(b)); p }
            TK::Call(c, a, true) => {
                let method = matches!(c, Callee::Inst(i) if self.ck.fns[self.ck.insts[*i as usize].f as usize].decl.self_conv.is_some());
                let mut v: Vec<Path> = a.iter().take(if method { 1 } else { a.len() }).filter(|a| !self.ck.is_copy(a.e.ty) || a.e.ty.has_ref()).flat_map(|a| self.paths(&a.e)).collect();
                for p in &mut v { p.exact = false }
                v
            }
            TK::If(_, a, b) if e.ty.has_ref() => { let mut p = self.paths(a); if let Some(b) = b { p.extend(self.paths(b)) } p }
            TK::Match(_, _, arms) if e.ty.has_ref() => arms.iter().flat_map(|a| self.paths(&a.body)).collect(),
            TK::Block(_, Some(t)) if e.ty.has_ref() => self.paths(t),
            TK::Variant(_, v) if e.ty.has_ref() || v.iter().any(|x| matches!(x.k, TK::Intrin("view", ..))) => v.iter().flat_map(|e| self.paths(e)).collect(),
            TK::Closure(c) => { let mut v = vec![]; for l in captures(self.ck, *c, self.locals) { v.extend(self.local_paths(l)) } v }
            _ => vec![],
        }
    }
    fn local_paths(&self, l: LocalId) -> Vec<Path> {
        let mut v = match self.locals[l as usize].kind { LK::Alias | LK::View if !self.locals[l as usize].param => vec![], _ => vec![Path { root: l, fields: vec![], exact: true }] };
        if let Some(s) = self.srcs.get(&l) { v.extend(s.iter().cloned()) }
        v
    }
    /// Can two places share memory? Names bound by one pattern never do.
    fn clash(&self, a: &[Path], b: &[Path]) -> bool {
        if a.iter().any(|p| self.sib.get(&p.root).is_some_and(|g| b.iter().any(|q| q.root != p.root && self.sib.get(&q.root) == Some(g)))) && !a.iter().any(|p| self.sib.contains_key(&p.root) && b.iter().any(|q| q.root == p.root)) { return false }
        a.iter().any(|p| b.iter().any(|q| overlap(p, q)))
    }
    /// Does a view point into a value that only lives for this statement?
    fn temp(&self, e: &TE) -> bool {
        let owned = |x: &TE| !self.ck.is_copy(x.ty) && !x.is_place() && !self.ck.borrowed(x) && !matches!(x.k, TK::Str(_) | TK::Move(_));
        match &e.k {
            TK::Slice(b, ..) | TK::Field(b, _) | TK::Index(b, _) | TK::Unwrap(b) | TK::Try(b) | TK::Coalesce(b, _) | TK::Deref(b) | TK::MapAt { base: b, .. } => owned(b) || self.temp(b),
            TK::Intrin("addr" | "view", v, _) => owned(&v[0]) || self.temp(&v[0]),
            TK::Call(c, a, true) => { let m = matches!(c, Callee::Inst(i) if self.ck.fns[self.ck.insts[*i as usize].f as usize].decl.self_conv.is_some()); a.iter().take(if m { 1 } else { a.len() }).any(|a| owned(&a.e) || self.temp(&a.e)) }
            TK::Variant(_, v) => v.iter().any(|x| self.ck.borrowed(x) && self.temp(x)),
            _ => false,
        }
    }

    fn use_(&mut self, l: LocalId, span: Span) {
        if self.st.dead { return }
        match self.st.v[l as usize] {
            St::Live => {}
            St::Moved(s) | St::Maybe(s) => {
                let n = self.locals[l as usize].name.clone();
                let maybe = matches!(self.st.v[l as usize], St::Maybe(_));
                let d = Diag::new("E0301", span, format!("`{n}` was {}moved", if maybe { "possibly " } else { "already " }));
                let d = if s == span { d.note("this is inside a loop, so the value is already gone in the second round") } else { d.note_at(s, "moved here") };
                self.err(d.fix("copy it where it was moved", vec![(s.tail(), ".copy()".into())]));
                self.st.v[l as usize] = St::Live;
            }
        }
        if !self.quiet { self.uses.entry(l).or_default().push(self.pos) }
    }
    fn change(&mut self, e: &TE, span: Span, what: &'static str) {
        let paths = self.paths(e);
        self.event(paths, span, what)
    }
    fn event(&mut self, paths: Vec<Path>, span: Span, what: &'static str) {
        if self.st.dead { return }
        for (h, s, start) in self.held.clone() {
            // `for mut x in xs` may change elements through `x`, but not the list itself.
            if start.is_some_and(|st| paths.iter().any(|p| self.decl.get(&p.root).is_some_and(|d| *d > st) && self.locals[p.root as usize].kind == LK::MutRef)) { continue }
            if let Some(p) = paths.iter().find(|p| h.iter().any(|h| overlap(p, h))) {
                let n = self.locals[p.root as usize].name.clone();
                self.err(Diag::new("E0304", span, format!("`{n}` is {what} while a loop is iterating over it")).note_at(s, "the loop borrows it here").note("collect the changes and apply them after the loop, or loop over indices"));
            }
        }
        if !self.quiet { self.events.push(Event { paths, pos: self.pos, span, what }) }
    }
    fn conflicts(&mut self) {
        for e in std::mem::take(&mut self.events) {
            for (v, src) in &self.srcs {
                if !src.iter().any(|s| e.paths.iter().any(|p| overlap(p, s))) { continue }
                let d = self.decl.get(v).copied().unwrap_or(0);
                if d >= e.pos { continue }
                // Changing something through the view's own binding is not a conflict.
                if e.paths.iter().any(|p| p.root == *v) { continue }
                // Names bound by the same pattern stand for different parts of the value.
                if let Some(g) = self.sib.get(v) { if e.paths.iter().any(|p| self.sib.get(&p.root) == Some(g)) { continue } }
                let Some(us) = self.uses.get(v) else { continue };
                let later = us.iter().any(|&u| u > e.pos && !self.groups.iter().any(|g| { let f = |x: u32| g.iter().position(|r| r.0 <= x && x < r.1); matches!((f(e.pos), f(u)), (Some(a), Some(b)) if a != b) }));
                let around = self.loops.iter().any(|l| d < l.0 && l.0 <= e.pos && e.pos < l.1 && us.iter().any(|&u| l.0 <= u && u < l.1));
                if later || around {
                    let lo = &self.locals[*v as usize];
                    let n = e.paths.first().map_or(String::new(), |p| self.locals[p.root as usize].name.clone());
                    let m = if lo.name.starts_with('$') { "a view of it".to_string() } else { format!("the view `{}`", lo.name) };
                    let d = Diag::new("E0304", e.span, format!("`{n}` is {} while {m} is still in use", e.what)).note_at(lo.span, "the view is created here").note("use the view before the change, or create it with `.copy()`");
                    self.ck.err(d);
                    break;
                }
            }
        }
    }

    fn bind(&mut self, l: LocalId, paths: Vec<Path>) {
        if self.quiet { return }
        self.pos += 1;
        self.decl.entry(l).or_insert(self.pos);
        if matches!(self.locals[l as usize].kind, LK::Alias | LK::View | LK::MutRef) || matches!(&*self.locals[l as usize].ty.k(), crate::types::TyK::Closure(_)) { self.srcs.entry(l).or_default().extend(paths) }
    }
    fn bind_pat(&mut self, p: &TPat, paths: &[Path]) { let g = self.pos; self.bind_part(p, paths, g) }
    fn bind_part(&mut self, p: &TPat, paths: &[Path], g: u32) {
        match p { TPat::Bind(l) => { if !self.quiet { self.sib.insert(*l, g); } self.st.v[*l as usize] = St::Live; self.bind(*l, paths.to_vec()) } TPat::Variant(_, v, _) | TPat::Tuple(v, _) => v.iter().for_each(|p| self.bind_part(p, paths, g)), TPat::Lit(e) => self.ex(e), TPat::Range(a, b, _) => { self.ex(a); self.ex(b) } TPat::Wild => {} }
    }
    fn view_paths(&self, e: &TE) -> Vec<Path> { let mut p = self.paths(e); for p in &mut p { p.exact = false } p }
    fn cond(&mut self, c: &TCond) {
        match c { TCond::E(e) => self.ex(e), TCond::Let(p, c, e) => { self.ex(e); if *c == Conv::Mut { self.change(e, e.span, "changed") } let ps = self.view_paths(e); self.bind_pat(p, &ps) } }
    }
    fn looped(&mut self, f: &mut dyn FnMut(&mut Self)) {
        self.pos += 1;
        let start = self.pos;
        let s0 = self.st.clone();
        self.breaks.push(vec![]); self.conts.push(vec![]);
        f(self);
        let mut end = self.st.clone();
        for c in self.conts.pop().unwrap() { end = self.join(end, c) }
        self.pos += 1;
        if !self.quiet { self.loops.push((start, self.pos)) }
        // Second round, only to find values moved in the first one.
        if !end.dead && end.v != s0.v {
            let q = std::mem::replace(&mut self.quiet, true);
            self.st = self.join(s0.clone(), end.clone());
            self.conts.push(vec![]);
            f(self);
            self.conts.pop();
            self.quiet = q;
        }
        let mut out = self.join(s0, end);
        for b in self.breaks.pop().unwrap() { out = self.join(out, b) }
        self.st = out;
    }

    fn ex(&mut self, e: &TE) {
        if !self.quiet { self.pos += 1 }
        let e: &'a TE = unsafe { &*(e as *const TE) }; // the tree outlives the analysis
        match &e.k {
            TK::Local(l) => self.use_(*l, e.span),
            TK::Move(l) => {
                self.use_(*l, e.span);
                let p = vec![Path { root: *l, fields: vec![], exact: true }];
                self.event(p, e.span, "moved");
                if !self.st.dead { self.st.v[*l as usize] = St::Moved(e.span) }
            }
            TK::Call(c, args, _) => {
                if let Callee::Value(v) = c { self.ex(v) }
                let mut ranges = vec![];
                for a in args { let n = self.events.len(); self.ex(&a.e); ranges.push((n, self.events.len())) }
                if !self.quiet { self.pos += 1 }
                let ps: Vec<Vec<Path>> = args.iter().map(|a| if self.ck.is_copy(a.e.ty) && a.conv != Conv::Mut && !a.e.ty.has_ref() && !matches!(a.e.k, TK::Closure(_)) { vec![] } else { self.paths(&a.e) }).collect();
                for (i, a) in args.iter().enumerate() {
                    for (j, b) in args.iter().enumerate() {
                        if i == j || b.conv == Conv::Own && !matches!(b.e.k, TK::Closure(_)) { continue }
                        let hit = a.conv == Conv::Mut && self.clash(&ps[i], &ps[j])
                            || i > j && self.events.get(ranges[i].0..ranges[i].1).is_some_and(|ev| ev.iter().any(|ev| self.clash(&ev.paths, &ps[j])));
                        if hit {
                            let n = ps[j].first().map_or(String::new(), |p| self.locals[p.root as usize].name.clone());
                            self.err(Diag::new("E0306", b.e.span, format!("`{n}` is changed by this call, so it cannot be used in another argument")).note_at(a.e.span, "changed here").note("pass a `.copy()`, or compute the value before the call"));
                        }
                    }
                }
                for a in args { if a.conv == Conv::Mut { self.change(&a.e, a.e.span, "changed") } }
            }
            TK::Bin(_, a, b) if !self.ck.is_copy(a.ty) => {
                self.ex(a); let n = self.events.len(); self.ex(b);
                let p = self.paths(a);
                if self.events.get(n..).is_some_and(|ev| ev.iter().any(|e| e.paths.iter().any(|x| p.iter().any(|y| overlap(x, y))))) { self.err(Diag::new("E0306", b.span, "the left side is changed while it is being compared")) }
            }
            TK::MapAt { base, key, conv, .. } => { self.ex(key); self.ex(base); if *conv == Conv::Mut { self.change(base, e.span, "changed") } }
            TK::Intrin(n, v, _) => { v.iter().for_each(|x| self.ex(x)); if matches!(*n, "take" | "addr_int") { self.change(&v[0], e.span, "changed") } }
            TK::And(a, b) | TK::Or(a, b) | TK::Coalesce(a, b) => { self.ex(a); let s = self.st.clone(); self.ex(b); let t = self.st.clone(); self.st = self.join(s, t) }
            TK::If(c, a, b) => {
                self.cond(c);
                let s = self.st.clone();
                let p0 = self.pos + 1; self.ex(a); self.pos += 1; let p1 = self.pos;
                let t = std::mem::replace(&mut self.st, s);
                if let Some(b) = b { self.ex(b) }
                self.pos += 1;
                if !self.quiet { self.groups.push(vec![(p0, p1), (p1, self.pos)]) }
                let u = self.st.clone(); self.st = self.join(t, u);
            }
            TK::Match(x, c, arms) => {
                self.ex(x);
                if *c == Conv::Mut { self.change(x, x.span, "changed") }
                let ps = self.view_paths(x);
                let s = self.st.clone();
                let mut out = State { v: s.v.clone(), dead: true };
                let mut g = vec![];
                for a in arms {
                    self.st = s.clone();
                    self.pos += 1; let p0 = self.pos;
                    for p in &a.pats { self.bind_pat(p, &ps) }
                    if let Some(g) = &a.guard { self.ex(g) }
                    self.ex(&a.body);
                    self.pos += 1; g.push((p0, self.pos));
                    let t = self.st.clone(); out = self.join(out, t);
                }
                if !self.quiet { self.groups.push(g) }
                self.st = out;
            }
            TK::Block(st, t) => {
                let d0 = self.pos;
                for s in st { self.stmt(s) }
                if let Some(t) = t {
                    self.ex(t);
                    if t.ty.has_ref() && !self.quiet { for p in self.paths(t) { if self.decl.get(&p.root).is_some_and(|d| *d > d0) && !self.st.dead { let n = self.locals[p.root as usize].name.clone(); self.err(Diag::new("E0305", t.span, format!("this view points into `{n}`, which ends with the block"))) } } }
                }
            }
            TK::Return(v) => {
                if let Some(v) = v {
                    self.ex(v);
                    if self.in_closure == 0 && self.ck.insts[self.inst as usize].ret_view && self.ck.borrowed_or_view(v) {
                        let method = self.ck.fns[self.ck.insts[self.inst as usize].f as usize].decl.self_conv.is_some();
                        let mut bad = self.temp(v).then(|| "a temporary value".to_string());
                        for p in self.paths(v) {
                            let l = &self.locals[p.root as usize];
                            if !l.param || matches!(l.kind, LK::Owned | LK::OwnedRef) { bad = Some(format!("`{}`", l.name)) }
                            else if method && l.name != "self" { self.err(Diag::new("E0305", v.span, format!("a method returns views of `self`, but this one points into `{}`", l.name)).note("make it a plain function, or return a copy")) }
                        }
                        if let Some(b) = bad { self.err(Diag::new("E0305", v.span, format!("the returned view points into {b}, which is destroyed when the function returns")).note("return an owned value: drop `view` from the signature and use `.copy()`")) }
                    }
                }
                self.st.dead = true;
            }
            TK::Panic(_) => { children(e, &mut |c| self.ex(c)); self.st.dead = true }
            TK::Break => { let s = self.st.clone(); if let Some(b) = self.breaks.last_mut() { b.push(s) } self.st.dead = true }
            TK::Continue => { let s = self.st.clone(); if let Some(b) = self.conts.last_mut() { b.push(s) } self.st.dead = true }
            TK::Closure(c) => {
                let b = self.ck.closures[*c as usize].body.clone();
                if let Some(b) = b {
                    let s = self.st.clone(); let (br, co) = (std::mem::take(&mut self.breaks), std::mem::take(&mut self.conts));
                    self.in_closure += 1;
                    let b: &TE = unsafe { &*(&*b as *const TE) };
                    self.looped(&mut |o| o.ex(b)); // may be called many times
                    self.in_closure -= 1;
                    self.st = s; self.breaks = br; self.conts = co;
                }
            }
            _ => children(e, &mut |c| self.ex(c)),
        }
    }
    fn stmt(&mut self, s: &'a TS) {
        if !self.quiet { self.pos += 1 }
        match s {
            TS::Expr(e) => self.ex(e),
            TS::Let(l, e) => { self.ex(e); let p = self.paths(e); self.st.v[*l as usize] = St::Live; self.bind(*l, p) }
            TS::LetPat(p, c, e, els) => {
                self.ex(e);
                if *c == Conv::Mut { self.change(e, e.span, "changed") }
                if let Some(x) = els { let s = self.st.clone(); self.ex(x); self.st = s }
                let ps = self.view_paths(e); self.bind_pat(p, &ps)
            }
            TS::Assign(p, v) => {
                self.ex(v);
                if let TK::Local(l) = p.k {
                    let lo = &self.locals[l as usize];
                    if matches!(lo.kind, LK::Alias | LK::View) && !lo.param {
                        let ps = self.paths(v);
                        let d = self.decl.get(&l).copied().unwrap_or(0);
                        if self.temp(v) || ps.iter().any(|p| self.decl.get(&p.root).copied().unwrap_or(0) > d) { let n = lo.name.clone(); self.err(Diag::new("E0304", v.span, format!("`{n}` would outlive the value it points into")).note("declare the value before the view, or hold a `.copy()`")) }
                        if !self.quiet { self.srcs.entry(l).or_default().extend(ps) }
                        return;
                    }
                    self.change(p, p.span, "replaced");
                    if !self.st.dead { self.st.v[l as usize] = St::Live }
                    return;
                }
                self.ex(p); self.change(p, p.span, "changed");
            }
            TS::AssignOp(p, _, v) => { self.ex(v); self.ex(p); self.change(p, p.span, "changed") }
            TS::While(c, b) => {
                let endless = matches!(c, TCond::E(TE { k: TK::Bool(true), .. }));
                let s0 = self.st.clone();
                self.looped(&mut |o| { o.cond(c); o.ex(b) });
                if endless { let _ = s0; /* only breaks leave; joining the entry state is conservative */ if !has_break(b) { self.st.dead = true } }
            }
            TS::ForRange { var, from, to, body, .. } => { self.ex(from); self.ex(to); if let Some(v) = var { self.bind(*v, vec![]) } self.looped(&mut |o| o.ex(body)) }
            TS::ForList { index, conv, pat, list, second, body } => {
                self.ex(list);
                if let Some((_, l)) = second { self.ex(l) }
                let ps = self.view_paths(list);
                if *conv == Conv::Mut { self.change(second.as_ref().map_or(list, |s| &s.1), list.span, "changed") }
                if let Some(i) = index { self.bind(*i, vec![]) }
                let mut all = ps.clone();
                let p2 = second.as_ref().map(|s| self.view_paths(&s.1));
                if let Some(p) = &p2 { all.extend(p.clone()) }
                self.held.push((all, list.span, (*conv == Conv::Mut).then_some(self.pos)));
                self.looped(&mut |o| { o.bind_pat(pat, &ps); if let Some((p, _)) = second { o.bind_pat(p, p2.as_ref().unwrap()) } o.ex(body) });
                self.held.pop();
            }
        }
    }
}
fn has_break(e: &TE) -> bool {
    if matches!(e.k, TK::Break) { return true }
    if let TK::Block(s, _) = &e.k { if s.iter().any(|s| matches!(s, TS::While(..) | TS::ForRange { .. } | TS::ForList { .. })) { let mut r = false; for s in s { match s { TS::While(..) | TS::ForRange { .. } | TS::ForList { .. } => {} TS::Expr(e) | TS::Let(_, e) | TS::LetPat(_, _, e, None) | TS::Assign(_, e) | TS::AssignOp(_, _, e) => r |= has_break(e), TS::LetPat(_, _, e, Some(x)) => r |= has_break(e) || has_break(x) } } if let TK::Block(_, Some(t)) = &e.k { r |= has_break(t) } return r } }
    let mut r = false; children(e, &mut |c| r |= has_break(c)); r
}
/// Variables of the surrounding function that a closure uses.
pub fn captures(ck: &Ck, c: u32, locals: &[Local]) -> Vec<LocalId> {
    let mut v = vec![];
    fn go(ck: &Ck, e: &TE, c: u32, locals: &[Local], v: &mut Vec<LocalId>, inner: &mut Vec<u32>) {
        match &e.k {
            TK::Local(l) | TK::Move(l) => { let k = locals[*l as usize].closure; if k != c + 1 && !inner.contains(&k) && !v.contains(l) { v.push(*l) } }
            TK::Closure(d) => { inner.push(d + 1); if let Some(b) = ck.closures[*d as usize].body.clone() { go(ck, &b, c, locals, v, inner) } }
            _ => children(e, &mut |x| go(ck, x, c, locals, v, inner)),
        }
    }
    if let Some(b) = ck.closures[c as usize].body.clone() { go(ck, &b, c, locals, &mut v, &mut vec![]) }
    v
}
impl Ck { pub fn borrowed_or_view(&self, e: &TE) -> bool { self.borrowed(e) || matches!(&e.k, TK::Variant(..)) || e.is_place() } }
