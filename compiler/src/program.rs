//! Declarations of the whole program: modules, types, functions, traits.
use crate::{ast::*, diag::*, tast::*, types::*};
use std::{collections::{HashMap, HashSet}, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Def { Fn(u32), Adt(u32), Trait(u32), Const(u32), Mod(u32) }
pub struct Module { pub name: String, pub file: u32, pub is_std: bool, pub defs: HashMap<String, Def>, pub used: std::cell::RefCell<HashSet<String>>, pub imports: Vec<(String, Span)> }
pub struct FieldInfo { pub name: String, pub ty: Ty, pub default: Option<Expr> }
pub struct VariantInfo { pub name: String, pub fields: Vec<(Option<String>, Ty)> }
pub enum AdtKind { Struct(Vec<FieldInfo>), Enum(Vec<VariantInfo>) }
pub struct Adt { pub name: String, pub module: u32, pub params: Vec<u8>, pub kind: AdtKind, pub decl: Rc<TypeDecl> }
#[derive(Clone)]
pub struct Sig { pub params: Vec<(Conv, Ty)>, pub ret: Ty, pub ret_view: bool }
pub struct FnInfo { pub decl: Rc<FnDecl>, pub module: u32, pub self_ty: Option<Ty>, pub tparams: Vec<u8>, pub bounds: Vec<(u8, String)>, pub sig: Sig, pub ext: Option<String>, pub test: bool, pub trait_: Option<u32> }
pub struct ConstInfo { pub decl: Rc<ConstDecl>, pub module: u32, pub te: Option<Rc<TE>>, pub busy: bool }
#[derive(Clone)]
pub struct Inst { pub f: u32, pub subst: Subst, pub fnargs: Vec<Ty>, pub params: Vec<(Conv, Ty)>, pub ret: Ty, pub ret_view: bool }

#[derive(Default)]
pub struct Cx {
    pub module: u32, pub f: u32, pub inst: u32, pub subst: Subst, pub locals: Vec<Local>, pub scopes: Vec<Vec<(String, LocalId)>>,
    pub ret: Option<Ty>, pub ret_view: bool, pub closures: Vec<u32>, pub loops: u32, pub unsafe_: u32, pub self_ty: Option<Ty>, pub ensures: Vec<Expr>,
}
pub struct Ck {
    pub src: Sources, pub diags: Vec<Diag>, pub mods: Vec<Module>, pub prelude: HashMap<String, Def>,
    pub adts: Vec<Adt>, pub fns: Vec<FnInfo>, pub traits: Vec<(Rc<TraitDecl>, u32)>, pub consts: Vec<ConstInfo>,
    pub methods: HashMap<String, Vec<u32>>, pub impls: Vec<(String, Ty)>,
    pub insts: Vec<Inst>, pub inst_map: HashMap<(u32, Vec<Ty>, Vec<Ty>), u32>, pub bodies: Vec<Option<Rc<TFn>>>, pub closures: Vec<ClosureInfo>,
    pub cx: Cx, pub copy_cache: std::cell::RefCell<HashMap<Ty, bool>>,
    pub refs: HashSet<(u32, Def)>, pub record: bool, pub types_at: Vec<(Span, Ty)>, pub uses_at: Vec<(Span, Def)>,
    pub l_str: u32, pub l_list: u32, pub l_opt: u32, pub l_res: u32, pub l_map: u32, pub l_set: u32, pub l_err: u32,
}

impl Ck {
    pub fn new(src: Sources) -> Ck {
        reset();
        Ck { src, diags: vec![], mods: vec![], prelude: HashMap::new(), adts: vec![], fns: vec![], traits: vec![], consts: vec![], methods: HashMap::new(), impls: vec![],
            insts: vec![], inst_map: HashMap::new(), bodies: vec![], closures: vec![], cx: Cx::default(), copy_cache: Default::default(), refs: HashSet::new(), record: false, types_at: vec![], uses_at: vec![],
            l_str: 0, l_list: 0, l_opt: 0, l_res: 0, l_map: 0, l_set: 0, l_err: 0 }
    }
    pub fn err(&mut self, d: Diag) { if d.warning || !self.diags.iter().any(|x| x.span == d.span && x.code == d.code) { self.diags.push(d) } }

    pub fn str_(&self) -> Ty { mk(TyK::Adt(self.l_str, vec![])) }
    pub fn list(&self, t: Ty) -> Ty { mk(TyK::Adt(self.l_list, vec![t])) }
    pub fn opt(&self, t: Ty) -> Ty { mk(TyK::Adt(self.l_opt, vec![t])) }
    pub fn res(&self, t: Ty) -> Ty { mk(TyK::Adt(self.l_res, vec![t])) }
    pub fn error(&self) -> Ty { mk(TyK::Adt(self.l_err, vec![])) }
    fn arg_of(&self, t: Ty, a: u32) -> Option<Ty> { match &*t.k() { TyK::Adt(x, v) if *x == a => Some(v[0]), _ => None } }
    pub fn as_list(&self, t: Ty) -> Option<Ty> { self.arg_of(t, self.l_list) }
    pub fn as_opt(&self, t: Ty) -> Option<Ty> { self.arg_of(t, self.l_opt) }
    pub fn as_res(&self, t: Ty) -> Option<Ty> { self.arg_of(t, self.l_res) }
    pub fn as_map(&self, t: Ty) -> Option<(Ty, Ty)> { match &*t.k() { TyK::Adt(x, v) if *x == self.l_map => Some((v[0], v[1])), _ => None } }
    /// Text and lists share a three-word header, so a view of them is just a copy of the header.
    pub fn is_header(&self, t: Ty) -> bool { matches!(&*t.k(), TyK::Adt(a, _) if *a == self.l_str || *a == self.l_list) }

    pub fn ty_s(&self, t: Ty) -> String {
        match &*t.k() {
            TyK::Err => "?".into(), TyK::Never => "never".into(), TyK::Unit => "()".into(), TyK::Bool => "bool".into(), TyK::Char => "char".into(), TyK::F32 => "f32".into(), TyK::F64 => "f64".into(),
            TyK::Int(64, true) => "int".into(), TyK::Int(b, s) => format!("{}{b}", if *s { 'i' } else { 'u' }),
            TyK::Param(c) => (*c as char).to_string(),
            TyK::Adt(a, v) => {
                if *a == self.l_str { return "str".into() }
                if *a == self.l_opt { return format!("{}?", self.ty_s(v[0])) }
                if *a == self.l_res { return format!("{}!", self.ty_s(v[0])) }
                let n = &self.adts[*a as usize].name;
                if v.is_empty() { n.clone() } else { format!("{n}[{}]", v.iter().map(|t| self.ty_s(*t)).collect::<Vec<_>>().join(", ")) }
            }
            TyK::Tuple(v) => format!("({})", v.iter().map(|t| self.ty_s(*t)).collect::<Vec<_>>().join(", ")),
            TyK::Array(t, n) => format!("Array[{}, {n}]", self.ty_s(*t)),
            TyK::Ptr(t) => format!("Ptr[{}]", self.ty_s(*t)),
            TyK::Ref(t) => format!("view {}", self.ty_s(*t)),
            TyK::Closure(_) => "closure".into(),
            TyK::FnItem(i) => format!("fn {}", self.fns[self.insts[*i as usize].f as usize].decl.name),
            TyK::Fn { sync, params, ret } => {
                let p: Vec<_> = params.iter().map(|(c, t)| format!("{}{}", match c { Conv::Borrow => "", Conv::Mut => "mut ", Conv::Own => "own " }, self.ty_s(*t))).collect();
                format!("{}fn({}){}", if *sync { "sync " } else { "" }, p.join(", "), if *ret == UNIT { String::new() } else { format!(" -> {}", self.ty_s(*ret)) })
            }
        }
    }

    /// Field types of a struct, or of one enum variant, for concrete type arguments.
    pub fn fields(&self, t: Ty, variant: usize) -> Vec<Ty> {
        match &*t.k() {
            TyK::Adt(a, v) => {
                let d = &self.adts[*a as usize];
                let s = Subst(d.params.iter().copied().zip(v.iter().copied()).collect());
                match &d.kind { AdtKind::Struct(f) => f.iter().map(|f| f.ty.subst(&s)).collect(), AdtKind::Enum(vs) => vs[variant].fields.iter().map(|f| f.1.subst(&s)).collect() }
            }
            TyK::Tuple(v) => v.clone(),
            _ => vec![],
        }
    }
    pub fn variants(&self, t: Ty) -> Option<&Vec<VariantInfo>> { if let TyK::Adt(a, _) = &*t.k() { if let AdtKind::Enum(v) = &self.adts[*a as usize].kind { return Some(v) } } None }

    /// A type is copied freely when no part of it owns a resource.
    pub fn is_copy(&self, t: Ty) -> bool {
        if t.0 <= F64.0 { return true }
        if let Some(&c) = self.copy_cache.borrow().get(&t) { return c }
        self.copy_cache.borrow_mut().insert(t, false); // recursive types own their children
        let r = match &*t.k() {
            TyK::Adt(a, _) => {
                if *a == self.l_str || *a == self.l_list || self.find_method(t, "drop").is_some() { false }
                else { match self.variants(t).map(|v| v.len()) { Some(n) => (0..n).all(|i| self.fields(t, i).iter().all(|f| self.is_copy(*f))), None => self.fields(t, 0).iter().all(|f| self.is_copy(*f)) } }
            }
            TyK::Tuple(v) => v.iter().all(|t| self.is_copy(*t)),
            TyK::Array(t, _) => self.is_copy(*t),
            _ => true,
        };
        self.copy_cache.borrow_mut().insert(t, r);
        r
    }
    /// The representation of `view T`.
    pub fn view_ty(&self, t: Ty) -> Ty {
        if self.is_copy(t) || self.is_header(t) { return t }
        if let Some(x) = self.as_opt(t) { return self.opt(self.view_ty(x)) }
        if let Some(x) = self.as_res(t) { return self.res(self.view_ty(x)) }
        mk(TyK::Ref(t))
    }
    pub fn find_method(&self, t: Ty, name: &str) -> Option<(u32, Subst)> {
        let mut best: Option<(u32, Subst)> = None;
        for &f in self.methods.get(name)? {
            let mut s = Subst::default();
            if s.unify(self.fns[f as usize].self_ty?, t) && best.as_ref().is_none_or(|b| s.0.len() < b.1.0.len()) { best = Some((f, s)) }
        }
        best
    }

    // ---- collection ----
    pub fn add_module(&mut self, name: &str, file: u32, is_std: bool) -> u32 {
        self.mods.push(Module { name: name.into(), file, is_std, defs: HashMap::new(), used: Default::default(), imports: vec![] });
        self.mods.len() as u32 - 1
    }
    fn define(&mut self, m: u32, prelude: bool, name: &str, span: Span, d: Def) {
        if self.mods[m as usize].defs.insert(name.into(), d).is_some() { self.err(Diag::new("E0209", span, format!("`{name}` is already defined in this module"))) }
        if prelude { self.prelude.insert(name.into(), d); }
    }
    /// Register every declaration. `mods` holds (module, visible everywhere, items).
    pub fn collect(&mut self, mods: Vec<(u32, bool, Vec<Item>)>) {
        for (m, pre, items) in &mods {
            for it in items {
                match it {
                    Item::Type(d) => {
                        let id = self.adts.len() as u32;
                        let kind = match &d.body { TypeBody::Struct(_) => AdtKind::Struct(vec![]), TypeBody::Enum(_) => AdtKind::Enum(vec![]) };
                        self.adts.push(Adt { name: d.name.clone(), module: *m, params: d.params.iter().map(|p| p.as_bytes()[0]).collect(), kind, decl: d.clone() });
                        self.define(*m, *pre, &d.name, d.name_span, Def::Adt(id));
                        if *pre { match d.name.as_str() { "Str" => self.l_str = id, "List" => self.l_list = id, "Optional" => self.l_opt = id, "Result" => self.l_res = id, "Map" => self.l_map = id, "Set" => self.l_set = id, "Error" => self.l_err = id, _ => {} } }
                    }
                    Item::Trait(d) => { let id = self.traits.len() as u32; self.traits.push((d.clone(), *m)); self.define(*m, *pre, &d.name, d.name_span, Def::Trait(id)) }
                    Item::Const(d) => { let id = self.consts.len() as u32; self.consts.push(ConstInfo { decl: d.clone(), module: *m, te: None, busy: false }); self.define(*m, *pre, &d.name, d.name_span, Def::Const(id)) }
                    _ => {}
                }
            }
        }
        for (m, _, items) in &mods {
            for it in items {
                let Item::Import(im) = it else { continue };
                let full = im.path.join(".");
                let Some(t) = self.mods.iter().position(|x| x.name == full) else { continue };
                let alias = im.path.last().unwrap().clone();
                if im.names.is_empty() { self.mods[*m as usize].imports.push((alias.clone(), im.span)); self.mods[*m as usize].defs.insert(alias, Def::Mod(t as u32)); }
                else { for (n, _) in &im.names { if let Some(d) = self.mods[t].defs.get(n).copied() { self.mods[*m as usize].defs.insert(n.clone(), d); } } }
            }
        }
        for (_, _, items) in &mods {
            for it in items {
                let Item::Type(d) = it else { continue };
                let id = self.adts.iter().position(|a| Rc::ptr_eq(&a.decl, d)).unwrap();
                let m = self.adts[id].module;
                let ps: Vec<u8> = self.adts[id].params.clone();
                let kind = match &d.body {
                    TypeBody::Struct(f) => AdtKind::Struct(f.iter().map(|f| { let ty = self.sig_ty(&f.ty, m, None); self.check_params(ty, &ps, f.ty.span); FieldInfo { name: f.name.clone(), ty, default: f.default.clone() } }).collect()),
                    TypeBody::Enum(v) => AdtKind::Enum(v.iter().map(|v| VariantInfo { name: v.name.clone(), fields: v.fields.iter().map(|(n, t)| { let ty = self.sig_ty(t, m, None); self.check_params(ty, &ps, t.span); (n.clone(), ty) }).collect() }).collect()),
                };
                self.adts[id].kind = kind;
            }
        }
        for (m, pre, items) in &mods {
            for it in items {
                match it {
                    Item::Fn(d) => { let f = self.add_fn(d.clone(), *m, None, &[], None); self.define(*m, *pre, &d.name, d.name_span, Def::Fn(f)) }
                    Item::Test(_, d) => { let f = self.add_fn(d.clone(), *m, None, &[], None); self.fns[f as usize].test = true }
                    Item::Extern(lib, fs) => for d in fs { let f = self.add_fn(d.clone(), *m, None, &[], Some(lib.clone())); self.define(*m, *pre, &d.name, d.name_span, Def::Fn(f)) },
                    Item::Impl(im) => {
                        let st = self.sig_ty(&im.ty, *m, None);
                        if let Some((n, sp)) = &im.trait_ {
                            self.impls.push((n.clone(), st));
                            if let Some(Def::Trait(t)) = self.lookup(n, *m) {
                                let (td, tm) = self.traits[t as usize].clone();
                                for f in &td.fns {
                                    if im.fns.iter().any(|x| x.name == f.name) { continue }
                                    if f.body.is_some() { let id = self.add_fn(f.clone(), tm, Some(st), &im.bounds, None); self.methods.entry(f.name.clone()).or_default().push(id); }
                                    else { self.err(Diag::new("E0208", *sp, format!("`{}` is missing the method `{}` that trait `{n}` requires", self.ty_s(st), f.name)).note_at(f.name_span, "required here")) }
                                }
                            } else if !BUILTIN_TRAITS.contains(&n.as_str()) { self.err(Diag::new("E0201", *sp, format!("there is no trait named `{n}`"))) }
                        }
                        for d in &im.fns {
                            let id = self.add_fn(d.clone(), *m, Some(st), &im.bounds, None);
                            if let Some(&o) = self.methods.get(&d.name).and_then(|v| v.iter().find(|&&o| self.fns[o as usize].self_ty == Some(st))) {
                                let s = self.fns[o as usize].decl.name_span;
                                self.err(Diag::new("E0209", d.name_span, format!("`{}` already has a method `{}`", self.ty_s(st), d.name)).note_at(s, "first defined here"));
                            }
                            self.methods.entry(d.name.clone()).or_default().push(id);
                        }
                    }
                    _ => {}
                }
            }
        }
        for (m, _, items) in &mods {
            for it in items {
                let Item::Import(im) = it else { continue };
                let full = im.path.join(".");
                let Some(t) = self.mods.iter().position(|x| x.name == full) else { self.err(Diag::new("E0201", im.span, format!("there is no module `{full}`")).note(format!("modules are files: `import {full}` reads `src/{}.vant`", im.path.join("/")))); continue };
                for (n, sp) in &im.names {
                    match self.mods[t].defs.get(n).copied() {
                        Some(d) => { self.mods[*m as usize].defs.insert(n.clone(), d); self.mods[*m as usize].imports.push((n.clone(), *sp)); }
                        None => self.err(Diag::new("E0201", *sp, format!("module `{full}` has no `{n}`"))),
                    }
                }
            }
        }
    }
    fn check_params(&mut self, t: Ty, ps: &[u8], span: Span) {
        let mut v = vec![]; t.params(&mut v);
        for c in v { if !ps.contains(&c) { self.err(Diag::new("E0201", span, format!("type parameter `{}` is not declared after the type name", c as char))) } }
    }
    fn add_fn(&mut self, d: Rc<FnDecl>, m: u32, self_ty: Option<Ty>, ib: &[(String, Vec<String>)], ext: Option<String>) -> u32 {
        let mut params = vec![];
        if let (Some(c), Some(t)) = (d.self_conv, self_ty) { params.push((c, t)) }
        for p in &d.params { let t = self.sig_ty(&p.ty, m, self_ty); params.push((p.conv, t)) }
        let ret = d.ret.as_ref().map_or(UNIT, |r| self.sig_ty(r, m, self_ty));
        let mut tparams = vec![];
        if let Some(t) = self_ty { t.params(&mut tparams) }
        params.iter().for_each(|p| p.1.params(&mut tparams));
        ret.params(&mut tparams);
        let bounds = d.bounds.iter().chain(ib).flat_map(|(n, b)| b.iter().map(move |b| (n.as_bytes()[0], b.clone()))).collect();
        self.fns.push(FnInfo { decl: d.clone(), module: m, self_ty, tparams, bounds, sig: Sig { params, ret, ret_view: d.ret_view }, ext, test: false, trait_: None });
        self.fns.len() as u32 - 1
    }
    pub fn lookup(&self, name: &str, m: u32) -> Option<Def> {
        if let Some(d) = self.mods[m as usize].defs.get(name) { self.mods[m as usize].used.borrow_mut().insert(name.into()); return Some(*d) }
        let d = self.prelude.get(name).copied()?;
        // Runtime internals are only visible to the standard library.
        let inner = || ["rt_", "os_", "RT_", "show_", "hash_"].iter().any(|p| name.starts_with(p)) || matches!(d, Def::Fn(f) if self.fns[f as usize].ext.is_some()) || name == "Heap" || name == "Str";
        if !self.mods[m as usize].is_std && inner() { return None }
        Some(d)
    }
    /// Resolve a written type. Type parameters stay symbolic.
    pub fn sig_ty(&mut self, t: &TypeExpr, m: u32, self_ty: Option<Ty>) -> Ty {
        match &t.kind {
            TyKind::Int(_) => { self.err(Diag::new("E0202", t.span, "expected a type, found a number")); ERR }
            TyKind::Opt(x) => { let x = self.sig_ty(x, m, self_ty); self.opt(x) }
            TyKind::Res(x) => { let x = self.sig_ty(x, m, self_ty); self.res(x) }
            TyKind::Tuple(v) => if v.is_empty() { UNIT } else { let v = v.iter().map(|t| self.sig_ty(t, m, self_ty)).collect(); mk(TyK::Tuple(v)) },
            TyKind::Fn { sync, params, ret } => {
                let params = params.iter().map(|(c, t)| (*c, self.sig_ty(t, m, self_ty))).collect();
                let ret = ret.as_ref().map_or(UNIT, |r| self.sig_ty(r, m, self_ty));
                mk(TyK::Fn { sync: *sync, params, ret })
            }
            TyKind::Name(md, n, args) => {
                if md.is_none() {
                    if let Some(p) = PRIMS.iter().find(|p| p.0 == n) { return p.1 }
                    if n == "str" { return self.str_() }
                    if n == "Self" { if let Some(t) = self_ty { return t } }
                    if n.len() == 1 && n.as_bytes()[0].is_ascii_uppercase() { return mk(TyK::Param(n.as_bytes()[0])) }
                    if n == "Ptr" && args.len() == 1 { let a = self.sig_ty(&args[0], m, self_ty); return mk(TyK::Ptr(a)) }
                    if n == "Array" && args.len() == 2 {
                        let a = self.sig_ty(&args[0], m, self_ty);
                        if let TyKind::Int(c) = args[1].kind { return mk(TyK::Array(a, c)) }
                        if let TyKind::Name(None, c, _) = &args[1].kind { if let Some(Def::Const(c)) = self.lookup(c, m) { if let EK::Int(v) = self.consts[c as usize].decl.value.kind { return mk(TyK::Array(a, v)) } } }
                        self.err(Diag::new("E0202", args[1].span, "the array length must be a number, for example `Array[int, 8]`")); return ERR;
                    }
                    let hint = match n.as_str() { "string" | "String" => Some("str"), "integer" | "Int" | "usize" | "isize" => Some("int"), "double" | "Float" => Some("f64"), "Vec" | "Array" | "list" | "vector" => Some("List"), "HashMap" | "Dict" | "dict" | "map" => Some("Map"), "HashSet" => Some("Set"), "Option" => Some("T?"), "boolean" | "Bool" => Some("bool"), _ => None };
                    if let Some(h) = hint { if self.lookup(n, m).is_none() {
                        let end = Span { end: t.span.start + n.len() as u32, ..t.span };
                        self.err(Diag::new("E0201", t.span, format!("there is no type `{n}`")).fix(format!("use `{h}`"), if h == "T?" { vec![] } else { vec![(end, h.into())] })); return ERR;
                    } }
                }
                let d = match md { None => self.lookup(n, m), Some(x) => match self.lookup(x, m) { Some(Def::Mod(x)) => self.mods[x as usize].defs.get(n).copied(), _ => None } };
                let Some(Def::Adt(a)) = d else {
                    let c = self.suggest(n, m, true);
                    let mut e = Diag::new("E0201", t.span, format!("there is no type `{n}`"));
                    if let Some(c) = c { e = e.fix(format!("use `{c}`"), vec![(Span { end: t.span.start + n.len() as u32, ..t.span }, c)]) }
                    self.err(e); return ERR
                };
                self.note_ref(t.span, Def::Adt(a));
                let want = self.adts[a as usize].params.len();
                if want != args.len() { let s = self.adts[a as usize].params.iter().map(|c| (*c as char).to_string()).collect::<Vec<_>>().join(", "); self.err(Diag::new("E0204", t.span, format!("`{n}` takes {want} type argument{}", if want == 1 { "" } else { "s" })).note(format!("write `{n}[{s}]` with concrete types"))); return ERR }
                let v = args.iter().map(|t| self.sig_ty(t, m, self_ty)).collect();
                mk(TyK::Adt(a, v))
            }
        }
    }
    pub fn note_ref(&mut self, span: Span, d: Def) { let f = self.cx.f; self.refs.insert((f, d)); if self.record { self.uses_at.push((span, d)) } }
    /// The closest known name, for "did you mean" fixes.
    pub fn suggest(&self, n: &str, m: u32, types: bool) -> Option<String> {
        let mut c: Vec<String> = self.mods[m as usize].defs.iter().chain(self.prelude.iter()).filter(|(_, d)| matches!(d, Def::Adt(_)) == types).map(|x| x.0.clone()).collect();
        if !types { c.extend(self.cx.scopes.iter().flatten().map(|x| x.0.clone())) }
        closest(n, c.iter().map(|s| s.as_str()))
    }
}
pub const BUILTIN_TRAITS: &[&str] = &["Show", "Eq", "Hash", "Ord", "Copy", "Num", "Drop"];
pub fn closest<'a>(n: &str, c: impl Iterator<Item = &'a str>) -> Option<String> {
    let max = (n.len() / 3).max(1);
    let mut v: Vec<(usize, &str)> = c.filter(|x| !x.starts_with('$')).map(|x| (distance(n, x), x)).filter(|x| x.0 <= max && x.0 > 0).collect();
    v.sort();
    v.first().map(|x| x.1.to_string())
}
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut r: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() { let mut p = r[0]; r[0] = i + 1; for j in 0..b.len() { let t = r[j + 1]; r[j + 1] = (p + (x != b[j]) as usize).min(r[j] + 1).min(t + 1); p = t } }
    r[b.len()]
}
