//! Interned types.
use crate::ast::Conv;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Ty(pub u32);
pub type AdtId = u32;
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum TyK {
    Err, Never, Unit, Bool, Char,
    Int(u8, bool), F32, F64,
    Param(u8), Adt(AdtId, Vec<Ty>), Tuple(Vec<Ty>), Array(Ty, u64), Ptr(Ty),
    /// A borrowed pointer. Never stored in user data.
    Ref(Ty),
    Closure(u32), FnItem(u32),
    Fn { sync: bool, params: Vec<(Conv, Ty)>, ret: Ty },
}
macro_rules! tys { ($($n:ident = $i:expr, $k:expr;)*) => { $(pub const $n: Ty = Ty($i);)* const BASE: &[TyK] = &[$($k),*]; } }
tys! {
    ERR = 0, TyK::Err; NEVER = 1, TyK::Never; UNIT = 2, TyK::Unit; BOOL = 3, TyK::Bool; CHAR = 4, TyK::Char;
    I8 = 5, TyK::Int(8, true); I16 = 6, TyK::Int(16, true); I32 = 7, TyK::Int(32, true); INT = 8, TyK::Int(64, true);
    U8 = 9, TyK::Int(8, false); U16 = 10, TyK::Int(16, false); U32 = 11, TyK::Int(32, false); U64 = 12, TyK::Int(64, false);
    F32 = 13, TyK::F32; F64 = 14, TyK::F64;
}
pub const PRIMS: &[(&str, Ty)] = &[("int", INT), ("i64", INT), ("i32", I32), ("i16", I16), ("i8", I8), ("u64", U64), ("u32", U32), ("u16", U16), ("u8", U8), ("byte", U8),
    ("f64", F64), ("float", F64), ("f32", F32), ("bool", BOOL), ("char", CHAR)];

#[derive(Default)]
struct Interner { v: Vec<Rc<TyK>>, m: HashMap<Rc<TyK>, u32> }
thread_local! { static IN: RefCell<Interner> = RefCell::new(Interner::default()); }
pub fn reset() { IN.with(|i| { let mut i = i.borrow_mut(); *i = Interner::default(); for k in BASE { let r = Rc::new(k.clone()); let n = i.v.len() as u32; i.v.push(r.clone()); i.m.insert(r, n); } }) }
pub fn mk(k: TyK) -> Ty {
    IN.with(|i| {
        let mut i = i.borrow_mut();
        if let Some(&n) = i.m.get(&k) { return Ty(n) }
        let r = Rc::new(k); let n = i.v.len() as u32;
        i.v.push(r.clone()); i.m.insert(r, n); Ty(n)
    })
}
impl Ty {
    pub fn k(self) -> Rc<TyK> { IN.with(|i| i.borrow().v[self.0 as usize].clone()) }
    pub fn is_int(self) -> bool { (5..=12).contains(&self.0) }
    pub fn is_float(self) -> bool { self == F32 || self == F64 }
    pub fn is_num(self) -> bool { (5..=14).contains(&self.0) }
    pub fn int(self) -> Option<(u8, bool)> { if let TyK::Int(b, s) = *self.k() { Some((b, s)) } else { None } }
    pub fn is_signed(self) -> bool { self.is_int() && self.0 < 9 }
    pub fn adt(self) -> Option<(AdtId, Vec<Ty>)> { if let TyK::Adt(a, v) = &*self.k() { Some((*a, v.clone())) } else { None } }
    pub fn strip(self) -> Ty { if let TyK::Ref(t) = *self.k() { t } else { self } }
    pub fn has_param(self) -> bool {
        match &*self.k() {
            TyK::Param(_) => true, TyK::Adt(_, v) | TyK::Tuple(v) => v.iter().any(|t| t.has_param()),
            TyK::Array(t, _) | TyK::Ptr(t) | TyK::Ref(t) => t.has_param(),
            TyK::Fn { params, ret, .. } => params.iter().any(|p| p.1.has_param()) || ret.has_param(),
            _ => false,
        }
    }
    pub fn has_ref(self) -> bool {
        match &*self.k() { TyK::Ref(_) => true, TyK::Adt(_, v) | TyK::Tuple(v) => v.iter().any(|t| t.has_ref()), TyK::Array(t, _) => t.has_ref(), _ => false }
    }
    pub fn params(self, out: &mut Vec<u8>) {
        match &*self.k() {
            TyK::Param(c) => if !out.contains(c) { out.push(*c) },
            TyK::Adt(_, v) | TyK::Tuple(v) => v.iter().for_each(|t| t.params(out)),
            TyK::Array(t, _) | TyK::Ptr(t) | TyK::Ref(t) => t.params(out),
            TyK::Fn { params, ret, .. } => { params.iter().for_each(|p| p.1.params(out)); ret.params(out) }
            _ => {}
        }
    }
    pub fn subst(self, s: &Subst) -> Ty {
        match &*self.k() {
            TyK::Param(c) => s.get(*c).unwrap_or(self),
            TyK::Adt(a, v) if !v.is_empty() => mk(TyK::Adt(*a, v.iter().map(|t| t.subst(s)).collect())),
            TyK::Tuple(v) => mk(TyK::Tuple(v.iter().map(|t| t.subst(s)).collect())),
            TyK::Array(t, n) => mk(TyK::Array(t.subst(s), *n)),
            TyK::Ptr(t) => mk(TyK::Ptr(t.subst(s))),
            TyK::Ref(t) => mk(TyK::Ref(t.subst(s))),
            TyK::Fn { sync, params, ret } => mk(TyK::Fn { sync: *sync, params: params.iter().map(|p| (p.0, p.1.subst(s))).collect(), ret: ret.subst(s) }),
            _ => self,
        }
    }
}
#[derive(Clone, Default, Debug)]
pub struct Subst(pub Vec<(u8, Ty)>);
impl Subst {
    pub fn get(&self, c: u8) -> Option<Ty> { self.0.iter().find(|x| x.0 == c).map(|x| x.1) }
    /// Match a signature type against a concrete type, binding parameters.
    pub fn unify(&mut self, sig: Ty, t: Ty) -> bool {
        if sig == t { return true }
        match (&*sig.k(), &*t.k()) {
            (TyK::Param(c), _) => match self.get(*c) { Some(b) => b == t || t == NEVER || t == ERR, None => { if t != NEVER { self.0.push((*c, t)) } true } },
            (TyK::Adt(a, v), TyK::Adt(b, w)) => a == b && v.iter().zip(w).all(|(x, y)| self.unify(*x, *y)),
            (TyK::Tuple(v), TyK::Tuple(w)) => v.len() == w.len() && v.iter().zip(w).all(|(x, y)| self.unify(*x, *y)),
            (TyK::Array(a, n), TyK::Array(b, m)) => n == m && self.unify(*a, *b),
            (TyK::Ptr(a), TyK::Ptr(b)) | (TyK::Ref(a), TyK::Ref(b)) => self.unify(*a, *b),
            (_, TyK::Err | TyK::Never) => true,
            _ => false,
        }
    }
}
