//! Bytecode representation: instructions, constants and code objects.
//!
//! The instruction set is a compact stack machine in the spirit of CPython's
//! wordcode: names and constants live in per-code tables, nested functions are
//! constants holding their own `CodeObject`, and jumps are absolute indices.

use crate::ast::{BinOp, CmpOp, UnOp};
use std::collections::HashSet;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub enum Instr {
    Const(u32),
    LoadName(u32),
    StoreName(u32),
    DeleteName(u32),
    Pop,
    Dup,
    Dup2,
    Rot3,
    Swap,
    Unary(UnOp),
    Bin(BinOp),
    Inplace(BinOp),
    Jump(u32),
    PopJumpIfFalse(u32),
    PopJumpIfTrue(u32),
    /// If TOS is falsy keep it and jump; otherwise pop it and fall through.
    JumpIfFalseKeep(u32),
    Compare(CmpOp),
    /// Fused `Compare` + `PopJumpIfFalse`: jump if the comparison is falsy.
    CompareJumpFalse {
        op: CmpOp,
        target: u32,
    },
    /// Fused `LoadName d; LoadName s; Inplace op; StoreName d` for fast names.
    InplaceName {
        dst: u32,
        src: u32,
        op: BinOp,
    },
    /// Fused `LoadName d; Const k; Inplace op; StoreName d` for fast names.
    InplaceNameConst {
        dst: u32,
        k: u32,
        op: BinOp,
    },
    GetIter,
    ForNext(u32),
    BuildList(u32),
    BuildTuple(u32),
    BuildDict(u32),
    BuildSet(u32),
    BuildSlice(u32),
    Unpack(u32),
    UnpackEx {
        before: u32,
        after: u32,
    },
    LoadSubscr,
    /// Fused `LoadSubscr` + `PopJumpIfFalse`: jump if the item is falsy.
    LoadSubscrJumpFalse {
        target: u32,
    },
    StoreSubscr,
    /// Fused `LoadName obj; LoadName idx; Rot3; StoreSubscr` (fast names).
    /// Consumes the value to store from the stack.
    StoreSubscrFast {
        obj: u32,
        idx: u32,
    },
    DeleteSubscr,
    LoadAttr(u32),
    /// Fused `LoadName obj; LoadAttr attr` for fast names: read an attribute
    /// without pushing the object first.
    LoadAttrName {
        obj: u32,
        attr: u32,
    },
    /// Fused `LoadName obj; Swap; StoreAttr attr`: consume the value on the
    /// stack and store it on `obj.attr`.
    StoreAttrStack {
        obj: u32,
        attr: u32,
    },
    /// Fused `LoadName obj; LoadMethod method`.
    LoadMethodOfName {
        obj: u32,
        method: u32,
    },
    /// Fused `Const k; Bin op`: apply `op` with a constant right operand.
    BinConst {
        op: BinOp,
        k: u32,
    },
    /// Fused `ForNext target; StoreName name` for fast names.
    ForNextStore {
        target: u32,
        name: u32,
    },
    /// Resolves a method call target without materialising a bound method:
    /// pushes `receiver` (or None) then the callable.
    LoadMethod(u32),
    /// Calls the pair pushed by `LoadMethod` with `argc` args / kwargs.
    CallMethod {
        argc: u32,
        kwnames: Vec<u32>,
    },
    StoreAttr(u32),
    DeleteAttr(u32),
    StoreTemp(u8),
    LoadTemp(u8),
    /// Pops a value and appends it to the list held in temp slot `t`.
    AppendTemp(u8),
    Call {
        argc: u32,
        kwnames: Vec<u32>,
    },
    MakeFunction {
        code: u32,
        defaults: u32,
    },
    Return,
    SetupTry(u32),
    PopTry,
    Raise,
    RaiseBare,
    /// Pops a type and an exception copy, pushes whether the exception matches.
    ExceptMatch,
    Reraise,
    AssertFail,
    BuildClass {
        code: u32,
        nbase: u32,
        name: u32,
    },
}

#[derive(Debug, Clone)]
pub enum Constant {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    None,
    Code(Rc<CodeObject>),
}

/// How a name in `CodeObject::names` resolves at runtime; assigned by the
/// compiler so the VM needs no scope-set hashing while executing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// Module body: the module globals dict, then builtins.
    Module,
    /// Class body: class namespace, enclosing scopes, globals, builtins.
    Class,
    /// Function local stored in the frame's fast slot vector.
    LocalFast,
    /// Function local captured by a nested scope (cell variable).
    LocalCell,
    /// Explicitly declared `global`.
    Global,
    /// Explicitly declared `nonlocal`.
    Nonlocal,
    /// Free variable: enclosing scopes, globals, builtins.
    Free,
}

#[derive(Debug, Clone)]
pub struct CodeObject {
    pub name: String,
    pub params: Vec<String>,
    /// Per-instruction inline cache for `LoadAttr`/`StoreAttr`:
    /// `(class id, attribute slot)`.
    pub attr_cache: std::cell::RefCell<Vec<(u64, u32)>>,
    /// Precomputed call setup flags derived from `name_kinds`.
    pub has_fast: bool,
    pub has_cells: bool,
    pub has_local_cells: bool,
    /// Index in `names` for each parameter (parallel to `params`).
    pub param_indices: Vec<u32>,
    /// Resolution kind for each entry of `names`.
    pub name_kinds: Vec<NameKind>,
    pub ntemps: u8,
    pub locals: HashSet<String>,
    pub globals: HashSet<String>,
    pub nonlocals: HashSet<String>,
    pub is_module: bool,
    pub is_class_body: bool,
    pub code: Vec<Instr>,
    pub lines: Vec<u32>,
    pub consts: Vec<Constant>,
    pub names: Vec<String>,
}

impl CodeObject {
    /// Human-readable disassembly, recursing into nested code objects.
    pub fn dis(&self) -> String {
        let mut out = String::new();
        self.dis_into(&mut out, 0);
        out
    }

    fn dis_into(&self, out: &mut String, indent: usize) {
        let pad = "    ".repeat(indent);
        out.push_str(&format!(
            "{pad}code <{}> params={:?} locals={:?}\n",
            self.name,
            self.params,
            self.locals.iter().collect::<Vec<_>>()
        ));
        for (ip, instr) in self.code.iter().enumerate() {
            let line = self.lines.get(ip).copied().unwrap_or(0);
            out.push_str(&format!(
                "{pad}  {ip:4} L{line:<4} {}\n",
                self.fmt_instr(instr)
            ));
        }
        for c in &self.consts {
            if let Constant::Code(code) = c {
                code.dis_into(out, indent + 1);
            }
        }
    }

    fn fmt_instr(&self, instr: &Instr) -> String {
        let name = |i: &u32| -> String {
            self.names
                .get(*i as usize)
                .cloned()
                .unwrap_or_else(|| format!("#{i}"))
        };
        match instr {
            Instr::Const(i) => format!("CONST {}", self.fmt_const(*i)),
            Instr::LoadName(i) => format!("LOAD_NAME {}", name(i)),
            Instr::StoreName(i) => format!("STORE_NAME {}", name(i)),
            Instr::DeleteName(i) => format!("DELETE_NAME {}", name(i)),
            Instr::CompareJumpFalse { op, target } => {
                format!("COMPARE_JUMP_FALSE {op:?} -> {target}")
            }
            Instr::InplaceName { dst, src, op } => {
                format!("INPLACE_NAME {} {:?}= {}", name(dst), op, name(src))
            }
            Instr::InplaceNameConst { dst, k, op } => {
                format!(
                    "INPLACE_NAME_CONST {} {:?}= {}",
                    name(dst),
                    op,
                    self.fmt_const(*k)
                )
            }
            Instr::LoadSubscrJumpFalse { target } => {
                format!("LOAD_SUBSCR_JUMP_FALSE -> {target}")
            }
            Instr::StoreSubscrFast { obj, idx } => {
                format!("STORE_SUBSCR_FAST {}[{}]", name(obj), name(idx))
            }
            Instr::LoadAttr(i) => format!("LOAD_ATTR {}", name(i)),
            Instr::StoreAttr(i) => format!("STORE_ATTR {}", name(i)),
            Instr::DeleteAttr(i) => format!("DELETE_ATTR {}", name(i)),
            Instr::Call { argc, kwnames } => {
                if kwnames.is_empty() {
                    format!("CALL {argc}")
                } else {
                    let kw: Vec<String> = kwnames.iter().map(name).collect();
                    format!("CALL {argc} kw={kw:?}")
                }
            }
            Instr::LoadAttrName { obj, attr } => {
                format!("LOAD_ATTR_NAME {}.{}", name(obj), name(attr))
            }
            Instr::StoreAttrStack { obj, attr } => {
                format!("STORE_ATTR_STACK {}.{}", name(obj), name(attr))
            }
            Instr::LoadMethodOfName { obj, method } => {
                format!("LOAD_METHOD_NAME {}.{}", name(obj), name(method))
            }
            Instr::BinConst { op, k } => {
                format!("BIN_CONST {op:?} {}", self.fmt_const(*k))
            }
            Instr::ForNextStore { target, name: nm } => {
                format!("FOR_NEXT_STORE {} -> {target}", name(nm))
            }
            Instr::LoadMethod(i) => format!("LOAD_METHOD {}", name(i)),
            Instr::CallMethod { argc, kwnames } => {
                if kwnames.is_empty() {
                    format!("CALL_METHOD {argc}")
                } else {
                    let kw: Vec<String> = kwnames.iter().map(name).collect();
                    format!("CALL_METHOD {argc} kw={kw:?}")
                }
            }
            Instr::MakeFunction { code, defaults } => {
                format!("MAKE_FUNCTION const#{code} defaults={defaults}")
            }
            Instr::BuildClass {
                code,
                nbase,
                name: n,
            } => {
                format!("BUILD_CLASS {} const#{code} bases={nbase}", name(n))
            }
            other => format!("{other:?}"),
        }
    }

    fn fmt_const(&self, i: u32) -> String {
        match self.consts.get(i as usize) {
            Some(Constant::Int(v)) => v.to_string(),
            Some(Constant::Float(v)) => v.to_string(),
            Some(Constant::Str(s)) => format!("{s:?}"),
            Some(Constant::Bool(b)) => b.to_string(),
            Some(Constant::None) => "None".into(),
            Some(Constant::Code(c)) => format!("<code {}>", c.name),
            None => "?".into(),
        }
    }
}
