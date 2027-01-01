//! Structured machine-independent IR shared by every backend.
pub use crate::layout::V;

pub type Reg = u32;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op { Add, Sub, Mul, SDiv, UDiv, SRem, URem, And, Or, Xor, Shl, LShr, AShr, FAdd, FSub, FMul, FDiv, MulHi }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmp { Eq, Ne, SLt, SLe, SGt, SGe, ULt, ULe, UGt, UGe, FEq, FNe, FLt, FLe, FGt, FGe }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Un { Sqrt, Floor, Ceil, Trunc, FAbs, FNeg, Clz, Ctz, Popcnt }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cv { Trunc, ZExt, SExt, SToF, UToF, FToS, FToU, FCvt, Bits }
#[derive(Clone, Debug, PartialEq)]
pub enum E {
    I(V, i64), F(V, f64), R(Reg), Slot(u32), Data(u32), Fn(u32),
    /// Address of `base + index * scale + offset`.
    Gep(Box<E>, Box<E>, u32, i32),
    Load(V, Box<E>, i32, u8),
    Bin(Op, V, Box<E>, Box<E>), Cmp(Cmp, V, Box<E>, Box<E>), Un(Un, V, Box<E>), Conv(Cv, V, V, Box<E>),
    Select(V, Box<E>, Box<E>, Box<E>),
    Call(Target, Vec<E>),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Target { Fn(u32), Ext(u32), Ptr(Box<E>, Vec<V>, Option<V>), Builtin(&'static str) }
#[derive(Clone, Debug)]
pub enum S {
    Set(Reg, E), Do(E), Store(V, E, i32, E, u8),
    Copy(E, E, E), Move(E, E, E), Zero(E, E),
    If(E, Vec<S>, Vec<S>),
    /// `Br` to a block leaves it; `Br` to a loop starts the next round.
    Block(u32, Vec<S>), Loop(u32, Vec<S>), Br(u32),
    /// Checked arithmetic: on overflow run the statements (which do not return).
    Chk(Reg, Op, V, bool, E, E, Vec<S>),
    Ret(Option<E>), Trap,
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum PAttr { #[default] None, /// read-only, not written during the call
    Read, /// exclusive
    Mut, /// result slot
    Sret }
#[derive(Default, Debug)]
pub struct Func { pub name: String, pub params: Vec<(V, PAttr, u32)>, pub ret: Option<V>, pub regs: Vec<V>, pub slots: Vec<(u32, u32)>, pub body: Vec<S>, pub export: bool, pub noinline: bool, pub inline: bool, pub cold: bool, pub noret: bool, pub alloc: bool, pub origin: u32 }
#[derive(Debug, Clone)]
pub struct Ext { pub lib: String, pub name: String, pub params: Vec<V>, pub ret: Option<V> }
#[derive(Default, Debug)]
pub struct Data { pub bytes: Vec<u8>, pub relocs: Vec<(u32, u32)>, pub writable: bool, pub align: u32, pub zero: u32 }
#[derive(Default)]
pub struct Module { pub funcs: Vec<Func>, pub exts: Vec<Ext>, pub data: Vec<Data>, pub entry: u32 }

pub fn visit(b: &[S], f: &mut dyn FnMut(&S)) { for s in b { f(s); match s { S::If(_, a, c) => { visit(a, f); visit(c, f) } S::Block(_, a) | S::Loop(_, a) | S::Chk(.., a) => visit(a, f), _ => {} } } }
