//! Cranelift backend: compiles much faster than LLVM and is used for development builds.
use crate::{build::libs, driver::Target, ir::{self, Cmp, Cv, E, Func, Op, S, Un, V}, link};
use cranelift_codegen::{Context, ir::{self as c, AbiParam, InstBuilder, MemFlagsData, Signature, StackSlotData, StackSlotKind, TrapCode, Value, condcodes::{FloatCC, IntCC}, types}, isa::{self, CallConv, OwnedTargetIsa}, settings::{self, Configurable}};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, DataId, FuncId, Linkage, Module as _};
use cranelift_object::{ObjectBuilder, ObjectModule};
use std::{collections::HashMap, sync::atomic::{AtomicUsize, Ordering}};

fn t(v: V) -> c::Type { match v { V::I8 => types::I8, V::I16 => types::I16, V::I32 => types::I32, V::I64 | V::Ptr => types::I64, V::F32 => types::F32, V::F64 => types::F64 } }
fn sig(cc: CallConv, p: impl Iterator<Item = V>, r: Option<V>) -> Signature { let mut s = Signature::new(cc); s.params.extend(p.map(|v| AbiParam::new(t(v)))); s.returns.extend(r.map(|v| AbiParam::new(t(v)))); s }
fn fl() -> MemFlagsData { MemFlagsData::trusted() }

struct Ids { funcs: Vec<FuncId>, exts: Vec<FuncId>, data: Vec<DataId>, mem: [FuncId; 3], sys: Option<FuncId> }

pub fn compile(m: &ir::Module, target: Target, gui: bool) -> Result<(Vec<u8>, link::Symbols), String> {
    let mut b = settings::builder();
    for (k, v) in [("opt_level", "none"), ("regalloc_algorithm", "backtracking"), ("enable_verifier", "false"), ("is_pic", "false"), ("enable_probestack", "true"), ("probestack_strategy", "inline"), ("unwind_info", "false")] { b.set(k, v).map_err(|e| e.to_string())?; }
    let triple = if target == Target::Linux { "x86_64-unknown-linux-gnu" } else { "x86_64-pc-windows-gnu" };
    let mut ib = isa::lookup_by_name(triple).map_err(|e| e.to_string())?;
    ib.enable("nehalem").map_err(|e| e.to_string())?;
    let isa: OwnedTargetIsa = ib.finish(settings::Flags::new(b)).map_err(|e| e.to_string())?;
    let cc = isa.default_call_conv();
    let mut om = ObjectModule::new(ObjectBuilder::new(isa.clone(), "vant", cranelift_module::default_libcall_names()).map_err(|e| e.to_string())?);
    let er = |e: cranelift_module::ModuleError| e.to_string();
    let mut ids = Ids { funcs: vec![], exts: vec![], data: vec![], mem: [FuncId::from_u32(0); 3], sys: None };
    if target == Target::Linux { ids.sys = Some(om.declare_function("vant_syscall", Linkage::Import, &sig(cc, [V::I64; 7].into_iter(), Some(V::I64))).map_err(er)?) }
    for (i, n) in ["memcpy", "memmove", "memset"].iter().enumerate() {
        let s = sig(cc, [V::Ptr, V::Ptr, V::I64].into_iter().enumerate().map(|(j, v)| if i == 2 && j == 1 { V::I32 } else { v }), Some(V::Ptr));
        ids.mem[i] = om.declare_function(n, Linkage::Import, &s).map_err(er)?;
    }
    for (i, f) in m.funcs.iter().enumerate() {
        let s = sig(cc, f.params.iter().map(|p| p.0), f.ret);
        let (n, l) = if f.export { (f.name.clone(), Linkage::Export) } else { (format!("f{i}"), Linkage::Local) };
        ids.funcs.push(om.declare_function(&n, l, &s).map_err(er)?);
    }
    for e in &m.exts { let s = sig(cc, e.params.iter().copied(), e.ret); ids.exts.push(om.declare_function(&e.name, Linkage::Import, &s).map_err(er)?) }
    for (i, d) in m.data.iter().enumerate() { ids.data.push(om.declare_data(&format!("d{i}"), Linkage::Local, d.writable, false).map_err(er)?) }
    for (i, d) in m.data.iter().enumerate() {
        let mut dd = DataDescription::new();
        if d.zero > 0 { dd.define_zeroinit(d.zero as usize) } else { dd.define(d.bytes.clone().into_boxed_slice()) }
        dd.set_align(d.align.max(1) as u64);
        for (off, s) in &d.relocs { let g = om.declare_data_in_data(ids.data[*s as usize], &mut dd); dd.write_data_addr(*off, g, 0) }
        if d.zero == 0 && d.bytes.is_empty() { dd.define(vec![0].into_boxed_slice()) }
        om.define_data(ids.data[i], &dd).map_err(er)?;
    }
    // Build and compile functions on a few threads, then place them in order so that output is reproducible.
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4).min(m.funcs.len().div_ceil(40));
    let mut parts: Vec<(usize, Context)> = vec![];
    let (omr, idr, isar) = (&om, &ids, &isa);
    std::thread::scope(|s| -> Result<(), String> {
        let hs: Vec<_> = (0..threads).map(|_| s.spawn(|| -> Result<Vec<(usize, Context)>, String> {
            let mut fc = FunctionBuilderContext::new();
            let mut out = vec![];
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(f) = m.funcs.get(i) else { return Ok(out) };
                let mut cx = Context::new();
                cx.func.signature = omr.declarations().get_function_decl(idr.funcs[i]).signature.clone();
                Fb::build(&mut cx.func, &mut fc, f, m, omr, idr, cc);
                cx.compile(&**isar, &mut Default::default()).map_err(|e| format!("{}: {:?}", f.name, e.inner))?;
                out.push((i, cx));
            }
        })).collect();
        for h in hs { parts.extend(h.join().map_err(|_| "the code generator crashed")??) }
        Ok(())
    })?;
    parts.sort_by_key(|p| p.0);
    for (i, cx) in parts {
        let code = cx.compiled_code().unwrap();
        let relocs: Vec<_> = code.buffer.relocs().iter().map(|r| cranelift_module::ModuleReloc::from_mach_reloc(r, &cx.func, ids.funcs[i])).collect();
        om.define_function_bytes(ids.funcs[i], code.buffer.min_alignment as u64, code.buffer.data(), &relocs).map_err(er)?;
    }
    let obj = om.finish().emit().map_err(|e| e.to_string())?;
    if target == Target::Linux { link::elf(&obj, "_start") } else { link::pe(&obj, "_start", &libs(m), gui) }
}

struct Fb<'a, 'b> { b: FunctionBuilder<'b>, f: &'a Func, m: &'a ir::Module, om: &'a ObjectModule, ids: &'a Ids, cc: CallConv, vars: Vec<Variable>, slots: Vec<c::StackSlot>, labels: HashMap<u32, c::Block>, frefs: HashMap<FuncId, c::FuncRef>, drefs: HashMap<u32, c::GlobalValue> }
impl Fb<'_, '_> {
    fn build(func: &mut c::Function, fc: &mut FunctionBuilderContext, f: &Func, m: &ir::Module, om: &ObjectModule, ids: &Ids, cc: CallConv) {
        let mut b = FunctionBuilder::new(func, fc);
        let e = b.create_block();
        b.append_block_params_for_function_params(e);
        b.switch_to_block(e);
        let vars: Vec<Variable> = f.regs.iter().map(|r| b.declare_var(t(*r))).collect();
        let ps = b.block_params(e).to_vec();
        for (v, p) in vars.iter().zip(ps) { b.def_var(*v, p) }
        let slots = f.slots.iter().map(|s| b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, s.0, s.1.max(1).trailing_zeros() as u8))).collect();
        let mut x = Fb { b, f, m, om, ids, cc, vars, slots, labels: HashMap::new(), frefs: HashMap::new(), drefs: HashMap::new() };
        if !x.block(&f.body) { x.b.ins().trap(TrapCode::unwrap_user(1)); }
        x.b.seal_all_blocks();
        x.b.finalize(om.isa().frontend_config());
    }
    fn fref(&mut self, id: FuncId) -> c::FuncRef {
        if let Some(r) = self.frefs.get(&id) { return *r }
        let d = self.om.declarations().get_function_decl(id);
        let signature = self.b.import_signature(d.signature.clone());
        let n = self.b.func.declare_imported_user_function(c::UserExternalName { namespace: 0, index: id.as_u32() });
        let r = self.b.import_function(c::ExtFuncData { name: c::ExternalName::user(n), signature, colocated: true, patchable: false });
        self.frefs.insert(id, r); r
    }
    fn dref(&mut self, d: u32) -> c::GlobalValue {
        if let Some(r) = self.drefs.get(&d) { return *r }
        let n = self.b.func.declare_imported_user_function(c::UserExternalName { namespace: 1, index: self.ids.data[d as usize].as_u32() });
        let r = self.b.create_global_value(c::GlobalValueData::Symbol { name: c::ExternalName::user(n), offset: 0.into(), colocated: true, tls: false });
        self.drefs.insert(d, r); r
    }
    fn block(&mut self, b: &[S]) -> bool { for s in b { if self.stmt(s) { return true } } false }
    fn jump(&mut self, b: c::Block) { self.b.ins().jump(b, &[]); }
    fn stmt(&mut self, s: &S) -> bool {
        match s {
            S::Set(r, e) => { let v = self.e(e); self.b.def_var(self.vars[*r as usize], v) }
            S::Do(e) => { self.call(e); }
            S::Store(_, a, o, x, _) => { let x = self.e(x); let (a, o) = self.addr(a, *o); self.b.ins().store(fl(), x, a, o); }
            S::Copy(d, s, n) => {
                let (d, s) = (self.e(d), self.e(s));
                if let E::I(_, k) = n { if *k <= 64 { return self.small(d, s, *k) } }
                let n = self.e(n); self.mem(0, &[d, s, n])
            }
            S::Move(d, s, n) => { let v = [self.e(d), self.e(s), self.e(n)]; self.mem(1, &v) }
            S::Zero(d, n) => {
                let d = self.e(d);
                if let E::I(_, k) = n { if *k <= 64 { let (mut o, k) = (0, *k as i32); for (w, ty) in [(8, types::I64), (4, types::I32), (2, types::I16), (1, types::I8)] { let z = if o + w <= k { self.b.ins().iconst(ty, 0) } else { continue }; while o + w <= k { self.b.ins().store(fl(), z, d, o); o += w } } return false } }
                let z = self.b.ins().iconst(types::I32, 0); let n = self.e(n); self.mem(2, &[d, z, n])
            }
            S::If(c, x, y) => {
                let (tb, fb, end) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
                self.cond(c, tb, if y.is_empty() { end } else { fb });
                self.b.switch_to_block(tb);
                let p = self.block(x); if !p { self.jump(end) }
                self.b.switch_to_block(fb);
                if y.is_empty() { self.b.ins().trap(TrapCode::unwrap_user(1)); self.b.switch_to_block(end); return false }
                let q = self.block(y); if !q { self.jump(end) }
                self.b.switch_to_block(end);
                if p && q { self.b.ins().trap(TrapCode::unwrap_user(1)); return true }
            }
            S::Block(l, b) => { let end = self.b.create_block(); self.labels.insert(*l, end); if !self.block(b) { self.jump(end) } self.b.switch_to_block(end) }
            S::Loop(l, b) => { let h = self.b.create_block(); self.labels.insert(*l, h); self.jump(h); self.b.switch_to_block(h); if !self.block(b) { self.b.ins().trap(TrapCode::unwrap_user(1)); } return true }
            S::Br(l) => { let b = self.labels[l]; self.jump(b); return true }
            S::Chk(r, op, v, sg, a, b, tr) => {
                let (a, b) = (self.e(a), self.e(b)); let ty = t(*v);
                let (x, of) = if matches!(v, V::I8 | V::I16) {
                    let w = |s: &mut Self, x| if *sg { s.b.ins().sextend(types::I64, x) } else { s.b.ins().uextend(types::I64, x) };
                    let (a, b) = (w(self, a), w(self, b));
                    let x = match op { Op::Add => self.b.ins().iadd(a, b), Op::Sub => self.b.ins().isub(a, b), _ => self.b.ins().imul(a, b) };
                    let n = self.b.ins().ireduce(ty, x); let y = w(self, n); (n, self.b.ins().icmp(IntCC::NotEqual, x, y))
                } else { let i = self.b.ins(); match (op, sg) { (Op::Add, true) => i.sadd_overflow(a, b), (Op::Add, _) => i.uadd_overflow(a, b), (Op::Sub, true) => i.ssub_overflow(a, b), (Op::Sub, _) => i.usub_overflow(a, b), (_, true) => i.smul_overflow(a, b), _ => i.umul_overflow(a, b) } };
                self.b.def_var(self.vars[*r as usize], x);
                let (bad, ok) = (self.b.create_block(), self.b.create_block());
                self.b.set_cold_block(bad);
                self.b.ins().brif(of, bad, &[], ok, &[]);
                self.b.switch_to_block(bad); if !self.block(tr) { self.jump(ok) }
                self.b.switch_to_block(ok);
            }
            S::Ret(e) => {
                let v = match (e, self.f.ret) { (Some(e), Some(_)) => vec![self.e(e)], (Some(e), None) => { self.e(e); vec![] } (None, Some(r)) => vec![self.zero(r)], _ => vec![] };
                self.b.ins().return_(&v); return true
            }
            S::Trap => { self.b.ins().trap(TrapCode::unwrap_user(1)); return true }
        }
        false
    }
    fn zero(&mut self, v: V) -> Value { match v { V::F32 => self.b.ins().f32const(0.0), V::F64 => self.b.ins().f64const(0.0), v => self.b.ins().iconst(t(v), 0) } }
    fn small(&mut self, d: Value, s: Value, k: i64) -> bool {
        let (mut o, k) = (0, k as i32);
        let mut v = vec![];
        for (w, ty) in [(16, types::I8X16), (8, types::I64), (4, types::I32), (2, types::I16), (1, types::I8)] { while o + w <= k { let mut f = fl(); f = f.with_notrap(); let mut g = MemFlagsData::new(); g = g.with_notrap(); let _ = f; v.push((self.b.ins().load(ty, g, s, o), o)); o += w } }
        for (x, o) in v { self.b.ins().store(MemFlagsData::new().with_notrap(), x, d, o); }
        false
    }
    fn mem(&mut self, i: usize, a: &[Value]) { let f = self.fref(self.ids.mem[i]); self.b.ins().call(f, a); }
    fn addr(&mut self, a: &E, o: i32) -> (Value, i32) { match a { E::Gep(p, i, s, k) if matches!(**i, E::I(..)) => { let E::I(_, n) = **i else { unreachable!() }; let p = self.e(p); let x = n * *s as i64 + *k as i64 + o as i64; if let Ok(x) = i32::try_from(x) { (p, x) } else { (self.b.ins().iadd_imm_s(p, x), 0) } } _ => (self.e(a), o) } }
    fn cond(&mut self, e: &E, tb: c::Block, fb: c::Block) {
        match e { E::Bin(Op::Xor, V::I8, a, b) if **b == E::I(V::I8, 1) => self.cond(a, fb, tb), _ => { let v = self.e(e); self.b.ins().brif(v, tb, &[], fb, &[]); } }
    }
    fn call(&mut self, e: &E) -> Option<Value> {
        let E::Call(tg, a) = e else { return Some(self.e(e)) };
        let p = if let Target_::Ptr(p, ..) = tg { Some(self.e(p)) } else { None };
        let v: Vec<Value> = a.iter().map(|x| self.e(x)).collect();
        let i = match tg {
            Target_::Fn(f) => { let f = self.fref(self.ids.funcs[*f as usize]); self.b.ins().call(f, &v) }
            Target_::Ext(f) => { let f = self.fref(self.ids.exts[*f as usize]); self.b.ins().call(f, &v) }
            Target_::Ptr(_, ps, r) => { let s = sig(self.cc, ps.iter().copied(), *r); let s = self.b.import_signature(s); self.b.ins().call_indirect(s, p.unwrap(), &v) }
            Target_::Builtin(n) => {
                let g = MemFlagsData::trusted();
                return Some(match *n {
                    "atomic_add" => self.b.ins().atomic_rmw(types::I64, g, c::AtomicRmwOp::Add, v[0], v[1]),
                    "atomic_load" => self.b.ins().atomic_load(types::I64, g, v[0]),
                    "syscall" => { let id = self.ids.sys.expect("system calls are for Linux"); let f = self.fref(id); let mut a = v.clone(); while a.len() < 7 { a.push(self.b.ins().iconst(types::I64, 0)) } let c = self.b.ins().call(f, &a); self.b.inst_results(c)[0] }
                    "atomic_store" => { self.b.ins().atomic_store(g, v[1], v[0]); v[1] }
                    "atomic_cas" => self.b.ins().atomic_cas(g, v[0], v[1], v[2]),
                    _ => self.b.ins().iconst(types::I64, 0),
                });
            }
        };
        self.b.inst_results(i).first().copied()
    }
    fn e(&mut self, e: &E) -> Value {
        match e {
            E::I(v, n) => { let b = crate::layout::vsize(*v) * 8; let n = if b == 64 { *n } else { n & ((1i64 << b) - 1) }; self.b.ins().iconst(t(*v), n) }
            E::F(V::F32, f) => self.b.ins().f32const(*f as f32), E::F(_, f) => self.b.ins().f64const(*f),
            E::R(r) => self.b.use_var(self.vars[*r as usize]),
            E::Slot(s) => self.b.ins().stack_addr(types::I64, self.slots[*s as usize], 0),
            E::Data(d) => { let g = self.dref(*d); self.b.ins().symbol_value(types::I64, g) }
            E::Fn(f) => { let f = self.fref(self.ids.funcs[*f as usize]); self.b.ins().func_addr(types::I64, f) }
            E::Gep(p, i, s, o) => {
                let p = self.e(p);
                if let E::I(_, n) = **i { let n = n * *s as i64 + *o as i64; return if n == 0 { p } else { self.b.ins().iadd_imm_s(p, n) } }
                let i = self.e(i);
                let i = if *s == 1 { i } else if s.is_power_of_two() { self.b.ins().ishl_imm_u(i, s.trailing_zeros() as i64) } else { self.b.ins().imul_imm_s(i, *s as i64) };
                let p = self.b.ins().iadd(p, i);
                if *o == 0 { p } else { self.b.ins().iadd_imm_s(p, *o as i64) }
            }
            E::Load(v, a, o, _) => { let (a, o) = self.addr(a, *o); self.b.ins().load(t(*v), fl(), a, o) }
            E::Bin(op, v, a, b) => {
                let (a, b) = (self.e(a), self.e(b)); let n = matches!(v, V::I8 | V::I16); let i = self.b.ins();
                match op {
                    Op::Add => i.iadd(a, b), Op::Sub => i.isub(a, b), Op::Mul => i.imul(a, b), Op::MulHi => i.umulhi(a, b),
                    Op::And => i.band(a, b), Op::Or => i.bor(a, b), Op::Xor => i.bxor(a, b), Op::Shl => i.ishl(a, b), Op::LShr => i.ushr(a, b), Op::AShr => i.sshr(a, b),
                    Op::FAdd => i.fadd(a, b), Op::FSub => i.fsub(a, b), Op::FMul => i.fmul(a, b), Op::FDiv => i.fdiv(a, b),
                    _ if n => {
                        let s = matches!(op, Op::SDiv | Op::SRem);
                        let (x, y) = if s { (self.b.ins().sextend(types::I32, a), self.b.ins().sextend(types::I32, b)) } else { (self.b.ins().uextend(types::I32, a), self.b.ins().uextend(types::I32, b)) };
                        let i = self.b.ins(); let r = match op { Op::SDiv => i.sdiv(x, y), Op::UDiv => i.udiv(x, y), Op::SRem => i.srem(x, y), _ => i.urem(x, y) };
                        self.b.ins().ireduce(t(*v), r)
                    }
                    Op::SDiv => i.sdiv(a, b), Op::UDiv => i.udiv(a, b), Op::SRem => i.srem(a, b), Op::URem => i.urem(a, b),
                }
            }
            E::Cmp(k, _, a, b) => {
                let (a, b) = (self.e(a), self.e(b)); let i = self.b.ins();
                let ic = |k| match k { Cmp::Eq => IntCC::Equal, Cmp::Ne => IntCC::NotEqual, Cmp::SLt => IntCC::SignedLessThan, Cmp::SLe => IntCC::SignedLessThanOrEqual, Cmp::SGt => IntCC::SignedGreaterThan, Cmp::SGe => IntCC::SignedGreaterThanOrEqual, Cmp::ULt => IntCC::UnsignedLessThan, Cmp::ULe => IntCC::UnsignedLessThanOrEqual, Cmp::UGt => IntCC::UnsignedGreaterThan, _ => IntCC::UnsignedGreaterThanOrEqual };
                match k { Cmp::FEq => i.fcmp(FloatCC::Equal, a, b), Cmp::FNe => i.fcmp(FloatCC::NotEqual, a, b), Cmp::FLt => i.fcmp(FloatCC::LessThan, a, b), Cmp::FLe => i.fcmp(FloatCC::LessThanOrEqual, a, b), Cmp::FGt => i.fcmp(FloatCC::GreaterThan, a, b), Cmp::FGe => i.fcmp(FloatCC::GreaterThanOrEqual, a, b), k => i.icmp(ic(*k), a, b) }
            }
            E::Un(u, _, a) => { let a = self.e(a); let i = self.b.ins(); match u { Un::Sqrt => i.sqrt(a), Un::Floor => i.floor(a), Un::Ceil => i.ceil(a), Un::Trunc => i.trunc(a), Un::FAbs => i.fabs(a), Un::FNeg => i.fneg(a), Un::Clz => i.clz(a), Un::Ctz => i.ctz(a), Un::Popcnt => i.popcnt(a) } }
            E::Conv(k, f, to, a) => {
                let a = self.e(a); let (ft, tt) = (t(*f), t(*to)); let small = matches!(to, V::I8 | V::I16);
                match k {
                    Cv::Trunc => self.b.ins().ireduce(tt, a), Cv::ZExt => self.b.ins().uextend(tt, a), Cv::SExt => self.b.ins().sextend(tt, a),
                    Cv::SToF => { let a = if matches!(f, V::I8 | V::I16) { self.b.ins().sextend(types::I32, a) } else { a }; self.b.ins().fcvt_from_sint(tt, a) }
                    Cv::UToF => { let a = if matches!(f, V::I8 | V::I16) { self.b.ins().uextend(types::I32, a) } else { a }; self.b.ins().fcvt_from_uint(tt, a) }
                    Cv::FToS if small => { let x = self.b.ins().fcvt_to_sint_sat(types::I32, a); let m = (1i64 << (crate::layout::vsize(*to) * 8 - 1)) - 1; let (lo, hi) = (self.b.ins().iconst(types::I32, -m - 1), self.b.ins().iconst(types::I32, m)); let x = self.b.ins().smax(x, lo); let x = self.b.ins().smin(x, hi); self.b.ins().ireduce(tt, x) }
                    Cv::FToU if small => { let x = self.b.ins().fcvt_to_sint_sat(types::I32, a); let m = (1i64 << (crate::layout::vsize(*to) * 8)) - 1; let (lo, hi) = (self.b.ins().iconst(types::I32, 0), self.b.ins().iconst(types::I32, m)); let x = self.b.ins().smax(x, lo); let x = self.b.ins().smin(x, hi); self.b.ins().ireduce(tt, x) }
                    Cv::FToS => self.b.ins().fcvt_to_sint_sat(tt, a), Cv::FToU => self.b.ins().fcvt_to_uint_sat(tt, a),
                    Cv::FCvt => if *to == V::F64 { self.b.ins().fpromote(tt, a) } else { self.b.ins().fdemote(tt, a) },
                    Cv::Bits => if ft == tt { a } else { self.b.ins().bitcast(tt, MemFlagsData::new(), a) },
                }
            }
            E::Select(_, c, a, b) => { let c = self.e(c); let (a, b) = (self.e(a), self.e(b)); self.b.ins().select(c, a, b) }
            E::Call(..) => { let r = self.call(e); match r { Some(v) => v, None => self.b.ins().iconst(types::I64, 0) } }
        }
    }
}
use crate::ir::Target as Target_;
