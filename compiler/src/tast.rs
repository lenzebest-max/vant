//! The typed tree: names resolved, types known, conversions explicit.
use crate::{ast::{BinOp, Conv}, diag::Span, types::*};
use std::rc::Rc;

pub type LocalId = u32;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LK {
    /// Lives in this frame and is destroyed at the end of its scope.
    Owned,
    /// Owned parameter that arrives by pointer.
    OwnedRef,
    /// Read-only pointer to somebody else's storage (borrowed parameter or alias).
    Alias,
    /// Writable pointer to somebody else's storage.
    MutRef,
    /// The bits of a value that somebody else owns (a view); never destroyed here.
    View,
}
#[derive(Clone, Debug)]
pub struct Local { pub name: String, pub ty: Ty, pub mutable: bool, pub kind: LK, pub span: Span, pub param: bool, pub closure: u32 }

#[derive(Clone, Debug)]
pub struct TE { pub k: TK, pub ty: Ty, pub span: Span }
pub type BT = Box<TE>;
#[derive(Clone, Debug)]
pub struct TArg { pub conv: Conv, pub e: TE }
#[derive(Clone, Debug)]
pub enum IP { Lit(Rc<str>), E(TE, Spec) }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spec { pub prec: Option<u32>, pub width: u32, pub align: u8, pub zero: bool, pub hex: bool }
#[derive(Clone, Debug)]
pub enum Callee { Inst(u32), Value(BT), Extern(u32) }
#[derive(Clone, Debug)]
pub enum TK {
    Err, Int(i64), Float(f64), Bool(bool), Str(Rc<str>), Unit, Null,
    Local(LocalId), Move(LocalId), Static(u32), Const(u32),
    Field(BT, u32), Deref(BT), PtrAt(BT, BT),
    Index(BT, BT), MapAt { base: BT, key: BT, read: u32, slot: u32, conv: Conv }, Slice(BT, Option<BT>, Option<BT>, bool),
    /// Callee, arguments in source order, whether the result is a view of the arguments.
    Call(Callee, Vec<TArg>, bool),
    Struct(Vec<TE>), Variant(u32, Vec<TE>), List(Vec<TE>), Repeat(BT, BT),
    Neg(BT), Not(BT), BitNot(BT), Bin(BinOp, BT, BT), And(BT, BT), Or(BT, BT), Cast(BT),
    If(Box<TCond>, BT, Option<BT>), Match(BT, Conv, Vec<TArm>), Block(Vec<TS>, Option<BT>),
    Try(BT), Unwrap(BT), Coalesce(BT, BT),
    Closure(u32), FnItem(u32),
    Interp(Vec<IP>), Print(bool, Vec<IP>),
    Copy(BT), Hash(BT),
    Return(Option<BT>), Break, Continue,
    /// Compiler intrinsics used by the standard library.
    Intrin(&'static str, Vec<TE>, Ty),
    Panic(Vec<IP>),
}
#[derive(Clone, Debug)]
pub enum TCond { E(TE), Let(TPat, Conv, TE) }
#[derive(Clone, Debug)]
pub struct TArm { pub pats: Vec<TPat>, pub guard: Option<TE>, pub body: TE }
#[derive(Clone, Debug)]
pub enum TPat { Wild, Bind(LocalId), Lit(TE), Range(TE, TE, bool), Variant(u32, Vec<TPat>, Ty), Tuple(Vec<TPat>, Ty) }
#[derive(Clone, Debug)]
pub enum TS {
    Let(LocalId, TE), LetPat(TPat, Conv, TE, Option<TE>),
    Assign(TE, TE), AssignOp(TE, BinOp, TE),
    Expr(TE), While(TCond, TE),
    ForRange { var: Option<LocalId>, from: TE, to: TE, inc: bool, body: TE },
    ForList { index: Option<LocalId>, conv: Conv, pat: TPat, list: TE, second: Option<(TPat, TE)>, body: TE },
}
pub struct TFn { pub params: Vec<LocalId>, pub locals: Vec<Local>, pub body: TE, pub ret: Ty, pub ret_view: bool, pub span: Span }
#[derive(Clone)]
pub struct ClosureInfo { pub owner: u32, pub params: Vec<LocalId>, pub body: Option<Rc<TE>>, pub ret: Ty, pub sync: bool, pub convs: Vec<Conv>, pub tys: Vec<Ty>, pub span: Span }

impl TE {
    pub fn new(k: TK, ty: Ty, span: Span) -> TE { TE { k, ty, span } }
    pub fn is_place(&self) -> bool {
        match &self.k {
            TK::Local(_) | TK::Static(_) | TK::PtrAt(..) | TK::Deref(_) | TK::MapAt { .. } => true,
            TK::Field(b, _) | TK::Index(b, _) => b.is_place(),
            _ => false,
        }
    }
}

/// Visit the direct children of an expression in evaluation order.
pub fn children<'a>(e: &'a TE, f: &mut dyn FnMut(&'a TE)) {
    match &e.k {
        TK::Field(a, _) | TK::Deref(a) | TK::Neg(a) | TK::Not(a) | TK::BitNot(a) | TK::Cast(a) | TK::Try(a) | TK::Unwrap(a) | TK::Copy(a) | TK::Hash(a) | TK::Return(Some(a)) => f(a),
        TK::PtrAt(a, b) | TK::Index(a, b) | TK::Repeat(a, b) | TK::Bin(_, a, b) | TK::And(a, b) | TK::Or(a, b) | TK::Coalesce(a, b) => { f(a); f(b) }
        TK::MapAt { base, key, .. } => { f(key); f(base) }
        TK::Slice(a, b, c, _) => { f(a); if let Some(b) = b { f(b) } if let Some(c) = c { f(c) } }
        TK::Call(c, a, _) => { if let Callee::Value(v) = c { f(v) } a.iter().for_each(|a| f(&a.e)) }
        TK::Struct(v) | TK::Variant(_, v) | TK::List(v) | TK::Intrin(_, v, _) => v.iter().for_each(f),
        TK::Interp(p) | TK::Print(_, p) | TK::Panic(p) => for p in p { if let IP::E(e, _) = p { f(e) } },
        TK::If(c, a, b) => { cond_children(c, f); f(a); if let Some(b) = b { f(b) } }
        TK::Match(x, _, arms) => { f(x); for a in arms { a.pats.iter().for_each(|p| pat_children(p, f)); if let Some(g) = &a.guard { f(g) } f(&a.body) } }
        TK::Block(s, t) => {
            for s in s { match s {
                TS::Let(_, e) | TS::Expr(e) => f(e),
                TS::LetPat(p, _, e, els) => { f(e); pat_children(p, f); if let Some(x) = els { f(x) } }
                TS::Assign(a, b) | TS::AssignOp(a, _, b) => { f(b); f(a) }
                TS::While(c, b) => { cond_children(c, f); f(b) }
                TS::ForRange { from, to, body, .. } => { f(from); f(to); f(body) }
                TS::ForList { list, second, body, .. } => { f(list); if let Some((_, l)) = second { f(l) } f(body) }
            } }
            if let Some(t) = t { f(t) }
        }
        _ => {}
    }
}
pub fn cond_children<'a>(c: &'a TCond, f: &mut dyn FnMut(&'a TE)) { match c { TCond::E(e) => f(e), TCond::Let(p, _, e) => { f(e); pat_children(p, f) } } }
pub fn pat_children<'a>(p: &'a TPat, f: &mut dyn FnMut(&'a TE)) { match p { TPat::Lit(e) => f(e), TPat::Range(a, b, _) => { f(a); f(b) } TPat::Variant(_, v, _) | TPat::Tuple(v, _) => v.iter().for_each(|p| pat_children(p, f)), _ => {} } }
