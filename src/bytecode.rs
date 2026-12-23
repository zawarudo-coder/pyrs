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
    StoreSubscr,
    DeleteSubscr,
    LoadAttr(u32),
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

#[derive(Debug, Clone)]
pub struct CodeObject {
    pub name: String,
    pub params: Vec<String>,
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
