//! Memory layout: compact, with no hidden headers.
use crate::{program::*, types::*};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// Machine value kinds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum V { I8, I16, I32, I64, F32, F64, Ptr }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tag { None, Byte, Niche }
#[derive(Debug)]
pub struct Layout { pub size: u32, pub align: u32, pub s: Option<V>, pub tag: Tag, pub offs: Vec<Vec<u32>>, pub boxed: Vec<Vec<bool>> }
thread_local! { static CACHE: RefCell<HashMap<Ty, Rc<Layout>>> = RefCell::new(HashMap::new()); pub static PTR: std::cell::Cell<u32> = const { std::cell::Cell::new(8) }; }
pub fn reset(ptr: u32) { CACHE.with(|c| c.borrow_mut().clear()); PTR.with(|p| p.set(ptr)) }
pub fn vsize(v: V) -> u32 { match v { V::I8 => 1, V::I16 => 2, V::I32 | V::F32 => 4, V::I64 | V::F64 => 8, V::Ptr => PTR.with(|p| p.get()) } }
fn up(n: u32, a: u32) -> u32 { n.div_ceil(a) * a }

impl Ck {
    /// Does storing `t` inline inside `c` make `c` contain itself?
    fn reaches(&self, t: Ty, c: Ty, seen: &mut Vec<Ty>) -> bool {
        if t == c { return true }
        if seen.contains(&t) { return false }
        seen.push(t);
        match &*t.k() {
            TyK::Adt(..) => { let n = self.variants(t).map_or(1, |v| v.len()); (0..n).any(|i| self.fields(t, i).into_iter().any(|f| self.reaches(f, c, seen))) }
            TyK::Tuple(v) => v.iter().any(|f| self.reaches(*f, c, seen)),
            TyK::Array(t, _) => self.reaches(*t, c, seen),
            _ => false,
        }
    }
    fn is_boxed(&self, c: Ty, f: Ty) -> bool { f.adt().is_some_and(|(a, _)| a != self.l_opt && a != self.l_res) && self.reaches(f, c, &mut vec![]) }
    pub fn layout(&self, t: Ty) -> Rc<Layout> {
        if let Some(l) = CACHE.with(|c| c.borrow().get(&t).cloned()) { return l }
        let sc = |v: V| Layout { size: vsize(v), align: vsize(v), s: Some(v), tag: Tag::None, offs: vec![], boxed: vec![] };
        let l = match &*t.k() {
            TyK::Err | TyK::Never | TyK::Unit | TyK::Param(_) | TyK::Fn { .. } => Layout { size: 0, align: 1, s: None, tag: Tag::None, offs: vec![], boxed: vec![] },
            TyK::Bool => sc(V::I8), TyK::Char => sc(V::I32),
            TyK::Int(b, _) => sc(match b { 8 => V::I8, 16 => V::I16, 32 => V::I32, _ => V::I64 }),
            TyK::F32 => sc(V::F32), TyK::F64 => sc(V::F64),
            TyK::Ptr(_) | TyK::Ref(_) | TyK::Closure(_) | TyK::FnItem(_) => sc(V::Ptr),
            TyK::Array(e, n) => { let l = self.layout(*e); Layout { size: l.size * *n as u32, align: l.align, s: None, tag: Tag::None, offs: vec![], boxed: vec![] } }
            TyK::Tuple(_) | TyK::Adt(..) => {
                let vs = self.variants(t).map(|v| v.len());
                let fs: Vec<Vec<Ty>> = (0..vs.unwrap_or(1)).map(|i| self.fields(t, i)).collect();
                let boxed: Vec<Vec<bool>> = fs.iter().map(|f| f.iter().map(|f| self.is_boxed(t, *f)).collect()).collect();
                if vs.is_some() && fs.iter().all(|f| f.is_empty()) { Layout { offs: vec![vec![]; fs.len()], boxed, ..sc(if fs.len() > 256 { V::I16 } else { V::I8 }) } }
                else if t.adt().is_some_and(|a| a.0 == self.l_opt) && (boxed[1][0] || matches!(&*fs[1][0].k(), TyK::Ref(_))) { Layout { tag: Tag::Niche, offs: vec![vec![], vec![0]], boxed, ..sc(V::Ptr) } }
                else {
                    let tag = if vs.is_some_and(|n| n > 1) { Tag::Byte } else { Tag::None };
                    let (mut size, mut align) = (0, 1);
                    let mut offs = vec![];
                    for (f, b) in fs.iter().zip(&boxed) {
                        let mut o = vec![0; f.len()];
                        let mut at = if tag == Tag::Byte { 1 } else { 0 };
                        let la: Vec<(u32, u32)> = f.iter().zip(b).map(|(t, b)| if *b { (vsize(V::Ptr), vsize(V::Ptr)) } else { let l = self.layout(*t); (l.size, l.align) }).collect();
                        // Largest alignment first wastes no padding; after a tag, smallest first fills the gap.
                        let mut ord: Vec<usize> = (0..f.len()).collect();
                        ord.sort_by_key(|&i| if tag == Tag::Byte { la[i].1 as i64 } else { -(la[i].1 as i64) });
                        for i in ord { at = up(at, la[i].1); o[i] = at; at += la[i].0; align = align.max(la[i].1) }
                        size = size.max(at);
                        offs.push(o);
                    }
                    Layout { size: up(size, align), align, s: None, tag, offs, boxed }
                }
            }
        };
        let l = Rc::new(l);
        CACHE.with(|c| c.borrow_mut().insert(t, l.clone()));
        l
    }
}
