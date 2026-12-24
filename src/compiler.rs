//! Bytecode compiler.
//!
//! Walks the AST, resolves scope structure the way CPython's symtable does
//! (locals vs globals vs nonlocals, scanned per function without descending
//! into nested scopes), and emits stack-machine bytecode plus a code object.

use crate::ast::*;
use crate::bytecode::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

struct LoopCtx {
    continue_ip: usize,
    for_depth_before: usize,
    is_for: bool,
    try_depth: usize,
    breaks: Vec<usize>,
    continues: Vec<usize>,
}

#[derive(Clone)]
enum TryEntry {
    Except,
    Finally(Vec<Stmt>),
}

#[derive(Clone, Copy)]
enum CompKind<'a> {
    List(&'a Expr),
    Set(&'a Expr),
    Dict(&'a Expr, &'a Expr),
}

pub struct Compiler {
    name: String,
    params: Vec<String>,
    locals: HashSet<String>,
    globals: HashSet<String>,
    nonlocals: HashSet<String>,
    captured: HashSet<String>,
    is_module: bool,
    is_class_body: bool,
    code: Vec<Instr>,
    lines: Vec<u32>,
    consts: Vec<Constant>,
    names: Vec<String>,
    name_map: HashMap<String, u32>,
    ntemps: u8,
    loops: Vec<LoopCtx>,
    for_depth: usize,
    try_stack: Vec<TryEntry>,
    in_finally: bool,
    cur_line: u32,
}

pub fn compile_module(body: &[Stmt]) -> Result<Rc<CodeObject>, String> {
    let mut c = Compiler::new(
        "<module>".to_string(),
        Vec::new(),
        HashSet::new(),
        HashSet::new(),
        HashSet::new(),
        true,
        false,
    );
    c.compile_stmts(body)?;
    let none = c.add_const(Constant::None);
    c.emit(Instr::Const(none));
    c.emit(Instr::Return);
    Ok(c.finish())
}

impl Compiler {
    fn new(
        name: String,
        params: Vec<String>,
        locals: HashSet<String>,
        globals: HashSet<String>,
        nonlocals: HashSet<String>,
        is_module: bool,
        is_class_body: bool,
    ) -> Self {
        Compiler {
            name,
            params,
            locals,
            globals,
            nonlocals,
            captured: HashSet::new(),
            is_module,
            is_class_body,
            code: Vec::new(),
            lines: Vec::new(),
            consts: Vec::new(),
            names: Vec::new(),
            name_map: HashMap::new(),
            ntemps: 0,
            loops: Vec::new(),
            for_depth: 0,
            try_stack: Vec::new(),
            in_finally: false,
            cur_line: 1,
        }
    }

    fn finish(mut self) -> Rc<CodeObject> {
        // Parameters are always part of `names` (even when unused in the body).
        for p in self.params.clone() {
            self.name_idx(&p);
        }
        let name_kinds: Vec<NameKind> = self
            .names
            .iter()
            .map(|n| {
                if self.is_module {
                    NameKind::Module
                } else if self.is_class_body {
                    NameKind::Class
                } else if self.globals.contains(n) {
                    NameKind::Global
                } else if self.nonlocals.contains(n) {
                    NameKind::Nonlocal
                } else if self.locals.contains(n) {
                    if self.captured.contains(n) {
                        NameKind::LocalCell
                    } else {
                        NameKind::LocalFast
                    }
                } else {
                    NameKind::Free
                }
            })
            .collect();
        let mut has_fast = false;
        let mut has_cells = false;
        let mut has_local_cells = false;
        for kind in &name_kinds {
            match kind {
                NameKind::LocalFast | NameKind::Global => has_fast = true,
                NameKind::Free => {
                    has_fast = true;
                    has_cells = true;
                }
                NameKind::LocalCell => {
                    has_cells = true;
                    has_local_cells = true;
                }
                NameKind::Nonlocal => has_cells = true,
                NameKind::Module | NameKind::Class => {}
            }
        }
        for p in &self.params {
            if let Some(i) = self.name_map.get(p) {
                if name_kinds.get(*i as usize) != Some(&NameKind::LocalCell) {
                    has_fast = true;
                }
            }
        }
        let kinds_for_peephole = name_kinds.clone();
        self.peephole(&kinds_for_peephole);
        let code_len = self.code.len();
        let param_indices: Vec<u32> = self
            .params
            .iter()
            .map(|p| self.name_map.get(p).copied().unwrap_or(0))
            .collect();
        Rc::new(CodeObject {
            name: self.name,
            params: self.params,
            attr_cache: std::cell::RefCell::new(vec![(0, 0); code_len]),
            has_fast,
            has_cells,
            has_local_cells,
            param_indices,
            name_kinds,
            ntemps: self.ntemps,
            locals: self.locals,
            globals: self.globals,
            nonlocals: self.nonlocals,
            is_module: self.is_module,
            is_class_body: self.is_class_body,
            code: self.code,
            lines: self.lines,
            consts: self.consts,
            names: self.names,
        })
    }

    /// Rewrites hot instruction windows into superinstructions. Any window a
    /// jump points into is left alone so control flow stays exact.
    fn peephole(&mut self, kinds: &[NameKind]) {
        loop {
            let n = self.code.len();
            let mut fused = false;
            let mut i = 0;
            while i < n && !fused {
                if i + 1 < n {
                    if let (Instr::Compare(op), Instr::PopJumpIfFalse(t)) =
                        (&self.code[i], &self.code[i + 1])
                    {
                        let (op, t) = (*op, *t);
                        if !self.jumps_into_window(i, i + 2) {
                            let target = if (t as usize) >= i + 2 { t - 1 } else { t };
                            self.replace_window(i, 2, Instr::CompareJumpFalse { op, target });
                            fused = true;
                            break;
                        }
                    }
                    if let (Instr::LoadSubscr, Instr::PopJumpIfFalse(t)) =
                        (&self.code[i], &self.code[i + 1])
                    {
                        let t = *t;
                        if !self.jumps_into_window(i, i + 2) {
                            let target = if (t as usize) >= i + 2 { t - 1 } else { t };
                            self.replace_window(i, 2, Instr::LoadSubscrJumpFalse { target });
                            fused = true;
                            break;
                        }
                    }
                }
                if i + 1 < n {
                    match (&self.code[i], &self.code[i + 1]) {
                        (Instr::LoadName(o), Instr::LoadAttr(a)) if fast_kind(kinds, *o) => {
                            let (o, a) = (*o, *a);
                            if !self.jumps_into_window(i, i + 2) {
                                self.replace_window(i, 2, Instr::LoadAttrName { obj: o, attr: a });
                                fused = true;
                                break;
                            }
                        }
                        (Instr::LoadName(o), Instr::LoadMethod(m)) if fast_kind(kinds, *o) => {
                            let (o, m) = (*o, *m);
                            if !self.jumps_into_window(i, i + 2) {
                                self.replace_window(
                                    i,
                                    2,
                                    Instr::LoadMethodOfName { obj: o, method: m },
                                );
                                fused = true;
                                break;
                            }
                        }
                        (Instr::Const(k), Instr::Bin(op)) => {
                            let (k, op) = (*k, *op);
                            if !self.jumps_into_window(i, i + 2) {
                                self.replace_window(i, 2, Instr::BinConst { op, k });
                                fused = true;
                                break;
                            }
                        }
                        (Instr::ForNext(t), Instr::StoreName(nm)) if fast_kind(kinds, *nm) => {
                            let (t, nm) = (*t, *nm);
                            if !self.jumps_into_window(i, i + 2) {
                                let target = if (t as usize) >= i + 2 { t - 1 } else { t };
                                self.replace_window(i, 2, Instr::ForNextStore { target, name: nm });
                                fused = true;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                if i + 2 < n {
                    if let (Instr::LoadName(o), Instr::Swap, Instr::StoreAttr(a)) =
                        (&self.code[i], &self.code[i + 1], &self.code[i + 2])
                    {
                        if fast_kind(kinds, *o) && !self.jumps_into_window(i, i + 3) {
                            let (o, a) = (*o, *a);
                            self.replace_window(i, 3, Instr::StoreAttrStack { obj: o, attr: a });
                            fused = true;
                            break;
                        }
                    }
                }
                if i + 3 < n {
                    match (
                        &self.code[i],
                        &self.code[i + 1],
                        &self.code[i + 2],
                        &self.code[i + 3],
                    ) {
                        (
                            Instr::LoadName(d1),
                            Instr::LoadName(src),
                            Instr::Inplace(op),
                            Instr::StoreName(d2),
                        ) if d1 == d2 && fast_kind(kinds, *d1) && fast_kind(kinds, *src) => {
                            let (d, src, op) = (*d1, *src, *op);
                            if !self.jumps_into_window(i, i + 4) {
                                self.replace_window(i, 4, Instr::InplaceName { dst: d, src, op });
                                fused = true;
                                break;
                            }
                        }
                        (
                            Instr::LoadName(d1),
                            Instr::Const(k),
                            Instr::Inplace(op),
                            Instr::StoreName(d2),
                        ) if d1 == d2 && fast_kind(kinds, *d1) => {
                            let (d, k, op) = (*d1, *k, *op);
                            if !self.jumps_into_window(i, i + 4) {
                                self.replace_window(
                                    i,
                                    4,
                                    Instr::InplaceNameConst { dst: d, k, op },
                                );
                                fused = true;
                                break;
                            }
                        }
                        (
                            Instr::LoadName(obj),
                            Instr::LoadName(idx),
                            Instr::Rot3,
                            Instr::StoreSubscr,
                        ) if fast_kind(kinds, *obj) && fast_kind(kinds, *idx) => {
                            let (obj, idx) = (*obj, *idx);
                            if !self.jumps_into_window(i, i + 4) {
                                self.replace_window(i, 4, Instr::StoreSubscrFast { obj, idx });
                                fused = true;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                i += 1;
            }
            if !fused {
                break;
            }
        }
    }

    /// A jump to the window's first instruction is fine (the fused
    /// instruction does the same work); a jump into its interior is not.
    fn jumps_into_window(&self, start: usize, end: usize) -> bool {
        self.code.iter().any(|instr| match jump_target(instr) {
            Some(t) => {
                let t = t as usize;
                t > start && t < end
            }
            None => false,
        })
    }

    fn replace_window(&mut self, at: usize, len: usize, new_instr: Instr) {
        for instr in self.code.iter_mut() {
            if let Some(t) = jump_target_mut(instr) {
                let tv = *t as usize;
                if tv >= at + len {
                    *t = (tv - (len - 1)) as u32;
                }
            }
        }
        self.code.splice(at..at + len, std::iter::once(new_instr));
        let line = self.lines[at];
        self.lines.splice(at..at + len, std::iter::once(line));
    }

    // ---- emission helpers ----------------------------------------------

    fn emit(&mut self, instr: Instr) -> usize {
        self.code.push(instr);
        self.lines.push(self.cur_line);
        self.code.len() - 1
    }

    fn here(&self) -> usize {
        self.code.len()
    }

    fn patch_jump(&mut self, idx: usize, target: usize) {
        let target = target as u32;
        match &mut self.code[idx] {
            Instr::Jump(t)
            | Instr::PopJumpIfFalse(t)
            | Instr::PopJumpIfTrue(t)
            | Instr::JumpIfFalseKeep(t)
            | Instr::ForNext(t)
            | Instr::SetupTry(t) => *t = target,
            other => panic!("patch_jump on non-jump instruction {other:?}"),
        }
    }

    fn add_const(&mut self, c: Constant) -> u32 {
        self.consts.push(c);
        (self.consts.len() - 1) as u32
    }

    fn compile_none(&mut self) -> Result<(), String> {
        let i = self.add_const(Constant::None);
        self.emit(Instr::Const(i));
        Ok(())
    }

    fn name_idx(&mut self, name: &str) -> u32 {
        if let Some(i) = self.name_map.get(name) {
            return *i;
        }
        let i = self.names.len() as u32;
        self.names.push(name.to_string());
        self.name_map.insert(name.to_string(), i);
        i
    }

    fn alloc_temp(&mut self) -> Result<u8, String> {
        if self.ntemps >= 250 {
            return Err(format!(
                "line {}: too many temporaries in one function",
                self.cur_line
            ));
        }
        let t = self.ntemps;
        self.ntemps += 1;
        Ok(t)
    }

    // ---- scope scanning (symtable equivalent) --------------------------

    fn compile_function(
        name: String,
        params: &[Param],
        body: &[Stmt],
        is_class_body: bool,
    ) -> Result<Rc<CodeObject>, String> {
        let (locals, globals, nonlocals) = scan_scope(params, body)?;
        let param_names: Vec<String> = params.iter().map(|p| p.name.clone()).collect();
        let mut captured = HashSet::new();
        if !is_class_body {
            // A local becomes a cell when any nested scope mentions its name.
            for n in names_used_in_nested_scopes(body) {
                if locals.contains(&n) {
                    captured.insert(n);
                }
            }
        }
        let mut c = Compiler::new(
            name,
            param_names,
            locals,
            globals,
            nonlocals,
            false,
            is_class_body,
        );
        c.captured = captured;
        c.compile_stmts(body)?;
        c.cur_line = body.last().map(|s| s.line).unwrap_or(c.cur_line);
        let none = c.add_const(Constant::None);
        c.emit(Instr::Const(none));
        c.emit(Instr::Return);
        Ok(c.finish())
    }

    fn compile_lambda_impl(params: &[Param], body: &Expr) -> Result<Rc<CodeObject>, String> {
        let ret = Stmt {
            line: 0,
            kind: StmtKind::Return(Some(body.clone())),
        };
        let stmts = vec![ret];
        Compiler::compile_function("<lambda>".to_string(), params, &stmts, false)
    }

    // ---- statements ----------------------------------------------------

    fn compile_stmts(&mut self, stmts: &[Stmt]) -> Result<(), String> {
        for s in stmts {
            self.compile_stmt(s)?;
        }
        Ok(())
    }

    fn compile_stmt(&mut self, stmt: &Stmt) -> Result<(), String> {
        self.cur_line = stmt.line;
        match &stmt.kind {
            StmtKind::Expr(e) => {
                self.compile_expr(e)?;
                self.emit(Instr::Pop);
            }
            StmtKind::Pass => {}
            StmtKind::Assign { targets, value } => {
                self.compile_expr(value)?;
                for (i, t) in targets.iter().enumerate() {
                    if i + 1 < targets.len() {
                        self.emit(Instr::Dup);
                    }
                    self.store_target(t)?;
                }
            }
            StmtKind::AugAssign { target, op, value } => {
                self.compile_aug_assign(target, *op, value)?;
            }
            StmtKind::If { test, body, orelse } => {
                self.compile_expr(test)?;
                let jf = self.emit(Instr::PopJumpIfFalse(0));
                self.compile_stmts(body)?;
                if orelse.is_empty() {
                    let end = self.here();
                    self.patch_jump(jf, end);
                } else {
                    let jend = self.emit(Instr::Jump(0));
                    let else_ip = self.here();
                    self.patch_jump(jf, else_ip);
                    self.compile_stmts(orelse)?;
                    let end = self.here();
                    self.patch_jump(jend, end);
                }
            }
            StmtKind::While { test, body, orelse } => {
                let start = self.here();
                self.compile_expr(test)?;
                let jf = self.emit(Instr::PopJumpIfFalse(0));
                self.loops.push(LoopCtx {
                    continue_ip: start,
                    for_depth_before: self.for_depth,
                    is_for: false,
                    try_depth: self.try_stack.len(),
                    breaks: Vec::new(),
                    continues: Vec::new(),
                });
                self.compile_stmts(body)?;
                let ctx = self.loops.pop().unwrap();
                let back = self.emit(Instr::Jump(start as u32));
                let _ = back;
                let else_ip = self.here();
                self.patch_jump(jf, else_ip);
                self.compile_stmts(orelse)?;
                let end = self.here();
                for j in ctx.breaks {
                    self.patch_jump(j, end);
                }
                for j in ctx.continues {
                    self.patch_jump(j, ctx.continue_ip);
                }
            }
            StmtKind::For {
                target,
                iter,
                body,
                orelse,
            } => {
                self.compile_expr(iter)?;
                self.emit(Instr::GetIter);
                self.for_depth += 1;
                let start = self.here();
                let next = self.emit(Instr::ForNext(0));
                self.store_target(target)?;
                self.loops.push(LoopCtx {
                    continue_ip: start,
                    for_depth_before: self.for_depth - 1,
                    is_for: true,
                    try_depth: self.try_stack.len(),
                    breaks: Vec::new(),
                    continues: Vec::new(),
                });
                self.compile_stmts(body)?;
                let ctx = self.loops.pop().unwrap();
                self.emit(Instr::Jump(start as u32));
                let else_ip = self.here();
                self.patch_jump(next, else_ip);
                self.for_depth -= 1;
                self.compile_stmts(orelse)?;
                let end = self.here();
                for j in ctx.breaks {
                    self.patch_jump(j, end);
                }
                for j in ctx.continues {
                    self.patch_jump(j, ctx.continue_ip);
                }
            }
            StmtKind::Def { name, params, body } => {
                let n_defaults = params.iter().filter(|p| p.default.is_some()).count();
                for p in params {
                    if let Some(d) = &p.default {
                        self.compile_expr(d)?;
                    }
                }
                let code = Self::compile_function(name.clone(), params, body, false)?;
                let ci = self.add_const(Constant::Code(code));
                self.emit(Instr::MakeFunction {
                    code: ci,
                    defaults: n_defaults as u32,
                });
                let ni = self.name_idx(name);
                self.emit(Instr::StoreName(ni));
            }
            StmtKind::Class { name, bases, body } => {
                for b in bases {
                    self.compile_expr(b)?;
                }
                let code = Self::compile_function(name.clone(), &[], body, true)?;
                let ci = self.add_const(Constant::Code(code));
                let ni = self.name_idx(name);
                self.emit(Instr::BuildClass {
                    code: ci,
                    nbase: bases.len() as u32,
                    name: ni,
                });
                self.emit(Instr::StoreName(ni));
            }
            StmtKind::Return(opt) => {
                if self.is_module || self.is_class_body {
                    return Err(format!("line {}: 'return' outside function", self.cur_line));
                }
                match opt {
                    Some(e) => self.compile_expr(e)?,
                    None => self.compile_none()?,
                }
                self.unwind_tries(0)?;
                self.emit(Instr::Return);
            }
            StmtKind::Break => self.compile_break()?,
            StmtKind::Continue => self.compile_continue()?,
            StmtKind::Global(_) | StmtKind::Nonlocal(_) => {}
            StmtKind::Delete(targets) => {
                for t in targets {
                    self.compile_delete(t)?;
                }
            }
            StmtKind::Raise(Some(e)) => {
                self.compile_expr(e)?;
                self.emit(Instr::Raise);
            }
            StmtKind::Raise(None) => {
                self.emit(Instr::RaiseBare);
            }
            StmtKind::Assert { test, msg } => {
                self.compile_expr(test)?;
                let jt = self.emit(Instr::PopJumpIfTrue(0));
                match msg {
                    Some(m) => self.compile_expr(m)?,
                    None => self.compile_none()?,
                }
                self.emit(Instr::AssertFail);
                let end = self.here();
                self.patch_jump(jt, end);
            }
            StmtKind::Try {
                body,
                handlers,
                orelse,
                finalbody,
            } => {
                self.compile_try(body, handlers, orelse, finalbody)?;
            }
        }
        Ok(())
    }

    fn compile_break(&mut self) -> Result<(), String> {
        if self.in_finally {
            return Err(format!(
                "line {}: 'break' inside a finally block is not supported by pyrs",
                self.cur_line
            ));
        }
        let (try_depth, for_count) = match self.loops.last() {
            // Breaking out of the innermost loop pops its own iterator (if
            // it is a for loop), so everything above `for_depth_before` goes.
            Some(ctx) => (ctx.try_depth, ctx.for_depth_before),
            None => return Err(format!("line {}: 'break' outside loop", self.cur_line)),
        };
        let pops = self.for_depth - for_count;
        self.unwind_tries(try_depth)?;
        for _ in 0..pops {
            self.emit(Instr::Pop);
        }
        let j = self.emit(Instr::Jump(0));
        self.loops.last_mut().unwrap().breaks.push(j);
        Ok(())
    }

    fn compile_continue(&mut self) -> Result<(), String> {
        if self.in_finally {
            return Err(format!(
                "line {}: 'continue' inside a finally block is not supported by pyrs",
                self.cur_line
            ));
        }
        let (try_depth, for_count, continue_ip) = match self.loops.last() {
            Some(ctx) => (
                ctx.try_depth,
                ctx.for_depth_before + usize::from(ctx.is_for),
                ctx.continue_ip,
            ),
            None => {
                return Err(format!(
                    "line {}: 'continue' not properly in loop",
                    self.cur_line
                ))
            }
        };
        let pops = self.for_depth - for_count;
        self.unwind_tries(try_depth)?;
        for _ in 0..pops {
            self.emit(Instr::Pop);
        }
        let j = self.emit(Instr::Jump(0));
        let _ = continue_ip;
        self.loops.last_mut().unwrap().continues.push(j);
        Ok(())
    }

    /// Emits `PopTry` (and inline finally bodies) for handler entries above
    /// `target`, so control flow leaving `try` blocks keeps the VM handler
    /// stack balanced. Reads the try stack without popping it: the try blocks
    /// are still lexically active for code compiled after this break/continue.
    /// While an inline finally body is compiled, the entry being unwound is
    /// hidden from the stack so a `return` inside it only unwinds outer tries.
    fn unwind_tries(&mut self, target: usize) -> Result<(), String> {
        if self.try_stack.len() <= target {
            return Ok(());
        }
        let saved = self.try_stack.clone();
        let entries: Vec<TryEntry> = self.try_stack[target..].iter().rev().cloned().collect();
        let mut len = self.try_stack.len();
        for entry in entries {
            len -= 1;
            self.emit(Instr::PopTry);
            if let TryEntry::Finally(body) = entry {
                self.try_stack.truncate(len);
                let res = self.compile_finally(&body);
                self.try_stack = saved.clone();
                res?;
            }
        }
        Ok(())
    }

    fn compile_finally(&mut self, body: &[Stmt]) -> Result<(), String> {
        let prev = self.in_finally;
        self.in_finally = true;
        let res = self.compile_stmts(body);
        self.in_finally = prev;
        res
    }

    fn compile_try(
        &mut self,
        body: &[Stmt],
        handlers: &[ExceptHandler],
        orelse: &[Stmt],
        finalbody: &[Stmt],
    ) -> Result<(), String> {
        if finalbody.is_empty() {
            return self.compile_try_core(body, handlers, orelse);
        }
        let setup = self.emit(Instr::SetupTry(0));
        self.try_stack.push(TryEntry::Finally(finalbody.to_vec()));
        self.compile_try_core(body, handlers, orelse)?;
        // normal path: pop finally handler, run finally, skip the exception path
        self.emit(Instr::PopTry);
        self.try_stack.pop();
        self.compile_finally(finalbody)?;
        let jend = self.emit(Instr::Jump(0));
        // exception path: exception is on the stack
        let fin_ip = self.here();
        self.patch_jump(setup, fin_ip);
        self.compile_finally(finalbody)?;
        self.emit(Instr::Reraise);
        let end = self.here();
        self.patch_jump(jend, end);
        Ok(())
    }

    fn compile_try_core(
        &mut self,
        body: &[Stmt],
        handlers: &[ExceptHandler],
        orelse: &[Stmt],
    ) -> Result<(), String> {
        if handlers.is_empty() {
            self.compile_stmts(body)?;
            self.compile_stmts(orelse)?;
            return Ok(());
        }
        let setup = self.emit(Instr::SetupTry(0));
        self.try_stack.push(TryEntry::Except);
        self.compile_stmts(body)?;
        self.emit(Instr::PopTry);
        self.try_stack.pop();
        let j_skip_handlers = self.emit(Instr::Jump(0));
        let handler_ip = self.here();
        self.patch_jump(setup, handler_ip);
        let mut end_jumps = Vec::new();
        for h in handlers {
            let jf = match &h.typ {
                Some(typ) => {
                    self.emit(Instr::Dup); // [exc, exc]
                    self.compile_expr(typ)?; // [exc, exc, typ]
                    self.emit(Instr::ExceptMatch); // [exc, bool]
                    Some(self.emit(Instr::PopJumpIfFalse(0)))
                }
                None => None,
            };
            if let Some(nm) = &h.name {
                let ni = self.name_idx(nm);
                self.emit(Instr::StoreName(ni));
            } else {
                self.emit(Instr::Pop);
            }
            self.compile_stmts(&h.body)?;
            end_jumps.push(self.emit(Instr::Jump(0)));
            let next_ip = self.here();
            if let Some(jf) = jf {
                self.patch_jump(jf, next_ip);
            }
        }
        self.emit(Instr::Reraise);
        let else_ip = self.here();
        self.patch_jump(j_skip_handlers, else_ip);
        self.compile_stmts(orelse)?;
        let end = self.here();
        for j in end_jumps {
            self.patch_jump(j, end);
        }
        Ok(())
    }

    fn compile_delete(&mut self, target: &Expr) -> Result<(), String> {
        match target {
            Expr::Name(n) => {
                let ni = self.name_idx(n);
                self.emit(Instr::DeleteName(ni));
            }
            Expr::Attr { obj, name } => {
                self.compile_expr(obj)?;
                let ni = self.name_idx(name);
                self.emit(Instr::DeleteAttr(ni));
            }
            Expr::Subscript { obj, index } => {
                self.compile_expr(obj)?;
                self.compile_expr(index)?;
                self.emit(Instr::DeleteSubscr);
            }
            Expr::Tuple(elts) | Expr::List(elts) => {
                for e in elts {
                    self.compile_delete(e)?;
                }
            }
            _ => return Err(format!("line {}: cannot delete expression", self.cur_line)),
        }
        Ok(())
    }

    fn compile_aug_assign(&mut self, target: &Expr, op: BinOp, value: &Expr) -> Result<(), String> {
        match target {
            Expr::Name(n) => {
                let ni = self.name_idx(n);
                self.emit(Instr::LoadName(ni));
                self.compile_expr(value)?;
                self.emit(Instr::Inplace(op));
                let ni = self.name_idx(n);
                self.emit(Instr::StoreName(ni));
            }
            Expr::Attr { obj, name } => {
                self.compile_expr(obj)?;
                self.emit(Instr::Dup);
                let ni = self.name_idx(name);
                self.emit(Instr::LoadAttr(ni));
                self.compile_expr(value)?;
                self.emit(Instr::Inplace(op));
                let ni = self.name_idx(name);
                self.emit(Instr::StoreAttr(ni));
            }
            Expr::Subscript { obj, index } => {
                if matches!(**index, Expr::Slice { .. }) {
                    return Err(format!(
                        "line {}: augmented assignment to a slice is not supported by pyrs",
                        self.cur_line
                    ));
                }
                self.compile_expr(obj)?;
                self.compile_expr(index)?;
                self.emit(Instr::Dup2);
                self.emit(Instr::LoadSubscr);
                self.compile_expr(value)?;
                self.emit(Instr::Inplace(op));
                self.emit(Instr::StoreSubscr);
            }
            _ => {
                return Err(format!(
                    "line {}: illegal expression for augmented assignment",
                    self.cur_line
                ))
            }
        }
        Ok(())
    }

    /// Stores TOS into an assignment target, consuming it.
    fn store_target(&mut self, target: &Expr) -> Result<(), String> {
        match target {
            Expr::Name(n) => {
                let ni = self.name_idx(n);
                self.emit(Instr::StoreName(ni));
            }
            Expr::Attr { obj, name } => {
                self.compile_expr(obj)?; // [value, obj]
                self.emit(Instr::Swap); // [obj, value]
                let ni = self.name_idx(name);
                self.emit(Instr::StoreAttr(ni));
            }
            Expr::Subscript { obj, index } => {
                self.compile_expr(obj)?; // [value, obj]
                self.compile_expr(index)?; // [value, obj, idx]
                self.emit(Instr::Rot3); // [obj, idx, value]
                self.emit(Instr::StoreSubscr);
            }
            Expr::Tuple(elts) | Expr::List(elts) => {
                let star = elts.iter().position(|e| matches!(e, Expr::Starred(_)));
                match star {
                    Some(pos) => {
                        let before = pos as u32;
                        let after = (elts.len() - pos - 1) as u32;
                        self.emit(Instr::UnpackEx { before, after });
                        for (i, e) in elts.iter().enumerate() {
                            if i == pos {
                                match e {
                                    Expr::Starred(inner) => self.store_target(inner)?,
                                    _ => unreachable!(),
                                }
                            } else {
                                self.store_target(e)?;
                            }
                        }
                    }
                    None => {
                        self.emit(Instr::Unpack(elts.len() as u32));
                        for e in elts {
                            self.store_target(e)?;
                        }
                    }
                }
            }
            Expr::Starred(inner) => self.store_target(inner)?,
            _ => {
                return Err(format!(
                    "line {}: cannot assign to expression",
                    self.cur_line
                ))
            }
        }
        Ok(())
    }

    // ---- expressions ---------------------------------------------------

    fn compile_expr(&mut self, e: &Expr) -> Result<(), String> {
        match e {
            Expr::Int(v) => {
                let i = self.add_const(Constant::Int(*v));
                self.emit(Instr::Const(i));
            }
            Expr::Float(v) => {
                let i = self.add_const(Constant::Float(*v));
                self.emit(Instr::Const(i));
            }
            Expr::Str(s) => {
                let i = self.add_const(Constant::Str(s.clone()));
                self.emit(Instr::Const(i));
            }
            Expr::Bool(b) => {
                let i = self.add_const(Constant::Bool(*b));
                self.emit(Instr::Const(i));
            }
            Expr::None => self.compile_none()?,
            Expr::Name(n) => {
                let ni = self.name_idx(n);
                self.emit(Instr::LoadName(ni));
            }
            Expr::List(elts) => {
                for el in elts {
                    if matches!(el, Expr::Starred(_)) {
                        return Err(format!(
                            "line {}: starred expressions in list literals are not supported by pyrs",
                            self.cur_line
                        ));
                    }
                    self.compile_expr(el)?;
                }
                self.emit(Instr::BuildList(elts.len() as u32));
            }
            Expr::Tuple(elts) => {
                for el in elts {
                    if matches!(el, Expr::Starred(_)) {
                        return Err(format!(
                            "line {}: starred expressions in tuple literals are not supported by pyrs",
                            self.cur_line
                        ));
                    }
                    self.compile_expr(el)?;
                }
                self.emit(Instr::BuildTuple(elts.len() as u32));
            }
            Expr::Dict(pairs) => {
                for (k, v) in pairs {
                    self.compile_expr(k)?;
                    self.compile_expr(v)?;
                }
                self.emit(Instr::BuildDict(pairs.len() as u32));
            }
            Expr::Set(elts) => {
                for el in elts {
                    self.compile_expr(el)?;
                }
                self.emit(Instr::BuildSet(elts.len() as u32));
            }
            Expr::Unary { op, operand } => {
                self.compile_expr(operand)?;
                self.emit(Instr::Unary(*op));
            }
            Expr::Binary { op, left, right } => {
                self.compile_expr(left)?;
                self.compile_expr(right)?;
                self.emit(Instr::Bin(*op));
            }
            Expr::BoolOp { op, values } => {
                self.compile_expr(&values[0])?;
                let mut jumps = Vec::new();
                for v in &values[1..] {
                    self.emit(Instr::Dup);
                    let j = match op {
                        BoolOp::And => self.emit(Instr::PopJumpIfFalse(0)),
                        BoolOp::Or => self.emit(Instr::PopJumpIfTrue(0)),
                    };
                    jumps.push(j);
                    self.emit(Instr::Pop);
                    self.compile_expr(v)?;
                }
                let end = self.here();
                for j in jumps {
                    self.patch_jump(j, end);
                }
            }
            Expr::Compare {
                left,
                ops,
                comparators,
            } => {
                if ops.len() == 1 {
                    self.compile_expr(left)?;
                    self.compile_expr(&comparators[0])?;
                    self.emit(Instr::Compare(ops[0]));
                } else {
                    let t = self.alloc_temp()?;
                    self.compile_expr(left)?;
                    let n = ops.len();
                    let mut short_jumps = Vec::new();
                    for i in 0..n {
                        self.compile_expr(&comparators[i])?;
                        if i + 1 < n {
                            self.emit(Instr::Dup);
                            self.emit(Instr::StoreTemp(t));
                            self.emit(Instr::Compare(ops[i]));
                            let j = self.emit(Instr::JumpIfFalseKeep(0));
                            short_jumps.push(j);
                            self.emit(Instr::LoadTemp(t));
                        } else {
                            self.emit(Instr::Compare(ops[i]));
                        }
                    }
                    let end = self.here();
                    for j in short_jumps {
                        self.patch_jump(j, end);
                    }
                }
            }
            Expr::Ternary { test, then, orelse } => {
                self.compile_expr(test)?;
                let jf = self.emit(Instr::PopJumpIfFalse(0));
                self.compile_expr(then)?;
                let jend = self.emit(Instr::Jump(0));
                let else_ip = self.here();
                self.patch_jump(jf, else_ip);
                self.compile_expr(orelse)?;
                let end = self.here();
                self.patch_jump(jend, end);
            }
            Expr::Call { func, args, kwargs } => {
                // `obj.method(...)` resolves the method before the arguments
                // are evaluated (as CPython does) and skips building a bound
                // method object.
                let is_method = match func.as_ref() {
                    Expr::Attr { obj, name } => {
                        self.compile_expr(obj)?;
                        let ni = self.name_idx(name);
                        self.emit(Instr::LoadMethod(ni));
                        true
                    }
                    other => {
                        self.compile_expr(other)?;
                        false
                    }
                };
                for a in args {
                    if matches!(a, Expr::Starred(_)) {
                        return Err(format!(
                            "line {}: *args in calls are not supported by pyrs",
                            self.cur_line
                        ));
                    }
                    self.compile_expr(a)?;
                }
                let mut kwnames = Vec::new();
                for (name, v) in kwargs {
                    self.compile_expr(v)?;
                    kwnames.push(self.name_idx(name));
                }
                if is_method {
                    self.emit(Instr::CallMethod {
                        argc: args.len() as u32,
                        kwnames,
                    });
                } else {
                    self.emit(Instr::Call {
                        argc: args.len() as u32,
                        kwnames,
                    });
                }
            }
            Expr::Attr { obj, name } => {
                self.compile_expr(obj)?;
                let ni = self.name_idx(name);
                self.emit(Instr::LoadAttr(ni));
            }
            Expr::Subscript { obj, index } => {
                self.compile_expr(obj)?;
                self.compile_expr(index)?;
                self.emit(Instr::LoadSubscr);
            }
            Expr::Slice { start, stop, step } => {
                for part in [start, stop, step] {
                    match part {
                        Some(e) => self.compile_expr(e)?,
                        None => self.compile_none()?,
                    }
                }
                self.emit(Instr::BuildSlice(3));
            }
            Expr::Lambda { params, body } => {
                let n_defaults = params.iter().filter(|p| p.default.is_some()).count();
                for p in params {
                    if let Some(d) = &p.default {
                        self.compile_expr(d)?;
                    }
                }
                let code = Self::compile_lambda_impl(params, body)?;
                let ci = self.add_const(Constant::Code(code));
                self.emit(Instr::MakeFunction {
                    code: ci,
                    defaults: n_defaults as u32,
                });
            }
            Expr::ListComp { elt, clauses } => {
                self.compile_comprehension(CompKind::List(elt), clauses)?;
            }
            Expr::SetComp { elt, clauses } => {
                self.compile_comprehension(CompKind::Set(elt), clauses)?;
            }
            Expr::DictComp {
                key,
                value,
                clauses,
            } => {
                self.compile_comprehension(CompKind::Dict(key, value), clauses)?;
            }
            Expr::Starred(_) => {
                return Err(format!(
                    "line {}: starred expression is not allowed here",
                    self.cur_line
                ))
            }
        }
        Ok(())
    }

    fn compile_comprehension(
        &mut self,
        kind: CompKind,
        clauses: &[CompClause],
    ) -> Result<(), String> {
        let mut locals: HashSet<String> = HashSet::new();
        locals.insert(".0".to_string());
        for cl in clauses {
            collect_names(&cl.target, &mut locals)?;
        }
        let mut c = Compiler::new(
            "<comp>".to_string(),
            vec![".0".to_string()],
            locals,
            HashSet::new(),
            HashSet::new(),
            false,
            false,
        );
        // Locals referenced by lambdas / nested comprehensions inside this
        // comprehension are closure cells too.
        let mut nested = HashSet::new();
        match kind {
            CompKind::List(e) | CompKind::Set(e) => scan_nested_expr(e, &mut nested),
            CompKind::Dict(k, v) => {
                scan_nested_expr(k, &mut nested);
                scan_nested_expr(v, &mut nested);
            }
        }
        for cl in clauses {
            scan_nested_expr(&cl.target, &mut nested);
            scan_nested_expr(&cl.iter, &mut nested);
            for cond in &cl.conds {
                scan_nested_expr(cond, &mut nested);
            }
        }
        let captured: HashSet<String> = nested
            .into_iter()
            .filter(|n| c.locals.contains(n))
            .collect();
        c.captured = captured;
        let t0 = c.alloc_temp()?;
        c.emit(Instr::BuildList(0));
        c.emit(Instr::StoreTemp(t0));
        c.compile_comp_loop(kind, clauses, 0, t0)?;
        match kind {
            CompKind::List(_) => {
                c.emit(Instr::LoadTemp(t0));
            }
            CompKind::Set(_) => {
                let ni = c.name_idx("set");
                c.emit(Instr::LoadName(ni));
                c.emit(Instr::LoadTemp(t0));
                c.emit(Instr::Call {
                    argc: 1,
                    kwnames: Vec::new(),
                });
            }
            CompKind::Dict(_, _) => {
                let ni = c.name_idx("dict");
                c.emit(Instr::LoadName(ni));
                c.emit(Instr::LoadTemp(t0));
                c.emit(Instr::Call {
                    argc: 1,
                    kwnames: Vec::new(),
                });
            }
        }
        c.emit(Instr::Return);
        let code = c.finish();
        let ci = self.add_const(Constant::Code(code));
        self.emit(Instr::MakeFunction {
            code: ci,
            defaults: 0,
        });
        self.compile_expr(&clauses[0].iter)?;
        self.emit(Instr::Call {
            argc: 1,
            kwnames: Vec::new(),
        });
        Ok(())
    }

    fn compile_comp_loop(
        &mut self,
        kind: CompKind,
        clauses: &[CompClause],
        idx: usize,
        t0: u8,
    ) -> Result<(), String> {
        let cl = &clauses[idx];
        if idx == 0 {
            let ni = self.name_idx(".0");
            self.emit(Instr::LoadName(ni));
        } else {
            self.compile_expr(&cl.iter)?;
        }
        self.emit(Instr::GetIter);
        let start = self.here();
        let next = self.emit(Instr::ForNext(0));
        self.store_target(&cl.target)?;
        for cond in &cl.conds {
            self.compile_expr(cond)?;
            self.emit(Instr::PopJumpIfFalse(start as u32));
        }
        if idx + 1 < clauses.len() {
            self.compile_comp_loop(kind, clauses, idx + 1, t0)?;
            self.emit(Instr::Jump(start as u32));
            let end = self.here();
            self.patch_jump(next, end);
        } else {
            match kind {
                CompKind::List(elt) | CompKind::Set(elt) => {
                    self.compile_expr(elt)?;
                }
                CompKind::Dict(k, v) => {
                    self.compile_expr(k)?;
                    self.compile_expr(v)?;
                    self.emit(Instr::BuildTuple(2));
                }
            }
            self.emit(Instr::AppendTemp(t0));
            self.emit(Instr::Jump(start as u32));
            let end = self.here();
            self.patch_jump(next, end);
        }
        Ok(())
    }
}

/// Collects the names bound by an assignment target.
pub fn collect_names(e: &Expr, out: &mut HashSet<String>) -> Result<(), String> {
    match e {
        Expr::Name(n) => {
            out.insert(n.clone());
        }
        Expr::Attr { .. } | Expr::Subscript { .. } => {}
        Expr::Tuple(elts) | Expr::List(elts) => {
            for el in elts {
                collect_names(el, out)?;
            }
        }
        Expr::Starred(inner) => collect_names(inner, out)?,
        _ => return Err("cannot assign to expression".to_string()),
    }
    Ok(())
}

/// Names resolved by the scope pass: locals, `global` declarations, `nonlocal` declarations.
pub type ScopeSets = (HashSet<String>, HashSet<String>, HashSet<String>);

/// Scope pass: walks `body` without descending into nested functions/classes.
pub fn scan_scope(params: &[Param], body: &[Stmt]) -> Result<ScopeSets, String> {
    let mut locals = HashSet::new();
    let mut globals = HashSet::new();
    let mut nonlocals = HashSet::new();
    for p in params {
        locals.insert(p.name.clone());
    }
    for s in body {
        scan_stmt(s, &mut locals, &mut globals, &mut nonlocals)?;
    }
    for g in &globals {
        if params.iter().any(|p| &p.name == g) {
            return Err(format!("name '{g}' is parameter and global"));
        }
    }
    for g in &globals {
        locals.remove(g);
    }
    for n in &nonlocals {
        locals.remove(n);
    }
    Ok((locals, globals, nonlocals))
}

fn scan_stmt(
    stmt: &Stmt,
    locals: &mut HashSet<String>,
    globals: &mut HashSet<String>,
    nonlocals: &mut HashSet<String>,
) -> Result<(), String> {
    match &stmt.kind {
        StmtKind::Assign { targets, .. } => {
            for t in targets {
                collect_names(t, locals)?;
            }
        }
        StmtKind::AugAssign { target, .. } => {
            collect_names(target, locals)?;
        }
        StmtKind::If { body, orelse, .. } => {
            for s in body {
                scan_stmt(s, locals, globals, nonlocals)?;
            }
            for s in orelse {
                scan_stmt(s, locals, globals, nonlocals)?;
            }
        }
        StmtKind::While { body, orelse, .. } => {
            for s in body {
                scan_stmt(s, locals, globals, nonlocals)?;
            }
            for s in orelse {
                scan_stmt(s, locals, globals, nonlocals)?;
            }
        }
        StmtKind::For {
            target,
            body,
            orelse,
            ..
        } => {
            collect_names(target, locals)?;
            for s in body {
                scan_stmt(s, locals, globals, nonlocals)?;
            }
            for s in orelse {
                scan_stmt(s, locals, globals, nonlocals)?;
            }
        }
        StmtKind::Def { name, .. } => {
            locals.insert(name.clone());
        }
        StmtKind::Class { name, .. } => {
            locals.insert(name.clone());
        }
        StmtKind::Global(names) => {
            for n in names {
                globals.insert(n.clone());
            }
        }
        StmtKind::Nonlocal(names) => {
            for n in names {
                nonlocals.insert(n.clone());
            }
        }
        StmtKind::Delete(targets) => {
            for t in targets {
                collect_names(t, locals)?;
            }
        }
        StmtKind::Try {
            body,
            handlers,
            orelse,
            finalbody,
        } => {
            for s in body {
                scan_stmt(s, locals, globals, nonlocals)?;
            }
            for h in handlers {
                if let Some(n) = &h.name {
                    locals.insert(n.clone());
                }
                for s in &h.body {
                    scan_stmt(s, locals, globals, nonlocals)?;
                }
            }
            for s in orelse {
                scan_stmt(s, locals, globals, nonlocals)?;
            }
            for s in finalbody {
                scan_stmt(s, locals, globals, nonlocals)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Every identifier mentioned inside nested function / class / lambda /
/// comprehension scopes of `body` (conservative superset).
fn names_used_in_nested_scopes(body: &[Stmt]) -> HashSet<String> {
    let mut out = HashSet::new();
    for s in body {
        scan_nested_stmt(s, &mut out);
    }
    out
}

fn scan_nested_clause(c: &CompClause, out: &mut HashSet<String>) {
    collect_all_expr(&c.target, out);
    collect_all_expr(&c.iter, out);
    for cond in &c.conds {
        collect_all_expr(cond, out);
    }
}

/// Walks this scope's own statements, descending into nested scopes only to
/// collect the names they use (which marks outer locals as captured).
fn scan_nested_stmt(s: &Stmt, out: &mut HashSet<String>) {
    match &s.kind {
        StmtKind::Expr(e) => scan_nested_expr(e, out),
        StmtKind::Assign { targets, value } => {
            for t in targets {
                scan_nested_expr(t, out);
            }
            scan_nested_expr(value, out);
        }
        StmtKind::AugAssign { target, value, .. } => {
            scan_nested_expr(target, out);
            scan_nested_expr(value, out);
        }
        StmtKind::If { test, body, orelse } => {
            scan_nested_expr(test, out);
            for st in body {
                scan_nested_stmt(st, out);
            }
            for st in orelse {
                scan_nested_stmt(st, out);
            }
        }
        StmtKind::While { test, body, orelse } => {
            scan_nested_expr(test, out);
            for st in body {
                scan_nested_stmt(st, out);
            }
            for st in orelse {
                scan_nested_stmt(st, out);
            }
        }
        StmtKind::For {
            target,
            iter,
            body,
            orelse,
        } => {
            scan_nested_expr(target, out);
            scan_nested_expr(iter, out);
            for st in body {
                scan_nested_stmt(st, out);
            }
            for st in orelse {
                scan_nested_stmt(st, out);
            }
        }
        StmtKind::Def { params, body, .. } => {
            for p in params {
                if let Some(d) = &p.default {
                    scan_nested_expr(d, out);
                }
            }
            for st in body {
                collect_all_stmt(st, out);
            }
        }
        StmtKind::Class { bases, body, .. } => {
            for b in bases {
                scan_nested_expr(b, out);
            }
            for st in body {
                collect_all_stmt(st, out);
            }
        }
        StmtKind::Return(Some(e)) | StmtKind::Raise(Some(e)) => scan_nested_expr(e, out),
        StmtKind::Return(None)
        | StmtKind::Raise(None)
        | StmtKind::Pass
        | StmtKind::Break
        | StmtKind::Continue
        | StmtKind::Global(_)
        | StmtKind::Nonlocal(_) => {}
        StmtKind::Delete(es) => {
            for e in es {
                scan_nested_expr(e, out);
            }
        }
        StmtKind::Assert { test, msg } => {
            scan_nested_expr(test, out);
            if let Some(m) = msg {
                scan_nested_expr(m, out);
            }
        }
        StmtKind::Try {
            body,
            handlers,
            orelse,
            finalbody,
        } => {
            for st in body {
                scan_nested_stmt(st, out);
            }
            for h in handlers {
                if let Some(t) = &h.typ {
                    scan_nested_expr(t, out);
                }
                for st in &h.body {
                    scan_nested_stmt(st, out);
                }
            }
            for st in orelse {
                scan_nested_stmt(st, out);
            }
            for st in finalbody {
                scan_nested_stmt(st, out);
            }
        }
    }
}

fn scan_nested_expr(e: &Expr, out: &mut HashSet<String>) {
    match e {
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Str(_)
        | Expr::Bool(_)
        | Expr::None
        | Expr::Name(_) => {}
        Expr::List(es) | Expr::Tuple(es) | Expr::Set(es) => {
            for x in es {
                scan_nested_expr(x, out);
            }
        }
        Expr::Dict(pairs) => {
            for (k, v) in pairs {
                scan_nested_expr(k, out);
                scan_nested_expr(v, out);
            }
        }
        Expr::Unary { operand, .. } => scan_nested_expr(operand, out),
        Expr::Binary { left, right, .. } => {
            scan_nested_expr(left, out);
            scan_nested_expr(right, out);
        }
        Expr::BoolOp { values, .. } => {
            for v in values {
                scan_nested_expr(v, out);
            }
        }
        Expr::Compare {
            left, comparators, ..
        } => {
            scan_nested_expr(left, out);
            for c in comparators {
                scan_nested_expr(c, out);
            }
        }
        Expr::Ternary { test, then, orelse } => {
            scan_nested_expr(test, out);
            scan_nested_expr(then, out);
            scan_nested_expr(orelse, out);
        }
        Expr::Call { func, args, kwargs } => {
            scan_nested_expr(func, out);
            for a in args {
                scan_nested_expr(a, out);
            }
            for (_, v) in kwargs {
                scan_nested_expr(v, out);
            }
        }
        Expr::Attr { obj, .. } => scan_nested_expr(obj, out),
        Expr::Subscript { obj, index } => {
            scan_nested_expr(obj, out);
            scan_nested_expr(index, out);
        }
        Expr::Slice { start, stop, step } => {
            for x in [start, stop, step].into_iter().flatten() {
                scan_nested_expr(x, out);
            }
        }
        Expr::Starred(inner) => scan_nested_expr(inner, out),
        Expr::Lambda { params, body } => {
            for p in params {
                if let Some(d) = &p.default {
                    scan_nested_expr(d, out);
                }
            }
            collect_all_expr(body, out);
        }
        Expr::ListComp { elt, clauses } | Expr::SetComp { elt, clauses } => {
            collect_all_expr(elt, out);
            for c in clauses {
                scan_nested_clause(c, out);
            }
        }
        Expr::DictComp {
            key,
            value,
            clauses,
        } => {
            collect_all_expr(key, out);
            collect_all_expr(value, out);
            for c in clauses {
                scan_nested_clause(c, out);
            }
        }
    }
}

fn collect_all_clause(c: &CompClause, out: &mut HashSet<String>) {
    collect_all_expr(&c.target, out);
    collect_all_expr(&c.iter, out);
    for cond in &c.conds {
        collect_all_expr(cond, out);
    }
}

fn collect_all_stmt(s: &Stmt, out: &mut HashSet<String>) {
    match &s.kind {
        StmtKind::Expr(e) => collect_all_expr(e, out),
        StmtKind::Assign { targets, value } => {
            for t in targets {
                collect_all_expr(t, out);
            }
            collect_all_expr(value, out);
        }
        StmtKind::AugAssign { target, value, .. } => {
            collect_all_expr(target, out);
            collect_all_expr(value, out);
        }
        StmtKind::If { test, body, orelse } => {
            collect_all_expr(test, out);
            for st in body {
                collect_all_stmt(st, out);
            }
            for st in orelse {
                collect_all_stmt(st, out);
            }
        }
        StmtKind::While { test, body, orelse } => {
            collect_all_expr(test, out);
            for st in body {
                collect_all_stmt(st, out);
            }
            for st in orelse {
                collect_all_stmt(st, out);
            }
        }
        StmtKind::For {
            target,
            iter,
            body,
            orelse,
        } => {
            collect_all_expr(target, out);
            collect_all_expr(iter, out);
            for st in body {
                collect_all_stmt(st, out);
            }
            for st in orelse {
                collect_all_stmt(st, out);
            }
        }
        StmtKind::Def { params, body, .. } => {
            for p in params {
                if let Some(d) = &p.default {
                    collect_all_expr(d, out);
                }
            }
            for st in body {
                collect_all_stmt(st, out);
            }
        }
        StmtKind::Class { bases, body, .. } => {
            for b in bases {
                collect_all_expr(b, out);
            }
            for st in body {
                collect_all_stmt(st, out);
            }
        }
        StmtKind::Return(Some(e)) | StmtKind::Raise(Some(e)) => collect_all_expr(e, out),
        StmtKind::Return(None)
        | StmtKind::Raise(None)
        | StmtKind::Pass
        | StmtKind::Break
        | StmtKind::Continue
        | StmtKind::Global(_)
        | StmtKind::Nonlocal(_) => {}
        StmtKind::Delete(es) => {
            for e in es {
                collect_all_expr(e, out);
            }
        }
        StmtKind::Assert { test, msg } => {
            collect_all_expr(test, out);
            if let Some(m) = msg {
                collect_all_expr(m, out);
            }
        }
        StmtKind::Try {
            body,
            handlers,
            orelse,
            finalbody,
        } => {
            for st in body {
                collect_all_stmt(st, out);
            }
            for h in handlers {
                if let Some(t) = &h.typ {
                    collect_all_expr(t, out);
                }
                for st in &h.body {
                    collect_all_stmt(st, out);
                }
            }
            for st in orelse {
                collect_all_stmt(st, out);
            }
            for st in finalbody {
                collect_all_stmt(st, out);
            }
        }
    }
}

fn collect_all_expr(e: &Expr, out: &mut HashSet<String>) {
    match e {
        Expr::Name(n) => {
            out.insert(n.clone());
        }
        Expr::Int(_) | Expr::Float(_) | Expr::Str(_) | Expr::Bool(_) | Expr::None => {}
        Expr::List(es) | Expr::Tuple(es) | Expr::Set(es) => {
            for x in es {
                collect_all_expr(x, out);
            }
        }
        Expr::Dict(pairs) => {
            for (k, v) in pairs {
                collect_all_expr(k, out);
                collect_all_expr(v, out);
            }
        }
        Expr::Unary { operand, .. } => collect_all_expr(operand, out),
        Expr::Binary { left, right, .. } => {
            collect_all_expr(left, out);
            collect_all_expr(right, out);
        }
        Expr::BoolOp { values, .. } => {
            for v in values {
                collect_all_expr(v, out);
            }
        }
        Expr::Compare {
            left, comparators, ..
        } => {
            collect_all_expr(left, out);
            for c in comparators {
                collect_all_expr(c, out);
            }
        }
        Expr::Ternary { test, then, orelse } => {
            collect_all_expr(test, out);
            collect_all_expr(then, out);
            collect_all_expr(orelse, out);
        }
        Expr::Call { func, args, kwargs } => {
            collect_all_expr(func, out);
            for a in args {
                collect_all_expr(a, out);
            }
            for (_, v) in kwargs {
                collect_all_expr(v, out);
            }
        }
        Expr::Attr { obj, .. } => collect_all_expr(obj, out),
        Expr::Subscript { obj, index } => {
            collect_all_expr(obj, out);
            collect_all_expr(index, out);
        }
        Expr::Slice { start, stop, step } => {
            for x in [start, stop, step].into_iter().flatten() {
                collect_all_expr(x, out);
            }
        }
        Expr::Starred(inner) => collect_all_expr(inner, out),
        Expr::Lambda { params, body } => {
            for p in params {
                if let Some(d) = &p.default {
                    collect_all_expr(d, out);
                }
            }
            collect_all_expr(body, out);
        }
        Expr::ListComp { elt, clauses } | Expr::SetComp { elt, clauses } => {
            collect_all_expr(elt, out);
            for c in clauses {
                collect_all_clause(c, out);
            }
        }
        Expr::DictComp {
            key,
            value,
            clauses,
        } => {
            collect_all_expr(key, out);
            collect_all_expr(value, out);
            for c in clauses {
                collect_all_clause(c, out);
            }
        }
    }
}

fn fast_kind(kinds: &[NameKind], idx: u32) -> bool {
    matches!(
        kinds.get(idx as usize),
        Some(NameKind::LocalFast) | Some(NameKind::Module)
    )
}

fn jump_target(instr: &Instr) -> Option<u32> {
    match instr {
        Instr::Jump(t)
        | Instr::PopJumpIfFalse(t)
        | Instr::PopJumpIfTrue(t)
        | Instr::JumpIfFalseKeep(t)
        | Instr::ForNext(t)
        | Instr::SetupTry(t)
        | Instr::LoadSubscrJumpFalse { target: t }
        | Instr::ForNextStore { target: t, .. }
        | Instr::CompareJumpFalse { target: t, .. } => Some(*t),
        _ => None,
    }
}

fn jump_target_mut(instr: &mut Instr) -> Option<&mut u32> {
    match instr {
        Instr::Jump(t)
        | Instr::PopJumpIfFalse(t)
        | Instr::PopJumpIfTrue(t)
        | Instr::JumpIfFalseKeep(t)
        | Instr::ForNext(t)
        | Instr::SetupTry(t)
        | Instr::LoadSubscrJumpFalse { target: t }
        | Instr::ForNextStore { target: t, .. }
        | Instr::CompareJumpFalse { target: t, .. } => Some(t),
        _ => None,
    }
}
