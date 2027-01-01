use crate::diag::Span;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct TypeExpr { pub kind: TyKind, pub span: Span }
#[derive(Clone, Debug)]
pub enum TyKind {
    /// Optional module alias, name, arguments.
    Name(Option<String>, String, Vec<TypeExpr>),
    Int(u64),
    Opt(Box<TypeExpr>), Res(Box<TypeExpr>), Tuple(Vec<TypeExpr>),
    Fn { sync: bool, params: Vec<(Conv, TypeExpr)>, ret: Option<Box<TypeExpr>> },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Conv { Borrow, Mut, Own }

#[derive(Clone, Debug)]
pub struct Expr { pub kind: EK, pub span: Span }
pub type BE = Box<Expr>;
#[derive(Clone, Debug)]
pub struct Arg { pub mutable: bool, pub name: Option<(String, Span)>, pub e: Expr }
#[derive(Clone, Debug)]
pub enum SP { Lit(String), E(Expr, String) }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BinOp { Add, Sub, Mul, Div, Rem, WAdd, WSub, WMul, And, Or, Xor, Shl, Shr, Eq, Ne, Lt, Le, Gt, Ge }
#[derive(Clone, Debug)]
pub enum EK {
    Int(u64), Float(f64), Char(u32), Bool(bool), None, Str(Vec<SP>),
    Ident(String), SelfRef, Type(TypeExpr),
    Field(BE, String, Span), DotVariant(String),
    Call(BE, Vec<Arg>), Index(BE, BE), Slice(BE, Option<BE>, Option<BE>, bool),
    List(Vec<Expr>), Repeat(BE, BE), Map(Vec<(Expr, Expr)>), Tuple(Vec<Expr>),
    Neg(BE), Not(BE), BitNot(BE), Bin(BinOp, BE, BE), And(BE, BE), Or(BE, BE), Coalesce(BE, BE),
    Range(BE, BE, bool), Cast(BE, TypeExpr), Try(BE), Unwrap(BE),
    If(Box<Cond>, Block, Option<BE>), Match(Conv, BE, Vec<Arm>), Block(Block), Unsafe(Block),
    Closure(Vec<(String, Span, Option<TypeExpr>)>, BE),
    Return(Option<BE>), Break, Continue, Fail(BE),
}
#[derive(Clone, Debug)]
pub enum Cond { E(Expr), Let(Pat, Conv, Expr) }
#[derive(Clone, Debug)]
pub struct Arm { pub pats: Vec<Pat>, pub guard: Option<Expr>, pub body: Expr }
#[derive(Clone, Debug)]
pub struct Pat { pub kind: PK, pub span: Span }
#[derive(Clone, Debug)]
pub enum PK { Wild, Bind(String), Lit(BE), Range(BE, BE, bool), Variant(String, Vec<Pat>), Tuple(Vec<Pat>) }
#[derive(Clone, Debug)]
pub struct Block { pub stmts: Vec<Stmt>, pub span: Span }
#[derive(Clone, Debug)]
pub struct Stmt { pub kind: SK, pub span: Span }
#[derive(Clone, Debug)]
pub enum SK {
    Let { mutable: bool, pat: Pat, ty: Option<TypeExpr>, init: Expr, els: Option<Block> },
    Assign(Expr, Option<BinOp>, Expr),
    Expr(Expr),
    While(Cond, Block),
    For { index: Option<(String, Span)>, conv: Conv, pat: Pat, iter: Expr, body: Block },
    Assert(Expr),
}

#[derive(Clone, Debug)]
pub struct Param { pub name: String, pub span: Span, pub conv: Conv, pub ty: TypeExpr, pub default: Option<Expr> }
#[derive(Debug)]
pub struct FnDecl {
    pub name: String, pub name_span: Span, pub span: Span, pub doc: String,
    pub bounds: Vec<(String, Vec<String>)>,
    pub self_conv: Option<Conv>,
    pub params: Vec<Param>, pub ret_view: bool, pub ret: Option<TypeExpr>,
    pub requires: Vec<Expr>, pub ensures: Vec<Expr>,
    pub body: Option<Block>, pub export: bool, pub is_unsafe: bool, pub private: bool,
}
#[derive(Debug)]
pub struct FieldDecl { pub name: String, pub span: Span, pub ty: TypeExpr, pub default: Option<Expr>, pub doc: String }
#[derive(Debug)]
pub struct VariantDecl { pub name: String, pub span: Span, pub fields: Vec<(Option<String>, TypeExpr)>, pub doc: String }
#[derive(Debug)]
pub struct TypeDecl { pub name: String, pub name_span: Span, pub span: Span, pub doc: String, pub params: Vec<String>, pub body: TypeBody, pub private: bool }
#[derive(Debug)]
pub enum TypeBody { Struct(Vec<FieldDecl>), Enum(Vec<VariantDecl>) }
#[derive(Debug)]
pub struct TraitDecl { pub name: String, pub name_span: Span, pub span: Span, pub doc: String, pub fns: Vec<Rc<FnDecl>> }
#[derive(Debug)]
pub struct ImplDecl { pub trait_: Option<(String, Span)>, pub ty: TypeExpr, pub span: Span, pub bounds: Vec<(String, Vec<String>)>, pub fns: Vec<Rc<FnDecl>> }
#[derive(Debug)]
pub struct ConstDecl { pub name: String, pub name_span: Span, pub span: Span, pub doc: String, pub ty: Option<TypeExpr>, pub value: Expr, pub is_static: bool }
#[derive(Debug)]
pub struct ImportDecl { pub path: Vec<String>, pub names: Vec<(String, Span)>, pub span: Span }
#[derive(Debug)]
pub enum Item {
    Fn(Rc<FnDecl>), Type(Rc<TypeDecl>), Trait(Rc<TraitDecl>), Impl(Rc<ImplDecl>), Const(Rc<ConstDecl>), Import(ImportDecl),
    Extern(String, Vec<Rc<FnDecl>>), Test(String, Rc<FnDecl>),
}
