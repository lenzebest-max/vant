//! WebAssembly backend. It writes the module directly and needs no other tools,
//! so the compiler itself can run in a browser.
use crate::{ir::*, layout::vsize};
use std::collections::HashMap;

const STACK: u32 = 1 << 20;
fn u(o: &mut Vec<u8>, mut n: u64) { loop { let b = (n & 127) as u8; n >>= 7; if n == 0 { o.push(b); return } o.push(b | 128) } }
fn s(o: &mut Vec<u8>, mut n: i64) { loop { let b = (n & 127) as u8; n >>= 7; if n == 0 && b & 64 == 0 || n == -1 && b & 64 != 0 { o.push(b); return } o.push(b | 128) } }
fn name(o: &mut Vec<u8>, n: &str) { u(o, n.len() as u64); o.extend(n.bytes()) }
fn vt(v: V) -> u8 { match v { V::I8 | V::I16 | V::I32 | V::Ptr => 0x7F, V::I64 => 0x7E, V::F32 => 0x7D, V::F64 => 0x7C } }
fn section(o: &mut Vec<u8>, id: u8, b: &[u8]) { o.push(id); u(o, b.len() as u64); o.extend_from_slice(b) }
fn up(n: u32, a: u32) -> u32 { n.div_ceil(a) * a }

struct W<'a> {
    m: &'a Module, types: Vec<Vec<u8>>, data_at: Vec<u32>, heap: u32, table: Vec<u32>, tidx: HashMap<u32, u32>, err: Option<String>,
    o: Vec<u8>, f: &'a Func, depth: u32, labels: HashMap<u32, u32>, slots: Vec<u32>, fp: u32, sc: u32, frame: u32,
}
pub fn emit(m: &Module) -> Result<Vec<u8>, String> {
    if let Some(e) = m.exts.iter().find(|e| !matches!(e.lib.as_str(), "env" | "ucrtbase.dll" | "")) { return Err(format!("`{}` from {} is not available in WebAssembly: files, processes and sockets need a native program", e.name, e.lib)) }
    let mut at = STACK;
    let mut data_at = vec![];
    for d in &m.data { at = up(at, d.align.max(1)); data_at.push(at); at += (d.bytes.len() as u32).max(d.zero) }
    let heap = up(at, 16);
    let dummy = Func::default();
    let mut w = W { m, types: vec![], data_at, heap, table: vec![], tidx: HashMap::new(), err: None, o: vec![], f: &dummy, depth: 0, labels: HashMap::new(), slots: vec![], fp: 0, sc: 0, frame: 0 };
    let ext_t: Vec<u32> = m.exts.iter().map(|e| w.ty(&e.params, e.ret)).collect();
    let fn_t: Vec<u32> = m.funcs.iter().map(|f| { let p: Vec<V> = f.params.iter().map(|p| p.0).collect(); w.ty(&p, f.ret) }).collect();
    let mut codes = vec![];
    for f in &m.funcs { w.f = f; codes.push(w.func()) }
    if let Some(e) = w.err { return Err(e) }
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    let mut b = vec![]; u(&mut b, w.types.len() as u64); for t in &w.types { b.extend_from_slice(t) } section(&mut out, 1, &b);
    if !m.exts.is_empty() { b.clear(); u(&mut b, m.exts.len() as u64); for (e, t) in m.exts.iter().zip(&ext_t) { name(&mut b, "env"); name(&mut b, &e.name); b.push(0); u(&mut b, *t as u64) } section(&mut out, 2, &b); }
    b.clear(); u(&mut b, fn_t.len() as u64); for t in &fn_t { u(&mut b, *t as u64) } section(&mut out, 3, &b);
    if !w.table.is_empty() { b.clear(); b.extend([1, 0x70, 0]); u(&mut b, w.table.len() as u64 + 1); section(&mut out, 4, &b); }
    b.clear(); b.extend([1, 0]); u(&mut b, (heap.div_ceil(65536) + 1) as u64); section(&mut out, 5, &b);
    b.clear(); b.extend([1, 0x7F, 1, 0x41]); s(&mut b, STACK as i64); b.push(0x0B); section(&mut out, 6, &b);
    b.clear(); let ex: Vec<_> = m.funcs.iter().enumerate().filter(|f| f.1.export).collect();
    u(&mut b, ex.len() as u64 + 1); name(&mut b, "memory"); b.extend([2, 0]);
    for (i, f) in ex { name(&mut b, &f.name); b.push(0); u(&mut b, (m.exts.len() + i) as u64) } section(&mut out, 7, &b);
    if !w.table.is_empty() { b.clear(); b.extend([1, 0, 0x41, 1, 0x0B]); u(&mut b, w.table.len() as u64); for f in &w.table { u(&mut b, (m.exts.len() as u32 + f) as u64) } section(&mut out, 9, &b); }
    b.clear(); u(&mut b, codes.len() as u64); for c in &codes { u(&mut b, c.len() as u64); b.extend_from_slice(c) } section(&mut out, 10, &b);
    b.clear(); let ds: Vec<_> = m.data.iter().enumerate().filter(|d| d.1.bytes.iter().any(|x| *x != 0) || !d.1.relocs.is_empty()).collect();
    u(&mut b, ds.len() as u64);
    for (i, d) in ds { let mut x = d.bytes.clone(); for (off, t) in &d.relocs { let o = *off as usize; x[o..o + 4].copy_from_slice(&w.data_at[*t as usize].to_le_bytes()) } b.extend([0, 0x41]); s(&mut b, w.data_at[i] as i64); b.push(0x0B); u(&mut b, x.len() as u64); b.extend(x) }
    section(&mut out, 11, &b);
    Ok(out)
}
impl<'a> W<'a> {
    fn ty(&mut self, p: &[V], r: Option<V>) -> u32 {
        let mut t = vec![0x60]; u(&mut t, p.len() as u64); t.extend(p.iter().map(|v| vt(*v))); u(&mut t, r.is_some() as u64); t.extend(r.map(vt));
        if let Some(i) = self.types.iter().position(|x| *x == t) { return i as u32 } self.types.push(t); self.types.len() as u32 - 1
    }
    fn b(&mut self, b: u8) { self.o.push(b) }
    fn i32c(&mut self, n: i32) { self.b(0x41); s(&mut self.o, n as i64) }
    fn i64c(&mut self, n: i64) { self.b(0x42); s(&mut self.o, n) }
    fn get(&mut self, l: u32) { self.b(0x20); u(&mut self.o, l as u64) }
    fn set(&mut self, l: u32) { self.b(0x21); u(&mut self.o, l as u64) }
    fn tee(&mut self, l: u32) { self.b(0x22); u(&mut self.o, l as u64) }
    fn func(&mut self) -> Vec<u8> {
        let f = self.f;
        let n = f.regs.len() as u32;
        self.fp = n; self.sc = n + 1; self.depth = 0; self.labels.clear(); self.slots.clear(); self.o = vec![];
        let mut fr = 0; for (z, a) in &f.slots { fr = up(fr, (*a).max(1)); self.slots.push(fr); fr += z } self.frame = up(fr, 16);
        // Locals: registers, frame pointer, three 64-bit and two 32-bit scratch values.
        let mut l = vec![]; let rest: Vec<u8> = f.regs[f.params.len()..].iter().map(|v| vt(*v)).chain([0x7F, 0x7E, 0x7E, 0x7E, 0x7F, 0x7F]).collect();
        let mut runs: Vec<(u32, u8)> = vec![]; for t in rest { match runs.last_mut() { Some(r) if r.1 == t => r.0 += 1, _ => runs.push((1, t)) } }
        u(&mut l, runs.len() as u64); for (c, t) in runs { u(&mut l, c as u64); l.push(t) }
        if self.frame > 0 { self.b(0x23); self.b(0); self.i32c(self.frame as i32); self.b(0x6B); self.tee(self.fp); self.b(0x24); self.b(0) }
        self.block(&f.body);
        self.b(0); self.b(0x0B);
        l.extend(std::mem::take(&mut self.o)); l
    }
    fn block(&mut self, b: &[S]) -> bool { for x in b { if self.stmt(x) { return true } } false }
    fn leave(&mut self) { if self.frame > 0 { self.get(self.fp); self.i32c(self.frame as i32); self.b(0x6A); self.b(0x24); self.b(0) } self.b(0x0F) }
    fn mask(&mut self, v: V) { match v { V::I8 => { self.i32c(255); self.b(0x71) } V::I16 => { self.i32c(65535); self.b(0x71) } _ => {} } }
    /// Small integers are kept zero-extended; signed operations extend them first.
    fn sx(&mut self, v: V) { match v { V::I8 => self.b(0xC0), V::I16 => self.b(0xC1), _ => {} } }
    fn size(&mut self, n: &E) { if let E::I(_, n) = n { self.i32c(*n as i32) } else { self.e(n); self.b(0xA7) } }
    fn stmt(&mut self, x: &S) -> bool {
        match x {
            S::Set(r, e) => { self.e(e); self.set(*r) }
            S::Do(e) => if self.e(e) { self.b(0x1A) },
            S::Store(v, a, o, x, _) => { let o = self.addr(a, *o); self.e(x); self.b(match v { V::I8 => 0x3A, V::I16 => 0x3B, V::I32 | V::Ptr => 0x36, V::I64 => 0x37, V::F32 => 0x38, V::F64 => 0x39 }); self.b(0); u(&mut self.o, o as u64) }
            S::Copy(d, s, n) | S::Move(d, s, n) => { self.e(d); self.e(s); self.size(n); self.o.extend([0xFC, 10, 0, 0]) }
            S::Zero(d, n) => { self.e(d); self.i32c(0); self.size(n); self.o.extend([0xFC, 11, 0]) }
            S::If(c, a, b) => {
                self.e(c); self.b(0x04); self.b(0x40); self.depth += 1;
                let p = self.block(a); let mut q = false;
                if !b.is_empty() { self.b(0x05); q = self.block(b) }
                self.b(0x0B); self.depth -= 1;
                if p && q { self.b(0); return true }
            }
            S::Block(l, b) => { self.b(0x02); self.b(0x40); self.depth += 1; self.labels.insert(*l, self.depth); self.block(b); self.b(0x0B); self.depth -= 1 }
            S::Loop(l, b) => { self.b(0x03); self.b(0x40); self.depth += 1; self.labels.insert(*l, self.depth); self.block(b); self.b(0x0B); self.depth -= 1; self.b(0); return true }
            S::Br(l) => { let d = self.depth - self.labels[l]; self.b(0x0C); u(&mut self.o, d as u64); return true }
            S::Chk(r, op, v, sg, a, b, tr) => {
                let (x, y, z) = (self.sc, self.sc + 1, self.sc + 2); let small = *v != V::I64;
                let ext = |w: &mut Self| if small { if *sg { w.sx(*v) } w.b(if *sg { 0xAC } else { 0xAD }) };
                self.e(a); ext(self); self.set(x); self.e(b); ext(self); self.set(y);
                self.get(x); self.get(y); self.b(match op { Op::Add => 0x7C, Op::Sub => 0x7D, _ => 0x7E }); self.set(z);
                if small { self.get(z); self.b(0xA7); self.mask(*v); self.set(*r); self.get(*r); ext(self); self.get(z); self.b(0x52) }
                else {
                    self.get(z); self.set(*r);
                    match (op, sg) {
                        (Op::Add, true) => { self.get(x); self.get(z); self.b(0x85); self.get(y); self.get(z); self.b(0x85); self.b(0x83); self.i64c(0); self.b(0x53) }
                        (Op::Sub, true) => { self.get(x); self.get(y); self.b(0x85); self.get(x); self.get(z); self.b(0x85); self.b(0x83); self.i64c(0); self.b(0x53) }
                        (Op::Add, _) => { self.get(z); self.get(x); self.b(0x54) } (Op::Sub, _) => { self.get(x); self.get(y); self.b(0x54) }
                        (_, sg) => {
                            // Dividing the product gives the other factor back unless it overflowed.
                            self.get(x); self.b(0x50); self.b(0x04); self.b(0x7F); self.i32c(0); self.b(0x05);
                            if *sg { self.get(x); self.i64c(-1); self.b(0x51); self.b(0x04); self.b(0x7F); self.get(y); self.i64c(i64::MIN); self.b(0x51); self.b(0x05); self.get(z); self.get(x); self.b(0x7F); self.get(y); self.b(0x52); self.b(0x0B) } else { self.get(z); self.get(x); self.b(0x80); self.get(y); self.b(0x52) }
                            self.b(0x0B)
                        }
                    }
                }
                self.b(0x04); self.b(0x40); self.depth += 1; self.block(tr); self.b(0x0B); self.depth -= 1
            }
            S::Ret(e) => { match (e, self.f.ret) { (Some(e), Some(_)) => { self.e(e); } (Some(e), None) => { if self.e(e) { self.b(0x1A) } } (None, Some(v)) => self.zero(v), _ => {} } self.leave(); return true }
            S::Trap => { self.b(0); return true }
        }
        false
    }
    fn zero(&mut self, v: V) { match v { V::I64 => self.i64c(0), V::F32 => { self.b(0x43); self.o.extend([0; 4]) } V::F64 => { self.b(0x44); self.o.extend([0; 8]) } _ => self.i32c(0) } }
    fn addr(&mut self, a: &E, o: i32) -> u32 {
        if let E::Gep(p, i, k, x) = a { if let E::I(_, n) = **i { let t = n * *k as i64 + *x as i64 + o as i64; if (0..1 << 30).contains(&t) { self.e(p); return t as u32 } } }
        self.e(a); if o < 0 { self.i32c(o); self.b(0x6A); 0 } else { o as u32 }
    }
    /// Returns whether a value was left on the stack.
    fn e(&mut self, e: &E) -> bool {
        match e {
            E::I(V::I64, n) => self.i64c(*n),
            E::I(v, n) => { let n = match v { V::I8 => n & 255, V::I16 => n & 65535, _ => *n }; self.i32c(n as i32) }
            E::F(V::F32, f) => { self.b(0x43); self.o.extend((*f as f32).to_le_bytes()) } E::F(_, f) => { self.b(0x44); self.o.extend(f.to_le_bytes()) }
            E::R(r) => self.get(*r),
            E::Slot(x) => { self.get(self.fp); let o = self.slots[*x as usize]; if o > 0 { self.i32c(o as i32); self.b(0x6A) } }
            E::Data(d) => { let a = self.data_at[*d as usize]; self.i32c(a as i32) }
            E::Fn(f) => { let n = self.table.len() as u32 + 1; let i = *self.tidx.entry(*f).or_insert(n); if i == n { self.table.push(*f) } self.i32c(i as i32) }
            E::Gep(p, i, k, o) => {
                self.e(p);
                if let E::I(_, n) = **i { let t = n * *k as i64 + *o as i64; if t != 0 { self.i32c(t as i32); self.b(0x6A) } return true }
                self.e(i); self.b(0xA7); if *k != 1 { self.i32c(*k as i32); self.b(0x6C) } self.b(0x6A);
                if *o != 0 { self.i32c(*o); self.b(0x6A) }
            }
            E::Load(v, a, o, _) => { let o = self.addr(a, *o); self.b(match v { V::I8 => 0x2D, V::I16 => 0x2F, V::I32 | V::Ptr => 0x28, V::I64 => 0x29, V::F32 => 0x2A, V::F64 => 0x2B }); self.b(0); u(&mut self.o, o as u64) }
            E::Bin(Op::MulHi, _, a, b) => {
                let (x, y, t) = (self.sc, self.sc + 1, self.sc + 2); self.e(a); self.set(x); self.e(b); self.set(y);
                // hi = h1*h2 + (t >> 32) + ((l2*h1... schoolbook multiplication with 32-bit halves.
                let lo = |w: &mut Self, r| { w.get(r); w.i64c(0xFFFF_FFFF); w.b(0x83) }; let hi = |w: &mut Self, r| { w.get(r); w.i64c(32); w.b(0x88) };
                lo(self, x); lo(self, y); self.b(0x7E); self.i64c(32); self.b(0x88); hi(self, x); lo(self, y); self.b(0x7E); self.b(0x7C); self.set(t);
                lo(self, x); hi(self, y); self.b(0x7E); self.get(t); self.i64c(0xFFFF_FFFF); self.b(0x83); self.b(0x7C); self.i64c(32); self.b(0x88);
                self.get(t); self.i64c(32); self.b(0x88); self.b(0x7C); hi(self, x); hi(self, y); self.b(0x7E); self.b(0x7C)
            }
            E::Bin(op, v, a, b) => {
                let sg = matches!(op, Op::SDiv | Op::SRem | Op::AShr);
                self.e(a); if sg { self.sx(*v) } self.e(b); if sg { self.sx(*v) }
                let w = *v == V::I64;
                let c = match op {
                    Op::Add => 0x6A, Op::Sub => 0x6B, Op::Mul => 0x6C, Op::SDiv => 0x6D, Op::UDiv => 0x6E, Op::SRem => 0x6F, Op::URem => 0x70, Op::And => 0x71, Op::Or => 0x72, Op::Xor => 0x73, Op::Shl => 0x74, Op::AShr => 0x75, Op::LShr => 0x76,
                    Op::FAdd | Op::FSub | Op::FMul | Op::FDiv => { let k = match op { Op::FAdd => 0, Op::FSub => 1, Op::FMul => 2, _ => 3 }; self.b(if *v == V::F32 { 0x92 } else { 0xA0 } + k); return true }
                    Op::MulHi => unreachable!(),
                };
                self.b(if w { c + 0x12 } else { c }); if !matches!(op, Op::And | Op::Or | Op::Xor | Op::UDiv | Op::URem | Op::LShr) { self.mask(*v) }
            }
            E::Cmp(c, v, a, b) => {
                let sg = matches!(c, Cmp::SLt | Cmp::SLe | Cmp::SGt | Cmp::SGe);
                self.e(a); if sg { self.sx(*v) } self.e(b); if sg { self.sx(*v) }
                let k = match c { Cmp::Eq => 0, Cmp::Ne => 1, Cmp::SLt => 2, Cmp::ULt => 3, Cmp::SGt => 4, Cmp::UGt => 5, Cmp::SLe => 6, Cmp::ULe => 7, Cmp::SGe => 8, Cmp::UGe => 9, Cmp::FEq => 20, Cmp::FNe => 21, Cmp::FLt => 22, Cmp::FGt => 23, Cmp::FLe => 24, Cmp::FGe => 25 };
                self.b(if k >= 20 { k - 20 + if *v == V::F32 { 0x5B } else { 0x61 } } else if *v == V::I64 { 0x51 + k } else { 0x46 + k })
            }
            E::Un(x, v, a) => {
                self.e(a); let f32_ = *v == V::F32;
                match x {
                    Un::Clz | Un::Ctz | Un::Popcnt => { let k = match x { Un::Clz => 0, Un::Ctz => 1, _ => 2 }; self.b(if *v == V::I64 { 0x79 } else { 0x67 } + k) }
                    _ => { let k = match x { Un::FAbs => 0, Un::FNeg => 1, Un::Ceil => 2, Un::Floor => 3, Un::Trunc => 4, _ => 6 }; self.b(if f32_ { 0x8B } else { 0x99 } + k) }
                }
            }
            E::Conv(c, f, t, a) => {
                self.e(a);
                let (f64_, t64) = (*f == V::I64, *t == V::I64);
                match c {
                    Cv::Trunc => { if f64_ { self.b(0xA7) } self.mask(*t) }
                    Cv::ZExt => if t64 { self.b(0xAD) },
                    Cv::SExt => { self.sx(*f); if t64 { self.b(0xAC) } else { self.mask(*t) } }
                    Cv::SToF | Cv::UToF => { if *c == Cv::SToF { self.sx(*f) } let k = (*c == Cv::UToF) as u8 + if f64_ { 2 } else { 0 }; self.b(if *t == V::F32 { 0xB2 } else { 0xB7 } + k) }
                    Cv::FToS | Cv::FToU => {
                        let sm = vsize(*t) < 4; let un = (*c == Cv::FToU && !sm) as u8;
                        self.b(0xFC); self.b(un + if *f == V::F64 { 2 } else { 0 } + if t64 { 4 } else { 0 });
                        if sm {
                            let bits = vsize(*t) * 8; let (lo, hi) = if *c == Cv::FToS { (-(1i32 << (bits - 1)), (1i32 << (bits - 1)) - 1) } else { (0, (1i32 << bits) - 1) };
                            let r = self.sc + 3;
                            self.tee(r); self.i32c(lo); self.get(r); self.i32c(lo); self.b(0x4A); self.b(0x1B); self.tee(r); self.i32c(hi); self.get(r); self.i32c(hi); self.b(0x48); self.b(0x1B); self.mask(*t)
                        }
                    }
                    Cv::FCvt => self.b(if *t == V::F64 { 0xBB } else { 0xB6 }),
                    Cv::Bits => match (*f, *t) { (V::Ptr, V::I64) => self.b(0xAD), (V::I64, V::Ptr) => self.b(0xA7), (V::F32, V::I32) => self.b(0xBC), (V::F64, V::I64) => self.b(0xBD), (V::I32, V::F32) => self.b(0xBE), (V::I64, V::F64) => self.b(0xBF), _ => {} },
                }
            }
            E::Select(_, c, a, b) => { self.e(a); self.e(b); self.e(c); self.b(0x1B) }
            E::Call(t, a) => match t {
                Target::Fn(f) => { for x in a { self.e(x); } self.b(0x10); u(&mut self.o, self.m.exts.len() as u64 + *f as u64); return self.m.funcs[*f as usize].ret.is_some() }
                Target::Ext(f) => { for x in a { self.e(x); } self.b(0x10); u(&mut self.o, *f as u64); return self.m.exts[*f as usize].ret.is_some() }
                Target::Ptr(p, ps, r) => { for x in a { self.e(x); } self.e(p); let t = self.ty(ps, *r); self.b(0x11); u(&mut self.o, t as u64); self.b(0); return r.is_some() }
                Target::Builtin(n) => {
                    let p = self.sc + 3; let ld = [0x29u8, 0, 0]; let st = [0x37u8, 0, 0];
                    match *n {
                        "pages" => { self.b(0x3F); self.b(0); self.b(0xAD) }
                        "grow" => { self.e(&a[0]); self.b(0xA7); self.b(0x40); self.b(0); self.b(0xAC) }
                        "heap_base" => self.i64c(self.heap as i64),
                        // There are no threads on this target, so plain memory access is enough.
                        "atomic_load" => { self.e(&a[0]); self.b(0xA7); self.o.extend(ld) }
                        "atomic_store" => { self.e(&a[0]); self.b(0xA7); self.e(&a[1]); self.o.extend(st); self.i64c(0) }
                        "atomic_add" => { let (x, y) = (self.sc, self.sc + 1); self.e(&a[1]); self.set(y); self.e(&a[0]); self.b(0xA7); self.tee(p); self.get(p); self.o.extend(ld); self.tee(x); self.get(y); self.b(0x7C); self.o.extend(st); self.get(x) }
                        "atomic_cas" => { let (x, y, z) = (self.sc, self.sc + 1, self.sc + 2); self.e(&a[1]); self.set(y); self.e(&a[2]); self.set(z); self.e(&a[0]); self.b(0xA7); self.tee(p); self.o.extend(ld); self.tee(x); self.get(y); self.b(0x51); self.b(0x04); self.b(0x40); self.get(p); self.get(z); self.o.extend(st); self.b(0x0B); self.get(x) }
                        x => { self.err = Some(format!("`{x}` is not available in WebAssembly")); self.i64c(0) }
                    }
                }
            },
        }
        true
    }
}
