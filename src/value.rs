//! Runtime values, errors and the pure (VM-free) operations on them:
//! equality/ordering, truthiness, repr/str conversion and iteration.

use crate::bytecode::CodeObject;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

#[derive(Debug, Clone)]
pub struct PyError {
    pub kind: String,
    pub msg: String,
    /// Frames unwound so far, innermost first: (function name, line).
    pub trace: Vec<(String, u32)>,
}

impl PyError {
    pub fn new(kind: &str, msg: impl Into<String>) -> Self {
        PyError {
            kind: kind.to_string(),
            msg: msg.into(),
            trace: Vec::new(),
        }
    }

    pub fn display(&self) -> String {
        let mut s = String::from("Traceback (most recent call last):\n");
        for (name, line) in self.trace.iter().rev() {
            s.push_str(&format!("  File \"<pyrs>\", line {line}, in {name}\n"));
        }
        if self.msg.is_empty() {
            s.push_str(&self.kind);
        } else {
            s.push_str(&format!("{}: {}", self.kind, self.msg));
        }
        s
    }
}

#[derive(Clone)]
pub struct Function {
    pub code: Rc<CodeObject>,
    pub defaults: Vec<Value>,
    pub closure: Option<Rc<Scope>>,
}

/// Non-cryptographic hasher for interpreter-internal tables (FNV-1a).
#[derive(Default)]
pub struct FastHasher {
    hash: u64,
}

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.hash == 0 {
            0xcbf29ce484222325
        } else {
            self.hash
        };
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        self.hash = h;
    }
}

/// `HashMap` with the interpreter's fast hasher.
pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

/// A closure variable cell: `None` while unbound.
pub type Cell = Rc<RefCell<Option<Value>>>;

/// Captured variables of a frame, keyed by name (shared with nested scopes).
pub type ScopeVars = Rc<RefCell<FastMap<String, Cell>>>;

#[derive(Clone)]
pub struct Scope {
    pub vars: ScopeVars,
    pub parent: Option<Rc<Scope>>,
}

#[derive(Clone, Default)]
pub struct Dict {
    pub entries: Vec<(Value, Value)>,
}

impl Dict {
    pub fn get(&self, k: &Value) -> Option<&Value> {
        self.entries
            .iter()
            .find(|(kk, _)| val_eq(kk, k))
            .map(|(_, v)| v)
    }

    pub fn set(&mut self, k: Value, v: Value) {
        if let Some(e) = self.entries.iter_mut().find(|(kk, _)| val_eq(kk, &k)) {
            e.1 = v;
        } else {
            self.entries.push((k, v));
        }
    }

    pub fn remove(&mut self, k: &Value) -> Option<Value> {
        if let Some(pos) = self.entries.iter().position(|(kk, _)| val_eq(kk, k)) {
            Some(self.entries.remove(pos).1)
        } else {
            None
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Clone)]
pub struct ClassData {
    pub name: String,
    /// Unique identity for inline attribute caches (never reused).
    pub id: u64,
    pub bases: Vec<Rc<RefCell<ClassData>>>,
    pub dict: Vec<(String, Value)>,
    /// Instance attribute names in first-assigned order (hidden-class slots).
    pub attr_slots: RefCell<Vec<String>>,
}

/// Whether a value may be used as a dict key / set element.
pub fn is_hashable(v: &Value) -> bool {
    match v {
        Value::List(_) | Value::Dict(_) | Value::Set(_) => false,
        Value::Tuple(t) => t.iter().all(is_hashable),
        _ => true,
    }
}

/// Whether a set contains a value equal to `x`.
pub fn set_contains(s: &Rc<RefCell<Vec<Value>>>, x: &Value) -> bool {
    s.borrow().iter().any(|e| val_eq(e, x))
}

/// Adds `x` unless an equal value is already present.
pub fn set_add(s: &Rc<RefCell<Vec<Value>>>, x: Value) {
    if !set_contains(s, &x) {
        s.borrow_mut().push(x);
    }
}

/// Removes the first value equal to `x`.
pub fn set_remove(s: &Rc<RefCell<Vec<Value>>>, x: &Value) -> Option<Value> {
    let mut v = s.borrow_mut();
    let pos = v.iter().position(|e| val_eq(e, x))?;
    Some(v.remove(pos))
}

#[derive(Clone)]
pub struct InstanceData {
    pub class: Rc<RefCell<ClassData>>,
    /// Attribute values indexed by `ClassData::attr_slots` (None = unset).
    pub attrs: Vec<Option<Value>>,
}

#[derive(Clone)]
pub enum MethodKind {
    Builtin(String),
    Function(Value),
}

#[derive(Clone)]
pub struct BoundMethodData {
    pub this: Value,
    pub kind: MethodKind,
}

#[derive(Clone)]
pub struct SliceVal {
    pub start: Value,
    pub stop: Value,
    pub step: Value,
}

pub enum Iterator {
    List(Rc<RefCell<Vec<Value>>>, usize),
    Tuple(Rc<Vec<Value>>, usize),
    Str(Vec<char>, usize),
    DictKeys(Rc<RefCell<Dict>>, usize),
    Set(Rc<RefCell<Vec<Value>>>, usize),
    Range { cur: i64, stop: i64, step: i64 },
    Enumerate(Rc<RefCell<Iterator>>, i64),
    Zip(Vec<Rc<RefCell<Iterator>>>),
}

impl Iterator {
    pub fn next_value(&mut self) -> Option<Value> {
        match self {
            Iterator::List(v, idx) => {
                let v = v.borrow();
                if *idx < v.len() {
                    let out = v[*idx].clone();
                    *idx += 1;
                    Some(out)
                } else {
                    None
                }
            }
            Iterator::Tuple(t, idx) => {
                if *idx < t.len() {
                    let out = t[*idx].clone();
                    *idx += 1;
                    Some(out)
                } else {
                    None
                }
            }
            Iterator::Str(chars, idx) => {
                if *idx < chars.len() {
                    let out = Value::Str(Rc::new(chars[*idx].to_string()));
                    *idx += 1;
                    Some(out)
                } else {
                    None
                }
            }
            Iterator::DictKeys(d, idx) => {
                let d = d.borrow();
                if *idx < d.entries.len() {
                    let out = d.entries[*idx].0.clone();
                    *idx += 1;
                    Some(out)
                } else {
                    None
                }
            }
            Iterator::Set(s, idx) => {
                let s = s.borrow();
                if *idx < s.len() {
                    let out = s[*idx].clone();
                    *idx += 1;
                    Some(out)
                } else {
                    None
                }
            }
            Iterator::Range { cur, stop, step } => {
                let more = if *step > 0 {
                    *cur < *stop
                } else {
                    *cur > *stop
                };
                if more {
                    let out = *cur;
                    *cur += *step;
                    Some(Value::Int(out))
                } else {
                    None
                }
            }
            Iterator::Enumerate(inner, n) => {
                if let Some(v) = inner.borrow_mut().next_value() {
                    let out = Value::Tuple(Rc::new(vec![Value::Int(*n), v]));
                    *n += 1;
                    Some(out)
                } else {
                    None
                }
            }
            Iterator::Zip(iters) => {
                if iters.is_empty() {
                    return None;
                }
                let mut items = Vec::with_capacity(iters.len());
                for it in iters.iter() {
                    {
                        let v = it.borrow_mut().next_value()?;
                        items.push(v)
                    }
                }
                Some(Value::Tuple(Rc::new(items)))
            }
        }
    }
}

/// Payload of `Value::Range`; kept behind an `Rc` so `Value` stays 24 bytes.
#[derive(Clone, Debug)]
pub struct RangeVal {
    pub start: i64,
    pub stop: i64,
    pub step: i64,
}

#[derive(Clone)]
pub enum Value {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Rc<String>),
    List(Rc<RefCell<Vec<Value>>>),
    Tuple(Rc<Vec<Value>>),
    Dict(Rc<RefCell<Dict>>),
    Set(Rc<RefCell<Vec<Value>>>),
    Range(Rc<RangeVal>),
    Iter(Rc<RefCell<Iterator>>),
    Function(Rc<Function>),
    Builtin(&'static str),
    BoundMethod(Rc<BoundMethodData>),
    Extype(&'static str),
    Exception(Rc<PyError>),
    Class(Rc<RefCell<ClassData>>),
    Instance(Rc<RefCell<InstanceData>>),
    Slice(Rc<SliceVal>),
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::None => write!(f, "None"),
            Value::Bool(b) => write!(f, "Bool({b})"),
            Value::Int(i) => write!(f, "Int({i})"),
            Value::Float(x) => write!(f, "Float({x})"),
            Value::Str(_) => write!(f, "Str"),
            Value::List(_) => write!(f, "List"),
            Value::Tuple(_) => write!(f, "Tuple"),
            Value::Dict(_) => write!(f, "Dict"),
            Value::Set(_) => write!(f, "Set"),
            Value::Range(..) => write!(f, "Range"),
            Value::Iter(_) => write!(f, "Iterator"),
            Value::Function(_) => write!(f, "Function"),
            Value::Builtin(n) => write!(f, "Builtin({n})"),
            Value::BoundMethod(_) => write!(f, "BoundMethod"),
            Value::Extype(n) => write!(f, "ExceptionType({n})"),
            Value::Exception(e) => write!(f, "Exception({})", e.kind),
            Value::Class(_) => write!(f, "Class"),
            Value::Instance(_) => write!(f, "Instance"),
            Value::Slice(_) => write!(f, "Slice"),
        }
    }
}

pub fn type_name(v: &Value) -> &'static str {
    match v {
        Value::None => "NoneType",
        Value::Bool(_) => "bool",
        Value::Int(_) => "int",
        Value::Float(_) => "float",
        Value::Str(_) => "str",
        Value::List(_) => "list",
        Value::Tuple(_) => "tuple",
        Value::Dict(_) => "dict",
        Value::Set(_) => "set",
        Value::Range(..) => "range",
        Value::Iter(_) => "iterator",
        Value::Function(_) => "function",
        Value::Builtin(_) => "builtin_function_or_method",
        Value::BoundMethod(_) => "method",
        Value::Extype(_) => "type",
        Value::Exception(_) => "Exception",
        Value::Class(_) => "type",
        Value::Instance(_) => "object",
        Value::Slice(_) => "slice",
    }
}

pub fn truthy(v: &Value) -> bool {
    match v {
        Value::None => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(x) => *x != 0.0,
        Value::Str(s) => !s.is_empty(),
        Value::List(l) => !l.borrow().is_empty(),
        Value::Tuple(t) => !t.is_empty(),
        Value::Dict(d) => !d.borrow().entries.is_empty(),
        Value::Set(s) => !s.borrow().is_empty(),
        Value::Range(r) => {
            if r.step > 0 {
                r.start < r.stop
            } else {
                r.start > r.stop
            }
        }
        _ => true,
    }
}

/// Numeric view used by arithmetic and comparisons.
#[derive(Clone, Copy)]
pub enum Num {
    I(i64),
    F(f64),
}

/// Integer view: ints and bools only (floats are rejected like Python's
/// "cannot be interpreted as an integer").
pub fn as_int(v: &Value) -> Option<i64> {
    match v {
        Value::Int(i) => Some(*i),
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}

pub fn as_num(v: &Value) -> Option<Num> {
    match v {
        Value::Int(i) => Some(Num::I(*i)),
        Value::Bool(b) => Some(Num::I(*b as i64)),
        Value::Float(x) => Some(Num::F(*x)),
        _ => None,
    }
}

pub fn num_f64(n: Num) -> f64 {
    match n {
        Num::I(i) => i as f64,
        Num::F(x) => x,
    }
}

pub fn val_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::None, Value::None) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Bool(x), Value::Int(y)) | (Value::Int(y), Value::Bool(x)) => *y == *x as i64,
        (Value::Bool(x), Value::Float(y)) | (Value::Float(y), Value::Bool(x)) => {
            *y == *x as i64 as f64
        }
        (Value::Int(x), Value::Float(y)) | (Value::Float(y), Value::Int(x)) => *x as f64 == *y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::List(x), Value::List(y)) => {
            let x = x.borrow();
            let y = y.borrow();
            seq_eq(&x, &y)
        }
        (Value::Tuple(x), Value::Tuple(y)) => seq_eq(x, y),
        (Value::Dict(x), Value::Dict(y)) => {
            let x = x.borrow();
            let y = y.borrow();
            if x.len() != y.len() {
                return false;
            }
            x.entries.iter().all(|(k, v)| match y.get(k) {
                Some(v2) => val_eq(v, v2),
                None => false,
            })
        }
        (Value::Set(x), Value::Set(y)) => {
            let x = x.borrow();
            let y = y.borrow();
            x.len() == y.len() && x.iter().all(|e| y.iter().any(|f| val_eq(e, f)))
        }
        (Value::Range(x), Value::Range(y)) => {
            // Compare by shape, not by materializing (ranges can be huge).
            let n1 = range_len(x.start, x.stop, x.step);
            let n2 = range_len(y.start, y.stop, y.step);
            n1 == n2 && (n1 == 0 || (x.start == y.start && x.step == y.step))
        }
        (Value::Instance(x), Value::Instance(y)) => Rc::ptr_eq(x, y),
        (Value::Class(x), Value::Class(y)) => Rc::ptr_eq(x, y),
        (Value::Function(x), Value::Function(y)) => Rc::ptr_eq(x, y),
        (Value::Builtin(x), Value::Builtin(y)) => x == y,
        (Value::BoundMethod(x), Value::BoundMethod(y)) => Rc::ptr_eq(x, y),
        (Value::Exception(x), Value::Exception(y)) => x.kind == y.kind && x.msg == y.msg,
        (Value::Extype(x), Value::Extype(y)) => x == y,
        (Value::Slice(x), Value::Slice(y)) => {
            val_eq(&x.start, &y.start) && val_eq(&x.stop, &y.stop) && val_eq(&x.step, &y.step)
        }
        (Value::Iter(x), Value::Iter(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

fn seq_eq(a: &[Value], b: &[Value]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| val_eq(x, y))
}

pub fn ptr_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::None, Value::None) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => Rc::ptr_eq(x, y),
        (Value::List(x), Value::List(y)) => Rc::ptr_eq(x, y),
        (Value::Tuple(x), Value::Tuple(y)) => Rc::ptr_eq(x, y),
        (Value::Dict(x), Value::Dict(y)) => Rc::ptr_eq(x, y),
        (Value::Set(x), Value::Set(y)) => Rc::ptr_eq(x, y),
        (Value::Iter(x), Value::Iter(y)) => Rc::ptr_eq(x, y),
        (Value::Function(x), Value::Function(y)) => Rc::ptr_eq(x, y),
        (Value::BoundMethod(x), Value::BoundMethod(y)) => Rc::ptr_eq(x, y),
        (Value::Extype(x), Value::Extype(y)) => x == y,
        (Value::Exception(x), Value::Exception(y)) => Rc::ptr_eq(x, y),
        (Value::Class(x), Value::Class(y)) => Rc::ptr_eq(x, y),
        (Value::Instance(x), Value::Instance(y)) => Rc::ptr_eq(x, y),
        (Value::Builtin(x), Value::Builtin(y)) => x == y,
        (Value::Range(x), Value::Range(y)) => {
            x.start == y.start && x.stop == y.stop && x.step == y.step
        }
        (Value::Slice(x), Value::Slice(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

pub fn compare_values(a: &Value, b: &Value) -> Result<Ordering, PyError> {
    if let (Some(x), Some(y)) = (as_num(a), as_num(b)) {
        return Ok(match (x, y) {
            (Num::I(x), Num::I(y)) => x.cmp(&y),
            _ => num_f64(x)
                .partial_cmp(&num_f64(y))
                .unwrap_or(Ordering::Equal),
        });
    }
    match (a, b) {
        (Value::Str(x), Value::Str(y)) => Ok(x.cmp(y)),
        (Value::List(x), Value::List(y)) => seq_cmp(&x.borrow(), &y.borrow()),
        (Value::Tuple(x), Value::Tuple(y)) => seq_cmp(x, y),
        _ => Err(PyError::new(
            "TypeError",
            format!(
                "'<' not supported between instances of '{}' and '{}'",
                type_name(a),
                type_name(b)
            ),
        )),
    }
}

fn seq_cmp(a: &[Value], b: &[Value]) -> Result<Ordering, PyError> {
    for (x, y) in a.iter().zip(b.iter()) {
        if !val_eq(x, y) {
            return compare_values(x, y);
        }
    }
    Ok(a.len().cmp(&b.len()))
}

pub fn range_len(start: i64, stop: i64, step: i64) -> i64 {
    if step > 0 {
        if start >= stop {
            0
        } else {
            (stop - start + step - 1) / step
        }
    } else if start <= stop {
        0
    } else {
        (start - stop + (-step) - 1) / (-step)
    }
}

pub fn range_vec(v: &Value) -> Vec<Value> {
    if let Value::Range(r) = v {
        let n = range_len(r.start, r.stop, r.step);
        (0..n).map(|i| Value::Int(r.start + i * r.step)).collect()
    } else {
        Vec::new()
    }
}

pub fn iter_value(v: &Value) -> Result<Value, PyError> {
    let it = match v {
        Value::List(l) => Iterator::List(l.clone(), 0),
        Value::Tuple(t) => Iterator::Tuple(t.clone(), 0),
        Value::Str(s) => Iterator::Str(s.chars().collect(), 0),
        Value::Dict(d) => Iterator::DictKeys(d.clone(), 0),
        Value::Set(s) => Iterator::Set(s.clone(), 0),
        Value::Range(r) => Iterator::Range {
            cur: r.start,
            stop: r.stop,
            step: r.step,
        },
        Value::Iter(it) => return Ok(Value::Iter(it.clone())),
        other => {
            return Err(PyError::new(
                "TypeError",
                format!("'{}' object is not iterable", type_name(other)),
            ))
        }
    };
    Ok(Value::Iter(Rc::new(RefCell::new(it))))
}

pub fn iter_values(v: &Value) -> Result<Vec<Value>, PyError> {
    match v {
        Value::List(l) => Ok(l.borrow().clone()),
        Value::Tuple(t) => Ok((**t).clone()),
        Value::Dict(d) => Ok(d.borrow().entries.iter().map(|(k, _)| k.clone()).collect()),
        Value::Set(s) => Ok(s.borrow().clone()),
        _ => {
            let it = iter_value(v)?;
            let mut out = Vec::new();
            if let Value::Iter(rc) = it {
                loop {
                    let n = rc.borrow_mut().next_value();
                    match n {
                        Some(val) => out.push(val),
                        None => break,
                    }
                }
            }
            Ok(out)
        }
    }
}

// ---- formatting --------------------------------------------------------

pub fn quote_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 32 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

pub fn fmt_float(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_string();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    // Rust's `{:e}` yields the shortest round-tripping mantissa, like
    // CPython's float repr. Reshape it to CPython's rule: positional
    // notation unless the decimal exponent is < -4 or >= 16.
    let sci = format!("{x:e}");
    let (mant, exp_str) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp_str.parse().unwrap_or(0);
    let neg = mant.starts_with('-');
    let mant = mant.trim_start_matches('-');
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let sign = if neg { "-" } else { "" };
    if (-4..16).contains(&exp) {
        let mut out = String::from(sign);
        if exp >= 0 {
            let int_len = exp as usize + 1;
            if digits.len() <= int_len {
                out.push_str(&digits);
                out.push_str(&"0".repeat(int_len - digits.len()));
                out.push_str(".0");
            } else {
                out.push_str(&digits[..int_len]);
                out.push('.');
                out.push_str(&digits[int_len..]);
            }
        } else {
            out.push_str("0.");
            out.push_str(&"0".repeat((-exp - 1) as usize));
            out.push_str(&digits);
        }
        out
    } else {
        let mut out = String::from(sign);
        let mut chars = digits.chars();
        if let Some(first) = chars.next() {
            out.push(first);
        }
        let rest: String = chars.collect();
        if !rest.is_empty() {
            out.push('.');
            out.push_str(&rest);
        }
        out.push('e');
        if exp < 0 {
            out.push('-');
        } else {
            out.push('+');
        }
        let abs = exp.unsigned_abs();
        if abs < 10 {
            out.push('0');
        }
        out.push_str(&abs.to_string());
        out
    }
}

pub fn to_repr(v: &Value) -> String {
    match v {
        Value::None => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(x) => fmt_float(*x),
        Value::Str(s) => quote_str(s),
        Value::List(l) => {
            let items: Vec<String> = l.borrow().iter().map(to_repr).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Tuple(t) => {
            let items: Vec<String> = t.iter().map(to_repr).collect();
            if items.len() == 1 {
                format!("({},)", items[0])
            } else {
                format!("({})", items.join(", "))
            }
        }
        Value::Dict(d) => {
            let items: Vec<String> = d
                .borrow()
                .entries
                .iter()
                .map(|(k, val)| format!("{}: {}", to_repr(k), to_repr(val)))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
        Value::Set(s) => {
            let s = s.borrow();
            if s.is_empty() {
                "set()".to_string()
            } else {
                let items: Vec<String> = s.iter().map(to_repr).collect();
                format!("{{{}}}", items.join(", "))
            }
        }
        Value::Range(r) => {
            if r.step == 1 {
                format!("range({}, {})", r.start, r.stop)
            } else {
                format!("range({}, {}, {})", r.start, r.stop, r.step)
            }
        }
        Value::Iter(_) => "<iterator>".to_string(),
        Value::Function(f) => format!("<function {}>", f.code.name),
        Value::Builtin(n) => format!("<built-in function {n}>"),
        Value::BoundMethod(_) => "<bound method>".to_string(),
        Value::Extype(n) => format!("<class '{n}'>"),
        Value::Exception(e) => {
            if e.msg.is_empty() {
                format!("{}()", e.kind)
            } else {
                format!("{}({})", e.kind, quote_str(&e.msg))
            }
        }
        Value::Class(c) => format!("<class '{}'>", c.borrow().name),
        Value::Instance(i) => format!("<{} object>", i.borrow().class.borrow().name),
        Value::Slice(_) => "slice(...)".to_string(),
    }
}

pub fn to_str(v: &Value) -> String {
    match v {
        Value::Str(s) => (**s).clone(),
        _ => to_repr(v),
    }
}
