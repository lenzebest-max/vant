//! LLVM backend: prints textual IR, which `opt` and `llc` turn into an object file.
use crate::ir::*;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq)]
pub enum Os { Windows, Linux }
struct G<'a> { m: &'a Module, o: String, n: u32, regs: &'a [V], os: Os }
fn t(v: V) -> &'static str { match v { V::I8 => "i8", V::I16 => "i16", V::I32 => "i32", V::I64 => "i64", V::F32 => "float", V::F64 => "double", V::Ptr => "ptr" } }
fn bits(v: V) -> u32 { crate::layout::vsize(v) * 8 }

pub fn emit(m: &Module, os: Os) -> String {
    let mut g = G { m, o: String::with_capacity(1 << 20), n: 0, regs: &[], os };
    let o = &mut g.o;
    match os {
        Os::Windows => o.push_str("target datalayout = \"e-m:w-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128\"\ntarget triple = \"x86_64-pc-windows-gnu\"\n"),
        Os::Linux => o.push_str("target datalayout = \"e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128\"\ntarget triple = \"x86_64-unknown-linux-gnu\"\n"),
    }
    for (i, d) in m.data.iter().enumerate() {
        let kind = if d.writable { "global" } else { "unnamed_addr constant" };
        if d.zero > 0 { let _ = writeln!(o, "@d{i} = internal {kind} [{} x i8] zeroinitializer, align {}", d.zero, d.align.max(1)); continue }
        if d.relocs.is_empty() { let _ = write!(o, "@d{i} = internal {kind} [{} x i8] ", d.bytes.len()); cstr(o, &d.bytes); let _ = writeln!(o, ", align {}", d.align.max(1)); continue }
        let (mut ty, mut val) = (String::from("<{ "), String::from("<{ "));
        let mut at = 0;
        let mut rel = d.relocs.clone(); rel.sort();
        let raw = |ty: &mut String, val: &mut String, b: &[u8]| if !b.is_empty() { let _ = write!(ty, "[{} x i8], ", b.len()); let _ = write!(val, "[{} x i8] ", b.len()); cstr(val, b); val.push_str(", ") };
        for (off, sym) in rel { raw(&mut ty, &mut val, &d.bytes[at..off as usize]); ty.push_str("ptr, "); let _ = write!(val, "ptr @d{sym}, "); at = off as usize + 8 }
        raw(&mut ty, &mut val, &d.bytes[at..]);
        let _ = writeln!(o, "@d{i} = internal {kind} {} }}> {} }}>, align {}", &ty[..ty.len() - 2], &val[..val.len() - 2], d.align.max(1));
    }
    for (i, e) in m.exts.iter().enumerate() {
        let _ = i;
        let p: Vec<_> = e.params.iter().map(|p| t(*p)).collect();
        if m.exts[..i].iter().any(|x| x.name == e.name) { continue }
        let _ = writeln!(o, "declare {}{} @{}({}) nounwind", if os == Os::Windows { "dllimport " } else { "" }, e.ret.map_or("void", t), e.name, p.join(", "));
    }
    for (i, f) in m.funcs.iter().enumerate() { g.func(i, f) }
    g.o.push_str("attributes #0 = { nounwind }\n!0 = !{!\"vant\"}\n!1 = !{!\"header\", !0}\n!2 = !{!\"data\", !0}\n!3 = !{!1, !1, i64 0}\n!4 = !{!2, !2, i64 0}\n");
    g.o
}
fn cstr(o: &mut String, b: &[u8]) { o.push_str("c\""); for c in b { if c.is_ascii_graphic() && *c != b'"' && *c != b'\\' || *c == b' ' { o.push(*c as char) } else { let _ = write!(o, "\\{c:02X}"); } } o.push('"') }

impl<'a> G<'a> {
    fn sym(&self, i: u32) -> String { let f = &self.m.funcs[i as usize]; if f.export { format!("@{}", f.name) } else { format!("@f{i}") } }
    fn func(&mut self, i: usize, f: &'a Func) {
        self.regs = &f.regs; self.n = 0;
        let ps: Vec<String> = f.params.iter().enumerate().map(|(i, (v, a, size))| {
            let d = if *size > 0 { format!(" dereferenceable({size})") } else { String::new() };
            let a = match a { PAttr::None => String::new(), PAttr::Read => format!(" noalias noundef nonnull readonly{d}"), PAttr::Mut => format!(" noalias noundef nonnull{d}"), PAttr::Sret => format!(" noalias noundef nonnull writable{d}") };
            format!("{}{a} %p{i}", t(*v))
        }).collect();
        let mut at = String::from("nounwind");
        if f.noinline || f.cold { at += " noinline" }
        if f.inline { at += " alwaysinline" }
        if f.cold { at += " cold" }
        if f.noret { at += " noreturn" }
        if f.alloc { at += " allocsize(0) allockind(\"alloc,uninitialized\")" }
        let _ = writeln!(self.o, "; {}\ndefine {}{}{} {}({}) {at} {{", f.name, if f.export { "" } else { "internal " }, if f.alloc { "noalias nonnull " } else { "" }, f.ret.map_or("void", t), self.sym(i as u32), ps.join(", "));
        for (i, r) in f.regs.iter().enumerate() { let _ = writeln!(self.o, "  %r{i} = alloca {}", t(*r)); }
        for (i, s) in f.slots.iter().enumerate() { let _ = writeln!(self.o, "  %s{i} = alloca [{} x i8], align {}", s.0, s.1.max(1)); }
        for (i, p) in f.params.iter().enumerate() { let _ = writeln!(self.o, "  store {} %p{i}, ptr %r{i}", t(p.0)); }
        if !self.block(&f.body, f) { self.o.push_str("  unreachable\n") }
        self.o.push_str("}\n");
    }
    fn tmp(&mut self) -> String { self.n += 1; format!("%t{}", self.n) }
    fn lab(&mut self) -> u32 { self.n += 1; self.n }
    /// Returns true when control cannot fall out of the end.
    fn block(&mut self, b: &[S], f: &Func) -> bool { for s in b { if self.stmt(s, f) { return true } } false }
    fn stmt(&mut self, s: &S, f: &Func) -> bool {
        match s {
            S::Set(r, e) => { let v = self.e(e); let ty = t(self.regs[*r as usize]); let _ = writeln!(self.o, "  store {ty} {v}, ptr %r{r}"); }
            S::Do(e) => { self.e(e); }
            S::Store(v, a, off, x, tag) => { let x = self.e(x); let p = self.addr(a, *off); let m = self.meta(*tag); let _ = writeln!(self.o, "  store {} {x}, ptr {p}{m}", t(*v)); }
            S::Copy(d, s, n) => { let (d, s, n) = (self.e(d), self.e(s), self.e(n)); self.o.push_str(&format!("  call void @llvm.memcpy.p0.p0.i64(ptr {d}, ptr {s}, i64 {n}, i1 false)\n")) }
            S::Move(d, s, n) => { let (d, s, n) = (self.e(d), self.e(s), self.e(n)); self.o.push_str(&format!("  call void @llvm.memmove.p0.p0.i64(ptr {d}, ptr {s}, i64 {n}, i1 false)\n")) }
            S::Zero(d, n) => { let (d, n) = (self.e(d), self.e(n)); self.o.push_str(&format!("  call void @llvm.memset.p0.i64(ptr {d}, i8 0, i64 {n}, i1 false)\n")) }
            S::If(c, a, b) => {
                let c = self.cond(c);
                let (la, lb, le) = (self.lab(), self.lab(), self.lab());
                let _ = writeln!(self.o, "  br i1 {c}, label %l{la}, label %l{}", if b.is_empty() { le } else { lb });
                let _ = writeln!(self.o, "l{la}:");
                let x = self.block(a, f); if !x { let _ = writeln!(self.o, "  br label %l{le}"); }
                let mut y = false;
                if !b.is_empty() { let _ = writeln!(self.o, "l{lb}:"); y = self.block(b, f); if !y { let _ = writeln!(self.o, "  br label %l{le}"); } }
                if x && y { return true }
                let _ = writeln!(self.o, "l{le}:");
            }
            S::Block(l, b) => { let x = self.block(b, f); let used = uses(b, *l); if !x { let _ = writeln!(self.o, "  br label %b{l}"); } if x && !used { return true } let _ = writeln!(self.o, "b{l}:"); }
            S::Loop(l, b) => { let _ = writeln!(self.o, "  br label %b{l}\nb{l}:"); if !self.block(b, f) { self.o.push_str("  unreachable\n") } return true }
            S::Br(l) => { let _ = writeln!(self.o, "  br label %b{l}"); return true }
            S::Chk(r, op, v, sg, a, b, tr) => {
                let (a, b) = (self.e(a), self.e(b)); let ty = t(*v);
                let n = format!("llvm.{}{}.with.overflow.{ty}", if *sg { 's' } else { 'u' }, match op { Op::Add => "add", Op::Sub => "sub", _ => "mul" });
                let (x, y, z) = (self.tmp(), self.tmp(), self.tmp());
                let _ = writeln!(self.o, "  {x} = call {{ {ty}, i1 }} @{n}({ty} {a}, {ty} {b})\n  {y} = extractvalue {{ {ty}, i1 }} {x}, 0\n  {z} = extractvalue {{ {ty}, i1 }} {x}, 1\n  store {ty} {y}, ptr %r{r}");
                let (la, le) = (self.lab(), self.lab());
                let _ = writeln!(self.o, "  br i1 {z}, label %l{la}, label %l{le}\nl{la}:");
                if !self.block(tr, f) { let _ = writeln!(self.o, "  br label %l{le}"); }
                let _ = writeln!(self.o, "l{le}:");
            }
            S::Ret(None) => { let _ = match f.ret { None => writeln!(self.o, "  ret void"), Some(v) => writeln!(self.o, "  ret {} undef", t(v)) }; return true }
            S::Ret(Some(e)) => { let v = self.e(e); let _ = match f.ret { Some(r) => writeln!(self.o, "  ret {} {v}", t(r)), None => writeln!(self.o, "  ret void") }; return true }
            S::Trap => { self.o.push_str("  unreachable\n"); return true }
        }
        false
    }
    fn meta(&self, tag: u8) -> &'static str { match tag { 1 => ", !tbaa !3", 2 => ", !tbaa !4", 3 => ", align 1", _ => "" } }
    fn addr(&mut self, a: &E, off: i32) -> String { let p = self.e(a); if off == 0 { return p } let r = self.tmp(); let _ = writeln!(self.o, "  {r} = getelementptr inbounds i8, ptr {p}, i64 {off}"); r }
    fn cond(&mut self, e: &E) -> String {
        if let E::Cmp(..) = e { return self.cmp(e) }
        if let E::Bin(Op::Xor, V::I8, a, b) = e { if **b == E::I(V::I8, 1) { let c = self.cond(a); let r = self.tmp(); let _ = writeln!(self.o, "  {r} = xor i1 {c}, true"); return r } }
        let v = self.e(e); let r = self.tmp(); let _ = writeln!(self.o, "  {r} = icmp ne i8 {v}, 0"); r
    }
    fn cmp(&mut self, e: &E) -> String {
        let E::Cmp(c, v, a, b) = e else { unreachable!() };
        let (a, b) = (self.e(a), self.e(b));
        let r = self.tmp();
        let op = match c { Cmp::Eq => "icmp eq", Cmp::Ne => "icmp ne", Cmp::SLt => "icmp slt", Cmp::SLe => "icmp sle", Cmp::SGt => "icmp sgt", Cmp::SGe => "icmp sge", Cmp::ULt => "icmp ult", Cmp::ULe => "icmp ule", Cmp::UGt => "icmp ugt", Cmp::UGe => "icmp uge", Cmp::FEq => "fcmp oeq", Cmp::FNe => "fcmp une", Cmp::FLt => "fcmp olt", Cmp::FLe => "fcmp ole", Cmp::FGt => "fcmp ogt", Cmp::FGe => "fcmp oge" };
        let _ = writeln!(self.o, "  {r} = {op} {} {a}, {b}", t(*v)); r
    }
    fn e(&mut self, e: &E) -> String {
        match e {
            E::I(V::Ptr, 0) => "null".into(),
            E::I(V::Ptr, n) => format!("inttoptr (i64 {n} to ptr)"),
            E::I(v, n) => { let b = bits(*v); format!("{}", n << (64 - b) >> (64 - b)) }
            E::F(V::F32, f) => format!("0x{:016X}", (*f as f32 as f64).to_bits()),
            E::F(_, f) => format!("0x{:016X}", f.to_bits()),
            E::R(r) => { let x = self.tmp(); let ty = t(self.regs[*r as usize]); let _ = writeln!(self.o, "  {x} = load {ty}, ptr %r{r}"); x }
            E::Slot(s) => format!("%s{s}"), E::Data(d) => format!("@d{d}"), E::Fn(f) => self.sym(*f),
            E::Gep(p, i, s, o) => {
                let p = self.e(p);
                if let E::I(_, n) = **i { let n = n * *s as i64 + *o as i64; if n == 0 { return p } let r = self.tmp(); let _ = writeln!(self.o, "  {r} = getelementptr inbounds i8, ptr {p}, i64 {n}"); return r }
                let i = self.e(i); let r = self.tmp();
                let ty = match s { 1 => "i8".into(), 2 => "i16".into(), 4 => "i32".into(), 8 => "i64".into(), n => format!("[{n} x i8]") };
                let _ = writeln!(self.o, "  {r} = getelementptr inbounds {ty}, ptr {p}, i64 {i}");
                if *o != 0 { let q = self.tmp(); let _ = writeln!(self.o, "  {q} = getelementptr inbounds i8, ptr {r}, i64 {o}"); return q }
                r
            }
            E::Load(v, a, o, tag) => { let p = self.addr(a, *o); let r = self.tmp(); let m = self.meta(*tag); let _ = writeln!(self.o, "  {r} = load {}, ptr {p}{m}", t(*v)); r }
            E::Bin(Op::MulHi, _, a, b) => {
                let (a, b) = (self.e(a), self.e(b)); let (x, y, z, w, r) = (self.tmp(), self.tmp(), self.tmp(), self.tmp(), self.tmp());
                let _ = writeln!(self.o, "  {x} = zext i64 {a} to i128\n  {y} = zext i64 {b} to i128\n  {z} = mul i128 {x}, {y}\n  {w} = lshr i128 {z}, 64\n  {r} = trunc i128 {w} to i64"); r
            }
            E::Bin(op, v, a, b) => {
                let (a, b) = (self.e(a), self.e(b)); let r = self.tmp();
                let n = match op { Op::Add => "add", Op::Sub => "sub", Op::Mul => "mul", Op::SDiv => "sdiv", Op::UDiv => "udiv", Op::SRem => "srem", Op::URem => "urem", Op::And => "and", Op::Or => "or", Op::Xor => "xor", Op::Shl => "shl", Op::LShr => "lshr", Op::AShr => "ashr", Op::FAdd => "fadd", Op::FSub => "fsub", Op::FMul => "fmul", Op::FDiv => "fdiv", Op::MulHi => unreachable!() };
                let _ = writeln!(self.o, "  {r} = {n} {} {a}, {b}", t(*v)); r
            }
            E::Cmp(..) => { let c = self.cmp(e); let r = self.tmp(); let _ = writeln!(self.o, "  {r} = zext i1 {c} to i8"); r }
            E::Un(Un::FNeg, v, a) => { let a = self.e(a); let r = self.tmp(); let _ = writeln!(self.o, "  {r} = fneg {} {a}", t(*v)); r }
            E::Un(u, v, a) => {
                let a = self.e(a); let r = self.tmp(); let ty = t(*v); let s = match v { V::F64 => "f64", V::F32 => "f32", _ => ty };
                let n = match u { Un::Sqrt => "sqrt", Un::Floor => "floor", Un::Ceil => "ceil", Un::Trunc => "trunc", Un::FAbs => "fabs", Un::Clz => "ctlz", Un::Ctz => "cttz", _ => "ctpop" };
                let x = if matches!(u, Un::Clz | Un::Ctz) { ", i1 false" } else { "" };
                let _ = writeln!(self.o, "  {r} = call {ty} @llvm.{n}.{s}({ty} {a}{x})"); r
            }
            E::Conv(c, f, to, a) => {
                let a = self.e(a); let r = self.tmp(); let (ft, tt) = (t(*f), t(*to));
                let op = match c {
                    Cv::Trunc => "trunc", Cv::ZExt => "zext", Cv::SExt => "sext", Cv::SToF => "sitofp", Cv::UToF => "uitofp",
                    Cv::FCvt => if *to == V::F64 { "fpext" } else { "fptrunc" },
                    Cv::Bits => if *f == V::Ptr { "ptrtoint" } else if *to == V::Ptr { "inttoptr" } else { "bitcast" },
                    Cv::FToS | Cv::FToU => { let s = if *f == V::F64 { "f64" } else { "f32" }; let _ = writeln!(self.o, "  {r} = call {tt} @llvm.fpto{}i.sat.{tt}.{s}({ft} {a})", if *c == Cv::FToS { 's' } else { 'u' }); return r }
                };
                let _ = writeln!(self.o, "  {r} = {op} {ft} {a} to {tt}"); r
            }
            E::Select(v, c, a, b) => { let c = self.cond(c); let (a, b) = (self.e(a), self.e(b)); let r = self.tmp(); let ty = t(*v); let _ = writeln!(self.o, "  {r} = select i1 {c}, {ty} {a}, {ty} {b}"); r }
            E::Call(tg, a) => self.call(tg, a),
        }
    }
    fn call(&mut self, tg: &Target, a: &[E]) -> String {
        let v: Vec<String> = a.iter().map(|x| self.e(x)).collect();
        let (ret, callee, tys): (Option<V>, String, Vec<V>) = match tg {
            Target::Fn(f) => { let x = &self.m.funcs[*f as usize]; (x.ret, self.sym(*f), x.params.iter().map(|p| p.0).collect()) }
            Target::Ext(x) => { let x = &self.m.exts[*x as usize]; (x.ret, format!("@{}", x.name), x.params.clone()) }
            Target::Ptr(p, ps, r) => { let p = self.e(p); (*r, p, ps.clone()) }
            Target::Builtin(n) => {
                let r = self.tmp();
                let o = &mut self.o;
                let p = |o: &mut String, x: &str| { let _ = writeln!(o, "  {r}p = inttoptr i64 {x} to ptr"); format!("{r}p") };
                match *n {
                    "atomic_add" => { let q = p(o, &v[0]); let _ = writeln!(o, "  {r} = atomicrmw add ptr {q}, i64 {} seq_cst", v[1]); }
                    "atomic_load" => { let q = p(o, &v[0]); let _ = writeln!(o, "  {r} = load atomic i64, ptr {q} seq_cst, align 8"); }
                    "atomic_store" => { let q = p(o, &v[0]); let _ = writeln!(o, "  store atomic i64 {}, ptr {q} seq_cst, align 8", v[1]); }
                    "atomic_cas" => { let q = p(o, &v[0]); let _ = writeln!(o, "  {r}c = cmpxchg ptr {q}, i64 {}, i64 {} seq_cst seq_cst\n  {r} = extractvalue {{ i64, i1 }} {r}c, 0", v[1], v[2]); }
                    "syscall" => {
                        let regs = ["{rax}", "{rdi}", "{rsi}", "{rdx}", "{r10}", "{r8}", "{r9}"];
                        let c: Vec<_> = regs[..v.len()].iter().map(|r| format!("\"{r}\"").replace('"', "")).collect();
                        let args: Vec<_> = v.iter().map(|x| format!("i64 {x}")).collect();
                        let _ = writeln!(o, "  {r} = call i64 asm sideeffect \"syscall\", \"={{rax}},{},~{{rcx}},~{{r11}},~{{memory}}\"({})", c.join(","), args.join(", "));
                    }
                    _ => { let _ = writeln!(o, "  {r} = add i64 0, 0"); }
                }
                return r;
            }
        };
        let args: Vec<_> = v.iter().zip(&tys).map(|(v, x)| format!("{} {v}", t(*x))).collect();
        let _ = self.os;
        match ret { Some(r) => { let x = self.tmp(); let _ = writeln!(self.o, "  {x} = call {} {callee}({}) #0", t(r), args.join(", ")); x } None => { let _ = writeln!(self.o, "  call void {callee}({}) #0", args.join(", ")); String::new() } }
    }
}
fn uses(b: &[S], l: u32) -> bool { let mut r = false; visit(b, &mut |s| if let S::Br(x) = s { r |= *x == l }); r }
