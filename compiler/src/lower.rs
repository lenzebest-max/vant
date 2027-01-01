//! Lowering from the typed tree to IR. Destruction, moves, boxes and bounds
//! checks become explicit here.
use crate::ir::Module;
use crate::{ast::{BinOp, Conv}, diag::*, ir::*, layout::*, own::captures, program::*, tast::*, types::*};
use std::{collections::{HashMap, HashSet}, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key { Inst(u32), Closure(u32), Drop(Ty), Copy(Ty), Eq(Ty), Less(Ty), Hash(Ty), Show(Ty), Shim(Ty), Start }
#[derive(Clone, Debug)]
struct Ad(E, i32);
#[derive(Clone, Debug)]
enum Sv { Val(E), At(Ad) }
#[derive(Clone, Debug)]
enum Loc { Reg(Reg), Mem(Ad) }
struct DropE { ad: Ad, ty: Ty, flag: Option<Reg> }
#[derive(Default)]
struct Fb {
    regs: Vec<V>, slots: Vec<(u32, u32)>, out: Vec<S>, locs: HashMap<LocalId, Loc>, flags: HashMap<LocalId, Reg>,
    scopes: Vec<Vec<DropE>>, loops: Vec<(u32, u32, usize)>, labels: u32, ret: Option<Ty>, sret: Option<E>, locals: Rc<Vec<Local>>, moved: HashSet<LocalId>, taken: HashSet<LocalId>, closure: u32,
}
#[derive(Clone, Default)]
pub struct Opts { pub checks: bool, pub tests: bool, pub wasm: bool, pub memprof: bool, pub separate: bool }

pub struct Lw<'c> { pub ck: &'c mut Ck, pub m: Module, pub opts: Opts, map: HashMap<Key, u32>, queue: Vec<(Key, u32)>, strs: HashMap<Rc<str>, u32>, hdrs: HashMap<Rc<str>, u32>, statics: HashMap<u32, u32>, exts: HashMap<u32, u32>, b: Fb, pub names: Vec<Key> }

fn b(e: E) -> Box<E> { Box::new(e) }
fn int(n: i64) -> E { E::I(V::I64, n) }
fn cmp(c: Cmp, v: V, x: E, y: E) -> E { E::Cmp(c, v, b(x), b(y)) }
fn escapes(e: &TE) -> bool { if matches!(e.k, TK::Try(_) | TK::Return(_) | TK::Break | TK::Continue) { return true } if matches!(e.k, TK::Closure(_)) { return false } let mut r = false; children(e, &mut |c| r |= escapes(c)); r }

pub fn lower(ck: &mut Ck, main: Option<u32>, tests: Vec<u32>, exports: Vec<u32>, opts: Opts) -> Module {
    crate::layout::reset(if opts.wasm { 4 } else { 8 });
    let mut lw = Lw { ck, m: Module::default(), opts, map: HashMap::new(), queue: vec![], strs: HashMap::new(), hdrs: HashMap::new(), statics: HashMap::new(), exts: HashMap::new(), b: Fb::default(), names: vec![] };
    let start = lw.func(Key::Start);
    lw.queue.clear();
    lw.start(start, main, &tests);
    for f in exports { let i = lw.ck.inst(f, Subst::default(), vec![]); let id = lw.func(Key::Inst(i)); let n = lw.ck.fns[f as usize].decl.name.clone(); lw.m.funcs[id as usize].export = true; lw.m.funcs[id as usize].name = n; }
    if lw.opts.wasm { for n in ["rt_alloc", "rt_free"] { let id = lw.rt(n); lw.m.funcs[id as usize].export = true; } }
    while let Some((k, id)) = lw.queue.pop() { lw.gen(k, id) }
    lw.m.entry = start;
    lw.m
}

impl<'c> Lw<'c> {
    // ---- program-level tables ----
    fn func(&mut self, k: Key) -> u32 {
        if let Some(&f) = self.map.get(&k) { return f }
        let id = self.m.funcs.len() as u32;
        let (name, mut f) = match k {
            Key::Inst(i) => {
                let it = &self.ck.insts[i as usize];
                let fi = &self.ck.fns[it.f as usize];
                let d = &fi.decl;
                let mut n = match fi.self_ty { Some(t) => format!("{}.{}", self.ck.ty_s(t.subst(&it.subst)), d.name), None => d.name.clone() };
                if fi.self_ty.is_none() { let m = &self.ck.mods[fi.module as usize]; if !m.is_std { n = format!("{}.{n}", m.name) } }
                if !it.fnargs.is_empty() || fi.self_ty.is_none() && !it.subst.0.is_empty() { n = format!("{n}#{i}") }
                let rt = self.ck.mods[fi.module as usize].is_std && fi.self_ty.is_none();
                let doc_inline = d.doc.contains("@inline");
                (n, Func { cold: rt && d.name.starts_with("rt_panic"), noret: rt && d.name.starts_with("rt_panic"), alloc: rt && d.name == "rt_alloc", noinline: self.opts.separate && !self.ck.mods[fi.module as usize].is_std || rt && matches!(d.name.as_str(), "rt_alloc" | "rt_free" | "rt_realloc") || d.doc.contains("@noinline"), inline: doc_inline, ..Default::default() })
            }
            Key::Closure(c) => (format!("closure#{c}"), Func::default()),
            Key::Start => ("_start".into(), Func { export: true, ..Default::default() }),
            Key::Drop(t) => (format!("drop {}", self.ck.ty_s(t)), Func::default()), Key::Copy(t) => (format!("copy {}", self.ck.ty_s(t)), Func::default()),
            Key::Eq(t) => (format!("eq {}", self.ck.ty_s(t)), Func::default()), Key::Less(t) => (format!("less {}", self.ck.ty_s(t)), Func::default()),
            Key::Hash(t) => (format!("hash {}", self.ck.ty_s(t)), Func::default()), Key::Show(t) => (format!("show {}", self.ck.ty_s(t)), Func::default()),
            Key::Shim(t) => (format!("shim#{}", t.0), Func::default()),
        };
        f.name = name;
        f.origin = id;
        self.m.funcs.push(f);
        self.names.push(k);
        self.map.insert(k, id);
        self.queue.push((k, id));
        id
    }
    fn rt(&mut self, n: &str) -> u32 { self.rt_with(n, Subst::default()) }
    fn rt_with(&mut self, n: &str, s: Subst) -> u32 { let Some(Def::Fn(f)) = self.ck.prelude.get(n).copied() else { panic!("runtime function {n} is missing") }; let i = self.ck.inst(f, s, vec![]); self.func(Key::Inst(i)) }
    fn method(&mut self, t: Ty, n: &str) -> Option<u32> { let (f, s) = self.ck.find_method(t, n)?; let i = self.ck.inst(f, s, vec![]); Some(self.func(Key::Inst(i))) }
    fn data(&mut self, d: Data) -> u32 { self.m.data.push(d); self.m.data.len() as u32 - 1 }
    fn bytes(&mut self, s: &Rc<str>) -> u32 { if let Some(&d) = self.strs.get(s) { return d } let d = self.data(Data { bytes: s.as_bytes().to_vec(), align: 1, ..Default::default() }); self.strs.insert(s.clone(), d); d }
    /// A complete, static `str` value.
    fn hdr(&mut self, s: &Rc<str>) -> u32 {
        if let Some(&d) = self.hdrs.get(s) { return d }
        let t = self.ck.str_(); let l = self.ck.layout(t);
        let mut d = Data { bytes: vec![0; l.size as usize], align: l.align, ..Default::default() };
        self.put_str(&mut d, 0, s, &l);
        let d = self.data(d); self.hdrs.insert(s.clone(), d); d
    }
    fn put_str(&mut self, d: &mut Data, at: u32, s: &Rc<str>, l: &Layout) { if !s.is_empty() { let p = self.bytes(s); d.relocs.push((at + l.offs[0][0], p)); } let o = (at + l.offs[0][1]) as usize; d.bytes[o..o + 8].copy_from_slice(&(s.len() as i64).to_le_bytes()) }
    fn static_(&mut self, c: u32) -> u32 {
        if let Some(&d) = self.statics.get(&c) { return d }
        let te = match self.ck.consts[c as usize].te.clone() { Some(t) => t, None => { let s = self.ck.consts[c as usize].decl.span; self.ck.cx.unsafe_ = 1; self.ck.const_(c, s); self.ck.consts[c as usize].te.clone().unwrap() } };
        let l = self.ck.layout(te.ty);
        let mut d = Data { bytes: vec![0; l.size as usize], align: l.align.max(1), writable: self.ck.consts[c as usize].decl.is_static, ..Default::default() };
        if !self.put(&mut d, 0, &te) { self.ck.err(Diag::new("E0211", te.span, "this value cannot be computed at compile time").note("constants are built from literals, operators on numbers, other constants, lists, structs and variants")) }
        if d.bytes.iter().all(|b| *b == 0) && d.relocs.is_empty() && d.writable { d.zero = d.bytes.len() as u32; d.bytes.clear() }
        let d = self.data(d); self.statics.insert(c, d); d
    }
    /// Write a constant expression into static data.
    fn put(&mut self, d: &mut Data, at: u32, e: &TE) -> bool {
        let l = self.ck.layout(e.ty);
        match &e.k {
            TK::Str(s) => { self.put_str(d, at, s, &l); true }
            TK::Const(c) => { let t = match self.ck.consts[*c as usize].te.clone() { Some(t) => t, None => return false }; self.put(d, at, &t) }
            TK::Struct(v) => v.iter().enumerate().all(|(i, x)| !l.boxed[0][i] && self.put(d, at + l.offs[0][i], x)),
            TK::Variant(i, v) => {
                if l.tag == Tag::Niche { return *i == 0 }
                if l.s.is_some() || l.tag == Tag::Byte { d.bytes[at as usize] = *i as u8 }
                v.iter().enumerate().all(|(j, x)| !l.boxed[*i as usize][j] && self.put(d, at + l.offs[*i as usize][j], x))
            }
            TK::List(v) => {
                if let TyK::Array(t, _) = &*e.ty.k() { let s = self.ck.layout(*t).size; return v.iter().enumerate().all(|(i, x)| self.put(d, at + i as u32 * s, x)) }
                let el = self.ck.as_list(e.ty).unwrap(); let el = self.ck.layout(el);
                let mut n = Data { bytes: vec![0; el.size as usize * v.len()], align: el.align.max(8), ..Default::default() };
                if !v.iter().enumerate().all(|(i, x)| self.put(&mut n, i as u32 * el.size, x)) { return false }
                if !v.is_empty() { let n = self.data(n); d.relocs.push((at + l.offs[0][0], n)); }
                let o = (at + l.offs[0][1]) as usize; d.bytes[o..o + 8].copy_from_slice(&(v.len() as i64).to_le_bytes());
                true
            }
            TK::Repeat(x, n) => { let (Some(c), TyK::Array(t, _)) = (self.num(n), &*e.ty.k()) else { return false }; let s = self.ck.layout(*t).size; (0..c.0 as u32).all(|i| self.put(d, at + i * s, x)) }
            TK::Unit | TK::Null => true,
            _ => {
                let Some((i, f)) = self.num(e) else { return false };
                let b = match l.s { Some(V::F64) => f.to_le_bytes(), Some(V::F32) => { let mut b = [0; 8]; b[..4].copy_from_slice(&(f as f32).to_le_bytes()); b } _ => i.to_le_bytes() };
                d.bytes[at as usize..(at + l.size) as usize].copy_from_slice(&b[..l.size as usize]);
                true
            }
        }
    }
    /// Compile-time arithmetic.
    fn num(&self, e: &TE) -> Option<(i64, f64)> {
        let wrap = |v: i64| match e.ty.int() { Some((b, true)) => v << (64 - b) >> (64 - b), Some((b, false)) => ((v as u64) << (64 - b) >> (64 - b)) as i64, None => v };
        Some(match &e.k {
            TK::Int(n) => (*n, 0.0), TK::Float(f) => (0, *f), TK::Bool(b) => (*b as i64, 0.0),
            TK::Const(c) => self.num(self.ck.consts[*c as usize].te.as_ref()?)?,
            TK::Neg(x) => { let (i, f) = self.num(x)?; (wrap(i.wrapping_neg()), -f) }
            TK::BitNot(x) => (wrap(!self.num(x)?.0), 0.0), TK::Not(x) => (1 - self.num(x)?.0, 0.0),
            TK::Cast(x) => { let (i, f) = self.num(x)?; if e.ty.is_float() { (0, if x.ty.is_float() { f } else if x.ty == U64 { i as u64 as f64 } else { i as f64 }) } else if x.ty.is_float() { (wrap(f as i64), 0.0) } else { (wrap(i), 0.0) } }
            TK::Bin(op, x, y) => {
                let ((a, x1), (b, y1)) = (self.num(x)?, self.num(y)?);
                if x.ty.is_float() { return Some((0, match op { BinOp::Add => x1 + y1, BinOp::Sub => x1 - y1, BinOp::Mul => x1 * y1, BinOp::Div => x1 / y1, _ => return None })) }
                let u = !x.ty.is_signed();
                (wrap(match op { BinOp::Add | BinOp::WAdd => a.wrapping_add(b), BinOp::Sub | BinOp::WSub => a.wrapping_sub(b), BinOp::Mul | BinOp::WMul => a.wrapping_mul(b), BinOp::Div => if b == 0 { return None } else if u { (a as u64 / b as u64) as i64 } else { a.wrapping_div(b) }, BinOp::Rem => if b == 0 { return None } else if u { (a as u64 % b as u64) as i64 } else { a.wrapping_rem(b) },
                    BinOp::And => a & b, BinOp::Or => a | b, BinOp::Xor => a ^ b, BinOp::Shl => a << (b & 63), BinOp::Shr => if u { (a as u64 >> (b & 63)) as i64 } else { a >> (b & 63) }, _ => return None }), 0.0)
            }
            _ => return None,
        })
    }

    // ---- builder helpers ----
    fn reg(&mut self, v: V) -> Reg { self.b.regs.push(v); self.b.regs.len() as u32 - 1 }
    fn slot(&mut self, t: Ty) -> Ad { let l = self.ck.layout(t); self.b.slots.push((l.size.max(1), l.align)); Ad(E::Slot(self.b.slots.len() as u32 - 1), 0) }
    fn s(&mut self, s: S) { self.b.out.push(s) }
    fn tmp(&mut self, v: V, e: E) -> E { if matches!(e, E::I(..) | E::F(..) | E::Data(_) | E::Fn(_) | E::Slot(_)) { return e } let r = self.reg(v); self.s(S::Set(r, e)); E::R(r) }
    fn label(&mut self) -> u32 { self.b.labels += 1; self.b.labels }
    fn sub(&mut self, f: impl FnOnce(&mut Self)) -> Vec<S> { let o = std::mem::take(&mut self.b.out); f(self); std::mem::replace(&mut self.b.out, o) }
    fn load(&mut self, v: V, a: &Ad, tag: u8) -> E { let e = E::Load(v, b(a.0.clone()), a.1, tag); self.tmp(v, e) }
    fn store(&mut self, v: V, a: &Ad, e: E, tag: u8) { self.s(S::Store(v, a.0.clone(), a.1, e, tag)) }
    fn ptr(&self, a: &Ad) -> E { if a.1 == 0 { a.0.clone() } else { E::Gep(b(a.0.clone()), b(int(0)), 1, a.1) } }
    fn at(&self, a: &Ad, off: u32) -> Ad { Ad(a.0.clone(), a.1 + off as i32) }
    fn mv(&mut self, dst: &Ad, src: &Ad, t: Ty) {
        let l = self.ck.layout(t);
        if let Some(v) = l.s { let x = self.load(v, src, 0); return self.store(v, dst, x, 0) }
        if l.size > 0 { let (d, s) = (self.ptr(dst), self.ptr(src)); self.s(S::Copy(d, s, int(l.size as i64))) }
    }
    fn call(&mut self, f: u32, a: Vec<E>, r: Option<V>) -> E { let e = E::Call(Target::Fn(f), a); match r { Some(v) => { let r = self.reg(v); self.s(S::Set(r, e)); E::R(r) } None => { self.s(S::Do(e)); int(0) } } }
    fn by_value(&self, t: Ty) -> bool { self.ck.is_copy(t) && self.ck.layout(t).s.is_some() }
    fn zst(&self, t: Ty) -> bool { self.ck.layout(t).size == 0 }

    // ---- scopes and destruction ----
    fn push(&mut self) { self.b.scopes.push(vec![]) }
    fn emit_drops(&mut self, from: usize) {
        for i in (from..self.b.scopes.len()).rev() {
            for j in (0..self.b.scopes[i].len()).rev() {
                let (ad, ty, flag) = { let d = &self.b.scopes[i][j]; (d.ad.clone(), d.ty, d.flag) };
                match flag { Some(r) => { let b = self.sub(|s| s.drop_at(&ad, ty)); self.s(S::If(E::R(r), b, vec![])) } None => self.drop_at(&ad, ty) }
            }
        }
    }
    fn pop(&mut self) { let n = self.b.scopes.len() - 1; if !matches!(self.b.out.last(), Some(S::Ret(_) | S::Br(_) | S::Trap)) { self.emit_drops(n) } self.b.scopes.pop(); }
    fn drop_at(&mut self, a: &Ad, t: Ty) { if self.ck.is_copy(t) { return } let f = self.func(Key::Drop(t)); let p = self.ptr(a); self.call(f, vec![p], None); }
    fn register(&mut self, a: Ad, t: Ty, flag: Option<Reg>) { if !self.ck.is_copy(t) { self.b.scopes.last_mut().unwrap().push(DropE { ad: a, ty: t, flag }) } }
    /// Create storage for a local and return where it lives.
    fn declare(&mut self, l: LocalId) -> Loc {
        let lo = self.b.locals[l as usize].clone();
        let ly = self.ck.layout(lo.ty);
        let loc = match lo.kind {
            LK::Alias | LK::MutRef => Loc::Reg(self.reg(V::Ptr)),
            _ if ly.s.is_some() && self.ck.is_copy(lo.ty) && !self.b.taken.contains(&l) => Loc::Reg(self.reg(ly.s.unwrap())),
            _ => Loc::Mem(self.slot(lo.ty)),
        };
        self.b.locs.insert(l, loc.clone());
        loc
    }
    /// An owned local now holds a value: schedule its destruction.
    fn init(&mut self, l: LocalId) {
        let lo = &self.b.locals[l as usize];
        if !matches!(lo.kind, LK::Owned | LK::OwnedRef) || self.ck.is_copy(lo.ty) { return }
        let t = lo.ty;
        let flag = if self.b.moved.contains(&l) { let r = self.reg(V::I8); self.b.flags.insert(l, r); self.s(S::Set(r, E::I(V::I8, 1))); Some(r) } else { None };
        let a = self.local_ad(l);
        self.register(a, t, flag);
    }
    fn local_ad(&self, l: LocalId) -> Ad {
        match &self.b.locs.get(&l) { Some(Loc::Mem(a)) => a.clone(), Some(Loc::Reg(r)) => Ad(E::R(*r), 0), None => panic!("no storage for `{}`", self.b.locals[l as usize].name) }
    }
    fn is_ref(&self, l: LocalId) -> bool { matches!(self.b.locals[l as usize].kind, LK::Alias | LK::MutRef) }
    fn loc(&mut self, sp: Span) -> Rc<str> { let (l, c) = self.ck.src.pos(sp.file, sp.start); let p = self.ck.src.files[sp.file as usize].path.replace('\\', "/"); format!("{p}:{l}:{c}").into() }
    fn trap(&mut self, f: &str, sp: Span, args: Vec<E>) -> Vec<S> {
        let l = self.loc(sp); let h = self.hdr(&l); let f = self.rt(f);
        let mut a = vec![E::Data(h)]; a.extend(args);
        vec![S::Do(E::Call(Target::Fn(f), a)), S::Trap]
    }
    fn in_rt(&self) -> bool { false }

    // ---- places ----
    fn hdr_tag(&self, t: Ty) -> u8 { if self.ck.is_header(t) { 1 } else { 0 } }
    fn tag(&self, e: &TE) -> u8 {
        match &e.k { TK::Field(x, _) => if self.ck.is_header(x.ty) { 1 } else if self.tag(x) == 2 { 2 } else { 0 }, TK::Index(..) => 2, TK::PtrAt(..) => 2, _ => 0 }
    }
    /// Address of a place, or of a temporary that lives until the scope ends.
    fn addr(&mut self, e: &TE) -> Ad {
        match &e.k {
            TK::Local(l) => {
                if let (Some(Loc::Reg(r)), false) = (self.b.locs.get(l), self.is_ref(*l)) { let (r, a) = (*r, self.slot(e.ty)); let v = self.b.regs[r as usize]; self.store(v, &a, E::R(r), 0); return a }
                self.local_ad(*l)
            }
            TK::Static(c) | TK::Const(c) => { let d = self.static_(*c); Ad(E::Data(d), 0) }
            TK::Str(s) => Ad(E::Data(self.hdr(s)), 0),
            TK::Deref(x) => { let p = self.val(x); Ad(p, 0) }
            TK::Intrin("addr", v, _) if false => self.addr(&v[0]),
            TK::PtrAt(p, i) => { let p = self.val(p); let i = self.val(i); let l = self.ck.layout(e.ty); self.gep(p, i, l.size) }
            TK::Field(x, i) => {
                let a = self.addr(x);
                let l = self.ck.layout(x.ty);
                let f = self.at(&a, l.offs[0][*i as usize]);
                if l.boxed[0][*i as usize] { let p = self.load(V::Ptr, &f, 0); Ad(p, 0) } else { f }
            }
            TK::Index(x, i) => {
                let i0 = self.val(i);
                let i = self.tmp(V::I64, i0);
                let (p, n) = self.span_of(x);
                let known = if let (E::I(_, a), E::I(_, b)) = (&i, &n) { *a >= 0 && a < b } else { false };
                if !known { let t = self.trap("rt_panic_index", e.span, vec![i.clone(), n.clone()]); self.s(S::If(cmp(Cmp::UGe, V::I64, i.clone(), n), t, vec![])); }
                let sz = self.ck.layout(e.ty).size;
                self.gep(p, i, sz)
            }
            TK::MapAt { base, key, read, slot, conv } => {
                let f = self.func(Key::Inst(if *conv == Conv::Mut { *slot } else { *read }));
                let k = if self.by_value(key.ty) { self.val(key) } else if *conv == Conv::Mut && !self.ck.is_copy(key.ty) {
                    // The map keeps the key only when it is new, so it copies it itself.
                    let a = self.addr(key); self.ptr(&a)
                } else { let a = self.addr(key); self.ptr(&a) };
                let m = self.addr(base); let m = self.ptr(&m);
                let mut a = vec![m, k];
                if *conv != Conv::Mut { let l = self.loc(e.span); let h = self.hdr(&l); a.push(E::Data(h)) }
                Ad(self.call(f, a, Some(V::Ptr)), 0)
            }
            TK::Unwrap(x) | TK::Coalesce(x, _) | TK::Try(x) => {
                let sv = self.scrut(x);
                let r = self.reg(V::Ptr);
                self.payload_or(e, x, sv, &mut |s, sv| { let a = s.sv_ad(sv, e.ty); let p = s.ptr(&a); s.s(S::Set(r, p)) }, &mut |s, d| { let a = s.addr(d); let p = s.ptr(&a); s.s(S::Set(r, p)) });
                Ad(E::R(r), 0)
            }
            _ => {
                let a = self.slot(e.ty);
                self.into(e, &a);
                if !self.ck.borrowed(e) { self.register(a.clone(), e.ty, None) }
                a
            }
        }
    }
    fn gep(&mut self, p: E, i: E, size: u32) -> Ad { if let E::I(_, n) = i { if let Ok(o) = i32::try_from(n * size as i64) { return Ad(p, o) } } let g = self.tmp(V::Ptr, E::Gep(b(p), b(i), size, 0)); Ad(g, 0) }
    /// Data pointer and length of something indexable.
    fn span_of(&mut self, x: &TE) -> (E, E) {
        if let TyK::Array(_, n) = &*x.ty.k() { let a = self.addr(x); return (self.ptr(&a), int(*n as i64)) }
        let a = self.addr(x);
        let l = self.ck.layout(x.ty);
        (self.load(V::Ptr, &self.at(&a, l.offs[0][0]), 1), self.load(V::I64, &self.at(&a, l.offs[0][1]), 1))
    }
    fn sv_ad(&mut self, sv: Sv, t: Ty) -> Ad { match sv { Sv::At(a) => a, Sv::Val(v) => { let a = self.slot(t); if let Some(k) = self.ck.layout(t).s { self.store(k, &a, v, 0) } a } } }
    fn sv_val(&mut self, sv: &Sv, t: Ty) -> E { match sv { Sv::Val(v) => v.clone(), Sv::At(a) => match self.ck.layout(t).s { Some(v) => self.load(v, a, 0), None => int(0) } } }
    /// Evaluate something that will be taken apart. Owned rvalues are not registered for destruction.
    fn scrut(&mut self, x: &TE) -> Sv { self.scrut_c(x, Conv::Borrow) }
    fn scrut_c(&mut self, x: &TE, c: Conv) -> Sv {
        if c == Conv::Mut { return Sv::At(self.addr(x)) }
        if self.by_value(x.ty) { let v = self.ck.layout(x.ty).s.unwrap(); let e = self.val(x); return Sv::Val(self.tmp(v, e)) }
        match &x.k {
            TK::Move(l) => { let a = self.local_ad(*l); self.clear(*l); Sv::At(a) }
            _ if x.is_place() || matches!(x.k, TK::Const(_) | TK::Str(_)) || self.ck.borrowed(x) => Sv::At(self.addr(x)),
            _ => { let a = self.slot(x.ty); self.into(x, &a); Sv::At(a) }
        }
    }
    fn clear(&mut self, l: LocalId) { if let Some(&r) = self.b.flags.get(&l) { self.s(S::Set(r, E::I(V::I8, 0))) } }
    fn is_variant(&mut self, sv: &Sv, t: Ty, i: u32) -> E {
        let l = self.ck.layout(t);
        match l.tag {
            Tag::Niche => { let p = self.sv_val(sv, t); cmp(if i == 0 { Cmp::Eq } else { Cmp::Ne }, V::Ptr, p, E::I(V::Ptr, 0)) }
            Tag::None if l.s.is_none() => E::I(V::I8, 1),
            _ => { let v = l.s.unwrap_or(V::I8); let x = match sv { Sv::Val(v) => v.clone(), Sv::At(a) => self.load(v, a, 0) }; cmp(Cmp::Eq, v, x, E::I(v, i as i64)) }
        }
    }
    fn payload(&mut self, sv: &Sv, t: Ty, i: u32, j: usize) -> Sv {
        let l = self.ck.layout(t);
        if l.tag == Tag::Niche { let p = self.sv_val(sv, t); return if l.boxed[1][0] { Sv::At(Ad(p, 0)) } else { Sv::Val(p) } }
        let Sv::At(a) = sv else { return Sv::Val(int(0)) };
        let f = self.at(a, l.offs[i as usize][j]);
        if l.boxed[i as usize][j] { let p = self.load(V::Ptr, &f, 0); Sv::At(Ad(p, 0)) } else { Sv::At(f) }
    }
    /// Shared shape of `x!`, `x ?? d` and `x?`: run `ok` with the payload, or handle its absence.
    fn payload_or(&mut self, e: &TE, x: &TE, sv: Sv, ok: &mut dyn FnMut(&mut Self, Sv), or: &mut dyn FnMut(&mut Self, &TE)) {
        let opt = self.ck.as_opt(x.ty).is_some();
        let good = opt as u32;
        let c = self.is_variant(&sv, x.ty, good);
        let owned = !(x.is_place() || self.ck.borrowed(x) || self.ck.is_copy(x.ty));
        let sv2 = sv.clone();
        let yes = self.sub(|s| { let p = s.payload(&sv2, x.ty, good, 0); ok(s, p.clone()); if owned { s.free_box(&sv2, x.ty, good) } });
        let no = self.sub(|s| match &e.k {
            TK::Coalesce(_, d) => { if owned { let a = s.sv_ad(sv, x.ty); s.drop_at(&a, x.ty) } if d.ty == NEVER { s.val(d); } else { or(s, d) } }
            TK::Unwrap(_) => {
                if opt { let t = s.trap("rt_panic_none", e.span, vec![]); s.b.out.extend(t) }
                else { let p = s.payload(&sv, x.ty, 1, 0); let et = s.ck.error(); let a = s.sv_ad(p, et); let p = s.ptr(&a); let t = s.trap("rt_panic_err", e.span, vec![p]); s.b.out.extend(t) }
            }
            _ => { // `?`
                let rt = s.b.ret.unwrap();
                let a = s.ret_slot(rt);
                if opt && s.ck.as_opt(rt).is_some() { s.set_variant(&a, rt, 0, &mut |_, _, _| {}) }
                else {
                    let et = s.ck.error();
                    if opt { let f = s.rt("rt_none_error"); let l = s.loc(e.span); let h = s.hdr(&l); s.set_variant(&a, rt, 1, &mut |s, _, d| { let p = s.ptr(d); s.call(f, vec![p, E::Data(h)], None); }) }
                    else { let p = s.payload(&sv, x.ty, 1, 0); let p = s.sv_ad(p, et); let owned = owned; s.set_variant(&a, rt, 1, &mut |s, _, d| if owned { s.mv(d, &p, et) } else { let f = s.func(Key::Copy(et)); let (x, y) = (s.ptr(d), s.ptr(&p)); s.call(f, vec![x, y], None); }) }
                }
                s.finish_ret(rt, &a);
            }
        });
        self.s(S::If(c, yes, no));
    }
    fn free_box(&mut self, sv: &Sv, t: Ty, i: u32) {
        let l = self.ck.layout(t);
        for (j, bx) in l.boxed[i as usize].iter().enumerate() { if *bx { let f = self.ck.fields(t, i as usize)[j]; if let Sv::At(a) = self.payload(sv, t, i, j) { self.free(a.0, f) } } }
    }
    fn free(&mut self, p: E, t: Ty) { let n = self.ck.layout(t).size.max(1); let f = self.rt("rt_free"); self.call(f, vec![p, int(n as i64)], None); }
    fn alloc(&mut self, t: Ty) -> E { let n = self.ck.layout(t).size.max(1); let f = self.rt("rt_alloc"); self.call(f, vec![int(n as i64)], Some(V::Ptr)) }
    fn ret_slot(&mut self, t: Ty) -> Ad { match &self.b.sret { Some(p) => Ad(p.clone(), 0), None => self.slot(t) } }
    fn finish_ret(&mut self, t: Ty, a: &Ad) { let l = self.ck.layout(t); let v = l.s.map(|v| self.load(v, a, 0)); self.emit_drops(0); self.s(S::Ret(v)) }
    fn set_variant(&mut self, dst: &Ad, t: Ty, i: u32, fill: &mut dyn FnMut(&mut Self, usize, &Ad)) {
        let l = self.ck.layout(t);
        let fs = self.ck.fields(t, i as usize);
        if l.tag == Tag::Niche {
            if i == 0 { return self.store(V::Ptr, dst, E::I(V::Ptr, 0), 0) }
            if l.boxed[1][0] { let p = self.alloc(fs[0]); fill(self, 0, &Ad(p.clone(), 0)); self.store(V::Ptr, dst, p, 0) } else { fill(self, 0, dst) }
            return;
        }
        for j in 0..fs.len() { let f = self.at(dst, l.offs[i as usize][j]); if l.boxed[i as usize][j] { let p = self.alloc(fs[j]); fill(self, j, &Ad(p.clone(), 0)); self.store(V::Ptr, &f, p, 0) } else { fill(self, j, &f) } }
        if let Some(v) = l.s { self.store(v, dst, E::I(v, i as i64), 0) } else if l.tag == Tag::Byte { self.store(V::I8, dst, E::I(V::I8, i as i64), 0) }
    }

    // ---- values ----
    /// Evaluate for side effects only.
    fn exec(&mut self, e: &TE) {
        let l = self.ck.layout(e.ty);
        if l.s.is_some() && self.ck.is_copy(e.ty) || l.size == 0 { let v = self.val(e); if matches!(v, E::Call(..)) { self.s(S::Do(v)) } return }
        if e.is_place() || self.ck.borrowed(e) { self.addr(e); return }
        let a = self.slot(e.ty); self.into(e, &a); self.drop_at(&a, e.ty);
    }
    /// Store an owned value into uninitialized memory.
    fn into(&mut self, e: &TE, dst: &Ad) {
        let l = self.ck.layout(e.ty);
        if e.ty == NEVER || l.size == 0 { self.val(e); return }
        if let (Some(v), true) = (l.s, self.ck.is_copy(e.ty)) { let x = self.val(e); let t = 0; return self.store(v, dst, x, t) }
        match &e.k {
            TK::Move(l) => { let a = self.local_ad(*l); self.mv(dst, &a, e.ty); self.clear(*l) }
            TK::Str(s) => { let h = self.hdr(s); self.mv(dst, &Ad(E::Data(h), 0), e.ty) }
            TK::Struct(v) => {
                let fs = self.ck.fields(e.ty, 0);
                let g: Vec<bool> = (0..v.len()).map(|i| v[i + 1..].iter().any(escapes)).collect();
                let mut flags = vec![];
                for (i, x) in v.iter().enumerate() {
                    let f = self.at(dst, l.offs[0][i]);
                    let f = if l.boxed[0][i] { let p = self.alloc(fs[i]); self.store(V::Ptr, &f, p.clone(), 0); Ad(p, 0) } else { f };
                    self.into(x, &f);
                    if g[i] && !self.ck.is_copy(x.ty) { flags.push(self.guard(&f, x.ty)) }
                }
                for r in flags { self.s(S::Set(r, E::I(V::I8, 0))) }
            }
            TK::Variant(i, v) => {
                let g: Vec<bool> = (0..v.len()).map(|i| v[i + 1..].iter().any(escapes)).collect();
                let mut flags = vec![];
                self.set_variant(dst, e.ty, *i, &mut |s, j, a| { s.into(&v[j], a); if g[j] && !s.ck.is_copy(v[j].ty) { let r = s.guard(a, v[j].ty); flags.push(r) } });
                for r in flags { self.s(S::Set(r, E::I(V::I8, 0))) }
            }
            TK::List(v) => {
                if let TyK::Array(t, _) = &*e.ty.k() { let z = self.ck.layout(*t).size; for (i, x) in v.iter().enumerate() { let a = self.at(dst, i as u32 * z); self.into(x, &a) } return }
                let el = self.ck.as_list(e.ty).unwrap(); let z = self.ck.layout(el).size;
                let n = v.len() as i64;
                if n == 0 { let p = self.ptr(dst); return self.s(S::Zero(p, int(l.size as i64))) }
                let f = self.rt("rt_alloc"); let p = self.call(f, vec![int((n * z as i64).max(1))], Some(V::Ptr));
                let esc = v.iter().any(escapes);
                let (a, b2, c) = (self.at(dst, l.offs[0][0]), self.at(dst, l.offs[0][1]), self.at(dst, l.offs[0][2]));
                self.store(V::Ptr, &a, p.clone(), 1); self.store(V::I64, &c, int(n), 1); self.store(V::I64, &b2, int(if esc { 0 } else { n }), 1);
                let g = esc.then(|| self.guard(dst, e.ty));
                for (i, x) in v.iter().enumerate() { self.into(x, &Ad(p.clone(), i as i32 * z as i32)); if esc { self.store(V::I64, &b2, int(i as i64 + 1), 1) } }
                if let Some(g) = g { self.s(S::Set(g, E::I(V::I8, 0))) }
            }
            TK::Repeat(x, n) => {
                let (el, count, p) = if let TyK::Array(t, n) = &*e.ty.k() { (*t, int(*n as i64), self.ptr(dst)) } else {
                    let el = self.ck.as_list(e.ty).unwrap(); let z = self.ck.layout(el).size;
                    let n = self.val(n); let n = self.tmp(V::I64, n);
                    let t = self.trap("rt_panic_size", e.span, vec![n.clone()]); self.s(S::If(cmp(Cmp::SLt, V::I64, n.clone(), int(0)), t, vec![]));
                    let zero = matches!(x.k, TK::Int(0) | TK::Bool(false)) || matches!(x.k, TK::Float(f) if f.to_bits() == 0);
                    let f = self.rt(if zero { "rt_alloc_zero" } else { "rt_alloc_list" });
                    let p = self.call(f, vec![n.clone(), int(z as i64)], Some(V::Ptr));
                    let (a, b2, c) = (self.at(dst, l.offs[0][0]), self.at(dst, l.offs[0][1]), self.at(dst, l.offs[0][2]));
                    self.store(V::Ptr, &a, p.clone(), 1); self.store(V::I64, &b2, n.clone(), 1); self.store(V::I64, &c, n.clone(), 1);
                    if zero { return }
                    (el, n, p)
                };
                let z = self.ck.layout(el).size;
                let v = self.slot(el); self.into(x, &v);
                let val = self.ck.layout(el).s.filter(|_| self.ck.is_copy(el)).map(|k| (k, self.load(k, &v, 0)));
                let i = self.reg(V::I64); self.s(S::Set(i, int(0)));
                let (bl, lp) = (self.label(), self.label());
                let body = self.sub(|s| {
                    s.s(S::If(cmp(Cmp::SGe, V::I64, E::R(i), count), vec![S::Br(bl)], vec![]));
                    let a = s.gep(p, E::R(i), z);
                    if let Some((k, v)) = val { s.store(k, &a, v, 2) } else if s.ck.is_copy(el) { s.mv(&a, &v, el) } else { let f = s.func(Key::Copy(el)); let (x, y) = (s.ptr(&a), s.ptr(&v)); s.call(f, vec![x, y], None); }
                    s.s(S::Set(i, E::Bin(Op::Add, V::I64, b(E::R(i)), b(int(1))))); s.s(S::Br(lp));
                });
                self.s(S::Block(bl, vec![S::Loop(lp, body)]));
                self.drop_at(&v, el);
            }
            TK::Slice(x, f, t, inc) => {
                let el = self.ck.as_list(x.ty).unwrap_or(U8); let z = self.ck.layout(el).size;
                let f = match f { Some(f) => { let f = self.val(f); self.tmp(V::I64, f) } None => int(0) };
                let t = match t { Some(t) => { let t = self.val(t); let t = if *inc { E::Bin(Op::Add, V::I64, b(t), b(int(1))) } else { t }; Some(self.tmp(V::I64, t)) } None => None };
                let (p, n) = self.span_of(x);
                let t = t.unwrap_or(n.clone());
                let tr = self.trap("rt_panic_slice", e.span, vec![f.clone(), t.clone(), n.clone()]);
                let tr2 = self.trap("rt_panic_slice", e.span, vec![f.clone(), t.clone(), n.clone()]);
                if t != n { self.s(S::If(cmp(Cmp::UGt, V::I64, t.clone(), n), tr, vec![])); }
                if f != int(0) || t != int(0) { self.s(S::If(cmp(Cmp::UGt, V::I64, f.clone(), t.clone()), tr2, vec![])); }
                let a = self.gep(p, f.clone(), z); let p = self.ptr(&a);
                let (a, b2, c) = (self.at(dst, l.offs[0][0]), self.at(dst, l.offs[0][1]), self.at(dst, l.offs[0][2]));
                self.store(V::Ptr, &a, p, 1); self.store(V::I64, &b2, E::Bin(Op::Sub, V::I64, b(t), b(f)), 1); self.store(V::I64, &c, int(0), 1);
            }
            TK::Interp(parts) => {
                let p = self.ptr(dst); self.s(S::Zero(p.clone(), int(l.size as i64)));
                let g = parts.iter().any(|x| matches!(x, IP::E(e, _) if escapes(e))).then(|| self.guard(dst, e.ty));
                self.push(); self.parts(parts, p); self.pop();
                if let Some(g) = g { self.s(S::Set(g, E::I(V::I8, 0))) }
            }
            TK::Copy(x) => { let a = self.addr(x); if self.ck.is_copy(e.ty) { return self.mv(dst, &a, e.ty) } let f = self.func(Key::Copy(e.ty)); let (d, s) = (self.ptr(dst), self.ptr(&a)); self.call(f, vec![d, s], None); }
            TK::Call(..) => { if l.s.is_some() { let v = self.call_e(e, None); return self.store(l.s.unwrap(), dst, v, 0) } self.call_e(e, Some(dst)); }
            TK::Intrin(n, v, t) => match *n {
                "view" => { let a = self.addr(&v[0]); self.mv(dst, &a, e.ty) }
                "zero" => { let p = self.ptr(dst); self.s(S::Zero(p, int(l.size as i64))) }
                "take" => { let a = self.addr(&v[0]); self.mv(dst, &a, e.ty); let p = self.ptr(&a); self.s(S::Zero(p, int(l.size as i64))) }
                "ptake" => { let p = self.val(&v[0]); let i = self.val(&v[1]); let z = self.ck.layout(*t).size; let a = self.gep(p, i, z); self.mv(dst, &a, e.ty) }
                _ => unreachable!("{n}"),
            },
            TK::If(..) | TK::Match(..) | TK::Block(..) => { self.flow(e, &mut |s, t| s.into(t, dst)); }
            TK::Unwrap(x) | TK::Try(x) | TK::Coalesce(x, _) if !(self.ck.borrowed(e)) => {
                let sv = self.scrut(x); let t = e.ty;
                self.payload_or(e, x, sv, &mut |s, sv| { let a = s.sv_ad(sv, t); s.mv(dst, &a, t) }, &mut |s, d| s.into(d, dst));
            }
            _ => { let a = self.addr(e); self.mv(dst, &a, e.ty) }
        }
    }
    fn guard(&mut self, a: &Ad, t: Ty) -> Reg { let r = self.reg(V::I8); self.s(S::Set(r, E::I(V::I8, 1))); self.register(a.clone(), t, Some(r)); r }

    /// Evaluate a value that fits in a register.
    fn val(&mut self, e: &TE) -> E {
        let l = self.ck.layout(e.ty);
        let v = l.s;
        if let (Some(v), false) = (v, self.ck.is_copy(e.ty)) { let a = self.slot(e.ty); self.into(e, &a); return self.load(v, &a, 0) }
        match &e.k {
            TK::Int(n) => if let Some(v) = v { E::I(v, *n) } else { int(*n) },
            TK::Float(f) => E::F(v.unwrap(), *f), TK::Bool(x) => E::I(V::I8, *x as i64), TK::Unit | TK::Err => int(0), TK::Null | TK::FnItem(_) => E::I(V::Ptr, 0),
            TK::Local(l2) | TK::Move(l2) => {
                let (Some(v), l2) = (v, *l2) else { return int(0) };
                match self.b.locs.get(&l2).cloned() {
                    Some(Loc::Reg(r)) if !self.is_ref(l2) => if self.b.locals[l2 as usize].mutable { self.tmp(v, E::R(r)) } else { E::R(r) },
                    _ => { let a = self.local_ad(l2); self.load(v, &a, 0) }
                }
            }
            TK::Const(c) => if v.is_some() { let t = self.ck.consts[*c as usize].te.clone().unwrap(); self.val(&t) } else { int(0) },
            TK::Static(_) | TK::Field(..) | TK::Index(..) | TK::Deref(_) | TK::PtrAt(..) | TK::MapAt { .. } => { let a = self.addr(e); let Some(v) = v else { return int(0) }; let t = self.tag(e); self.load(v, &a, t) }
            TK::Neg(x) => { let a = self.val(x); let v = v.unwrap(); if e.ty.is_float() { E::Un(Un::FNeg, v, b(a)) } else { self.arith(BinOp::Sub, e.ty, E::I(v, 0), a, e.span) } }
            TK::BitNot(x) => { let a = self.val(x); let v = v.unwrap(); E::Bin(Op::Xor, v, b(a), b(E::I(v, -1))) }
            TK::Not(x) => { let a = self.val(x); E::Bin(Op::Xor, V::I8, b(a), b(E::I(V::I8, 1))) }
            TK::And(x, y) | TK::Or(x, y) => {
                let and = matches!(e.k, TK::And(..));
                let a = self.val(x); let r = self.reg(V::I8); self.s(S::Set(r, a));
                let t = self.sub(|s| { s.push(); let c = s.val(y); s.s(S::Set(r, c)); s.pop() });
                self.s(if and { S::If(E::R(r), t, vec![]) } else { S::If(E::R(r), vec![], t) });
                E::R(r)
            }
            TK::Bin(op, x, y) => self.bin(*op, x, y, e),
            TK::Cast(x) => self.cast(x, e.ty),
            TK::Call(..) => self.call_e(e, None),
            TK::Closure(c) => self.closure(*c),
            TK::Hash(x) => { let sv = self.operand(x); self.hash(x.ty, sv) }
            TK::Print(err, parts) if parts.len() > 1 && parts[1..].iter().any(|p| matches!(p, IP::E(e, _) if mutates(e))) => {
                // A later part changes something: build the text in order first.
                let t = TE::new(TK::Interp(parts.clone()), self.ck.str_(), e.span);
                return self.val(&TE::new(TK::Print(*err, vec![IP::E(t, Spec::default())]), UNIT, e.span));
            }
            TK::Print(err, parts) => {
                let (f, g) = (self.rt(if *err { "rt_err_begin" } else { "rt_out_begin" }), self.rt(if *err { "rt_err_end" } else { "rt_out_end" }));
                self.push();
                if parts.iter().any(|p| matches!(p, IP::E(e, _) if has_call(e))) { let svs = self.part_vals(parts); let p = self.call(f, vec![], Some(V::Ptr)); self.part_show(parts, svs, p) } else { let p = self.call(f, vec![], Some(V::Ptr)); self.parts(parts, p) }
                self.call(g, vec![], None);
                self.pop();
                int(0)
            }
            TK::Panic(parts) => {
                let t = self.ck.str_(); let a = self.slot(t); let p = self.ptr(&a); let z = self.ck.layout(t).size; self.s(S::Zero(p.clone(), int(z as i64)));
                self.push();
                self.parts(parts, p.clone());
                let tr = self.trap("rt_panic_msg", e.span, vec![p]); self.b.out.extend(tr);
                self.b.scopes.pop();
                int(0)
            }
            TK::Return(x) => {
                match x {
                    None => { self.emit_drops(0); self.s(S::Ret(None)) }
                    Some(x) => {
                        let t = self.b.ret.unwrap();
                        let l = self.ck.layout(t);
                        if l.size == 0 { self.val(x); self.emit_drops(0); self.s(S::Ret(None)) }
                        else if let Some(v) = l.s { self.push(); let a = self.val(x); let a = self.tmp(v, a); self.emit_drops(0); self.b.scopes.pop(); self.s(S::Ret(Some(a))) }
                        else { let p = self.b.sret.clone().unwrap(); self.push(); self.into(x, &Ad(p, 0)); self.emit_drops(0); self.b.scopes.pop(); self.s(S::Ret(None)) }
                    }
                }
                int(0)
            }
            TK::Break | TK::Continue => { let &(br, co, d) = self.b.loops.last().unwrap(); self.emit_drops(d); self.s(S::Br(if matches!(e.k, TK::Break) { br } else { co })); int(0) }
            TK::If(..) | TK::Match(..) | TK::Block(..) => {
                let Some(v) = v else { self.flow(e, &mut |s, t| { if t.ty == NEVER || s.zst(t.ty) { s.val(t); } else { s.exec(t) } }); return int(0) };
                let r = self.reg(v);
                self.flow(e, &mut |s, t| { let x = s.val(t); if t.ty != NEVER { s.s(S::Set(r, x)) } });
                E::R(r)
            }
            TK::Unwrap(x) | TK::Try(x) | TK::Coalesce(x, _) => {
                let sv = self.scrut(x);
                let t = e.ty; let r = v.map(|v| self.reg(v));
                self.payload_or(e, x, sv, &mut |s, sv| { let x = s.sv_val(&sv, t); if let Some(r) = r { s.s(S::Set(r, x)) } }, &mut |s, d| { let x = s.val(d); if let Some(r) = r { s.s(S::Set(r, x)) } });
                r.map_or(int(0), E::R)
            }
            TK::Variant(i, a) => {
                if l.tag == Tag::Niche { return if *i == 0 { E::I(V::Ptr, 0) } else { self.val(&a[0]) } }
                match v { Some(v) => E::I(v, *i as i64), None => { let a = self.slot(e.ty); self.into(e, &a); int(0) } }
            }
            TK::Intrin(n, a, t) => self.intrin(n, a, *t, e),
            TK::Copy(x) => self.val(x),
            k => unreachable!("value of {k:?}"),
        }
    }
    fn cast(&mut self, x: &TE, to: Ty) -> E {
        let a = self.val(x);
        let (f, t) = (self.ck.layout(x.ty).s.unwrap(), self.ck.layout(to).s.unwrap());
        if let (E::I(_, n), true) = (&a, to.is_int()) { let w = vsize(t) * 8; let n = if to.is_signed() { n << (64 - w) >> (64 - w) } else { ((*n as u64) << (64 - w) >> (64 - w)) as i64 }; return E::I(t, n) }
        let (ff, tf) = (x.ty.is_float(), to.is_float());
        let ptr = |v: V| v == V::Ptr;
        let k = match (ff, tf) {
            (true, true) => if f == t { return a } else { Cv::FCvt },
            (true, false) => if to.is_signed() { Cv::FToS } else { Cv::FToU },
            (false, true) => if x.ty.is_signed() { Cv::SToF } else { Cv::UToF },
            _ => { if f == t || ptr(f) && ptr(t) { return a } let (a, b) = (vsize(f), vsize(t)); if a == b { Cv::Bits } else if a > b { Cv::Trunc } else if x.ty.is_signed() { Cv::SExt } else { Cv::ZExt } }
        };
        E::Conv(k, f, t, b(a))
    }
    fn arith(&mut self, op: BinOp, ty: Ty, x: E, y: E, sp: Span) -> E {
        let v = self.ck.layout(ty).s.unwrap();
        if ty.is_float() {
            let o = match op { BinOp::Add => Op::FAdd, BinOp::Sub => Op::FSub, BinOp::Mul => Op::FMul, BinOp::Div => Op::FDiv, _ => {
                let f = self.rt("float_rem"); let w = |e| if v == V::F32 { E::Conv(Cv::FCvt, V::F32, V::F64, b(e)) } else { e };
                let r = self.call(f, vec![w(x), w(y)], Some(V::F64)); return if v == V::F32 { E::Conv(Cv::FCvt, V::F64, V::F32, b(r)) } else { r } } };
            return E::Bin(o, v, b(x), b(y));
        }
        let sg = ty.is_signed();
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                let o = match op { BinOp::Add => Op::Add, BinOp::Sub => Op::Sub, _ => Op::Mul };
                if self.opts.checks && !self.in_rt() && self.ck.src.files[sp.file as usize].is_std == false { let t = self.trap("rt_panic_overflow", sp, vec![]); let r = self.reg(v); self.s(S::Chk(r, o, v, sg, x, y, t)); return E::R(r) }
                E::Bin(o, v, b(x), b(y))
            }
            BinOp::WAdd => E::Bin(Op::Add, v, b(x), b(y)), BinOp::WSub => E::Bin(Op::Sub, v, b(x), b(y)), BinOp::WMul => E::Bin(Op::Mul, v, b(x), b(y)),
            BinOp::And => E::Bin(Op::And, v, b(x), b(y)), BinOp::Or => E::Bin(Op::Or, v, b(x), b(y)), BinOp::Xor => E::Bin(Op::Xor, v, b(x), b(y)),
            BinOp::Shl | BinOp::Shr => { let m = vsize(v) as i64 * 8 - 1; let y = if let E::I(k, n) = y { E::I(k, n & m) } else { E::Bin(Op::And, v, b(y), b(E::I(v, m))) }; E::Bin(if op == BinOp::Shl { Op::Shl } else if sg { Op::AShr } else { Op::LShr }, v, b(x), b(y)) }
            BinOp::Div | BinOp::Rem => {
                let y = self.tmp(v, y);
                let o = match (op, sg) { (BinOp::Div, true) => Op::SDiv, (BinOp::Div, _) => Op::UDiv, (_, true) => Op::SRem, _ => Op::URem };
                let known = matches!(y, E::I(_, n) if n != 0 && n != -1);
                if known { return E::Bin(o, v, b(x), b(y)) }
                let x = self.tmp(v, x);
                let t = self.trap("rt_panic_div", sp, vec![]); self.s(S::If(cmp(Cmp::Eq, v, y.clone(), E::I(v, 0)), t, vec![]));
                if !sg { return E::Bin(o, v, b(x), b(y)) }
                let r = self.reg(v);
                let m1 = if op == BinOp::Div { E::Bin(Op::Sub, v, b(E::I(v, 0)), b(x.clone())) } else { E::I(v, 0) };
                self.s(S::If(cmp(Cmp::Eq, v, y.clone(), E::I(v, -1)), vec![S::Set(r, m1)], vec![S::Set(r, E::Bin(o, v, b(x), b(y)))]));
                E::R(r)
            }
            _ => unreachable!(),
        }
    }
    fn bin(&mut self, op: BinOp, x: &TE, y: &TE, e: &TE) -> E {
        let t = x.ty;
        let cmpop = matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge);
        if !cmpop { let a = self.val(x); let v = self.ck.layout(t).s.unwrap(); let a = if has_call(y) { self.tmp(v, a) } else { a }; let c = self.val(y); return self.arith(op, t, a, c, e.span) }
        let (a, c) = (self.operand(x), self.operand(y));
        self.compare(op, t, a, c)
    }
    /// A readable operand: a register value, or an address for anything bigger.
    fn operand(&mut self, x: &TE) -> Sv { if self.by_value(x.ty) { let v = self.ck.layout(x.ty).s.unwrap(); let e = self.val(x); Sv::Val(self.tmp(v, e)) } else { Sv::At(self.addr(x)) } }
    fn compare(&mut self, op: BinOp, t: Ty, a: Sv, c: Sv) -> E {
        let prim = t.is_num() || matches!(&*t.k(), TyK::Bool | TyK::Char | TyK::Ptr(_)) || self.ck.variants(t).is_some() && self.by_value(t) && self.ck.find_method(t, "equals").is_none();
        if prim {
            let v = self.ck.layout(t).s.unwrap();
            let (a, c) = (self.sv_val(&a, t), self.sv_val(&c, t));
            let (f, s) = (t.is_float(), t.is_signed());
            let o = match op { BinOp::Eq => if f { Cmp::FEq } else { Cmp::Eq }, BinOp::Ne => if f { Cmp::FNe } else { Cmp::Ne },
                BinOp::Lt => if f { Cmp::FLt } else if s { Cmp::SLt } else { Cmp::ULt }, BinOp::Le => if f { Cmp::FLe } else if s { Cmp::SLe } else { Cmp::ULe },
                BinOp::Gt => if f { Cmp::FGt } else if s { Cmp::SGt } else { Cmp::UGt }, _ => if f { Cmp::FGe } else if s { Cmp::SGe } else { Cmp::UGe } };
            return cmp(o, v, a, c);
        }
        if self.zst(t) { return E::I(V::I8, matches!(op, BinOp::Eq | BinOp::Le | BinOp::Ge) as i64) }
        let (a, c) = (self.sv_ad(a, t), self.sv_ad(c, t));
        let (a, c) = (self.ptr(&a), self.ptr(&c));
        let (k, a, c, n) = match op { BinOp::Eq => (Key::Eq(t), a, c, false), BinOp::Ne => (Key::Eq(t), a, c, true), BinOp::Lt => (Key::Less(t), a, c, false), BinOp::Gt => (Key::Less(t), c, a, false), BinOp::Ge => (Key::Less(t), a, c, true), _ => (Key::Less(t), c, a, true) };
        let f = self.func(k);
        let r = self.call(f, vec![a, c], Some(V::I8));
        if n { E::Bin(Op::Xor, V::I8, b(r), b(E::I(V::I8, 1))) } else { r }
    }
    fn hash(&mut self, t: Ty, x: Sv) -> E {
        if self.zst(t) { return int(0) }
        let v = if t.is_num() || matches!(t, BOOL | CHAR) || self.ck.variants(t).is_some() && self.by_value(t) {
            let k = self.ck.layout(t).s.unwrap(); let e = self.sv_val(&x, t);
            let e = match k { V::F64 => E::Conv(Cv::Bits, V::F64, V::I64, b(e)), V::F32 => E::Conv(Cv::ZExt, V::I32, V::I64, b(E::Conv(Cv::Bits, V::F32, V::I32, b(e)))), V::I64 => e, _ => E::Conv(if t.is_signed() { Cv::SExt } else { Cv::ZExt }, k, V::I64, b(e)) };
            let f = self.rt("hash_int"); return self.call(f, vec![e], Some(V::I64));
        } else { let a = self.sv_ad(x, t); self.ptr(&a) };
        let f = self.func(Key::Hash(t));
        self.call(f, vec![v], Some(V::I64))
    }

    // ---- text output ----
    fn part_vals(&mut self, parts: &[IP]) -> Vec<Option<Sv>> { parts.iter().map(|p| if let IP::E(e, _) = p { Some(self.operand(e)) } else { None }).collect() }
    fn part_show(&mut self, parts: &[IP], svs: Vec<Option<Sv>>, out: E) {
        for (p, sv) in parts.iter().zip(svs) {
            match p { IP::Lit(s) => if !s.is_empty() { let h = self.hdr(s); let t = self.ck.str_(); self.show(t, Sv::At(Ad(E::Data(h), 0)), &Spec::default(), out.clone()) }, IP::E(e, sp) => self.show(e.ty, sv.unwrap(), sp, out.clone()) }
        }
    }
    fn parts(&mut self, parts: &[IP], out: E) {
        for p in parts { let sv = self.part_vals(std::slice::from_ref(p)); self.part_show(std::slice::from_ref(p), sv, out.clone()) }
    }
    fn show(&mut self, t: Ty, x: Sv, sp: &Spec, out: E) {
        let st = self.ck.str_();
        if sp.width > 0 {
            let a = self.slot(st); let p = self.ptr(&a); let z = self.ck.layout(st).size; self.s(S::Zero(p.clone(), int(z as i64)));
            self.show(t, x, &Spec { width: 0, ..sp.clone() }, p.clone());
            let f = self.rt("rt_pad");
            let al = if sp.align == 0 { if t.is_num() { b'>' } else { b'<' } } else { sp.align };
            self.call(f, vec![p, int(sp.width as i64), int(al as i64), E::I(V::I8, sp.zero as i64), out], None);
            return self.drop_at(&a, st);
        }
        let w = |k: Cv, f: V, t: V, e: E| E::Conv(k, f, t, b(e));
        if t.is_float() {
            let v = self.sv_val(&x, t); 
            if let Some(p) = sp.prec { let v = if t == F32 { w(Cv::FCvt, V::F32, V::F64, v) } else { v }; let f = self.rt("show_fixed"); self.call(f, vec![v, int(p as i64), out], None); return }
            let v = if t == F32 { w(Cv::FCvt, V::F32, V::F64, v) } else { v };
            let f = self.rt(if t == F32 { "show_f32" } else { "show_float" }); self.call(f, vec![v, out], None); return
        }
        if t.is_int() {
            let k = self.ck.layout(t).s.unwrap(); let v = self.sv_val(&x, t);
            let v = if k == V::I64 { v } else { w(if t.is_signed() { Cv::SExt } else { Cv::ZExt }, k, V::I64, v) };
            let f = self.rt(if sp.hex { "show_hex" } else if t == U64 { "show_uint" } else { "show_int" }); self.call(f, vec![v, out], None); return
        }
        if t == CHAR { let v = self.sv_val(&x, t); let f = self.rt("show_char"); self.call(f, vec![v, out], None); return }
        if t == BOOL { let v = self.sv_val(&x, t); let f = self.rt("show_bool"); self.call(f, vec![v, out], None); return }
        if t == st { let a = self.sv_ad(x, t); let p = self.ptr(&a); let f = self.method(st, "append").unwrap(); self.call(f, vec![out, p], None); return }
        let a = self.sv_ad(x, t);
        if self.ck.as_opt(t).is_some() {
            // Directly printed optionals show just the value; inside containers text keeps its quotes.
            let sp = sp.clone();
            return self.each(t, &a, &mut |s, i, fs| {
                if i == 0 { return s.lit("none", out.clone()) }
                let (ft, x) = &fs[0];
                let (ft, x) = if let TyK::Ref(r) = *ft.k() { let q = s.load(V::Ptr, x, 0); (r, Ad(q, 0)) } else { (*ft, x.clone()) };
                let v = s.opnd(&x, ft); s.show(ft, v, &sp, out.clone())
            });
        }
        let p = self.ptr(&a);
        let f = self.func(Key::Show(t)); self.call(f, vec![p, out], None);
    }
    /// Print a value inside a container: text and characters are quoted.
    fn show_in(&mut self, t: Ty, x: Sv, out: E) {
        if t == self.ck.str_() { let d = self.sv_ad(x, t); let p = self.ptr(&d); let f = self.rt("show_quoted"); self.call(f, vec![p, out], None); }
        else if t == CHAR { self.lit("'", out.clone()); self.show(t, x, &Spec::default(), out.clone()); self.lit("'", out) }
        else if self.ck.as_opt(t).is_some() { let a = self.sv_ad(x, t); let p = self.ptr(&a); let f = self.func(Key::Show(t)); self.call(f, vec![p, out], None); }
        else { self.show(t, x, &Spec::default(), out) }
    }
    fn lit(&mut self, s: &str, out: E) { let t = self.ck.str_(); let h = self.hdr(&s.into()); self.show(t, Sv::At(Ad(E::Data(h), 0)), &Spec::default(), out) }

    // ---- calls ----
    fn call_e(&mut self, e: &TE, dst: Option<&Ad>) -> E {
        let TK::Call(c, args, _) = &e.k else { unreachable!() };
        let l = self.ck.layout(e.ty);
        let mut a: Vec<E> = vec![];
        let mut own_dst = None;
        let is_ext = matches!(c, Callee::Extern(_));
        if l.size > 0 && l.s.is_none() && e.ty != NEVER { let d = match dst { Some(d) => d.clone(), None => { let d = self.slot(e.ty); own_dst = Some(d.clone()); d } }; a.push(self.ptr(&d)) }
        let target = match c {
            Callee::Inst(i) => Target::Fn(self.func(Key::Inst(*i))),
            Callee::Extern(f) => Target::Ext(self.ext(*f)),
            Callee::Value(v) => match &*v.ty.k() { TyK::Closure(k) => { let env = self.val(v); a.push(env); Target::Fn(self.func(Key::Closure(*k))) } TyK::FnItem(i) => Target::Fn(self.func(Key::Inst(*i))), _ => return int(0) },
        };
        let mut vals: Vec<Option<E>> = vec![];
        let mut flags = vec![];
        for (i, x) in args.iter().enumerate() {
            let t = x.e.ty;
            vals.push(if x.conv != Conv::Mut && (self.by_value(t) || self.zst(t) || matches!(&*t.k(), TyK::Closure(_) | TyK::FnItem(_))) {
                let v = self.val(&x.e); let later = args[i + 1..].iter().any(|x| has_call(&x.e)) ; Some(if later { self.tmp(self.ck.layout(t).s.unwrap_or(V::I64), v) } else { v })
            } else if x.conv == Conv::Own {
                if let TK::Move(l) = x.e.k { let p = self.local_ad(l); self.clear(l); Some(self.ptr(&p)) }
                else {
                    let p = self.slot(t); self.into(&x.e, &p);
                    if !self.ck.is_copy(t) && args[i + 1..].iter().any(|x| escapes(&x.e)) { let r = self.guard(&p, t); flags.push(r) }
                    Some(self.ptr(&p))
                }
            } else if x.e.is_place() { None } else { let p = self.addr(&x.e); Some(self.ptr(&p)) });
        }
        for (v, x) in vals.into_iter().zip(args) { let v = match v { Some(v) => v, None => { let p = self.addr(&x.e); self.ptr(&p) } }; if !self.zst(x.e.ty) || x.conv == Conv::Mut { a.push(v) } }
        for r in flags { self.s(S::Set(r, E::I(V::I8, 0))) }
        let _ = (own_dst, is_ext);
        let call = E::Call(target, a);
        if let (Some(v), true) = (l.s, e.ty != NEVER) { let r = self.reg(v); self.s(S::Set(r, call)); return E::R(r) }
        self.s(S::Do(call));
        int(0)
    }
    fn ext(&mut self, f: u32) -> u32 {
        if let Some(&x) = self.exts.get(&f) { return x }
        let i = &self.ck.fns[f as usize];
        let (name, lib, sig) = (i.decl.name.clone(), i.ext.clone().unwrap(), i.sig.clone());
        let params = sig.params.iter().filter_map(|p| self.ck.layout(p.1).s).collect();
        let ret = self.ck.layout(sig.ret).s;
        self.m.exts.push(Ext { lib, name, params, ret });
        let x = self.m.exts.len() as u32 - 1; self.exts.insert(f, x); x
    }
    fn closure(&mut self, c: u32) -> E {
        self.func(Key::Closure(c));
        let locals = self.b.locals.clone();
        let caps = captures(self.ck, c, &locals);
        if caps.is_empty() { return E::I(V::Ptr, 0) }
        let p = vsize(V::Ptr);
        self.b.slots.push((p * caps.len() as u32, p));
        let env = Ad(E::Slot(self.b.slots.len() as u32 - 1), 0);
        for (i, l) in caps.iter().enumerate() {
            let a = self.local_ad(*l); let v = self.ptr(&a); let d = self.at(&env, i as u32 * p); self.store(V::Ptr, &d, v, 0);
        }
        self.ptr(&env)
    }
    fn intrin(&mut self, n: &str, a: &[TE], t: Ty, e: &TE) -> E {
        let v = self.ck.layout(e.ty).s;
        match n {
            "profiling" => E::I(V::I8, self.opts.memprof as i64),
            "size_of" => int(self.ck.layout(t).size as i64),
            "addr" => { let x = self.addr(&a[0]); self.ptr(&x) }
            "view" => { let x = self.addr(&a[0]); self.load(v.unwrap(), &x, 0) }
            "addr_int" => { let x = self.addr(&a[0]); let p = self.ptr(&x); self.p2i(p) }
            "zero" | "take" | "ptake" => { if self.zst(e.ty) { return int(0) } let s = self.slot(e.ty); let x = if n == "zero" { let p = self.ptr(&s); let z = self.ck.layout(e.ty).size; self.s(S::Zero(p, int(z as i64))); s } else if n == "take" { let x = self.addr(&a[0]); self.mv(&s, &x, e.ty); let p = self.ptr(&x); let z = self.ck.layout(e.ty).size; self.s(S::Zero(p, int(z as i64))); s } else { let p = self.val(&a[0]); let i = self.val(&a[1]); let z = self.ck.layout(t).size; self.gep(p, i, z) }; self.load(v.unwrap(), &x, 0) }
            "store" => {
                let l = self.ck.layout(t);
                if l.size == 0 { self.val(&a[2]); return int(0) }
                if let (Some(k), true) = (l.s, self.ck.is_copy(t)) { let x = self.val(&a[2]); let x = self.tmp(k, x); let p = self.val(&a[0]); let i = self.val(&a[1]); let d = self.gep(p, i, l.size); self.store(k, &d, x, 2); return int(0) }
                if matches!(a[2].k, TK::Move(_)) { let p = self.val(&a[0]); let i = self.val(&a[1]); let d = self.gep(p, i, l.size); self.into(&a[2], &d); return int(0) }
                let s = self.slot(t); self.into(&a[2], &s);
                let p = self.val(&a[0]); let i = self.val(&a[1]); let d = self.gep(p, i, l.size); self.mv(&d, &s, t); int(0)
            }
            "offset" => { let p = self.val(&a[0]); let i = self.val(&a[1]); let z = self.ck.layout(t).size; let d = self.gep(p, i, z); self.ptr(&d) }
            "drop_at" => { let p = self.val(&a[0]); self.drop_at(&Ad(p, 0), t); int(0) }
            "closure_env" => { let p = self.val(&a[0]); self.p2i(p) }
            "closure_code" => { let f = self.func(Key::Shim(t)); self.p2i(E::Fn(f)) }
            "call_env" => { let x: Vec<E> = a.iter().map(|x| self.val(x)).collect(); let [f, env, i] = &x[..] else { unreachable!() }; let c = E::Call(Target::Ptr(b(self.i2p(f.clone())), vec![V::Ptr, V::I64], None), vec![self.i2p(env.clone()), i.clone()]); self.s(S::Do(c)); int(0) }
            "call_code" => { let x: Vec<E> = a.iter().map(|x| self.val(x)).collect(); let c = E::Call(Target::Ptr(b(self.i2p(x[0].clone())), vec![V::I64], Some(V::I64)), vec![x[1].clone()]); self.tmp(V::I64, c) }
            "sqrt" | "floor" | "ceil" | "trunc" | "fabs" => { let x = self.val(&a[0]); let u = match n { "sqrt" => Un::Sqrt, "floor" => Un::Floor, "ceil" => Un::Ceil, "trunc" => Un::Trunc, _ => Un::FAbs }; E::Un(u, v.unwrap(), b(x)) }
            "clz" | "ctz" | "popcnt" => { let x = self.val(&a[0]); E::Un(match n { "clz" => Un::Clz, "ctz" => Un::Ctz, _ => Un::Popcnt }, V::I64, b(x)) }
            "bits" => { let x = self.val(&a[0]); E::Conv(Cv::Bits, V::F64, V::I64, b(x)) }
            "from_bits" => { let x = self.val(&a[0]); E::Conv(Cv::Bits, V::I64, V::F64, b(x)) }
            "mulhi" | "udiv" | "urem" => { let x = self.val(&a[0]); let y = self.val(&a[1]); E::Bin(match n { "mulhi" => Op::MulHi, "udiv" => Op::UDiv, _ => Op::URem }, V::I64, b(x), b(y)) }
            "ult" => { let x = self.val(&a[0]); let y = self.val(&a[1]); cmp(Cmp::ULt, V::I64, x, y) }
            "mem_copy" | "mem_move" => { let x: Vec<E> = a.iter().map(|x| { let v = self.val(x); self.tmp(V::I64, v) }).collect(); let (d, s) = (self.i2p(x[0].clone()), self.i2p(x[1].clone())); self.s(if n == "mem_copy" { S::Copy(d, s, x[2].clone()) } else { S::Move(d, s, x[2].clone()) }); int(0) }
            "mem_zero" => { let d = self.val(&a[0]); let z = self.val(&a[1]); let d = self.i2p(d); self.s(S::Zero(d, z)); int(0) }
            "equals" => { let (x, y) = (self.operand(&a[0]), self.operand(&a[1])); self.compare(BinOp::Eq, t, x, y) }
            "trap" => { self.s(S::Trap); int(0) }
            "load64" => { let x = self.val(&a[0]); let p = self.i2p(x); self.load(V::I64, &Ad(p, 0), 3) }
            "show_inner" => {
                let x = self.operand(&a[0]); let o = self.addr(&a[1]); let o = self.ptr(&o);
                self.show_in(t, x, o);
                int(0)
            }
            _ => {
                let x: Vec<E> = a.iter().map(|x| { let v = self.val(x); self.tmp(V::I64, v) }).collect();
                let k: &'static str = match n { "atomic_add" => "atomic_add", "atomic_load" => "atomic_load", "atomic_store" => "atomic_store", "atomic_cas" => "atomic_cas", "pages" => "pages", "grow" => "grow", "heap_base" => "heap_base", "syscall" => "syscall", _ => unreachable!("intrinsic {n}") };
                let c = E::Call(Target::Builtin(k), x);
                if k == "atomic_store" { self.s(S::Do(c)); return int(0) }
                self.tmp(V::I64, c)
            }
        }
    }
    fn p2i(&self, p: E) -> E { E::Conv(if vsize(V::Ptr) == 8 { Cv::Bits } else { Cv::ZExt }, V::Ptr, V::I64, b(p)) }
    fn i2p(&self, p: E) -> E { E::Conv(if vsize(V::Ptr) == 8 { Cv::Bits } else { Cv::Trunc }, V::I64, V::Ptr, b(p)) }

    // ---- control flow ----
    /// Lower branches, sending each result expression to `done`.
    fn flow(&mut self, e: &TE, done: &mut dyn FnMut(&mut Self, &TE)) {
        match &e.k {
            TK::Block(st, t) => {
                self.push();
                for s in st { self.stmt(s) }
                if let Some(t) = t { done(self, t) }
                self.pop();
            }
            TK::If(c, a, f) => match &**c {
                TCond::E(c) => {
                    self.push(); let c = self.val(c); let c = self.tmp(V::I8, c); self.pop();
                    let a = self.sub(|s| s.branch(a, done));
                    let f = self.sub(|s| if let Some(f) = f { s.branch(f, done) });
                    self.s(S::If(c, a, f));
                }
                TCond::Let(p, cv, x) => {
                    self.push();
                    let sv = self.scrut_c(x, *cv);
                    let mv = self.moving(*cv, x);
                    let (end, els) = (self.label(), self.label());
                    let body = self.sub(|s| {
                        let inner = s.sub(|s| { s.test(p, &sv, x.ty, els); s.push(); s.bind(p, &sv, x.ty); if mv { s.finish(p, &sv, x.ty) } s.branch(a, done); s.pop(); s.s(S::Br(end)) });
                        s.s(S::Block(els, inner));
                        if mv { let a = s.sv_ad(sv.clone(), x.ty); s.drop_at(&a, x.ty) }
                        if let Some(f) = f { s.branch(f, done) }
                    });
                    self.s(S::Block(end, body));
                    self.pop();
                }
            },
            TK::Match(x, cv, arms) => {
                self.push();
                let sv = self.scrut_c(x, *cv);
                let mv = self.moving(*cv, x);
                let end = self.label();
                let body = self.sub(|s| {
                    for a in arms {
                        let next = s.label();
                        let inner = s.sub(|s| {
                            if a.pats.len() == 1 { s.test(&a.pats[0], &sv, x.ty, next) }
                            else { let hit = s.label(); let t = s.sub(|s| { for p in &a.pats { let miss = s.label(); let t = s.sub(|s| { s.test(p, &sv, x.ty, miss); s.s(S::Br(hit)) }); s.s(S::Block(miss, t)) } s.s(S::Br(next)) }); s.s(S::Block(hit, t)) }
                            s.push();
                            let n = s.b.scopes.last().unwrap().len();
                            if a.pats.len() == 1 { s.bind(&a.pats[0], &sv, x.ty) }
                            if let Some(g) = &a.guard {
                                let c = s.val(g); let c = s.tmp(V::I8, c);
                                // A failed guard leaves the value untouched for the next arm.
                                let keep: Vec<DropE> = s.b.scopes.last_mut().unwrap().drain(n..).collect();
                                s.s(S::If(c, vec![], vec![S::Br(next)]));
                                s.b.scopes.last_mut().unwrap().extend(keep);
                            }
                            if mv { if a.pats.len() == 1 { s.finish(&a.pats[0], &sv, x.ty) } else { let a = s.sv_ad(sv.clone(), x.ty); s.drop_at(&a, x.ty) } }
                            s.branch(&a.body, done);
                            s.pop();
                            s.s(S::Br(end));
                        });
                        s.s(S::Block(next, inner));
                    }
                    s.s(S::Trap);
                });
                self.s(S::Block(end, body));
                self.pop();
            }
            _ => unreachable!(),
        }
    }
    fn branch(&mut self, e: &TE, done: &mut dyn FnMut(&mut Self, &TE)) { if matches!(e.k, TK::Block(..)) { self.flow(e, done) } else { self.push(); done(self, e); self.pop() } }
    fn moving(&self, c: Conv, x: &TE) -> bool { c == Conv::Own && !self.ck.is_copy(x.ty) }
    fn test(&mut self, p: &TPat, sv: &Sv, t: Ty, miss: u32) {
        let no = |s: &mut Self, c: E| s.s(S::If(c, vec![], vec![S::Br(miss)]));
        match p {
            TPat::Wild | TPat::Bind(_) => {}
            TPat::Lit(e) => { let x = self.operand(e); let (sv, t) = self.deref_sv(sv, t); let c = self.compare(BinOp::Eq, t, sv, x); no(self, c) }
            TPat::Range(a, c, inc) => {
                let (sv, t) = self.deref_sv(sv, t);
                let x = self.operand(a); let c1 = self.compare(BinOp::Ge, t, sv.clone(), x); no(self, c1);
                let x = self.operand(c); let c2 = self.compare(if *inc { BinOp::Le } else { BinOp::Lt }, t, sv, x); no(self, c2)
            }
            TPat::Variant(i, v, pt) => {
                let (sv, _) = self.deref_sv(sv, t);
                let c = self.is_variant(&sv, *pt, *i); if c != E::I(V::I8, 1) { no(self, c) }
                let fs = self.ck.fields(*pt, *i as usize);
                for (j, p) in v.iter().enumerate() { if !matches!(p, TPat::Wild | TPat::Bind(_)) { let x = self.payload(&sv, *pt, *i, j); self.test(p, &x, fs[j], miss) } }
            }
            TPat::Tuple(v, pt) => { let fs = self.ck.fields(*pt, 0); for (j, p) in v.iter().enumerate() { let x = self.field_sv(sv, *pt, j); self.test(p, &x, fs[j], miss) } }
        }
    }
    fn deref_sv(&mut self, sv: &Sv, t: Ty) -> (Sv, Ty) { if let TyK::Ref(x) = *t.k() { let p = self.sv_val(sv, t); (Sv::At(Ad(p, 0)), x) } else { (sv.clone(), t) } }
    fn field_sv(&mut self, sv: &Sv, t: Ty, j: usize) -> Sv { let l = self.ck.layout(t); let Sv::At(a) = sv else { return sv.clone() }; let f = self.at(a, l.offs[0][j]); if l.boxed[0][j] { let p = self.load(V::Ptr, &f, 0); Sv::At(Ad(p, 0)) } else { Sv::At(f) } }
    fn bind(&mut self, p: &TPat, sv: &Sv, t: Ty) {
        match p {
            TPat::Bind(l) => {
                let lo = self.b.locals[*l as usize].clone();
                let loc = self.declare(*l);
                match lo.kind {
                    LK::Alias | LK::MutRef => { let Loc::Reg(r) = loc else { unreachable!() }; let a = self.sv_ad(sv.clone(), t); let p = self.ptr(&a); self.s(S::Set(r, p)) }
                    _ => match loc { Loc::Reg(r) => { let v = self.sv_val(sv, t); self.s(S::Set(r, v)) } Loc::Mem(d) => { if self.zst(t) { return } let a = self.sv_ad(sv.clone(), t); self.mv(&d, &a, t) } },
                }
                self.init(*l);
            }
            TPat::Variant(i, v, pt) => { let (sv, _) = self.deref_sv(sv, t); let fs = self.ck.fields(*pt, *i as usize); for (j, p) in v.iter().enumerate() { if !matches!(p, TPat::Wild) { let x = self.payload(&sv, *pt, *i, j); self.bind(p, &x, fs[j]) } } }
            TPat::Tuple(v, pt) => { let fs = self.ck.fields(*pt, 0); for (j, p) in v.iter().enumerate() { if !matches!(p, TPat::Wild) { let x = self.field_sv(sv, *pt, j); self.bind(p, &x, fs[j]) } } }
            _ => {}
        }
    }
    /// After a consuming match: destroy what the pattern ignored and free emptied boxes.
    fn finish(&mut self, p: &TPat, sv: &Sv, t: Ty) {
        if self.ck.is_copy(t) { return }
        match p {
            TPat::Bind(_) => {}
            TPat::Variant(i, v, pt) => {
                let l = self.ck.layout(*pt); let fs = self.ck.fields(*pt, *i as usize);
                for (j, p) in v.iter().enumerate() { let x = self.payload(sv, *pt, *i, j); self.finish(p, &x, fs[j]); if l.boxed[*i as usize][j] { if let Sv::At(a) = x { self.free(a.0, fs[j]) } } }
            }
            TPat::Tuple(v, pt) => { let l = self.ck.layout(*pt); let fs = self.ck.fields(*pt, 0); for (j, p) in v.iter().enumerate() { let x = self.field_sv(sv, *pt, j); self.finish(p, &x, fs[j]); if l.boxed[0][j] { if let Sv::At(a) = x { self.free(a.0, fs[j]) } } } }
            _ => { let a = self.sv_ad(sv.clone(), t); self.drop_at(&a, t) }
        }
    }
    fn stmt(&mut self, s: &TS) {
        match s {
            TS::Expr(e) => { self.push(); self.exec(e); self.pop() }
            TS::Let(l, e) => {
                let lo = self.b.locals[*l as usize].clone();
                match lo.kind {
                    LK::Alias | LK::MutRef => { let a = self.addr(e); let p = self.ptr(&a); let Loc::Reg(r) = self.declare(*l) else { unreachable!() }; self.s(S::Set(r, p)) }
                    LK::View => { match self.declare(*l) { Loc::Reg(r) => { let v = self.val(e); self.s(S::Set(r, v)) } Loc::Mem(a) => { if e.is_place() { let x = self.addr(e); self.mv(&a, &x, e.ty) } else { self.into(e, &a) } } } }
                    _ => {
                        let loc = self.declare(*l);
                        self.push();
                        match loc { Loc::Reg(r) => { let v = self.val(e); self.s(S::Set(r, v)) } Loc::Mem(a) => self.into(e, &a) }
                        self.pop();
                        self.init(*l);
                    }
                }
            }
            TS::LetPat(p, c, e, els) => {
                let sv = self.scrut_c(e, *c);
                let mv = self.moving(*c, e);
                if let Some(x) = els {
                    let (ok, miss) = (self.label(), self.label());
                    let body = self.sub(|s| {
                        let t = s.sub(|s| { s.test(p, &sv, e.ty, miss); s.s(S::Br(ok)) });
                        s.s(S::Block(miss, t));
                        if mv { let a = s.sv_ad(sv.clone(), e.ty); s.drop_at(&a, e.ty) }
                        s.push(); s.exec(x); s.pop();
                        s.s(S::Trap);
                    });
                    self.s(S::Block(ok, body));
                }
                self.bind(p, &sv, e.ty);
                if mv { self.finish(p, &sv, e.ty) }
            }
            TS::Assign(p, v) => {
                self.push();
                let t = p.ty;
                if let TK::Local(l) = p.k {
                    let kind = self.b.locals[l as usize].kind;
                    if kind == LK::Alias && !self.b.locals[l as usize].param { let a = self.addr(v); let x = self.ptr(&a); let Some(Loc::Reg(r)) = self.b.locs.get(&l).cloned() else { unreachable!() }; self.s(S::Set(r, x)); return self.pop() }
                    if let (Some(Loc::Reg(r)), false) = (self.b.locs.get(&l).cloned(), self.is_ref(l)) { let x = self.val(v); self.s(S::Set(r, x)); return self.pop() }
                    if kind == LK::View { let a = self.local_ad(l); let s = self.slot(t); if v.is_place() { let x = self.addr(v); self.mv(&s, &x, t) } else { self.into(v, &s) } self.mv(&a, &s, t); return self.pop() }
                }
                if self.zst(t) { self.val(v); return self.pop() }
                if self.by_value(t) { let k = self.ck.layout(t).s.unwrap(); let x = self.val(v); let x = self.tmp(k, x); let a = self.addr(p); let tag = self.tag(p); self.store(k, &a, x, tag); return self.pop() }
                let s = self.slot(t); self.into(v, &s);
                let a = self.addr(p);
                match p.k { TK::Local(l) if self.b.flags.contains_key(&l) => { let r = self.b.flags[&l]; let d = self.sub(|s| s.drop_at(&a, t)); self.s(S::If(E::R(r), d, vec![])); self.s(S::Set(r, E::I(V::I8, 1))) } _ => self.drop_at(&a, t) }
                self.mv(&a, &s, t);
                self.pop();
            }
            TS::AssignOp(p, op, v) => {
                self.push();
                let k = self.ck.layout(p.ty).s.unwrap();
                let x = self.val(v); let x = self.tmp(k, x);
                if let TK::Local(l) = p.k { if let (Some(Loc::Reg(r)), false) = (self.b.locs.get(&l).cloned(), self.is_ref(l)) { let n = self.arith(*op, p.ty, E::R(r), x, p.span); self.s(S::Set(r, n)); return self.pop() } }
                let a = self.addr(p); let g = self.ptr(&a); let a = Ad(self.tmp(V::Ptr, g), 0); let tag = self.tag(p);
                let o = self.load(k, &a, tag);
                let n = self.arith(*op, p.ty, o, x, p.span);
                self.store(k, &a, n, tag);
                self.pop();
            }
            TS::While(c, body) => {
                let (br, lp, co) = (self.label(), self.label(), self.label());
                let b = self.sub(|s| {
                    s.push();
                    match c {
                        TCond::E(c) => { s.push(); let c = s.val(c); let c = s.tmp(V::I8, c); s.pop(); if c != E::I(V::I8, 1) { s.s(S::If(c, vec![], vec![S::Br(br)])) } s.body(body, br, co); }
                        TCond::Let(p, cv, x) => {
                            let sv = s.scrut_c(x, *cv); let mv = s.moving(*cv, x);
                            let miss = s.label();
                            let t = s.sub(|s| { s.test(p, &sv, x.ty, miss); s.push(); s.bind(p, &sv, x.ty); if mv { s.finish(p, &sv, x.ty) } s.body(body, br, co); s.pop(); let n = s.b.scopes.len() - 1; s.emit_drops(n); s.s(S::Br(lp)) });
                            s.s(S::Block(miss, t));
                            if mv { let a = s.sv_ad(sv.clone(), x.ty); s.drop_at(&a, x.ty) }
                            let n = s.b.scopes.len() - 1; s.emit_drops(n);
                            s.b.scopes.pop();
                            s.s(S::Br(br));
                            return;
                        }
                    }
                    s.pop();
                    s.s(S::Br(lp));
                });
                self.s(S::Block(br, vec![S::Loop(lp, b)]));
            }
            TS::ForRange { var, from, to, inc, body } => {
                self.push();
                let t = from.ty; let v = self.ck.layout(t).s.unwrap();
                let a = self.val(from); let i = self.reg(v); self.s(S::Set(i, a));
                let n = self.val(to); let n = self.tmp(v, n);
                let n = if let E::R(r) = n { let q = self.reg(v); self.s(S::Set(q, E::R(r))); E::R(q) } else { n };
                let (br, lp, co) = (self.label(), self.label(), self.label());
                let sg = t.is_signed();
                let b2 = self.sub(|s| {
                    let c = cmp(match (*inc, sg) { (true, true) => Cmp::SGt, (true, _) => Cmp::UGt, (_, true) => Cmp::SGe, _ => Cmp::UGe }, v, E::R(i), n.clone());
                    s.s(S::If(c, vec![S::Br(br)], vec![]));
                    if let Some(l) = var { match s.declare(*l) { Loc::Reg(r) => s.s(S::Set(r, E::R(i))), Loc::Mem(a) => s.store(v, &a, E::R(i), 0) } }
                    s.body(body, br, co);
                    if *inc { s.s(S::If(cmp(Cmp::Eq, v, E::R(i), n.clone()), vec![S::Br(br)], vec![])) }
                    s.s(S::Set(i, E::Bin(Op::Add, v, b(E::R(i)), b(E::I(v, 1)))));
                    s.s(S::Br(lp));
                });
                self.s(S::Block(br, vec![S::Loop(lp, b2)]));
                self.pop();
            }
            TS::ForList { index, pat, list, second, body, .. } => {
                self.push();
                let (p, n) = self.span_of(list);
                let p2 = second.as_ref().map(|s| (self.span_of(&s.1).0, &s.0, s.1.ty));
                let el = |s: &Self, t: Ty| s.ck.as_list(t).unwrap_or_else(|| if let TyK::Array(t, _) = &*t.k() { *t } else { ERR });
                let i = self.reg(V::I64); self.s(S::Set(i, int(0)));
                let (br, lp, co) = (self.label(), self.label(), self.label());
                let b2 = self.sub(|s| {
                    s.s(S::If(cmp(Cmp::SGe, V::I64, E::R(i), n.clone()), vec![S::Br(br)], vec![]));
                    s.push();
                    if let Some(l) = index { match s.declare(*l) { Loc::Reg(r) => s.s(S::Set(r, E::R(i))), Loc::Mem(a) => s.store(V::I64, &a, E::R(i), 0) } }
                    let mut one = |p: E, pat: &TPat, lt: Ty| { let t = el(s, lt); let z = s.ck.layout(t).size; let a = s.gep(p, E::R(i), z); let sv = if let (TPat::Bind(l), Some(v), true) = (pat, s.ck.layout(t).s, s.ck.is_copy(t)) { if s.b.locals[*l as usize].kind == LK::MutRef { Sv::At(a) } else { Sv::Val(s.load(v, &a, 2)) } } else { Sv::At(a) }; s.bind(pat, &sv, t) };
                    one(p.clone(), pat, list.ty);
                    if let Some((p, pat, t)) = &p2 { one(p.clone(), pat, *t) }
                    s.body(body, br, co);
                    s.pop();
                    s.s(S::Set(i, E::Bin(Op::Add, V::I64, b(E::R(i)), b(int(1)))));
                    s.s(S::Br(lp));
                });
                self.s(S::Block(br, vec![S::Loop(lp, b2)]));
                self.pop();
            }
        }
    }
    fn body(&mut self, e: &TE, br: u32, co: u32) {
        self.b.loops.push((br, co, self.b.scopes.len()));
        // `break` leaves the loop's own scopes as well, which own only borrowed bindings.
        let t = self.sub(|s| { s.push(); s.exec(e); s.pop() });
        self.b.loops.pop();
        self.s(S::Block(co, t));
    }

    // ---- function bodies ----
    fn begin(&mut self, ret: Ty) -> Vec<(V, PAttr, u32)> {
        self.b = Fb { scopes: vec![vec![]], ret: Some(ret), ..Default::default() };
        let l = self.ck.layout(ret);
        let mut ps = vec![];
        if l.size > 0 && l.s.is_none() { let r = self.reg(V::Ptr); self.b.sret = Some(E::R(r)); ps.push((V::Ptr, PAttr::Sret, l.size)) }
        ps
    }
    fn end(&mut self, id: u32, ps: Vec<(V, PAttr, u32)>, ret: Ty) {
        let b = std::mem::take(&mut self.b);
        let f = &mut self.m.funcs[id as usize];
        f.params = ps; f.ret = if ret == NEVER { None } else { self.ck.layout(ret).s }; f.regs = b.regs; f.slots = b.slots; f.body = b.out;
    }
    fn params(&mut self, ps: &mut Vec<(V, PAttr, u32)>, ls: &[LocalId], convs: &[Conv]) {
        let mut late = vec![];
        for (l, c) in ls.iter().zip(convs) {
            let t = self.b.locals[*l as usize].ty;
            let ly = self.ck.layout(t);
            if ly.size == 0 && *c != Conv::Mut { self.b.locs.insert(*l, Loc::Mem(Ad(E::I(V::Ptr, 8), 0))); continue }
            if *c != Conv::Mut && self.by_value(t) {
                let v = ly.s.unwrap(); let r = self.reg(v); ps.push((v, PAttr::None, 0));
                if self.b.taken.contains(l) { late.push((*l, r, v)) } else { self.b.locs.insert(*l, Loc::Reg(r)); }
            } else {
                let r = self.reg(V::Ptr);
                ps.push((V::Ptr, match c { Conv::Borrow => PAttr::Read, _ => PAttr::Mut }, ly.size));
                self.b.locs.insert(*l, if *c == Conv::Own { Loc::Mem(Ad(E::R(r), 0)) } else { Loc::Reg(r) });
            }
        }
        for (l, r, v) in late { let a = self.slot(self.b.locals[l as usize].ty); self.store(v, &a, E::R(r), 0); self.b.locs.insert(l, Loc::Mem(a)); }
        for l in ls { self.init(*l) }
    }
    fn scan(&mut self, e: &TE, c: u32) {
        let ck = &*self.ck; let b = &mut self.b; let locals = b.locals.clone();
        fn go(ck: &Ck, e: &TE, b: &mut Fb, c: u32, locals: &[Local]) {
            let mut take = |e: &TE| { let mut e = e; loop { match &e.k { TK::Local(l) => { b.taken.insert(*l); break } TK::Field(x, _) | TK::Index(x, _) | TK::Unwrap(x) => e = x, _ => break } } };
            match &e.k {
                TK::Move(l) => { b.moved.insert(*l); }
                TK::Call(_, a, _) => for a in a { if a.conv == Conv::Mut { take(&a.e) } },
                TK::Intrin("take" | "addr" | "addr_int", v, _) => take(&v[0]),
                TK::Match(x, Conv::Mut, _) => take(x),
                TK::If(c, ..) => if let TCond::Let(_, Conv::Mut, x) = &**c { take(x) },
                TK::Block(st, _) => for s in st { match s { TS::LetPat(_, Conv::Mut, x, _) | TS::While(TCond::Let(_, Conv::Mut, x), _) | TS::ForList { conv: Conv::Mut, list: x, .. } => take(x), _ => {} } },
                TK::Closure(k) => { for l in captures(ck, *k, locals) { b.taken.insert(l); } if let Some(x) = ck.closures[*k as usize].body.clone() { go(ck, &x, b, c, locals) } }
                _ => {}
            }
            children(e, &mut |x| go(ck, x, b, c, locals));
        }
        go(ck, e, b, c, &locals);
    }
    fn gen(&mut self, k: Key, id: u32) {
        match k {
            Key::Inst(i) => {
                let t = self.ck.body(i);
                let it = self.ck.insts[i as usize].clone();
                if self.ck.diags.iter().any(|d| !d.warning) { return }
                let mut ps = self.begin(it.ret);
                self.b.locals = Rc::new(t.locals.clone());
                self.scan(&t.body, 0);
                let convs: Vec<Conv> = it.params.iter().map(|p| p.0).collect();
                self.params(&mut ps, &t.params, &convs);
                self.exec(&t.body);
                self.s(S::Trap);
                self.end(id, ps, it.ret);
            }
            Key::Closure(c) => {
                let ci = self.ck.closures[c as usize].clone();
                let t = self.ck.body(ci.owner);
                let mut ps = self.begin(ci.ret);
                self.b.locals = Rc::new(t.locals.clone());
                self.b.closure = c + 1;
                let body = ci.body.clone().unwrap();
                self.scan(&body, c + 1);
                let env = self.reg(V::Ptr); ps.push((V::Ptr, PAttr::None, 0));
                self.params(&mut ps, &ci.params, &ci.convs);
                let locals = self.b.locals.clone();
                for (i, l) in captures(self.ck, c, &locals).iter().enumerate() {
                    let p = self.load(V::Ptr, &Ad(E::R(env), i as i32 * vsize(V::Ptr) as i32), 0);
                    let E::R(r) = p else { unreachable!() };
                    let loc = if self.is_ref(*l) { Loc::Reg(r) } else { Loc::Mem(Ad(p, 0)) };
                    self.b.locs.insert(*l, loc);
                }
                self.exec(&body);
                self.s(S::Trap);
                self.end(id, ps, ci.ret);
            }
            Key::Shim(t) => {
                // (env, int) entry point used to run a closure from another thread.
                let mut ps = self.begin(UNIT);
                let (e, i) = (self.reg(V::Ptr), self.reg(V::I64)); ps.push((V::Ptr, PAttr::None, 0)); ps.push((V::I64, PAttr::None, 0));
                match &*t.k() { TyK::Closure(c) => { let f = self.func(Key::Closure(*c)); self.call(f, vec![E::R(e), E::R(i)], None); } TyK::FnItem(x) => { let f = self.func(Key::Inst(*x)); self.call(f, vec![E::R(i)], None); } _ => {} }
                self.s(S::Ret(None)); self.end(id, ps, UNIT);
            }
            Key::Start => {}
            Key::Drop(t) => self.glue_drop(id, t), Key::Copy(t) => self.glue_copy(id, t), Key::Eq(t) => self.glue_cmp(id, t, true), Key::Less(t) => self.glue_cmp(id, t, false), Key::Hash(t) => self.glue_hash(id, t), Key::Show(t) => self.glue_show(id, t),
        }
    }
    fn start(&mut self, id: u32, main: Option<u32>, tests: &[u32]) {
        let ps = self.begin(UNIT);
        let f = self.rt("rt_init"); self.call(f, vec![], None);
        if self.opts.tests {
            let st = self.rt("rt_test_start"); let first = self.call(st, vec![], Some(V::I64));
            for (n, t) in tests.iter().enumerate() {
                let i = self.ck.inst(*t, Subst::default(), vec![]); let f = self.func(Key::Inst(i));
                let (b0, e0) = (self.rt("rt_test_begin"), self.rt("rt_test_end"));
                let body = self.sub(|s| { s.call(b0, vec![int(n as i64)], None); s.call(f, vec![], None); s.call(e0, vec![int(n as i64)], None); });
                self.s(S::If(cmp(Cmp::SLe, V::I64, first.clone(), int(n as i64)), body, vec![]));
            }
        } else if let Some(m) = main {
            let i = self.ck.inst(m, Subst::default(), vec![]);
            let ret = self.ck.insts[i as usize].ret;
            let f = self.func(Key::Inst(i));
            if let Some(x) = self.ck.as_res(ret) { let a = self.slot(ret); let p = self.ptr(&a); self.call(f, vec![p.clone()], None); let r = self.rt_with("rt_report", Subst(vec![(b'T', x)])); self.call(r, vec![p], None); } else { let v = self.ck.layout(ret).s; if ret == UNIT || v.is_some() { self.call(f, vec![], v); } }
        }
        let f = self.rt("rt_finish"); self.call(f, vec![], None);
        self.s(S::Ret(None));
        self.end(id, ps, UNIT);
    }

    // ---- generated functions ----
    /// Visit every variant of a type: `f(variant, field index, type, address)`.
    fn each(&mut self, t: Ty, a: &Ad, f: &mut dyn FnMut(&mut Self, usize, &[(Ty, Ad)])) {
        let l = self.ck.layout(t);
        let n = self.ck.variants(t).map_or(1, |v| v.len());
        let sv = Sv::At(a.clone());
        for i in 0..n {
            let fs = self.ck.fields(t, i);
            let c = if n == 1 { E::I(V::I8, 1) } else { self.is_variant(&sv, t, i as u32) };
            let body = self.sub(|s| {
                let v: Vec<(Ty, Ad)> = fs.iter().enumerate().map(|(j, ft)| (*ft, if l.tag == Tag::Niche && !l.boxed[1][0] { a.clone() } else if n == 1 { match s.field_sv(&sv, t, j) { Sv::At(a) => a, _ => unreachable!() } } else { match s.payload(&sv, t, i as u32, j) { Sv::At(a) => a, Sv::Val(v) => s.sv_ad(Sv::Val(v), *ft) } })).collect();
                f(s, i, &v)
            });
            if n == 1 { self.b.out.extend(body) } else if !body.is_empty() { self.s(S::If(c, body, vec![])) }
        }
    }
    fn array_loop(&mut self, n: u64, f: &mut dyn FnMut(&mut Self, E)) {
        let i = self.reg(V::I64); self.s(S::Set(i, int(0)));
        let (br, lp) = (self.label(), self.label());
        let t = self.sub(|s| { s.s(S::If(cmp(Cmp::SGe, V::I64, E::R(i), int(n as i64)), vec![S::Br(br)], vec![])); f(s, E::R(i)); s.s(S::Set(i, E::Bin(Op::Add, V::I64, b(E::R(i)), b(int(1))))); s.s(S::Br(lp)) });
        self.s(S::Block(br, vec![S::Loop(lp, t)]));
    }
    fn glue_drop(&mut self, id: u32, t: Ty) {
        let mut ps = self.begin(UNIT); let p = self.reg(V::Ptr); ps.push((V::Ptr, PAttr::Mut, self.ck.layout(t).size));
        let a = Ad(E::R(p), 0);
        if let Some(f) = self.method(t, "drop") { self.call(f, vec![E::R(p)], None); }
        if let TyK::Array(e, n) = &*t.k() { let z = self.ck.layout(*e).size; self.array_loop(*n, &mut |s, i| { let x = s.gep(E::R(p), i, z); s.drop_at(&x, *e) }) }
        else if !self.ck.is_header(t) {
            let l = self.ck.layout(t);
            self.each(t, &a, &mut |s, i, fs| for (j, (ft, x)) in fs.iter().enumerate() { s.drop_at(x, *ft); if l.boxed[i][j] { s.free(x.0.clone(), *ft) } });
        }
        self.s(S::Ret(None)); self.end(id, ps, UNIT);
    }
    fn copy_to(&mut self, d: &Ad, s: &Ad, t: Ty) { if self.ck.is_copy(t) { return self.mv(d, s, t) } let f = self.func(Key::Copy(t)); let (d, s) = (self.ptr(d), self.ptr(s)); self.call(f, vec![d, s], None); }
    fn glue_copy(&mut self, id: u32, t: Ty) {
        let mut ps = self.begin(UNIT); let (d, p) = (self.reg(V::Ptr), self.reg(V::Ptr)); let z = self.ck.layout(t).size; ps.push((V::Ptr, PAttr::Sret, z)); ps.push((V::Ptr, PAttr::Read, z));
        let (da, a) = (Ad(E::R(d), 0), Ad(E::R(p), 0));
        if let Some(f) = self.method(t, "copy") { if self.ck.layout(t).s.is_some() { let v = self.ck.layout(t).s.unwrap(); let r = self.call(f, vec![E::R(p)], Some(v)); self.store(v, &da, r, 0) } else { self.call(f, vec![E::R(d), E::R(p)], None); } }
        else if let TyK::Array(e, n) = &*t.k() { let z = self.ck.layout(*e).size; self.array_loop(*n, &mut |s, i| { let (x, y) = (s.gep(E::R(d), i.clone(), z), s.gep(E::R(p), i, z)); s.copy_to(&x, &y, *e) }) }
        else if self.ck.find_method(t, "drop").is_some() {
            let n = self.ck.ty_s(t); let sp = self.ck.adts[t.adt().unwrap().0 as usize].decl.name_span;
            self.ck.err(Diag::new("E0302", sp, format!("`{n}` owns a resource, so it cannot be copied automatically")).note(format!("a copy was requested somewhere; add `fn copy(self) -> {n}` if copying makes sense")));
        }
        else if self.ck.variants(t).is_some() { self.each(t, &a, &mut |s, i, fs| { let fs = fs.to_vec(); s.set_variant(&da, t, i as u32, &mut |s, j, x| s.copy_to(x, &fs[j].1, fs[j].0)) }) }
        else { let l = self.ck.layout(t); self.each(t, &a, &mut |s, _, fs| for (j, (ft, x)) in fs.iter().enumerate() { let f = s.at(&da, l.offs[0][j]); let f = if l.boxed[0][j] { let p = s.alloc(*ft); s.store(V::Ptr, &f, p.clone(), 0); Ad(p, 0) } else { f }; s.copy_to(&f, x, *ft) }) }
        self.s(S::Ret(None)); self.end(id, ps, UNIT);
    }
    fn opnd(&mut self, a: &Ad, t: Ty) -> Sv { if self.by_value(t) { let v = self.ck.layout(t).s.unwrap(); Sv::Val(self.load(v, a, 0)) } else { Sv::At(a.clone()) } }
    fn glue_cmp(&mut self, id: u32, t: Ty, eq: bool) {
        let mut ps = self.begin(BOOL); let (p, q) = (self.reg(V::Ptr), self.reg(V::Ptr)); let z = self.ck.layout(t).size; ps.push((V::Ptr, PAttr::Read, z)); ps.push((V::Ptr, PAttr::Read, z));
        let (a, c) = (Ad(E::R(p), 0), Ad(E::R(q), 0));
        let ret = |v: i64| S::Ret(Some(E::I(V::I8, v)));
        if let Some(f) = self.method(t, if eq { "equals" } else { "less" }) { let (x, y) = if self.by_value(t) { let v = self.ck.layout(t).s.unwrap(); (self.load(v, &a, 0), self.load(v, &c, 0)) } else { (E::R(p), E::R(q)) }; let r = self.call(f, vec![x, y], Some(V::I8)); self.s(S::Ret(Some(r))) }
        else if let TyK::Array(e, n) = &*t.k() { let z = self.ck.layout(*e).size; self.array_loop(*n, &mut |s, i| { let (x, y) = (s.gep(E::R(p), i.clone(), z), s.gep(E::R(q), i, z)); let (x, y) = (s.opnd(&x, *e), s.opnd(&y, *e)); let r = s.compare(BinOp::Eq, *e, x, y); s.s(S::If(r, vec![], vec![ret(0)])) }); self.s(ret(1)) }
        else if eq {
            let c2 = c.clone();
            self.each(t, &a, &mut |s, i, fs| {
                let sv = Sv::At(c2.clone());
                if s.ck.variants(t).is_some() { let k = s.is_variant(&sv, t, i as u32); if k != E::I(V::I8, 1) { s.s(S::If(k, vec![], vec![ret(0)])) } }
                for (j, (ft, x)) in fs.iter().enumerate() {
                    let y = if s.ck.variants(t).is_some() { match s.payload(&sv, t, i as u32, j) { Sv::At(a) => a, v => s.sv_ad(v, *ft) } } else { match s.field_sv(&sv, t, j) { Sv::At(a) => a, _ => unreachable!() } };
                    let (x, y) = (s.opnd(x, *ft), s.opnd(&y, *ft)); let r = s.compare(BinOp::Eq, *ft, x, y); s.s(S::If(r, vec![], vec![ret(0)]))
                }
                s.s(ret(1));
            });
            self.s(ret(0));
        } else {
            self.each(t, &a, &mut |s, _, fs| for (j, (ft, x)) in fs.iter().enumerate() {
                let Sv::At(y) = s.field_sv(&Sv::At(c.clone()), t, j) else { unreachable!() };
                let (x, y) = (s.opnd(x, *ft), s.opnd(&y, *ft));
                let r = s.compare(BinOp::Lt, *ft, x.clone(), y.clone()); s.s(S::If(r, vec![ret(1)], vec![]));
                let r = s.compare(BinOp::Lt, *ft, y, x); s.s(S::If(r, vec![ret(0)], vec![]));
            });
            self.s(ret(0));
        }
        self.end(id, ps, BOOL);
    }
    fn glue_hash(&mut self, id: u32, t: Ty) {
        let mut ps = self.begin(INT); let p = self.reg(V::Ptr); ps.push((V::Ptr, PAttr::Read, self.ck.layout(t).size));
        if let Some(f) = self.method(t, "hash_value") { let r = self.call(f, vec![E::R(p)], Some(V::I64)); self.s(S::Ret(Some(r))); return self.end(id, ps, INT) }
        let h = self.reg(V::I64); self.s(S::Set(h, int(17)));
        let mix = self.rt("hash_mix");
        if let TyK::Array(e, n) = &*t.k() { let z = self.ck.layout(*e).size; self.array_loop(*n, &mut |s, i| { let x = s.gep(E::R(p), i, z); let x = s.opnd(&x, *e); let v = s.hash(*e, x); let r = s.call(mix, vec![E::R(h), v], Some(V::I64)); s.s(S::Set(h, r)) }) }
        else { self.each(t, &Ad(E::R(p), 0), &mut |s, i, fs| { let r = s.call(mix, vec![E::R(h), int(i as i64)], Some(V::I64)); s.s(S::Set(h, r)); for (ft, x) in fs { let x = s.opnd(x, *ft); let v = s.hash(*ft, x); let r = s.call(mix, vec![E::R(h), v], Some(V::I64)); s.s(S::Set(h, r)) } }) }
        self.s(S::Ret(Some(E::R(h)))); self.end(id, ps, INT);
    }
    fn glue_show(&mut self, id: u32, t: Ty) {
        let mut ps = self.begin(UNIT); let (p, out) = (self.reg(V::Ptr), self.reg(V::Ptr)); ps.push((V::Ptr, PAttr::Read, self.ck.layout(t).size)); ps.push((V::Ptr, PAttr::Mut, 24));
        let out = E::R(out); let a = Ad(E::R(p), 0); let st = self.ck.str_();
        let inner = |s: &mut Self, t: Ty, x: &Ad, out: E| { let x = s.opnd(x, t); s.show_in(t, x, out) };
        let t0 = t.strip();
        if let TyK::Ref(_) = &*t.k() { let q = self.load(V::Ptr, &a, 0); inner(self, t0, &Ad(q, 0), out); }
        else if let Some(f) = self.method(t, "show_into") { let x = if self.by_value(t) { let v = self.ck.layout(t).s.unwrap(); self.load(v, &a, 0) } else { E::R(p) }; self.call(f, vec![x, out], None); }
        else if let Some(f) = self.method(t, "show") { let d = self.slot(st); let q = self.ptr(&d); let x = if self.by_value(t) { let v = self.ck.layout(t).s.unwrap(); self.load(v, &a, 0) } else { E::R(p) }; self.call(f, vec![q, x], None); self.show(st, Sv::At(d.clone()), &Spec::default(), out); self.drop_at(&d, st) }
        else if t == UNIT { self.lit("()", out) }
        else if let TyK::Ptr(_) = &*t.k() { self.lit("Ptr", out) }
        else if let TyK::Array(e, n) = &*t.k() { let z = self.ck.layout(*e).size; self.lit("[", out.clone()); self.array_loop(*n, &mut |s, i| { let c = s.sub(|s| s.lit(", ", out.clone())); s.s(S::If(cmp(Cmp::Ne, V::I64, i.clone(), int(0)), c, vec![])); let x = s.gep(E::R(p), i, z); inner(s, *e, &x, out.clone()) }); self.lit("]", out) }
        else {
            let names: Vec<(String, Vec<Option<String>>)> = match t.adt() {
                None => vec![(String::new(), vec![None; self.ck.fields(t, 0).len()])],
                Some((a, _)) => match &self.ck.adts[a as usize].kind { AdtKind::Struct(f) => vec![(self.ck.adts[a as usize].name.clone(), f.iter().map(|f| Some(f.name.clone())).collect())], AdtKind::Enum(v) => v.iter().map(|v| (v.name.clone(), v.fields.iter().map(|_| None).collect())).collect() },
            };
            let wrap = t.adt().is_some_and(|a| a.0 == self.ck.l_opt);
            self.each(t, &a, &mut |s, i, fs| {
                let (n, f) = &names[i];
                if wrap && i == 1 { return inner(s, fs[0].0, &fs[0].1, out.clone()) }
                if fs.is_empty() { return s.lit(n, out.clone()) }
                for (j, (ft, x)) in fs.iter().enumerate() { let l = format!("{}{}", if j == 0 { format!("{n}(") } else { ", ".into() }, f[j].as_ref().map_or(String::new(), |f| format!("{f}: "))); s.lit(&l, out.clone()); inner(s, *ft, x, out.clone()) }
                s.lit(")", out.clone());
            });
        }
        self.s(S::Ret(None)); self.end(id, ps, UNIT);
    }
}
fn mutates(e: &TE) -> bool { if let TK::Call(_, a, _) = &e.k { if a.iter().any(|a| a.conv == Conv::Mut) { return true } } let mut r = false; children(e, &mut |c| r |= mutates(c)); r }
fn has_call(e: &TE) -> bool { if matches!(e.k, TK::Call(..) | TK::Closure(_) | TK::Block(..) | TK::Print(..)) { return true } let mut r = false; children(e, &mut |c| r |= has_call(c)); r }
