//! Stack-machine bytecode interpreter for pyrs.
//!
//! Executes the instruction set emitted by `compiler` on `value::Value`s:
//! frames carry an operand stack, local namespace, temporaries and exception
//! handler stack; nested Python calls recurse into `execute_frame`.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::{BinOp, CmpOp, UnOp};
use crate::builtins;
use crate::bytecode::{CodeObject, Constant, Instr};
use crate::value::*;

const MAX_DEPTH: usize = 64;

struct Handler {
    target: usize,
    stack_len: usize,
}

struct Frame {
    code: Rc<CodeObject>,
    ip: usize,
    stack: Vec<Value>,
    locals: Rc<RefCell<HashMap<String, Value>>>,
    parent: Option<Rc<Scope>>,
    temps: Vec<Value>,
    handlers: Vec<Handler>,
}

impl Frame {
    fn pop(&mut self) -> Value {
        self.stack.pop().expect("pyrs: value stack underflow")
    }

    fn push(&mut self, v: Value) {
        self.stack.push(v);
    }

    fn peek(&self) -> Value {
        self.stack.last().cloned().unwrap_or(Value::None)
    }
}

enum Flow {
    Next,
    Return(Value),
}

pub struct Vm {
    pub globals: Rc<RefCell<HashMap<String, Value>>>,
    pub(crate) builtins: HashMap<String, Value>,
    pub(crate) output: Option<Rc<RefCell<Vec<u8>>>>,
    pub(crate) depth: usize,
    pub(crate) last_exc: Option<Value>,
    pub(crate) known_classes: HashMap<String, Rc<RefCell<ClassData>>>,
    pub(crate) ext_classes: HashMap<&'static str, Rc<RefCell<ClassData>>>,
}

impl Vm {
    pub fn new() -> Vm {
        Vm {
            globals: Rc::new(RefCell::new(HashMap::new())),
            builtins: builtins::builtins_table(),
            output: None,
            depth: 0,
            last_exc: None,
            known_classes: HashMap::new(),
            ext_classes: HashMap::new(),
        }
    }

    pub fn capture_output(&mut self) -> Rc<RefCell<Vec<u8>>> {
        let buf = Rc::new(RefCell::new(Vec::new()));
        self.output = Some(buf.clone());
        buf
    }

    pub fn run_module(&mut self, code: Rc<CodeObject>) -> Result<Value, PyError> {
        let locals = self.globals.clone();
        let temps = vec![Value::None; code.ntemps as usize];
        let mut frame = Frame {
            code,
            ip: 0,
            stack: Vec::new(),
            locals,
            parent: None,
            temps,
            handlers: Vec::new(),
        };
        self.execute_frame(&mut frame)
    }

    pub(crate) fn write_out(&mut self, s: &str) {
        match &self.output {
            Some(buf) => buf.borrow_mut().extend_from_slice(s.as_bytes()),
            None => {
                use std::io::Write;
                let mut out = std::io::stdout();
                let _ = out.write_all(s.as_bytes());
                let _ = out.flush();
            }
        }
    }

    fn err<T>(kind: &str, msg: impl Into<String>) -> Result<T, PyError> {
        Err(PyError::new(kind, msg))
    }

    /// Class object for a builtin type or exception name, used as a base
    /// when user classes inherit from them.
    pub(crate) fn ext_class(&mut self, name: &'static str) -> Rc<RefCell<ClassData>> {
        if let Some(c) = self.ext_classes.get(name) {
            return c.clone();
        }
        let bases = match builtins::exception_parent(name) {
            Some(p) => vec![self.ext_class(p)],
            None => Vec::new(),
        };
        let c = Rc::new(RefCell::new(ClassData {
            name: name.to_string(),
            bases,
            dict: HashMap::new(),
        }));
        self.ext_classes.insert(name, c.clone());
        c
    }

    /// Depth-first lookup of `name` in a class and its bases.
    pub(crate) fn class_attr(&self, class: &Rc<RefCell<ClassData>>, name: &str) -> Option<Value> {
        if let Some(v) = class.borrow().dict.get(name) {
            return Some(v.clone());
        }
        let bases = class.borrow().bases.clone();
        for b in bases {
            if let Some(v) = self.class_attr(&b, name) {
                return Some(v);
            }
        }
        None
    }

    /// Scope chain for functions/classes defined inside `frame`: module and
    /// class bodies do not create an enclosing scope for their children.
    fn defining_scope(frame: &Frame) -> Option<Rc<Scope>> {
        if frame.code.is_module {
            None
        } else if frame.code.is_class_body {
            frame.parent.clone()
        } else {
            Some(Rc::new(Scope {
                vars: frame.locals.clone(),
                parent: frame.parent.clone(),
            }))
        }
    }

    fn load_name(&mut self, frame: &Frame, name: &str) -> Result<Value, PyError> {
        let code = &frame.code;
        if code.is_module {
            if let Some(v) = frame.locals.borrow().get(name) {
                return Ok(v.clone());
            }
            return self.global_or_builtin(name);
        }
        if code.is_class_body {
            if let Some(v) = frame.locals.borrow().get(name) {
                return Ok(v.clone());
            }
            if let Some(scope) = &frame.parent {
                if let Some(v) = scope_get(scope, name) {
                    return Ok(v);
                }
            }
            return self.global_or_builtin(name);
        }
        if code.globals.contains(name) {
            return self.global_or_builtin(name);
        }
        if code.nonlocals.contains(name) {
            if let Some(scope) = &frame.parent {
                if let Some(v) = scope_get(scope, name) {
                    return Ok(v);
                }
            }
            return Self::err(
                "NameError",
                format!("free variable '{name}' referenced before assignment in enclosing scope"),
            );
        }
        if code.locals.contains(name) {
            let found = frame.locals.borrow().get(name).cloned();
            return match found {
                Some(v) => Ok(v),
                None => Self::err(
                    "UnboundLocalError",
                    format!("cannot access local variable '{name}' where it is not associated with a value"),
                ),
            };
        }
        if let Some(scope) = &frame.parent {
            if let Some(v) = scope_get(scope, name) {
                return Ok(v);
            }
        }
        self.global_or_builtin(name)
    }

    fn global_or_builtin(&self, name: &str) -> Result<Value, PyError> {
        let found = self.globals.borrow().get(name).cloned();
        if let Some(v) = found {
            return Ok(v);
        }
        if let Some(v) = self.builtins.get(name) {
            return Ok(v.clone());
        }
        Self::err("NameError", format!("name '{name}' is not defined"))
    }

    fn store_name(&mut self, frame: &Frame, name: &str, value: Value) -> Result<(), PyError> {
        let code = &frame.code;
        if code.is_module {
            frame.locals.borrow_mut().insert(name.to_string(), value);
            return Ok(());
        }
        if code.globals.contains(name) {
            self.globals.borrow_mut().insert(name.to_string(), value);
            return Ok(());
        }
        if code.nonlocals.contains(name) {
            if scope_set(&frame.parent, name, value) {
                return Ok(());
            }
            return Self::err(
                "NameError",
                format!("no binding for nonlocal '{name}' found"),
            );
        }
        frame.locals.borrow_mut().insert(name.to_string(), value);
        Ok(())
    }

    fn delete_name(&mut self, frame: &Frame, name: &str) -> Result<(), PyError> {
        let code = &frame.code;
        if code.is_module || code.is_class_body {
            let removed = frame.locals.borrow_mut().remove(name).is_some();
            if removed {
                return Ok(());
            }
            return Self::err("NameError", format!("name '{name}' is not defined"));
        }
        if code.globals.contains(name) {
            let removed = self.globals.borrow_mut().remove(name).is_some();
            if removed {
                return Ok(());
            }
            return Self::err("NameError", format!("name '{name}' is not defined"));
        }
        if code.nonlocals.contains(name) {
            if let Some(scope) = &frame.parent {
                let mut cur = Some(scope.clone());
                while let Some(s) = cur {
                    let removed = s.vars.borrow_mut().remove(name).is_some();
                    if removed {
                        return Ok(());
                    }
                    cur = s.parent.clone();
                }
            }
            return Self::err(
                "NameError",
                format!("free variable '{name}' referenced before assignment"),
            );
        }
        let removed = frame.locals.borrow_mut().remove(name).is_some();
        if removed {
            Ok(())
        } else if code.locals.contains(name) {
            Self::err(
                "UnboundLocalError",
                format!(
                    "cannot access local variable '{name}' where it is not associated with a value"
                ),
            )
        } else {
            Self::err("NameError", format!("name '{name}' is not defined"))
        }
    }
}

impl Default for Vm {
    fn default() -> Self {
        Self::new()
    }
}

fn scope_get(scope: &Rc<Scope>, name: &str) -> Option<Value> {
    let mut cur = Some(scope.clone());
    while let Some(s) = cur {
        if let Some(v) = s.vars.borrow().get(name) {
            return Some(v.clone());
        }
        cur = s.parent.clone();
    }
    None
}

fn scope_set(scope: &Option<Rc<Scope>>, name: &str, value: Value) -> bool {
    let mut cur = scope.clone();
    while let Some(s) = cur {
        let has = s.vars.borrow().contains_key(name);
        if has {
            s.vars.borrow_mut().insert(name.to_string(), value);
            return true;
        }
        cur = s.parent.clone();
    }
    false
}

/// Raises TypeError for unhashable dict keys / set elements.
pub(crate) fn ensure_hashable(v: &Value) -> Result<(), PyError> {
    if is_hashable(v) {
        Ok(())
    } else {
        Err(PyError::new(
            "TypeError",
            format!("unhashable type: '{}'", type_name(v)),
        ))
    }
}

fn bind_attr(this: Value, attr: Value) -> Value {
    if matches!(&attr, Value::Function(_)) {
        Value::BoundMethod(Rc::new(BoundMethodData {
            this,
            kind: MethodKind::Function(attr),
        }))
    } else {
        attr
    }
}

pub(crate) fn class_derives_from(
    target: &Rc<RefCell<ClassData>>,
    base: &Rc<RefCell<ClassData>>,
) -> bool {
    if Rc::ptr_eq(target, base) {
        return true;
    }
    let bases = target.borrow().bases.clone();
    for b in bases {
        if class_derives_from(&b, base) {
            return true;
        }
    }
    false
}
impl Vm {
    fn execute_frame(&mut self, frame: &mut Frame) -> Result<Value, PyError> {
        let code = frame.code.clone();
        loop {
            if frame.ip >= code.code.len() {
                return Ok(Value::None);
            }
            let ip = frame.ip;
            let instr = code.code[ip].clone();
            frame.ip += 1;
            match self.exec_instr(frame, &code, &instr) {
                Ok(Flow::Next) => {}
                Ok(Flow::Return(v)) => return Ok(v),
                Err(mut e) => {
                    let line = code.lines.get(ip).copied().unwrap_or(0);
                    e.trace.push((code.name.clone(), line));
                    if let Some(h) = frame.handlers.pop() {
                        let exc = Value::Exception(Rc::new(e));
                        self.last_exc = Some(exc.clone());
                        frame.stack.truncate(h.stack_len);
                        frame.stack.push(exc);
                        frame.ip = h.target;
                    } else {
                        return Err(e);
                    }
                }
            }
        }
    }

    fn exec_instr(
        &mut self,
        frame: &mut Frame,
        code: &Rc<CodeObject>,
        instr: &Instr,
    ) -> Result<Flow, PyError> {
        match instr {
            Instr::Const(i) => {
                let v = match code.consts.get(*i as usize) {
                    Some(Constant::Int(n)) => Value::Int(*n),
                    Some(Constant::Float(x)) => Value::Float(*x),
                    Some(Constant::Str(s)) => Value::Str(Rc::new(s.clone())),
                    Some(Constant::Bool(b)) => Value::Bool(*b),
                    Some(Constant::None) | Some(Constant::Code(_)) | None => Value::None,
                };
                frame.push(v);
            }
            Instr::LoadName(i) => {
                let name = code.names[*i as usize].clone();
                let v = self.load_name(frame, &name)?;
                frame.push(v);
            }
            Instr::StoreName(i) => {
                let name = code.names[*i as usize].clone();
                let v = frame.pop();
                self.store_name(frame, &name, v)?;
            }
            Instr::DeleteName(i) => {
                let name = code.names[*i as usize].clone();
                self.delete_name(frame, &name)?;
            }
            Instr::Pop => {
                frame.pop();
            }
            Instr::Dup => {
                let v = frame.peek();
                frame.push(v);
            }
            Instr::Dup2 => {
                let n = frame.stack.len();
                if n >= 2 {
                    let a = frame.stack[n - 2].clone();
                    let b = frame.stack[n - 1].clone();
                    frame.push(a);
                    frame.push(b);
                }
            }
            Instr::Rot3 => {
                let c = frame.pop();
                let b = frame.pop();
                let a = frame.pop();
                frame.push(b);
                frame.push(c);
                frame.push(a);
            }
            Instr::Swap => {
                let b = frame.pop();
                let a = frame.pop();
                frame.push(b);
                frame.push(a);
            }
            Instr::Unary(op) => {
                let v = frame.pop();
                let r = self.unary_op(*op, &v)?;
                frame.push(r);
            }
            Instr::Bin(op) => {
                let b = frame.pop();
                let a = frame.pop();
                let r = self.binary_op(*op, &a, &b, false)?;
                frame.push(r);
            }
            Instr::Inplace(op) => {
                let b = frame.pop();
                let a = frame.pop();
                let r = self.binary_op(*op, &a, &b, true)?;
                frame.push(r);
            }
            Instr::Jump(t) => {
                frame.ip = *t as usize;
            }
            Instr::PopJumpIfFalse(t) => {
                let v = frame.pop();
                if !self.is_truthy(&v)? {
                    frame.ip = *t as usize;
                }
            }
            Instr::PopJumpIfTrue(t) => {
                let v = frame.pop();
                if self.is_truthy(&v)? {
                    frame.ip = *t as usize;
                }
            }
            Instr::JumpIfFalseKeep(t) => {
                let v = frame.peek();
                if !self.is_truthy(&v)? {
                    frame.ip = *t as usize;
                } else {
                    frame.pop();
                }
            }
            Instr::Compare(op) => {
                let b = frame.pop();
                let a = frame.pop();
                let r = self.compare_op(*op, &a, &b)?;
                frame.push(r);
            }
            Instr::GetIter => {
                let v = frame.pop();
                let it = self.get_iter_value(&v)?;
                frame.push(it);
            }
            Instr::ForNext(t) => {
                let top = frame.peek();
                let nextv = match &top {
                    Value::Iter(it) => Some(it.borrow_mut().next_value()),
                    Value::Instance(_) => match self.try_dunder(&top, "__next__", Vec::new()) {
                        Ok(Some(v)) => Some(Some(v)),
                        Ok(None) => {
                            let cname = match &top {
                                Value::Instance(i) => i.borrow().class.borrow().name.clone(),
                                _ => type_name(&top).to_string(),
                            };
                            return Self::err(
                                "TypeError",
                                format!("'{cname}' object is not an iterator"),
                            );
                        }
                        Err(e) if e.kind == "StopIteration" => Some(None),
                        Err(e) => return Err(e),
                    },
                    _ => Some(None),
                };
                match nextv {
                    Some(Some(v)) => frame.push(v),
                    _ => {
                        frame.pop();
                        frame.ip = *t as usize;
                    }
                }
            }
            Instr::BuildList(n) => {
                let mut items = Vec::with_capacity(*n as usize);
                for _ in 0..*n {
                    items.push(frame.pop());
                }
                items.reverse();
                frame.push(Value::List(Rc::new(RefCell::new(items))));
            }
            Instr::BuildTuple(n) => {
                let mut items = Vec::with_capacity(*n as usize);
                for _ in 0..*n {
                    items.push(frame.pop());
                }
                items.reverse();
                frame.push(Value::Tuple(Rc::new(items)));
            }
            Instr::BuildDict(n) => {
                let mut pairs = Vec::with_capacity(*n as usize);
                for _ in 0..*n {
                    let v = frame.pop();
                    let k = frame.pop();
                    ensure_hashable(&k)?;
                    pairs.push((k, v));
                }
                pairs.reverse();
                let mut d = Dict::default();
                for (k, v) in pairs {
                    d.set(k, v);
                }
                frame.push(Value::Dict(Rc::new(RefCell::new(d))));
            }
            Instr::BuildSet(n) => {
                let mut items = Vec::with_capacity(*n as usize);
                for _ in 0..*n {
                    items.push(frame.pop());
                }
                items.reverse();
                let set = Rc::new(RefCell::new(Vec::new()));
                for v in items {
                    ensure_hashable(&v)?;
                    set_add(&set, v);
                }
                frame.push(Value::Set(set));
            }
            Instr::BuildSlice(_) => {
                let step = frame.pop();
                let stop = frame.pop();
                let start = frame.pop();
                frame.push(Value::Slice(Rc::new(SliceVal { start, stop, step })));
            }
            Instr::Unpack(n) => {
                let v = frame.pop();
                let items = self.into_values(&v)?;
                let expected = *n as usize;
                if items.len() < expected {
                    return Self::err(
                        "ValueError",
                        format!(
                            "not enough values to unpack (expected {expected}, got {})",
                            items.len()
                        ),
                    );
                }
                if items.len() > expected {
                    return Self::err(
                        "ValueError",
                        format!("too many values to unpack (expected {expected})"),
                    );
                }
                for x in items.into_iter().rev() {
                    frame.push(x);
                }
            }
            Instr::UnpackEx { before, after } => {
                let v = frame.pop();
                let mut items = self.into_values(&v)?;
                let b = *before as usize;
                let a = *after as usize;
                if items.len() < b + a {
                    return Self::err(
                        "ValueError",
                        format!(
                            "not enough values to unpack (expected at least {}, got {})",
                            b + a,
                            items.len()
                        ),
                    );
                }
                let tail = items.split_off(items.len() - a);
                let rest = items.split_off(b);
                let mut seq: Vec<Value> = items;
                seq.push(Value::List(Rc::new(RefCell::new(rest))));
                seq.extend(tail);
                for x in seq.into_iter().rev() {
                    frame.push(x);
                }
            }
            Instr::LoadSubscr => {
                let idx = frame.pop();
                let obj = frame.pop();
                let v = self.get_item(&obj, &idx)?;
                frame.push(v);
            }
            Instr::StoreSubscr => {
                let val = frame.pop();
                let idx = frame.pop();
                let obj = frame.pop();
                self.set_item(&obj, &idx, val)?;
            }
            Instr::DeleteSubscr => {
                let idx = frame.pop();
                let obj = frame.pop();
                self.del_item(&obj, &idx)?;
            }
            Instr::LoadAttr(i) => {
                let name = code.names[*i as usize].clone();
                let obj = frame.pop();
                let v = self.get_attr(&obj, &name)?;
                frame.push(v);
            }
            Instr::StoreAttr(i) => {
                let name = code.names[*i as usize].clone();
                let val = frame.pop();
                let obj = frame.pop();
                self.set_attr(&obj, &name, val)?;
            }
            Instr::DeleteAttr(i) => {
                let name = code.names[*i as usize].clone();
                let obj = frame.pop();
                self.del_attr(&obj, &name)?;
            }
            Instr::StoreTemp(t) => {
                let v = frame.pop();
                let slot = *t as usize;
                if slot < frame.temps.len() {
                    frame.temps[slot] = v;
                }
            }
            Instr::LoadTemp(t) => {
                let slot = *t as usize;
                let v = frame.temps.get(slot).cloned().unwrap_or(Value::None);
                frame.push(v);
            }
            Instr::AppendTemp(t) => {
                let v = frame.pop();
                let slot = *t as usize;
                if let Some(Value::List(list)) = frame.temps.get(slot) {
                    list.borrow_mut().push(v);
                } else {
                    return Self::err("RuntimeError", "internal: AppendTemp on non-list");
                }
            }
            Instr::Call { argc, kwnames } => {
                let mut kwargs = Vec::with_capacity(kwnames.len());
                for idx in kwnames.iter().rev() {
                    let v = frame.pop();
                    kwargs.push((code.names[*idx as usize].clone(), v));
                }
                kwargs.reverse();
                let mut args = Vec::with_capacity(*argc as usize);
                for _ in 0..*argc {
                    args.push(frame.pop());
                }
                args.reverse();
                let func = frame.pop();
                let result = self.call_value(&func, args, kwargs)?;
                frame.push(result);
            }
            Instr::MakeFunction { code: ci, defaults } => {
                let mut defs = Vec::with_capacity(*defaults as usize);
                for _ in 0..*defaults {
                    defs.push(frame.pop());
                }
                defs.reverse();
                let fcode = match code.consts.get(*ci as usize) {
                    Some(Constant::Code(c)) => c.clone(),
                    _ => return Self::err("RuntimeError", "internal: bad function constant"),
                };
                let closure = Self::defining_scope(frame);
                frame.push(Value::Function(Rc::new(Function {
                    code: fcode,
                    defaults: defs,
                    closure,
                })));
            }
            Instr::Return => return Ok(Flow::Return(frame.pop())),
            Instr::SetupTry(t) => {
                frame.handlers.push(Handler {
                    target: *t as usize,
                    stack_len: frame.stack.len(),
                });
            }
            Instr::PopTry => {
                frame.handlers.pop();
            }
            Instr::Raise => {
                let v = frame.pop();
                return Err(self.raise_value(v));
            }
            Instr::RaiseBare => match self.last_exc.clone() {
                Some(v) => return Err(self.raise_value(v)),
                None => return Self::err("RuntimeError", "No active exception to reraise"),
            },
            Instr::ExceptMatch => {
                let typ = frame.pop();
                let exc = frame.pop();
                let matched = self.exception_matches(&typ, &exc)?;
                frame.push(Value::Bool(matched));
            }
            Instr::Reraise => {
                let v = frame.pop();
                return Err(self.raise_value(v));
            }
            Instr::AssertFail => {
                let msg = frame.pop();
                let text = if matches!(msg, Value::None) {
                    String::new()
                } else {
                    self.to_str_value(&msg)?
                };
                return Err(PyError::new("AssertionError", text));
            }
            Instr::BuildClass {
                code: ci,
                nbase,
                name,
            } => {
                let mut bases = Vec::with_capacity(*nbase as usize);
                for _ in 0..*nbase {
                    bases.push(frame.pop());
                }
                bases.reverse();
                let cname = code.names[*name as usize].clone();
                let ccode = match code.consts.get(*ci as usize) {
                    Some(Constant::Code(c)) => c.clone(),
                    _ => return Self::err("RuntimeError", "internal: bad class constant"),
                };
                let mut base_classes = Vec::new();
                for b in bases {
                    match b {
                        Value::Class(c) => base_classes.push(c),
                        Value::Extype(n) => base_classes.push(self.ext_class(n)),
                        other => {
                            return Self::err(
                                "TypeError",
                                format!(
                                    "{}() bases must be classes, got '{}'",
                                    cname,
                                    type_name(&other)
                                ),
                            )
                        }
                    }
                }
                let class = Rc::new(RefCell::new(ClassData {
                    name: cname.clone(),
                    bases: base_classes,
                    dict: HashMap::new(),
                }));
                let ns = Rc::new(RefCell::new(HashMap::new()));
                let parent = Self::defining_scope(frame);
                let mut body_frame = Frame {
                    code: ccode.clone(),
                    ip: 0,
                    stack: Vec::new(),
                    locals: ns.clone(),
                    parent,
                    temps: vec![Value::None; ccode.ntemps as usize],
                    handlers: Vec::new(),
                };
                self.depth += 1;
                let res = self.execute_frame(&mut body_frame);
                self.depth -= 1;
                res?;
                let dict = ns.borrow().clone();
                class.borrow_mut().dict = dict;
                self.known_classes.insert(cname.clone(), class.clone());
                frame.push(Value::Class(class));
            }
        }
        Ok(Flow::Next)
    }
}
impl Vm {
    pub(crate) fn call_value(
        &mut self,
        func: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        match func {
            Value::Function(f) => self.call_function(f, args, kwargs),
            Value::Builtin(name) => self.call_builtin(name, args, kwargs),
            Value::BoundMethod(bm) => {
                let this = bm.this.clone();
                match &bm.kind {
                    MethodKind::Function(fv) => {
                        let mut a = Vec::with_capacity(args.len() + 1);
                        a.push(this);
                        a.extend(args);
                        self.call_value(fv, a, kwargs)
                    }
                    MethodKind::Builtin(name) => self.call_bound_method(name, &this, args, kwargs),
                }
            }
            Value::Extype(name) => self.call_extype(name, args, kwargs),
            Value::Class(c) => {
                let c = c.clone();
                self.instantiate(&c, args, kwargs)
            }
            Value::Instance(inst) => {
                let cls = inst.borrow().class.clone();
                if let Some(attr) = self.class_attr(&cls, "__call__") {
                    let bound = bind_attr(func.clone(), attr);
                    return self.call_value(&bound, args, kwargs);
                }
                let name = cls.borrow().name.clone();
                Self::err("TypeError", format!("'{name}' object is not callable"))
            }
            other => Self::err(
                "TypeError",
                format!("'{}' object is not callable", type_name(other)),
            ),
        }
    }

    fn call_function(
        &mut self,
        f: &Rc<Function>,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if self.depth >= MAX_DEPTH {
            return Self::err("RecursionError", "maximum recursion depth exceeded");
        }
        let code = f.code.clone();
        let n = code.params.len();
        if args.len() > n {
            return Self::err(
                "TypeError",
                format!(
                    "{}() takes {} positional argument{} but {} were given",
                    code.name,
                    n,
                    if n == 1 { "" } else { "s" },
                    args.len()
                ),
            );
        }
        let mut locals: HashMap<String, Value> = HashMap::new();
        let mut positional = args.into_iter();
        for p in code.params.iter() {
            if let Some(v) = positional.next() {
                locals.insert(p.clone(), v);
            }
        }
        for (k, v) in kwargs {
            if !code.params.iter().any(|p| p == &k) {
                return Self::err(
                    "TypeError",
                    format!("{}() got an unexpected keyword argument '{k}'", code.name),
                );
            }
            if locals.contains_key(&k) {
                return Self::err(
                    "TypeError",
                    format!("{}() got multiple values for argument '{k}'", code.name),
                );
            }
            locals.insert(k, v);
        }
        let nd = f.defaults.len();
        let first_default = n.saturating_sub(nd);
        for (i, p) in code.params.iter().enumerate() {
            if !locals.contains_key(p) {
                if i >= first_default && i - first_default < nd {
                    locals.insert(p.clone(), f.defaults[i - first_default].clone());
                } else {
                    return Self::err(
                        "TypeError",
                        format!(
                            "{}() missing required positional argument: '{p}'",
                            code.name
                        ),
                    );
                }
            }
        }
        let ntemps = code.ntemps as usize;
        let mut frame = Frame {
            code,
            ip: 0,
            stack: Vec::new(),
            locals: Rc::new(RefCell::new(locals)),
            parent: f.closure.clone(),
            temps: vec![Value::None; ntemps],
            handlers: Vec::new(),
        };
        self.depth += 1;
        let res = self.execute_frame(&mut frame);
        self.depth -= 1;
        res
    }

    fn is_exception_class(&self, class: &Rc<RefCell<ClassData>>) -> bool {
        if builtins::is_exception_type(&class.borrow().name) {
            return true;
        }
        let bases = class.borrow().bases.clone();
        bases.iter().any(|b| self.is_exception_class(b))
    }

    pub(crate) fn instantiate(
        &mut self,
        class: &Rc<RefCell<ClassData>>,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        let inst = Value::Instance(Rc::new(RefCell::new(InstanceData {
            class: class.clone(),
            attrs: HashMap::new(),
        })));
        if let Some(init) = self.class_attr(class, "__init__") {
            let bound = bind_attr(inst.clone(), init);
            self.call_value(&bound, args, kwargs)?;
        } else if self.is_exception_class(class) {
            if let Value::Instance(i) = &inst {
                i.borrow_mut()
                    .attrs
                    .insert("args".to_string(), Value::Tuple(Rc::new(args)));
            }
        } else if !args.is_empty() || !kwargs.is_empty() {
            let name = class.borrow().name.clone();
            return Self::err("TypeError", format!("{name}() takes no arguments"));
        }
        Ok(inst)
    }

    fn raise_value(&mut self, v: Value) -> PyError {
        match v {
            Value::Exception(e) => (*e).clone(),
            Value::Extype(name) => PyError::new(name, ""),
            Value::Class(c) => PyError::new(&c.borrow().name, ""),
            Value::Instance(i) => {
                let kind = i.borrow().class.borrow().name.clone();
                let msg = match i.borrow().attrs.get("args") {
                    Some(Value::Tuple(t)) => t.first().map(to_str).unwrap_or_default(),
                    Some(other) => to_str(other),
                    None => String::new(),
                };
                PyError::new(&kind, msg)
            }
            other => PyError::new(
                "TypeError",
                format!(
                    "exceptions must derive from BaseException, not {}",
                    type_name(&other)
                ),
            ),
        }
    }

    pub(crate) fn exception_matches(&mut self, typ: &Value, exc: &Value) -> Result<bool, PyError> {
        let kind = match exc {
            Value::Exception(e) => e.kind.clone(),
            _ => return Ok(false),
        };
        match typ {
            Value::Tuple(t) => {
                for x in t.iter() {
                    if self.exception_matches(x, exc)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Value::Extype(t) => {
                if builtins::is_exception_subclass(&kind, t) {
                    return Ok(true);
                }
                if let Some(kc) = self.known_classes.get(&kind).cloned() {
                    let mut stack = vec![kc];
                    while let Some(c) = stack.pop() {
                        let nm = c.borrow().name.clone();
                        if builtins::is_exception_subclass(&nm, t) {
                            return Ok(true);
                        }
                        stack.extend(c.borrow().bases.iter().cloned());
                    }
                }
                Ok(false)
            }
            Value::Class(c) => {
                if *c.borrow().name == kind {
                    return Ok(true);
                }
                if let Some(kc) = self.known_classes.get(&kind).cloned() {
                    return Ok(class_derives_from(&kc, c));
                }
                Ok(false)
            }
            other => Self::err(
                "TypeError",
                format!(
                    "catching classes that do not inherit from BaseException is not allowed ('{}')",
                    type_name(other)
                ),
            ),
        }
    }

    pub(crate) fn call_extype(
        &mut self,
        name: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        match name {
            "int" => self.build_int(args, kwargs),
            "float" => self.build_float(args, kwargs),
            "bool" => self.build_bool(args, kwargs),
            "str" => self.build_str(args, kwargs),
            "list" => self.build_list(args, kwargs),
            "tuple" => self.build_tuple(args, kwargs),
            "dict" => self.build_dict(args, kwargs),
            "set" => self.build_set(args, kwargs),
            "range" => self.build_range(args, kwargs),
            "slice" => self.build_slice(args, kwargs),
            "type" => self.build_type(args, kwargs),
            "object" => {
                if !args.is_empty() || !kwargs.is_empty() {
                    return Self::err("TypeError", "object() takes no arguments");
                }
                let cls = self.ext_class("object");
                Ok(Value::Instance(Rc::new(RefCell::new(InstanceData {
                    class: cls,
                    attrs: HashMap::new(),
                }))))
            }
            _ if builtins::is_exception_type(name) => {
                let msg = if args.is_empty() {
                    String::new()
                } else if args.len() == 1 {
                    self.to_str_value(&args[0])?
                } else {
                    to_repr(&Value::Tuple(Rc::new(args)))
                };
                Ok(Value::Exception(Rc::new(PyError::new(name, msg))))
            }
            _ => Self::err("TypeError", format!("'{name}' is not callable")),
        }
    }

    fn build_int(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if !kwargs.is_empty() {
            return Self::err("TypeError", "int() takes no keyword arguments");
        }
        if args.is_empty() {
            return Ok(Value::Int(0));
        }
        if args.len() > 2 {
            return Self::err("TypeError", "int() takes at most 2 arguments");
        }
        if args.len() == 2 {
            let base = match as_int(&args[1]) {
                Some(b) if (2..=36).contains(&b) => b as u32,
                _ => return Self::err("ValueError", "int() base must be >= 2 and <= 36"),
            };
            let s = match &args[0] {
                Value::Str(s) => (**s).trim().replace('_', ""),
                _ => {
                    return Self::err(
                        "TypeError",
                        "int() can't convert non-string with explicit base",
                    )
                }
            };
            let (neg, digits) = match s.strip_prefix('-') {
                Some(rest) => (true, rest.to_string()),
                None => match s.strip_prefix('+') {
                    Some(rest) => (false, rest.to_string()),
                    None => (false, s),
                },
            };
            let digits = if let Some(rest) = digits
                .strip_prefix("0x")
                .or_else(|| digits.strip_prefix("0X"))
            {
                if base == 16 {
                    rest.to_string()
                } else {
                    digits
                }
            } else if let Some(rest) = digits
                .strip_prefix("0o")
                .or_else(|| digits.strip_prefix("0O"))
            {
                if base == 8 {
                    rest.to_string()
                } else {
                    digits
                }
            } else if let Some(rest) = digits
                .strip_prefix("0b")
                .or_else(|| digits.strip_prefix("0B"))
            {
                if base == 2 {
                    rest.to_string()
                } else {
                    digits
                }
            } else {
                digits
            };
            let parsed = i64::from_str_radix(&digits, base).map_err(|_| {
                PyError::new(
                    "ValueError",
                    format!(
                        "invalid literal for int() with base {base}: {}",
                        to_repr(&args[0])
                    ),
                )
            })?;
            return Ok(Value::Int(if neg { -parsed } else { parsed }));
        }
        match &args[0] {
            Value::Int(i) => Ok(Value::Int(*i)),
            Value::Bool(b) => Ok(Value::Int(*b as i64)),
            Value::Float(x) => {
                if x.is_nan() || x.is_infinite() {
                    return Self::err(
                        "ValueError",
                        "cannot convert float NaN or infinity to integer",
                    );
                }
                Ok(Value::Int(*x as i64))
            }
            Value::Str(s) => {
                let t = s.trim().replace('_', "");
                let parsed: i64 = t.parse().map_err(|_| {
                    PyError::new(
                        "ValueError",
                        format!(
                            "invalid literal for int() with base 10: {}",
                            to_repr(&args[0])
                        ),
                    )
                })?;
                Ok(Value::Int(parsed))
            }
            other => {
                if let Some(r) = self.try_dunder(other, "__int__", Vec::new())? {
                    return Ok(r);
                }
                if let Some(r) = self.try_dunder(other, "__index__", Vec::new())? {
                    return Ok(r);
                }
                Self::err(
                    "TypeError",
                    format!("int() argument must be a string, a bytes-like object or a real number, not '{}'", type_name(other)),
                )
            }
        }
    }
}
impl Vm {
    fn build_float(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if !kwargs.is_empty() {
            return Self::err("TypeError", "float() takes no keyword arguments");
        }
        if args.is_empty() {
            return Ok(Value::Float(0.0));
        }
        if args.len() > 1 {
            return Self::err("TypeError", "float() takes at most 1 argument");
        }
        match &args[0] {
            Value::Float(x) => Ok(Value::Float(*x)),
            Value::Int(i) => Ok(Value::Float(*i as f64)),
            Value::Bool(b) => Ok(Value::Float(if *b { 1.0 } else { 0.0 })),
            Value::Str(s) => {
                let t = s.trim().replace('_', "").to_lowercase();
                let v = match t.as_str() {
                    "inf" | "+inf" | "infinity" | "+infinity" => f64::INFINITY,
                    "-inf" | "-infinity" => f64::NEG_INFINITY,
                    "nan" | "+nan" | "-nan" => f64::NAN,
                    _ => t.parse::<f64>().map_err(|_| {
                        PyError::new(
                            "ValueError",
                            format!("could not convert string to float: {}", to_repr(&args[0])),
                        )
                    })?,
                };
                Ok(Value::Float(v))
            }
            other => {
                if let Some(r) = self.try_dunder(other, "__float__", Vec::new())? {
                    return Ok(r);
                }
                Self::err(
                    "TypeError",
                    format!(
                        "float() argument must be a string or a real number, not '{}'",
                        type_name(other)
                    ),
                )
            }
        }
    }

    fn build_bool(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if !kwargs.is_empty() {
            return Self::err("TypeError", "bool() takes no keyword arguments");
        }
        if args.len() > 1 {
            return Self::err("TypeError", "bool() takes at most 1 argument");
        }
        let v = match args.first() {
            Some(v) => self.is_truthy(v)?,
            None => false,
        };
        Ok(Value::Bool(v))
    }

    fn build_str(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if !kwargs.is_empty() {
            return Self::err("TypeError", "str() takes no keyword arguments");
        }
        if args.len() > 1 {
            return Self::err("TypeError", "str() takes at most 1 argument");
        }
        match args.first() {
            None => Ok(Value::Str(Rc::new(String::new()))),
            Some(v) => {
                let s = self.to_str_value(v)?;
                Ok(Value::Str(Rc::new(s)))
            }
        }
    }

    fn build_list(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if !kwargs.is_empty() {
            return Self::err("TypeError", "list() takes no keyword arguments");
        }
        if args.len() > 1 {
            return Self::err("TypeError", "list() takes at most 1 argument");
        }
        let items = match args.first() {
            Some(v) => self.into_values(v)?,
            None => Vec::new(),
        };
        Ok(Value::List(Rc::new(RefCell::new(items))))
    }

    fn build_tuple(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if !kwargs.is_empty() {
            return Self::err("TypeError", "tuple() takes no keyword arguments");
        }
        if args.len() > 1 {
            return Self::err("TypeError", "tuple() takes at most 1 argument");
        }
        let items = match args.first() {
            Some(v) => self.into_values(v)?,
            None => Vec::new(),
        };
        Ok(Value::Tuple(Rc::new(items)))
    }

    fn build_set(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if !kwargs.is_empty() {
            return Self::err("TypeError", "set() takes no keyword arguments");
        }
        if args.len() > 1 {
            return Self::err("TypeError", "set() takes at most 1 argument");
        }
        let set = Rc::new(RefCell::new(Vec::new()));
        if let Some(v) = args.first() {
            let items = self.into_values(v)?;
            for item in items {
                ensure_hashable(&item)?;
                set_add(&set, item);
            }
        }
        Ok(Value::Set(set))
    }

    fn build_dict(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if args.len() > 1 {
            return Self::err("TypeError", "dict expected at most 1 argument");
        }
        let mut d = Dict::default();
        if let Some(arg) = args.first() {
            match arg {
                Value::Dict(src) => {
                    for (k, v) in src.borrow().entries.iter() {
                        d.set(k.clone(), v.clone());
                    }
                }
                other => {
                    let items = self.into_values(other)?;
                    for item in items {
                        let pair = self.into_values(&item)?;
                        if pair.len() != 2 {
                            return Self::err(
                                "ValueError",
                                format!(
                                    "dictionary update sequence element has length {}; 2 is required",
                                    pair.len()
                                ),
                            );
                        }
                        ensure_hashable(&pair[0])?;
                        d.set(pair[0].clone(), pair[1].clone());
                    }
                }
            }
        }
        for (k, v) in kwargs {
            d.set(Value::Str(Rc::new(k)), v);
        }
        Ok(Value::Dict(Rc::new(RefCell::new(d))))
    }

    fn build_range(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if !kwargs.is_empty() {
            return Self::err("TypeError", "range() takes no keyword arguments");
        }
        if args.is_empty() || args.len() > 3 {
            return Self::err("TypeError", "range expected at least 1 argument, got 0");
        }
        let get = |v: &Value| -> Result<i64, PyError> {
            as_int(v).ok_or_else(|| {
                PyError::new(
                    "TypeError",
                    format!(
                        "'{}' object cannot be interpreted as an integer",
                        type_name(v)
                    ),
                )
            })
        };
        let (start, stop, step) = match args.len() {
            1 => (0, get(&args[0])?, 1),
            2 => (get(&args[0])?, get(&args[1])?, 1),
            _ => (get(&args[0])?, get(&args[1])?, get(&args[2])?),
        };
        if step == 0 {
            return Self::err("ValueError", "range() arg 3 must not be zero");
        }
        Ok(Value::Range(start, stop, step))
    }

    fn build_slice(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if !kwargs.is_empty() {
            return Self::err("TypeError", "slice() takes no keyword arguments");
        }
        let (start, stop, step) = match args.len() {
            1 => (Value::None, args[0].clone(), Value::None),
            2 => (args[0].clone(), args[1].clone(), Value::None),
            3 => (args[0].clone(), args[1].clone(), args[2].clone()),
            _ => return Self::err("TypeError", "slice expected 1 to 3 arguments"),
        };
        Ok(Value::Slice(Rc::new(SliceVal { start, stop, step })))
    }

    fn build_type(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        if !kwargs.is_empty() {
            return Self::err("TypeError", "type() takes no keyword arguments");
        }
        if args.len() == 1 {
            let t = match &args[0] {
                Value::Class(c) => Value::Class(c.clone()),
                Value::Instance(i) => Value::Class(i.borrow().class.clone()),
                Value::Exception(e) => {
                    if let Some(c) = self.known_classes.get(&e.kind) {
                        Value::Class(c.clone())
                    } else if let Some(n) = builtins::exception_static(&e.kind) {
                        Value::Extype(n)
                    } else {
                        Value::Extype("Exception")
                    }
                }
                v => Value::Extype(type_name(v)),
            };
            return Ok(t);
        }
        if args.len() != 3 {
            return Self::err(
                "TypeError",
                format!("type() takes 1 or 3 arguments ({} given)", args.len()),
            );
        }
        let name = match &args[0] {
            Value::Str(s) => (**s).clone(),
            _ => return Self::err("TypeError", "type() argument 1 must be str"),
        };
        let mut base_classes = Vec::new();
        match &args[1] {
            Value::Tuple(t) => {
                for b in t.iter() {
                    match b {
                        Value::Class(c) => base_classes.push(c.clone()),
                        Value::Extype(n) => base_classes.push(self.ext_class(n)),
                        _ => return Self::err("TypeError", "bases must be classes"),
                    }
                }
            }
            _ => return Self::err("TypeError", "type() argument 2 must be tuple"),
        }
        let mut dict = HashMap::new();
        match &args[2] {
            Value::Dict(d) => {
                for (k, v) in d.borrow().entries.iter() {
                    if let Value::Str(s) = k {
                        dict.insert((**s).clone(), v.clone());
                    }
                }
            }
            _ => return Self::err("TypeError", "type() argument 3 must be dict"),
        }
        let class = Rc::new(RefCell::new(ClassData {
            name: name.clone(),
            bases: base_classes,
            dict,
        }));
        self.known_classes.insert(name, class.clone());
        Ok(Value::Class(class))
    }
}
impl Vm {
    pub(crate) fn is_truthy(&mut self, v: &Value) -> Result<bool, PyError> {
        if matches!(v, Value::Instance(_)) {
            if let Some(r) = self.try_dunder(v, "__bool__", Vec::new())? {
                return Ok(truthy(&r));
            }
            if let Some(r) = self.try_dunder(v, "__len__", Vec::new())? {
                return Ok(as_int(&r).unwrap_or(1) != 0);
            }
        }
        Ok(truthy(v))
    }

    pub(crate) fn try_dunder(
        &mut self,
        obj: &Value,
        name: &str,
        args: Vec<Value>,
    ) -> Result<Option<Value>, PyError> {
        let cls = match obj {
            Value::Instance(i) => i.borrow().class.clone(),
            _ => return Ok(None),
        };
        let attr = match self.class_attr(&cls, name) {
            Some(a) => a,
            None => return Ok(None),
        };
        let bound = bind_attr(obj.clone(), attr);
        Ok(Some(self.call_value(&bound, args, Vec::new())?))
    }

    fn unary_op(&mut self, op: UnOp, v: &Value) -> Result<Value, PyError> {
        match op {
            UnOp::Not => Ok(Value::Bool(!self.is_truthy(v)?)),
            UnOp::Neg => match v {
                Value::Int(i) => match i.checked_neg() {
                    Some(n) => Ok(Value::Int(n)),
                    None => Err(overflow()),
                },
                Value::Float(x) => Ok(Value::Float(-x)),
                Value::Bool(b) => Ok(Value::Int(-(*b as i64))),
                _ => {
                    if let Some(r) = self.try_dunder(v, "__neg__", Vec::new())? {
                        Ok(r)
                    } else {
                        Self::err(
                            "TypeError",
                            format!("bad operand type for unary -: '{}'", type_name(v)),
                        )
                    }
                }
            },
            UnOp::Pos => match v {
                Value::Int(_) | Value::Bool(_) => Ok(Value::Int(as_int(v).unwrap_or(0))),
                Value::Float(x) => Ok(Value::Float(*x)),
                _ => {
                    if let Some(r) = self.try_dunder(v, "__pos__", Vec::new())? {
                        Ok(r)
                    } else {
                        Self::err(
                            "TypeError",
                            format!("bad operand type for unary +: '{}'", type_name(v)),
                        )
                    }
                }
            },
            UnOp::Invert => match v {
                Value::Int(i) => Ok(Value::Int(!i)),
                Value::Bool(b) => Ok(Value::Int(!(*b as i64))),
                _ => {
                    if let Some(r) = self.try_dunder(v, "__invert__", Vec::new())? {
                        Ok(r)
                    } else {
                        Self::err(
                            "TypeError",
                            format!("bad operand type for unary ~: '{}'", type_name(v)),
                        )
                    }
                }
            },
        }
    }

    pub(crate) fn binary_op(
        &mut self,
        op: BinOp,
        a: &Value,
        b: &Value,
        inplace: bool,
    ) -> Result<Value, PyError> {
        let dunder = match op {
            BinOp::Add => "__add__",
            BinOp::Sub => "__sub__",
            BinOp::Mul => "__mul__",
            BinOp::Div => "__truediv__",
            BinOp::FloorDiv => "__floordiv__",
            BinOp::Mod => "__mod__",
            BinOp::Pow => "__pow__",
            BinOp::BitOr => "__or__",
            BinOp::BitXor => "__xor__",
            BinOp::BitAnd => "__and__",
            BinOp::Shl => "__lshift__",
            BinOp::Shr => "__rshift__",
        };
        if let Some(r) = self.try_dunder(a, dunder, vec![b.clone()])? {
            return Ok(r);
        }
        if matches!(a, Value::Instance(_)) || matches!(b, Value::Instance(_)) {
            let rd = format!("__r{}__", &dunder[2..dunder.len() - 2]);
            if let Some(r) = self.try_dunder(b, &rd, vec![a.clone()])? {
                return Ok(r);
            }
        }
        match op {
            BinOp::Add => {
                if let (Some(x), Some(y)) = (as_num(a), as_num(b)) {
                    return num_add(x, y);
                }
                match (a, b) {
                    (Value::Str(x), Value::Str(y)) => {
                        let mut s = String::with_capacity(x.len() + y.len());
                        s.push_str(x);
                        s.push_str(y);
                        Ok(Value::Str(Rc::new(s)))
                    }
                    (Value::List(x), Value::List(y)) => {
                        if inplace {
                            let extra = y.borrow().clone();
                            x.borrow_mut().extend(extra);
                            Ok(a.clone())
                        } else {
                            let mut items = x.borrow().clone();
                            items.extend(y.borrow().iter().cloned());
                            Ok(Value::List(Rc::new(RefCell::new(items))))
                        }
                    }
                    (Value::Tuple(x), Value::Tuple(y)) => {
                        let mut items = (**x).clone();
                        items.extend(y.iter().cloned());
                        Ok(Value::Tuple(Rc::new(items)))
                    }
                    _ => unsupported("+", a, b),
                }
            }
            BinOp::Sub => {
                if let (Some(x), Some(y)) = (as_num(a), as_num(b)) {
                    return num_sub(x, y);
                }
                if let (Value::Set(x), Value::Set(y)) = (a, b) {
                    let out: Vec<Value> = x
                        .borrow()
                        .iter()
                        .filter(|e| !set_contains(y, e))
                        .cloned()
                        .collect();
                    if inplace {
                        *x.borrow_mut() = out;
                        return Ok(a.clone());
                    }
                    return Ok(Value::Set(Rc::new(RefCell::new(out))));
                }
                unsupported("-", a, b)
            }
            BinOp::Mul => {
                if let (Some(x), Some(y)) = (as_num(a), as_num(b)) {
                    return num_mul(x, y);
                }
                match (a, b) {
                    (Value::Str(s), n) | (n, Value::Str(s)) if as_int(n).is_some() => {
                        let k = as_int(n).unwrap_or(0);
                        let out = if k <= 0 {
                            String::new()
                        } else {
                            s.repeat(k as usize)
                        };
                        Ok(Value::Str(Rc::new(out)))
                    }
                    (Value::List(l), n) | (n, Value::List(l)) if as_int(n).is_some() => {
                        let k = as_int(n).unwrap_or(0);
                        let base = l.borrow().clone();
                        let mut items = Vec::new();
                        if k > 0 {
                            for _ in 0..k {
                                items.extend(base.iter().cloned());
                            }
                        }
                        if inplace {
                            *l.borrow_mut() = items;
                            return Ok(a.clone());
                        }
                        Ok(Value::List(Rc::new(RefCell::new(items))))
                    }
                    (Value::Tuple(t), n) | (n, Value::Tuple(t)) if as_int(n).is_some() => {
                        let k = as_int(n).unwrap_or(0);
                        let mut items = Vec::new();
                        if k > 0 {
                            for _ in 0..k {
                                items.extend(t.iter().cloned());
                            }
                        }
                        Ok(Value::Tuple(Rc::new(items)))
                    }
                    _ => unsupported("*", a, b),
                }
            }
            BinOp::Div => {
                if let (Some(x), Some(y)) = (as_num(a), as_num(b)) {
                    let yv = num_f64(y);
                    if yv == 0.0 {
                        return Self::err("ZeroDivisionError", "division by zero");
                    }
                    return Ok(Value::Float(num_f64(x) / yv));
                }
                unsupported("/", a, b)
            }
            BinOp::FloorDiv => {
                if let (Some(x), Some(y)) = (as_num(a), as_num(b)) {
                    return match (x, y) {
                        (Num::I(x), Num::I(y)) => {
                            if y == 0 {
                                return Self::err(
                                    "ZeroDivisionError",
                                    "integer division or modulo by zero",
                                );
                            }
                            Ok(Value::Int(floor_div(x, y)?))
                        }
                        _ => {
                            let yv = num_f64(y);
                            if yv == 0.0 {
                                return Self::err(
                                    "ZeroDivisionError",
                                    "float floor division by zero",
                                );
                            }
                            Ok(Value::Float((num_f64(x) / yv).floor()))
                        }
                    };
                }
                unsupported("//", a, b)
            }
            BinOp::Mod => {
                if let (Some(x), Some(y)) = (as_num(a), as_num(b)) {
                    return match (x, y) {
                        (Num::I(x), Num::I(y)) => {
                            if y == 0 {
                                return Self::err("ZeroDivisionError", "integer modulo by zero");
                            }
                            Ok(Value::Int(py_mod(x, y)))
                        }
                        _ => {
                            let yv = num_f64(y);
                            if yv == 0.0 {
                                return Self::err("ZeroDivisionError", "float modulo");
                            }
                            let xv = num_f64(x);
                            let r = xv % yv;
                            let out = if r != 0.0 && ((r < 0.0) != (yv < 0.0)) {
                                r + yv
                            } else if r == 0.0 {
                                // Zero takes the sign of the divisor, like CPython.
                                r.copysign(yv)
                            } else {
                                r
                            };
                            Ok(Value::Float(out))
                        }
                    };
                }
                if let Value::Str(s) = a {
                    return self.percent_format(s, b);
                }
                unsupported("%", a, b)
            }
            BinOp::Pow => {
                if let (Some(x), Some(y)) = (as_num(a), as_num(b)) {
                    return match (x, y) {
                        (Num::I(x), Num::I(y)) => {
                            if y >= 0 {
                                if y > u32::MAX as i64 {
                                    return Err(overflow());
                                }
                                match x.checked_pow(y as u32) {
                                    Some(v) => Ok(Value::Int(v)),
                                    None => Err(overflow()),
                                }
                            } else {
                                if x == 0 {
                                    return Self::err(
                                        "ZeroDivisionError",
                                        "0.0 cannot be raised to a negative power",
                                    );
                                }
                                Ok(Value::Float((x as f64).powi(y as i32)))
                            }
                        }
                        _ => Ok(Value::Float(num_f64(x).powf(num_f64(y)))),
                    };
                }
                unsupported("**", a, b)
            }
            BinOp::BitOr => {
                if let (Some(x), Some(y)) = (as_int(a), as_int(b)) {
                    if let (Value::Bool(p), Value::Bool(q)) = (a, b) {
                        return Ok(Value::Bool(p | q));
                    }
                    return Ok(Value::Int(x | y));
                }
                if let (Value::Set(x), Value::Set(y)) = (a, b) {
                    let mut out = x.borrow().clone();
                    for v in y.borrow().iter() {
                        if !out.iter().any(|e| val_eq(e, v)) {
                            out.push(v.clone());
                        }
                    }
                    if inplace {
                        *x.borrow_mut() = out;
                        return Ok(a.clone());
                    }
                    return Ok(Value::Set(Rc::new(RefCell::new(out))));
                }
                if let (Value::Dict(x), Value::Dict(y)) = (a, b) {
                    let mut out = x.borrow().clone();
                    for (k, v) in y.borrow().entries.iter() {
                        out.set(k.clone(), v.clone());
                    }
                    if inplace {
                        *x.borrow_mut() = out;
                        return Ok(a.clone());
                    }
                    return Ok(Value::Dict(Rc::new(RefCell::new(out))));
                }
                unsupported("|", a, b)
            }
            BinOp::BitXor => {
                if let (Some(x), Some(y)) = (as_int(a), as_int(b)) {
                    if let (Value::Bool(p), Value::Bool(q)) = (a, b) {
                        return Ok(Value::Bool(p ^ q));
                    }
                    return Ok(Value::Int(x ^ y));
                }
                if let (Value::Set(x), Value::Set(y)) = (a, b) {
                    let mut out: Vec<Value> = Vec::new();
                    for e in x.borrow().iter() {
                        if !set_contains(y, e) {
                            out.push(e.clone());
                        }
                    }
                    for e in y.borrow().iter() {
                        if !set_contains(x, e) {
                            out.push(e.clone());
                        }
                    }
                    if inplace {
                        *x.borrow_mut() = out;
                        return Ok(a.clone());
                    }
                    return Ok(Value::Set(Rc::new(RefCell::new(out))));
                }
                unsupported("^", a, b)
            }
            BinOp::BitAnd => {
                if let (Some(x), Some(y)) = (as_int(a), as_int(b)) {
                    if let (Value::Bool(p), Value::Bool(q)) = (a, b) {
                        return Ok(Value::Bool(p & q));
                    }
                    return Ok(Value::Int(x & y));
                }
                if let (Value::Set(x), Value::Set(y)) = (a, b) {
                    let out: Vec<Value> = x
                        .borrow()
                        .iter()
                        .filter(|e| set_contains(y, e))
                        .cloned()
                        .collect();
                    if inplace {
                        *x.borrow_mut() = out;
                        return Ok(a.clone());
                    }
                    return Ok(Value::Set(Rc::new(RefCell::new(out))));
                }
                unsupported("&", a, b)
            }
            BinOp::Shl => {
                if let (Some(x), Some(y)) = (as_int(a), as_int(b)) {
                    if y < 0 {
                        return Self::err("ValueError", "negative shift count");
                    }
                    return match x.checked_shl(y as u32) {
                        Some(v) => Ok(Value::Int(v)),
                        None => Err(overflow()),
                    };
                }
                unsupported("<<", a, b)
            }
            BinOp::Shr => {
                if let (Some(x), Some(y)) = (as_int(a), as_int(b)) {
                    if y < 0 {
                        return Self::err("ValueError", "negative shift count");
                    }
                    if y >= 64 {
                        return Ok(Value::Int(if x < 0 { -1 } else { 0 }));
                    }
                    return Ok(Value::Int(x >> y));
                }
                unsupported(">>", a, b)
            }
        }
    }

    pub(crate) fn compare_op(&mut self, op: CmpOp, a: &Value, b: &Value) -> Result<Value, PyError> {
        let res = match op {
            CmpOp::Eq => self.values_equal(a, b)?,
            CmpOp::NotEq => !self.values_equal(a, b)?,
            CmpOp::Lt => self.ordering(a, b, "__lt__", "__gt__", |o| o == Ordering::Less)?,
            CmpOp::Gt => self.ordering(a, b, "__gt__", "__lt__", |o| o == Ordering::Greater)?,
            CmpOp::LtEq => self.ordering(a, b, "__le__", "__ge__", |o| {
                o == Ordering::Less || o == Ordering::Equal
            })?,
            CmpOp::GtEq => self.ordering(a, b, "__ge__", "__le__", |o| {
                o == Ordering::Greater || o == Ordering::Equal
            })?,
            CmpOp::In => self.contains(b, a)?,
            CmpOp::NotIn => !self.contains(b, a)?,
            CmpOp::Is => ptr_eq(a, b),
            CmpOp::IsNot => !ptr_eq(a, b),
        };
        Ok(Value::Bool(res))
    }

    pub(crate) fn values_equal(&mut self, a: &Value, b: &Value) -> Result<bool, PyError> {
        if let Some(r) = self.try_dunder(a, "__eq__", vec![b.clone()])? {
            return self.is_truthy(&r);
        }
        if let Some(r) = self.try_dunder(b, "__eq__", vec![a.clone()])? {
            return self.is_truthy(&r);
        }
        Ok(val_eq(a, b))
    }

    fn ordering(
        &mut self,
        a: &Value,
        b: &Value,
        dunder: &str,
        reflected: &str,
        keep: fn(Ordering) -> bool,
    ) -> Result<bool, PyError> {
        if let Some(r) = self.try_dunder(a, dunder, vec![b.clone()])? {
            return self.is_truthy(&r);
        }
        if let Some(r) = self.try_dunder(b, reflected, vec![a.clone()])? {
            return self.is_truthy(&r);
        }
        Ok(keep(compare_values(a, b)?))
    }

    pub(crate) fn contains(&mut self, container: &Value, item: &Value) -> Result<bool, PyError> {
        match container {
            Value::Str(s) => match item {
                Value::Str(sub) => Ok(s.contains(&***sub)),
                other => Self::err(
                    "TypeError",
                    format!(
                        "'in <string>' requires string as left operand, not {}",
                        type_name(other)
                    ),
                ),
            },
            Value::List(l) => {
                let items = l.borrow().clone();
                for x in items {
                    if self.values_equal(&x, item)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Value::Tuple(t) => {
                let items = (**t).clone();
                for x in items {
                    if self.values_equal(&x, item)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Value::Set(s) => {
                ensure_hashable(item)?;
                Ok(set_contains(s, item))
            }
            Value::Dict(d) => {
                ensure_hashable(item)?;
                let found = d.borrow().get(item).is_some();
                Ok(found)
            }
            Value::Iter(it) => loop {
                let next = it.borrow_mut().next_value();
                match next {
                    Some(x) => {
                        if self.values_equal(&x, item)? {
                            return Ok(true);
                        }
                    }
                    None => return Ok(false),
                }
            },
            Value::Range(..) => {
                for x in range_vec(container) {
                    if val_eq(&x, item) {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Value::Instance(_) => {
                if let Some(r) = self.try_dunder(container, "__contains__", vec![item.clone()])? {
                    return self.is_truthy(&r);
                }
                let vals = self.into_values(container)?;
                for x in vals {
                    if self.values_equal(&x, item)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            other => Self::err(
                "TypeError",
                format!("argument of type '{}' is not iterable", type_name(other)),
            ),
        }
    }
}

fn unsupported<T>(op: &str, a: &Value, b: &Value) -> Result<T, PyError> {
    Err(PyError::new(
        "TypeError",
        format!(
            "unsupported operand type(s) for {op}: '{}' and '{}'",
            type_name(a),
            type_name(b)
        ),
    ))
}

fn overflow() -> PyError {
    PyError::new(
        "OverflowError",
        "integer overflow (pyrs integers are 64-bit)",
    )
}

fn int_result(r: Option<i64>) -> Result<Value, PyError> {
    match r {
        Some(v) => Ok(Value::Int(v)),
        None => Err(overflow()),
    }
}

fn num_add(x: Num, y: Num) -> Result<Value, PyError> {
    match (x, y) {
        (Num::I(a), Num::I(b)) => int_result(a.checked_add(b)),
        _ => Ok(Value::Float(num_f64(x) + num_f64(y))),
    }
}

fn num_sub(x: Num, y: Num) -> Result<Value, PyError> {
    match (x, y) {
        (Num::I(a), Num::I(b)) => int_result(a.checked_sub(b)),
        _ => Ok(Value::Float(num_f64(x) - num_f64(y))),
    }
}

fn num_mul(x: Num, y: Num) -> Result<Value, PyError> {
    match (x, y) {
        (Num::I(a), Num::I(b)) => int_result(a.checked_mul(b)),
        _ => Ok(Value::Float(num_f64(x) * num_f64(y))),
    }
}

fn floor_div(a: i64, b: i64) -> Result<i64, PyError> {
    let q = a.checked_div(b).ok_or_else(overflow)?;
    let r = a % b;
    if r != 0 && ((r < 0) != (b < 0)) {
        Ok(q - 1)
    } else {
        Ok(q)
    }
}

fn py_mod(a: i64, b: i64) -> i64 {
    let r = a % b;
    if r != 0 && ((r < 0) != (b < 0)) {
        r + b
    } else {
        r
    }
}
impl Vm {
    #[allow(clippy::wrong_self_convention)]
    pub(crate) fn to_str_value(&mut self, v: &Value) -> Result<String, PyError> {
        match v {
            Value::Str(s) => Ok((**s).clone()),
            Value::Exception(e) => {
                if e.kind == "KeyError" {
                    Ok(quote_str(&e.msg))
                } else {
                    Ok(e.msg.clone())
                }
            }
            Value::Instance(_) => {
                if let Some(r) = self.try_dunder(v, "__str__", Vec::new())? {
                    return Ok(to_str(&r));
                }
                self.to_repr_value(v)
            }
            Value::List(_) | Value::Tuple(_) | Value::Dict(_) | Value::Set(_) => {
                self.repr_depth(v, 0)
            }
            _ => Ok(to_str(v)),
        }
    }

    #[allow(clippy::wrong_self_convention)]
    pub(crate) fn to_repr_value(&mut self, v: &Value) -> Result<String, PyError> {
        self.repr_depth(v, 0)
    }

    /// Repr that routes container elements and instances through `__repr__`
    /// and bounds nesting so cyclic containers cannot overflow the stack.
    fn repr_depth(&mut self, v: &Value, depth: usize) -> Result<String, PyError> {
        if depth > 32 {
            return Ok("...".to_string());
        }
        match v {
            Value::List(l) => {
                let items = l.borrow().clone();
                let mut parts = Vec::with_capacity(items.len());
                for it in &items {
                    parts.push(self.repr_depth(it, depth + 1)?);
                }
                Ok(format!("[{}]", parts.join(", ")))
            }
            Value::Tuple(t) => {
                let items = (**t).clone();
                let mut parts = Vec::with_capacity(items.len());
                for it in &items {
                    parts.push(self.repr_depth(it, depth + 1)?);
                }
                if parts.len() == 1 {
                    Ok(format!("({},)", parts[0]))
                } else {
                    Ok(format!("({})", parts.join(", ")))
                }
            }
            Value::Dict(d) => {
                let entries = d.borrow().entries.clone();
                let mut parts = Vec::with_capacity(entries.len());
                for (k, val) in &entries {
                    let ks = self.repr_depth(k, depth + 1)?;
                    let vs = self.repr_depth(val, depth + 1)?;
                    parts.push(format!("{ks}: {vs}"));
                }
                Ok(format!("{{{}}}", parts.join(", ")))
            }
            Value::Set(s) => {
                let items = s.borrow().clone();
                if items.is_empty() {
                    return Ok("set()".to_string());
                }
                let mut parts = Vec::with_capacity(items.len());
                for it in &items {
                    parts.push(self.repr_depth(it, depth + 1)?);
                }
                Ok(format!("{{{}}}", parts.join(", ")))
            }
            Value::Instance(_) => {
                if let Some(r) = self.try_dunder(v, "__repr__", Vec::new())? {
                    return Ok(to_str(&r));
                }
                Ok(to_repr(v))
            }
            _ => Ok(to_repr(v)),
        }
    }

    pub(crate) fn get_iter_value(&mut self, v: &Value) -> Result<Value, PyError> {
        if matches!(v, Value::Instance(_)) {
            if let Some(r) = self.try_dunder(v, "__iter__", Vec::new())? {
                if matches!(r, Value::Iter(_) | Value::Instance(_)) {
                    return Ok(r);
                }
                return iter_value(&r);
            }
            // An instance with __next__ but no __iter__ acts as its own iterator.
            if self.has_method(v, "__next__") {
                return Ok(v.clone());
            }
        }
        iter_value(v)
    }

    fn has_method(&self, v: &Value, name: &str) -> bool {
        match v {
            Value::Instance(i) => {
                let cls = i.borrow().class.clone();
                self.class_attr(&cls, name).is_some()
            }
            _ => false,
        }
    }

    pub(crate) fn iter_obj(&mut self, v: &Value) -> Result<Rc<RefCell<Iterator>>, PyError> {
        match self.get_iter_value(v)? {
            Value::Iter(rc) => Ok(rc),
            // shortcut: builtins like enumerate/zip/map/filter snapshot a
            // custom iterator object into a list iterator (loses laziness).
            other @ Value::Instance(_) => {
                let mut items = Vec::new();
                loop {
                    match self.try_dunder(&other, "__next__", Vec::new()) {
                        Ok(Some(x)) => items.push(x),
                        Ok(None) => break,
                        Err(e) if e.kind == "StopIteration" => break,
                        Err(e) => return Err(e),
                    }
                }
                Ok(Rc::new(RefCell::new(Iterator::List(
                    Rc::new(RefCell::new(items)),
                    0,
                ))))
            }
            _ => Err(PyError::new("TypeError", "iter() returned non-iterator")),
        }
    }

    #[allow(clippy::wrong_self_convention)]
    pub(crate) fn into_values(&mut self, v: &Value) -> Result<Vec<Value>, PyError> {
        if matches!(v, Value::Instance(_)) {
            let it = self.get_iter_value(v)?;
            let mut out = Vec::new();
            match it {
                Value::Iter(rc) => loop {
                    let n = rc.borrow_mut().next_value();
                    match n {
                        Some(x) => out.push(x),
                        None => break,
                    }
                },
                other @ Value::Instance(_) => loop {
                    match self.try_dunder(&other, "__next__", Vec::new()) {
                        Ok(Some(x)) => out.push(x),
                        Ok(None) => break,
                        Err(e) if e.kind == "StopIteration" => break,
                        Err(e) => return Err(e),
                    }
                },
                other => {
                    return Self::err(
                        "TypeError",
                        format!("'{}' object is not iterable", type_name(&other)),
                    )
                }
            }
            return Ok(out);
        }
        iter_values(v)
    }

    pub(crate) fn get_item(&mut self, obj: &Value, index: &Value) -> Result<Value, PyError> {
        match obj {
            Value::List(l) => match index {
                Value::Slice(sl) => {
                    let items = l.borrow().clone();
                    let idxs = slice_indices(sl, items.len())?;
                    let out: Vec<Value> = idxs.iter().map(|&i| items[i].clone()).collect();
                    Ok(Value::List(Rc::new(RefCell::new(out))))
                }
                _ => {
                    // Borrow just long enough to read one element: cloning the
                    // whole list here makes `xs[i]` reads O(n).
                    let len = l.borrow().len();
                    let i = normalize_index(index, len)?;
                    let v = l.borrow()[i].clone();
                    Ok(v)
                }
            },
            Value::Tuple(t) => match index {
                Value::Slice(sl) => {
                    let idxs = slice_indices(sl, t.len())?;
                    let out: Vec<Value> = idxs.iter().map(|&i| t[i].clone()).collect();
                    Ok(Value::Tuple(Rc::new(out)))
                }
                _ => {
                    let i = normalize_index(index, t.len())?;
                    Ok(t[i].clone())
                }
            },
            Value::Str(s) => match index {
                Value::Slice(sl) => {
                    let chars: Vec<char> = s.chars().collect();
                    let idxs = slice_indices(sl, chars.len())?;
                    let out: String = idxs.iter().map(|&i| chars[i]).collect();
                    Ok(Value::Str(Rc::new(out)))
                }
                _ => {
                    let n = s.chars().count();
                    let i = normalize_index(index, n)?;
                    let ch = s.chars().nth(i).unwrap_or('\0');
                    Ok(Value::Str(Rc::new(ch.to_string())))
                }
            },
            Value::Dict(d) => {
                ensure_hashable(index)?;
                let found = d.borrow().get(index).cloned();
                match found {
                    Some(v) => Ok(v),
                    None => Self::err("KeyError", to_repr(index)),
                }
            }
            Value::Range(a, b, step) => {
                let n = range_len(*a, *b, *step);
                match index {
                    Value::Slice(sl) => {
                        // Same arithmetic as CPython's range slicing: the
                        // slice bounds are normalized against the length and
                        // mapped back through the range's own start/step.
                        let len = n.max(0) as usize;
                        let (start_idx, stop_idx, stride) = slice_bounds(sl, len)?;
                        Ok(Value::Range(
                            *a + start_idx * *step,
                            *a + stop_idx * *step,
                            *step * stride,
                        ))
                    }
                    _ => {
                        let i = normalize_index(index, n.max(0) as usize)?;
                        Ok(Value::Int(*a + i as i64 * *step))
                    }
                }
            }
            Value::Instance(_) => {
                if let Some(r) = self.try_dunder(obj, "__getitem__", vec![index.clone()])? {
                    return Ok(r);
                }
                let name = match obj {
                    Value::Instance(i) => i.borrow().class.borrow().name.clone(),
                    _ => String::new(),
                };
                Self::err("TypeError", format!("'{name}' object is not subscriptable"))
            }
            other => Self::err(
                "TypeError",
                format!("'{}' object is not subscriptable", type_name(other)),
            ),
        }
    }

    pub(crate) fn set_item(
        &mut self,
        obj: &Value,
        index: &Value,
        value: Value,
    ) -> Result<(), PyError> {
        match obj {
            Value::List(l) => match index {
                Value::Slice(sl) => {
                    let len = l.borrow().len();
                    let stride = match &sl.step {
                        Value::None => 1,
                        v => as_int(v).ok_or_else(|| {
                            PyError::new("TypeError", "slice indices must be integers or None")
                        })?,
                    };
                    let new_vals = self.into_values(&value)?;
                    if stride == 1 {
                        let (start, stop, _) = slice_bounds(sl, len)?;
                        let start_u = start.max(0) as usize;
                        let stop_u = if stop < start {
                            start_u
                        } else {
                            stop.max(0) as usize
                        };
                        let mut list = l.borrow_mut();
                        list.splice(start_u..stop_u, new_vals);
                    } else {
                        let idxs = slice_indices(sl, len)?;
                        if new_vals.len() != idxs.len() {
                            return Self::err(
                                "ValueError",
                                format!(
                                    "attempt to assign sequence of size {} to extended slice of size {}",
                                    new_vals.len(),
                                    idxs.len()
                                ),
                            );
                        }
                        let mut list = l.borrow_mut();
                        for (i, v) in idxs.into_iter().zip(new_vals) {
                            list[i] = v;
                        }
                    }
                    Ok(())
                }
                _ => {
                    let len = l.borrow().len();
                    let i = normalize_index(index, len)?;
                    l.borrow_mut()[i] = value;
                    Ok(())
                }
            },
            Value::Dict(d) => {
                ensure_hashable(index)?;
                d.borrow_mut().set(index.clone(), value);
                Ok(())
            }
            Value::Instance(_) => {
                if self
                    .try_dunder(obj, "__setitem__", vec![index.clone(), value])?
                    .is_some()
                {
                    return Ok(());
                }
                let name = match obj {
                    Value::Instance(i) => i.borrow().class.borrow().name.clone(),
                    _ => String::new(),
                };
                Self::err(
                    "TypeError",
                    format!("'{name}' object does not support item assignment"),
                )
            }
            other => Self::err(
                "TypeError",
                format!(
                    "'{}' object does not support item assignment",
                    type_name(other)
                ),
            ),
        }
    }

    pub(crate) fn del_item(&mut self, obj: &Value, index: &Value) -> Result<(), PyError> {
        match obj {
            Value::List(l) => match index {
                Value::Slice(sl) => {
                    let len = l.borrow().len();
                    let mut idxs = slice_indices(sl, len)?;
                    idxs.sort_unstable();
                    let mut list = l.borrow_mut();
                    for i in idxs.into_iter().rev() {
                        list.remove(i);
                    }
                    Ok(())
                }
                _ => {
                    let len = l.borrow().len();
                    let i = normalize_index(index, len)?;
                    l.borrow_mut().remove(i);
                    Ok(())
                }
            },
            Value::Dict(d) => {
                ensure_hashable(index)?;
                let removed = d.borrow_mut().remove(index);
                if removed.is_some() {
                    Ok(())
                } else {
                    Self::err("KeyError", to_repr(index))
                }
            }
            Value::Instance(_) => {
                if self
                    .try_dunder(obj, "__delitem__", vec![index.clone()])?
                    .is_some()
                {
                    return Ok(());
                }
                let name = match obj {
                    Value::Instance(i) => i.borrow().class.borrow().name.clone(),
                    _ => String::new(),
                };
                Self::err(
                    "TypeError",
                    format!("'{name}' object does not support item deletion"),
                )
            }
            other => Self::err(
                "TypeError",
                format!(
                    "'{}' object does not support item deletion",
                    type_name(other)
                ),
            ),
        }
    }

    pub(crate) fn get_attr(&mut self, obj: &Value, name: &str) -> Result<Value, PyError> {
        match obj {
            Value::Instance(inst) => {
                let direct = inst.borrow().attrs.get(name).cloned();
                if let Some(v) = direct {
                    return Ok(v);
                }
                let cls = inst.borrow().class.clone();
                if let Some(attr) = self.class_attr(&cls, name) {
                    return Ok(bind_attr(obj.clone(), attr));
                }
                if name == "__class__" {
                    return Ok(Value::Class(cls));
                }
                let cname = cls.borrow().name.clone();
                Self::err(
                    "AttributeError",
                    format!("'{cname}' object has no attribute '{name}'"),
                )
            }
            Value::Class(c) => {
                if name == "__name__" {
                    return Ok(Value::Str(Rc::new(c.borrow().name.clone())));
                }
                if let Some(attr) = self.class_attr(c, name) {
                    return Ok(attr);
                }
                let cname = c.borrow().name.clone();
                Self::err(
                    "AttributeError",
                    format!("type object '{cname}' has no attribute '{name}'"),
                )
            }
            Value::Extype(t) => {
                if name == "__name__" {
                    return Ok(Value::Str(Rc::new((*t).to_string())));
                }
                Self::err(
                    "AttributeError",
                    format!("type object '{t}' has no attribute '{name}'"),
                )
            }
            Value::Function(f) => {
                if name == "__name__" {
                    return Ok(Value::Str(Rc::new(f.code.name.clone())));
                }
                Self::err(
                    "AttributeError",
                    format!("'function' object has no attribute '{name}'"),
                )
            }
            Value::Exception(e) => match name {
                "args" => Ok(Value::Tuple(Rc::new(if e.msg.is_empty() {
                    Vec::new()
                } else {
                    vec![Value::Str(Rc::new(e.msg.clone()))]
                }))),
                _ => Self::err(
                    "AttributeError",
                    format!("'{}' object has no attribute '{name}'", e.kind),
                ),
            },
            Value::Range(a, b, c) => match name {
                "start" => Ok(Value::Int(*a)),
                "stop" => Ok(Value::Int(*b)),
                "step" => Ok(Value::Int(*c)),
                _ => Self::err(
                    "AttributeError",
                    format!("'range' object has no attribute '{name}'"),
                ),
            },
            other => {
                let ty = type_name(other);
                if builtins::type_method_known(ty, name) {
                    Ok(Value::BoundMethod(Rc::new(BoundMethodData {
                        this: obj.clone(),
                        kind: MethodKind::Builtin(format!("{ty}.{name}")),
                    })))
                } else {
                    Self::err(
                        "AttributeError",
                        format!("'{ty}' object has no attribute '{name}'"),
                    )
                }
            }
        }
    }

    pub(crate) fn set_attr(
        &mut self,
        obj: &Value,
        name: &str,
        value: Value,
    ) -> Result<(), PyError> {
        match obj {
            Value::Instance(i) => {
                i.borrow_mut().attrs.insert(name.to_string(), value);
                Ok(())
            }
            Value::Class(c) => {
                c.borrow_mut().dict.insert(name.to_string(), value);
                Ok(())
            }
            other => Self::err(
                "AttributeError",
                format!(
                    "'{}' object attribute '{name}' is read-only",
                    type_name(other)
                ),
            ),
        }
    }

    pub(crate) fn del_attr(&mut self, obj: &Value, name: &str) -> Result<(), PyError> {
        match obj {
            Value::Instance(i) => {
                let removed = i.borrow_mut().attrs.remove(name).is_some();
                if removed {
                    Ok(())
                } else {
                    let cname = i.borrow().class.borrow().name.clone();
                    Self::err(
                        "AttributeError",
                        format!("'{cname}' object has no attribute '{name}'"),
                    )
                }
            }
            Value::Class(c) => {
                let removed = c.borrow_mut().dict.remove(name).is_some();
                if removed {
                    Ok(())
                } else {
                    let cname = c.borrow().name.clone();
                    Self::err(
                        "AttributeError",
                        format!("type object '{cname}' has no attribute '{name}'"),
                    )
                }
            }
            other => Self::err(
                "AttributeError",
                format!("'{}' object has no attribute '{name}'", type_name(other)),
            ),
        }
    }

    fn percent_format(&mut self, fmt: &str, arg: &Value) -> Result<Value, PyError> {
        // CPython treats non-tuple, non-str objects with a mapping protocol
        // (dict, list, range, __getitem__ instances) as `%` mapping operands.
        let mapping = matches!(arg, Value::List(_) | Value::Dict(_) | Value::Range(..));
        let vals: Vec<Value> = match arg {
            Value::Tuple(t) => (**t).clone(),
            other => vec![other.clone()],
        };
        let chars: Vec<char> = fmt.chars().collect();
        let mut out = String::new();
        let mut ai = 0usize;
        let mut i = 0usize;
        while i < chars.len() {
            let c = chars[i];
            if c != '%' {
                out.push(c);
                i += 1;
                continue;
            }
            i += 1;
            if i >= chars.len() {
                return Err(PyError::new("ValueError", "incomplete format"));
            }
            if chars[i] == '%' {
                out.push('%');
                i += 1;
                continue;
            }
            // Optional mapping key: %(name)s
            let mut map_key: Option<String> = None;
            if chars[i] == '(' {
                let kstart = i + 1;
                let mut j = kstart;
                while j < chars.len() && chars[j] != ')' {
                    j += 1;
                }
                if j >= chars.len() {
                    return Err(PyError::new("ValueError", "incomplete format key"));
                }
                map_key = Some(chars[kstart..j].iter().collect());
                i = j + 1;
            }
            let mut zero = false;
            let mut left = false;
            let mut plus = false;
            let mut space = false;
            while i < chars.len() && matches!(chars[i], '-' | '+' | ' ' | '0' | '#') {
                match chars[i] {
                    '-' => left = true,
                    '0' => zero = true,
                    '+' => plus = true,
                    ' ' => space = true,
                    _ => {}
                }
                i += 1;
            }
            let mut width = 0usize;
            while i < chars.len() && chars[i].is_ascii_digit() {
                width = width * 10 + (chars[i] as u8 - b'0') as usize;
                i += 1;
            }
            let mut prec: Option<usize> = None;
            if i < chars.len() && chars[i] == '.' {
                i += 1;
                let mut p = 0usize;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    p = p * 10 + (chars[i] as u8 - b'0') as usize;
                    i += 1;
                }
                prec = Some(p);
            }
            if i >= chars.len() {
                return Err(PyError::new("ValueError", "incomplete format"));
            }
            let conv = chars[i];
            i += 1;
            let v: Value = match &map_key {
                Some(k) => match arg {
                    Value::Dict(d) => {
                        let key = Value::Str(Rc::new(k.clone()));
                        match d.borrow().get(&key).cloned() {
                            Some(v) => v,
                            None => return Err(PyError::new("KeyError", to_repr(&key))),
                        }
                    }
                    Value::List(l) => {
                        let items = l.borrow();
                        let mut idx: i64 = k.parse().map_err(|_| {
                            PyError::new(
                                "TypeError",
                                "list indices must be integers, not str".to_string(),
                            )
                        })?;
                        if idx < 0 {
                            idx += items.len() as i64;
                        }
                        if idx < 0 || idx >= items.len() as i64 {
                            return Err(PyError::new("IndexError", "list index out of range"));
                        }
                        items[idx as usize].clone()
                    }
                    Value::Range(a, b, c) => {
                        let mut idx: i64 = k.parse().map_err(|_| {
                            PyError::new("TypeError", "range indices must be integers")
                        })?;
                        let n = range_len(*a, *b, *c);
                        if idx < 0 {
                            idx += n;
                        }
                        if idx < 0 || idx >= n {
                            return Err(PyError::new(
                                "IndexError",
                                "range object index out of range",
                            ));
                        }
                        Value::Int(*a + idx * *c)
                    }
                    other => {
                        return Err(PyError::new(
                            "TypeError",
                            format!("format requires a mapping, not {}", type_name(other)),
                        ))
                    }
                },
                None => {
                    if ai >= vals.len() {
                        return Err(PyError::new(
                            "TypeError",
                            "not enough arguments for format string",
                        ));
                    }
                    let v = vals[ai].clone();
                    ai += 1;
                    v
                }
            };
            let mut text = match conv {
                's' => self.to_str_value(&v)?,
                'r' => self.to_repr_value(&v)?,
                'd' | 'i' => match as_int(&v) {
                    Some(n) => n.to_string(),
                    None => match as_num(&v).map(num_f64) {
                        Some(x) if x.is_finite() => (x as i64).to_string(),
                        _ => {
                            return Err(PyError::new(
                                "TypeError",
                                format!(
                                    "%{conv} format: a real number is required, not {}",
                                    type_name(&v)
                                ),
                            ))
                        }
                    },
                },
                'f' | 'F' => {
                    let x = as_num(&v).map(num_f64).ok_or_else(|| {
                        PyError::new(
                            "TypeError",
                            format!("must be real number, not {}", type_name(&v)),
                        )
                    })?;
                    format!("{:.*}", prec.unwrap_or(6), x)
                }
                'e' | 'E' => {
                    let x = as_num(&v).map(num_f64).ok_or_else(|| {
                        PyError::new(
                            "TypeError",
                            format!("must be real number, not {}", type_name(&v)),
                        )
                    })?;
                    let s = format!("{:.*e}", prec.unwrap_or(6), x);
                    if conv == 'E' {
                        s.to_uppercase()
                    } else {
                        s
                    }
                }
                'x' | 'X' | 'o' => match as_int(&v) {
                    Some(n) => match conv {
                        'x' => format!("{n:x}"),
                        'X' => format!("{n:X}"),
                        _ => format!("{n:o}"),
                    },
                    None => {
                        return Err(PyError::new(
                            "TypeError",
                            format!(
                                "%{conv} format: an integer is required, not {}",
                                type_name(&v)
                            ),
                        ))
                    }
                },
                'c' => match &v {
                    Value::Str(s) => {
                        let mut it = s.chars();
                        match (it.next(), it.next()) {
                            (Some(ch), None) => ch.to_string(),
                            _ => return Err(PyError::new("TypeError", "%c requires int or char")),
                        }
                    }
                    other => match as_int(other) {
                        Some(n) if (0..=0x10FFFF).contains(&n) => match char::from_u32(n as u32) {
                            Some(ch) => ch.to_string(),
                            None => {
                                return Err(PyError::new(
                                    "OverflowError",
                                    "%c arg not in range(0x110000)",
                                ))
                            }
                        },
                        Some(_) => {
                            return Err(PyError::new(
                                "OverflowError",
                                "%c arg not in range(0x110000)",
                            ))
                        }
                        None => {
                            return Err(PyError::new(
                                "TypeError",
                                format!("%c requires int or char, not {}", type_name(other)),
                            ))
                        }
                    },
                },
                other => {
                    return Err(PyError::new(
                        "ValueError",
                        format!("unsupported format character '{other}'"),
                    ))
                }
            };
            if conv == 's' {
                if let Some(p) = prec {
                    if text.chars().count() > p {
                        text = text.chars().take(p).collect();
                    }
                }
            }
            if matches!(conv, 'd' | 'i' | 'f' | 'F' | 'e' | 'E') && !text.starts_with('-') {
                if plus {
                    text.insert(0, '+');
                } else if space {
                    text.insert(0, ' ');
                }
            }
            let len = text.chars().count();
            if len < width {
                let pad = width - len;
                if left {
                    text.push_str(&" ".repeat(pad));
                } else if zero
                    && matches!(conv, 'd' | 'i' | 'f' | 'F' | 'x' | 'X' | 'o' | 'e' | 'E')
                {
                    if let Some(rest) = text.strip_prefix('-') {
                        text = format!("-{}{}", "0".repeat(pad), rest);
                    } else if let Some(rest) = text.strip_prefix('+') {
                        text = format!("+{}{}", "0".repeat(pad), rest);
                    } else if let Some(rest) = text.strip_prefix(' ') {
                        text = format!(" {}{}", "0".repeat(pad), rest);
                    } else {
                        text = format!("{}{}", "0".repeat(pad), text);
                    }
                } else {
                    text = format!("{}{}", " ".repeat(pad), text);
                }
            }
            out.push_str(&text);
        }
        if ai < vals.len() && !mapping {
            return Err(PyError::new(
                "TypeError",
                "not all arguments converted during string formatting",
            ));
        }
        Ok(Value::Str(Rc::new(out)))
    }
}

fn normalize_index(index: &Value, len: usize) -> Result<usize, PyError> {
    let mut i = match as_int(index) {
        Some(i) => i,
        None => {
            return Err(PyError::new(
                "TypeError",
                format!("indices must be integers, not {}", type_name(index)),
            ))
        }
    };
    let n = len as i64;
    if i < 0 {
        i += n;
    }
    if i < 0 || i >= n {
        return Err(PyError::new("IndexError", "index out of range"));
    }
    Ok(i as usize)
}

fn slice_bounds(sl: &SliceVal, len: usize) -> Result<(i64, i64, i64), PyError> {
    let step = match &sl.step {
        Value::None => 1,
        v => as_int(v)
            .ok_or_else(|| PyError::new("TypeError", "slice indices must be integers or None"))?,
    };
    if step == 0 {
        return Err(PyError::new("ValueError", "slice step cannot be zero"));
    }
    let len_i = len as i64;
    let stop_default = matches!(&sl.stop, Value::None);
    let mut start = match &sl.start {
        Value::None => {
            if step > 0 {
                0
            } else {
                len_i - 1
            }
        }
        v => as_int(v)
            .ok_or_else(|| PyError::new("TypeError", "slice indices must be integers or None"))?,
    };
    let mut stop = match &sl.stop {
        Value::None => {
            if step > 0 {
                len_i
            } else {
                -1
            }
        }
        v => as_int(v)
            .ok_or_else(|| PyError::new("TypeError", "slice indices must be integers or None"))?,
    };
    if step > 0 {
        if start < 0 {
            start += len_i;
        }
        if start < 0 {
            start = 0;
        } else if start > len_i {
            start = len_i;
        }
        if stop < 0 {
            stop += len_i;
        }
        if stop < 0 {
            stop = 0;
        } else if stop > len_i {
            stop = len_i;
        }
    } else {
        if start < 0 {
            start += len_i;
        }
        if start < 0 {
            start = -1;
        } else if start >= len_i {
            start = len_i - 1;
        }
        if !stop_default {
            if stop < 0 {
                stop += len_i;
            }
            if stop < 0 {
                stop = -1;
            } else if stop >= len_i {
                stop = len_i - 1;
            }
        }
    }
    Ok((start, stop, step))
}

fn slice_indices(sl: &SliceVal, len: usize) -> Result<Vec<usize>, PyError> {
    let (start, stop, step) = slice_bounds(sl, len)?;
    let mut out = Vec::new();
    let mut i = start;
    let n = len as i64;
    if step > 0 {
        while i < stop {
            if i >= 0 && i < n {
                out.push(i as usize);
            }
            i += step;
        }
    } else {
        while i > stop {
            if i >= 0 && i < n {
                out.push(i as usize);
            }
            i += step;
        }
    }
    Ok(out)
}
