//! Builtin functions, type objects, exception hierarchy and methods for pyrs.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;

use crate::ast::BinOp;
use crate::value::*;
use crate::vm::{class_derives_from, ensure_hashable, Vm};

pub const BUILTIN_FNS: &[&str] = &[
    "print",
    "len",
    "abs",
    "min",
    "max",
    "sum",
    "sorted",
    "reversed",
    "enumerate",
    "zip",
    "map",
    "filter",
    "any",
    "all",
    "isinstance",
    "issubclass",
    "repr",
    "chr",
    "ord",
    "hex",
    "bin",
    "oct",
    "round",
    "pow",
    "divmod",
    "id",
    "hash",
    "callable",
    "iter",
    "next",
    "getattr",
    "setattr",
    "hasattr",
    "delattr",
];

pub const TYPE_NAMES: &[&str] = &[
    "int", "float", "str", "bool", "list", "tuple", "dict", "set", "range", "slice", "object",
    "type",
];

pub const EXCEPTIONS: &[(&str, &str)] = &[
    ("BaseException", ""),
    ("Exception", "BaseException"),
    ("ArithmeticError", "Exception"),
    ("ZeroDivisionError", "ArithmeticError"),
    ("OverflowError", "ArithmeticError"),
    ("FloatingPointError", "ArithmeticError"),
    ("LookupError", "Exception"),
    ("IndexError", "LookupError"),
    ("KeyError", "LookupError"),
    ("AssertionError", "Exception"),
    ("AttributeError", "Exception"),
    ("EOFError", "Exception"),
    ("ImportError", "Exception"),
    ("ModuleNotFoundError", "ImportError"),
    ("NameError", "Exception"),
    ("UnboundLocalError", "NameError"),
    ("OSError", "Exception"),
    ("FileNotFoundError", "OSError"),
    ("PermissionError", "OSError"),
    ("IsADirectoryError", "OSError"),
    ("NotADirectoryError", "OSError"),
    ("FileExistsError", "OSError"),
    ("RuntimeError", "Exception"),
    ("NotImplementedError", "RuntimeError"),
    ("RecursionError", "RuntimeError"),
    ("StopIteration", "Exception"),
    ("TypeError", "Exception"),
    ("ValueError", "Exception"),
    ("UnicodeError", "ValueError"),
    ("MemoryError", "Exception"),
    ("SyntaxError", "Exception"),
    ("IndentationError", "SyntaxError"),
    ("SystemExit", "BaseException"),
    ("KeyboardInterrupt", "BaseException"),
    ("GeneratorExit", "BaseException"),
];

pub fn builtins_table() -> FastMap<String, Value> {
    let mut m = FastMap::default();
    for n in BUILTIN_FNS {
        m.insert((*n).to_string(), Value::Builtin(n));
    }
    for n in TYPE_NAMES {
        m.insert((*n).to_string(), Value::Extype(n));
    }
    for (n, _) in EXCEPTIONS {
        m.insert((*n).to_string(), Value::Extype(n));
    }
    m
}

pub fn exception_parent(name: &str) -> Option<&'static str> {
    EXCEPTIONS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, p)| *p)
        .filter(|p| !p.is_empty())
}

pub fn is_exception_type(name: &str) -> bool {
    EXCEPTIONS.iter().any(|(n, _)| *n == name)
}

/// The static name of a builtin exception type, if `name` is one.
pub fn exception_static(name: &str) -> Option<&'static str> {
    EXCEPTIONS.iter().find(|(n, _)| *n == name).map(|(n, _)| *n)
}

pub fn is_exception_subclass(kind: &str, base: &str) -> bool {
    let mut cur = kind;
    loop {
        if cur == base {
            return true;
        }
        match EXCEPTIONS
            .iter()
            .find(|(n, _)| *n == cur)
            .and_then(|(_, p)| if p.is_empty() { None } else { Some(*p) })
        {
            Some(p) => cur = p,
            None => return false,
        }
    }
}

const STR_METHODS: &[&str] = &[
    "upper",
    "lower",
    "strip",
    "lstrip",
    "rstrip",
    "split",
    "rsplit",
    "splitlines",
    "join",
    "replace",
    "startswith",
    "endswith",
    "find",
    "rfind",
    "index",
    "rindex",
    "count",
    "isdigit",
    "isdecimal",
    "isnumeric",
    "isalpha",
    "isalnum",
    "isspace",
    "isupper",
    "islower",
    "title",
    "capitalize",
    "zfill",
    "ljust",
    "rjust",
    "center",
    "partition",
    "rpartition",
    "removeprefix",
    "removesuffix",
    "swapcase",
];
const LIST_METHODS: &[&str] = &[
    "append", "extend", "insert", "pop", "remove", "clear", "index", "count", "sort", "reverse",
    "copy",
];
const DICT_METHODS: &[&str] = &[
    "keys",
    "values",
    "items",
    "get",
    "pop",
    "popitem",
    "update",
    "setdefault",
    "clear",
    "copy",
];
const TUPLE_METHODS: &[&str] = &["count", "index"];
const SET_METHODS: &[&str] = &[
    "add",
    "remove",
    "discard",
    "pop",
    "clear",
    "union",
    "intersection",
    "difference",
    "symmetric_difference",
    "issubset",
    "issuperset",
    "update",
    "copy",
];
const INT_METHODS: &[&str] = &["bit_length"];
const FLOAT_METHODS: &[&str] = &["is_integer"];

pub fn type_method_known(ty: &str, attr: &str) -> bool {
    let list: &[&str] = match ty {
        "str" => STR_METHODS,
        "list" => LIST_METHODS,
        "dict" => DICT_METHODS,
        "tuple" => TUPLE_METHODS,
        "set" => SET_METHODS,
        "int" => INT_METHODS,
        "float" => FLOAT_METHODS,
        _ => &[],
    };
    list.contains(&attr)
}

pub fn perr<T>(kind: &str, msg: impl Into<String>) -> Result<T, PyError> {
    Err(PyError::new(kind, msg))
}

/// Sums plain int values; `Ok(None)` means a non-int forced the slow path.
fn sum_int_values<'a, I: std::iter::Iterator<Item = &'a Value>>(
    s0: i64,
    iter: I,
) -> Result<Option<i64>, PyError> {
    let mut acc = s0;
    for it in iter {
        if let Value::Int(x) = it {
            acc = match acc.checked_add(*x) {
                Some(a) => a,
                None => {
                    return perr(
                        "OverflowError",
                        "integer overflow (pyrs integers are 64-bit)",
                    )
                }
            };
        } else {
            return Ok(None);
        }
    }
    Ok(Some(acc))
}

fn check_args(fname: &str, args: &[Value], min: usize, max: usize) -> Result<(), PyError> {
    if args.len() < min {
        return perr(
            "TypeError",
            format!(
                "{fname}() takes at least {min} argument(s) ({} given)",
                args.len()
            ),
        );
    }
    if args.len() > max {
        return perr(
            "TypeError",
            format!(
                "{fname}() takes at most {max} argument(s) ({} given)",
                args.len()
            ),
        );
    }
    Ok(())
}

fn no_kwargs(fname: &str, kwargs: &[(String, Value)]) -> Result<(), PyError> {
    if let Some((k, _)) = kwargs.first() {
        return perr(
            "TypeError",
            format!("{fname}() got an unexpected keyword argument '{k}'"),
        );
    }
    Ok(())
}

fn take_kw(kwargs: &mut Vec<(String, Value)>, name: &str) -> Option<Value> {
    kwargs
        .iter()
        .position(|(k, _)| k == name)
        .map(|pos| kwargs.remove(pos).1)
}

fn as_str_arg<'a>(v: &'a Value, what: &str) -> Result<&'a str, PyError> {
    match v {
        Value::Str(s) => Ok(s.as_str()),
        other => perr(
            "TypeError",
            format!("{what} must be str, not {}", type_name(other)),
        ),
    }
}

fn arg_int(v: &Value, what: &str) -> Result<i64, PyError> {
    as_int(v).ok_or_else(|| {
        PyError::new(
            "TypeError",
            format!("{what} must be an integer, not '{}'", type_name(v)),
        )
    })
}
impl Vm {
    pub(crate) fn call_builtin(
        &mut self,
        name: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        match name {
            "print" => self.bi_print(args, kwargs),
            "len" => self.bi_len(args, kwargs),
            "abs" => self.bi_abs(args, kwargs),
            "min" => self.bi_minmax(false, args, kwargs),
            "max" => self.bi_minmax(true, args, kwargs),
            "sum" => self.bi_sum(args, kwargs),
            "sorted" => self.bi_sorted(args, kwargs),
            "reversed" => self.bi_reversed(args, kwargs),
            "enumerate" => self.bi_enumerate(args, kwargs),
            "zip" => self.bi_zip(args, kwargs),
            "map" => self.bi_map(args, kwargs),
            "filter" => self.bi_filter(args, kwargs),
            "any" => self.bi_any_all(true, args, kwargs),
            "all" => self.bi_any_all(false, args, kwargs),
            "isinstance" => self.bi_isinstance(args, kwargs),
            "issubclass" => self.bi_issubclass(args, kwargs),
            "repr" => self.bi_repr(args, kwargs),
            "chr" => self.bi_chr(args, kwargs),
            "ord" => self.bi_ord(args, kwargs),
            "hex" => self.bi_radix("hex", 16, args, kwargs),
            "bin" => self.bi_radix("bin", 2, args, kwargs),
            "oct" => self.bi_radix("oct", 8, args, kwargs),
            "round" => self.bi_round(args, kwargs),
            "pow" => self.bi_pow(args, kwargs),
            "divmod" => self.bi_divmod(args, kwargs),
            "id" => self.bi_id(args, kwargs),
            "hash" => self.bi_hash(args, kwargs),
            "callable" => self.bi_callable(args, kwargs),
            "iter" => self.bi_iter(args, kwargs),
            "next" => self.bi_next(args, kwargs),
            "getattr" => self.bi_getattr(args, kwargs),
            "setattr" => self.bi_setattr(args, kwargs),
            "hasattr" => self.bi_hasattr(args, kwargs),
            "delattr" => self.bi_delattr(args, kwargs),
            _ => perr("NameError", format!("name '{name}' is not defined")),
        }
    }

    fn bi_print(
        &mut self,
        args: Vec<Value>,
        mut kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        let sep = match take_kw(&mut kwargs, "sep") {
            Some(v) if !matches!(v, Value::None) => self.to_str_value(&v)?,
            _ => " ".to_string(),
        };
        let end = match take_kw(&mut kwargs, "end") {
            Some(v) if !matches!(v, Value::None) => self.to_str_value(&v)?,
            _ => "\n".to_string(),
        };
        if let Some((k, _)) = kwargs.first() {
            return perr(
                "TypeError",
                format!("'{}' is an invalid keyword argument for print()", k),
            );
        }
        let mut parts = Vec::with_capacity(args.len());
        for a in &args {
            parts.push(self.to_str_value(a)?);
        }
        let mut out = parts.join(&sep);
        out.push_str(&end);
        self.write_out(&out);
        Ok(Value::None)
    }

    fn bi_len(&mut self, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> Result<Value, PyError> {
        check_args("len", &args, 1, 1)?;
        no_kwargs("len", &kwargs)?;
        let n: i64 = match &args[0] {
            Value::Str(s) => s.chars().count() as i64,
            Value::List(l) => l.borrow().len() as i64,
            Value::Tuple(t) => t.len() as i64,
            Value::Dict(d) => d.borrow().len() as i64,
            Value::Set(s) => s.borrow().len() as i64,
            Value::Range(r) => range_len(r.start, r.stop, r.step),
            v @ Value::Instance(_) => match self.try_dunder(v, "__len__", Vec::new())? {
                Some(r) => as_int(&r).ok_or_else(|| {
                    PyError::new("TypeError", "__len__() should return an integer")
                })?,
                None => {
                    return perr(
                        "TypeError",
                        format!("object of type '{}' has no len()", type_name(v)),
                    )
                }
            },
            other => {
                return perr(
                    "TypeError",
                    format!("object of type '{}' has no len()", type_name(other)),
                )
            }
        };
        Ok(Value::Int(n))
    }

    fn bi_abs(&mut self, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> Result<Value, PyError> {
        check_args("abs", &args, 1, 1)?;
        no_kwargs("abs", &kwargs)?;
        match &args[0] {
            Value::Int(i) => match i.checked_abs() {
                Some(v) => Ok(Value::Int(v)),
                None => perr(
                    "OverflowError",
                    "integer overflow (pyrs integers are 64-bit)",
                ),
            },
            Value::Float(x) => Ok(Value::Float(x.abs())),
            Value::Bool(b) => Ok(Value::Int(*b as i64)),
            v @ Value::Instance(_) => {
                if let Some(r) = self.try_dunder(v, "__abs__", Vec::new())? {
                    Ok(r)
                } else {
                    perr(
                        "TypeError",
                        format!("bad operand type for abs(): '{}'", type_name(v)),
                    )
                }
            }
            other => perr(
                "TypeError",
                format!("bad operand type for abs(): '{}'", type_name(other)),
            ),
        }
    }

    fn bi_minmax(
        &mut self,
        is_max: bool,
        args: Vec<Value>,
        mut kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        let fname = if is_max { "max" } else { "min" };
        let mut key_fn = take_kw(&mut kwargs, "key");
        if let Some(Value::None) = key_fn {
            key_fn = None;
        }
        let default = take_kw(&mut kwargs, "default");
        if let Some((k, _)) = kwargs.first() {
            return perr(
                "TypeError",
                format!("{fname}() got an unexpected keyword argument '{k}'"),
            );
        }
        if args.is_empty() {
            return perr(
                "TypeError",
                format!("{fname} expected at least 1 argument, got 0"),
            );
        }
        let values: Vec<Value> = if args.len() == 1 {
            self.into_values(&args[0])?
        } else {
            if default.is_some() {
                return perr(
                    "TypeError",
                    format!(
                        "Cannot specify a default for {fname}() with multiple positional arguments"
                    ),
                );
            }
            args
        };
        if values.is_empty() {
            return match default {
                Some(d) => Ok(d),
                None => perr("ValueError", format!("{fname}() arg is an empty sequence")),
            };
        }
        let mut best_idx = 0usize;
        let mut best_key = match &key_fn {
            Some(f) => self.call_value(f, vec![values[0].clone()], Vec::new())?,
            None => values[0].clone(),
        };
        for (i, v) in values.iter().enumerate().skip(1) {
            let k = match &key_fn {
                Some(f) => self.call_value(f, vec![v.clone()], Vec::new())?,
                None => v.clone(),
            };
            let ord = compare_values(&k, &best_key)?;
            let better = if is_max {
                ord == Ordering::Greater
            } else {
                ord == Ordering::Less
            };
            if better {
                best_idx = i;
                best_key = k;
            }
        }
        Ok(values[best_idx].clone())
    }

    fn bi_sum(
        &mut self,
        args: Vec<Value>,
        mut kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("sum", &args, 1, 2)?;
        let start_kw = take_kw(&mut kwargs, "start");
        no_kwargs("sum", &kwargs)?;
        let mut total = match args.get(1) {
            Some(v) => v.clone(),
            None => start_kw.unwrap_or(Value::Int(0)),
        };
        // Fast path: summing plain ints avoids boxing each addition.
        if let Value::Int(s0) = total {
            let fast: Result<Option<i64>, PyError> = match &args[0] {
                Value::List(l) => sum_int_values(s0, l.borrow().iter()),
                Value::Tuple(t) => sum_int_values(s0, t.iter()),
                _ => Ok(None),
            };
            if let Some(acc) = fast? {
                return Ok(Value::Int(acc));
            }
            if let Value::Range(r) = &args[0] {
                let mut acc = s0;
                let mut cur = r.start;
                while (r.step > 0 && cur < r.stop) || (r.step < 0 && cur > r.stop) {
                    acc = match acc.checked_add(cur) {
                        Some(x) => x,
                        None => {
                            return perr(
                                "OverflowError",
                                "integer overflow (pyrs integers are 64-bit)",
                            )
                        }
                    };
                    cur += r.step;
                }
                return Ok(Value::Int(acc));
            }
        }
        let items = self.into_values(&args[0])?;
        for v in items {
            total = self.binary_op(BinOp::Add, &total, &v, false)?;
        }
        Ok(total)
    }

    fn bi_sorted(
        &mut self,
        args: Vec<Value>,
        mut kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("sorted", &args, 1, 1)?;
        let mut key_fn = take_kw(&mut kwargs, "key");
        if let Some(Value::None) = key_fn {
            key_fn = None;
        }
        let reverse = match take_kw(&mut kwargs, "reverse") {
            Some(v) => self.is_truthy(&v)?,
            None => false,
        };
        no_kwargs("sorted", &kwargs)?;
        let mut values = self.into_values(&args[0])?;
        let mut keys = Vec::with_capacity(values.len());
        for v in &values {
            let k = match &key_fn {
                Some(f) => self.call_value(f, vec![v.clone()], Vec::new())?,
                None => v.clone(),
            };
            keys.push(k);
        }
        for i in 1..values.len() {
            let mut j = i;
            while j > 0 {
                let ord = compare_values(&keys[j], &keys[j - 1])?;
                let swap = if reverse {
                    ord == Ordering::Greater
                } else {
                    ord == Ordering::Less
                };
                if !swap {
                    break;
                }
                values.swap(j, j - 1);
                keys.swap(j, j - 1);
                j -= 1;
            }
        }
        Ok(Value::List(Rc::new(RefCell::new(values))))
    }

    fn bi_reversed(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("reversed", &args, 1, 1)?;
        no_kwargs("reversed", &kwargs)?;
        if matches!(&args[0], Value::Instance(_)) {
            if let Some(r) = self.try_dunder(&args[0], "__reversed__", Vec::new())? {
                let items = self.into_values(&r)?;
                return Ok(Value::Iter(Rc::new(RefCell::new(Iterator::List(
                    Rc::new(RefCell::new(items)),
                    0,
                )))));
            }
            let cls = match &args[0] {
                Value::Instance(i) => i.borrow().class.clone(),
                _ => unreachable!(),
            };
            let name = cls.borrow().name.clone();
            let has_len = self.class_attr(&cls, "__len__").is_some();
            let has_getitem = self.class_attr(&cls, "__getitem__").is_some();
            if !(has_len && has_getitem) {
                return perr("TypeError", format!("'{name}' object is not reversible"));
            }
            let n = match self.try_dunder(&args[0], "__len__", Vec::new())? {
                Some(v) => as_int(&v).unwrap_or(0),
                None => 0,
            };
            let mut items = Vec::new();
            for idx in 0..n {
                match self.try_dunder(&args[0], "__getitem__", vec![Value::Int(idx)])? {
                    Some(v) => items.push(v),
                    None => break,
                }
            }
            items.reverse();
            return Ok(Value::Iter(Rc::new(RefCell::new(Iterator::List(
                Rc::new(RefCell::new(items)),
                0,
            )))));
        }
        let mut values = self.into_values(&args[0])?;
        values.reverse();
        Ok(Value::Iter(Rc::new(RefCell::new(Iterator::List(
            Rc::new(RefCell::new(values)),
            0,
        )))))
    }

    fn bi_enumerate(
        &mut self,
        args: Vec<Value>,
        mut kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("enumerate", &args, 1, 2)?;
        let start_kw = take_kw(&mut kwargs, "start");
        no_kwargs("enumerate", &kwargs)?;
        let start_val = match args.get(1) {
            Some(v) => v.clone(),
            None => start_kw.unwrap_or(Value::Int(0)),
        };
        let start = arg_int(&start_val, "enumerate() start")?;
        let inner = self.iter_obj(&args[0])?;
        Ok(Value::Iter(Rc::new(RefCell::new(Iterator::Enumerate(
            inner, start,
        )))))
    }

    fn bi_zip(&mut self, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> Result<Value, PyError> {
        no_kwargs("zip", &kwargs)?;
        let mut iters = Vec::with_capacity(args.len());
        for a in &args {
            iters.push(self.iter_obj(a)?);
        }
        Ok(Value::Iter(Rc::new(RefCell::new(Iterator::Zip(iters)))))
    }

    // shortcut: map/filter return eager lists instead of lazy iterators, so
    // next(map(...)) / iter(map(...)) do not work; upgrade by adding lazy
    // Iterator variants that can call back into the VM.
    fn bi_map(&mut self, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> Result<Value, PyError> {
        check_args("map", &args, 2, usize::MAX)?;
        no_kwargs("map", &kwargs)?;
        let func = args[0].clone();
        let mut iters = Vec::new();
        for a in &args[1..] {
            iters.push(self.iter_obj(a)?);
        }
        let mut out = Vec::new();
        'outer: loop {
            let mut call_args = Vec::with_capacity(iters.len());
            for it in &iters {
                let next = it.borrow_mut().next_value();
                match next {
                    Some(v) => call_args.push(v),
                    None => break 'outer,
                }
            }
            out.push(self.call_value(&func, call_args, Vec::new())?);
        }
        Ok(Value::List(Rc::new(RefCell::new(out))))
    }

    fn bi_filter(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("filter", &args, 2, 2)?;
        no_kwargs("filter", &kwargs)?;
        let func = args[0].clone();
        let items = self.into_values(&args[1])?;
        let mut out = Vec::new();
        for v in items {
            let keep = if matches!(func, Value::None) {
                self.is_truthy(&v)?
            } else {
                let r = self.call_value(&func, vec![v.clone()], Vec::new())?;
                self.is_truthy(&r)?
            };
            if keep {
                out.push(v);
            }
        }
        Ok(Value::List(Rc::new(RefCell::new(out))))
    }

    fn bi_any_all(
        &mut self,
        is_any: bool,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args(if is_any { "any" } else { "all" }, &args, 1, 1)?;
        no_kwargs(if is_any { "any" } else { "all" }, &kwargs)?;
        let items = self.into_values(&args[0])?;
        for v in items {
            let t = self.is_truthy(&v)?;
            if is_any && t {
                return Ok(Value::Bool(true));
            }
            if !is_any && !t {
                return Ok(Value::Bool(false));
            }
        }
        Ok(Value::Bool(!is_any))
    }
}
impl Vm {
    fn bi_isinstance(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("isinstance", &args, 2, 2)?;
        no_kwargs("isinstance", &kwargs)?;
        let r = self.isinstance_of(&args[0], &args[1])?;
        Ok(Value::Bool(r))
    }

    fn isinstance_of(&mut self, obj: &Value, cls: &Value) -> Result<bool, PyError> {
        match cls {
            Value::Tuple(t) => {
                for c in t.iter() {
                    if self.isinstance_of(obj, c)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Value::Extype(t) => Ok(self.matches_extype(obj, t)),
            Value::Class(c) => Ok(match obj {
                Value::Instance(i) => {
                    let ic = i.borrow().class.clone();
                    class_derives_from(&ic, c)
                }
                _ => false,
            }),
            other => perr(
                "TypeError",
                format!(
                    "isinstance() arg 2 must be a type, a tuple of types, or a union, not '{}'",
                    type_name(other)
                ),
            ),
        }
    }

    fn matches_extype(&self, obj: &Value, t: &str) -> bool {
        match t {
            "object" => true,
            "int" => matches!(obj, Value::Int(_) | Value::Bool(_)),
            "bool" => matches!(obj, Value::Bool(_)),
            "float" => matches!(obj, Value::Float(_)),
            "str" => matches!(obj, Value::Str(_)),
            "list" => matches!(obj, Value::List(_)),
            "tuple" => matches!(obj, Value::Tuple(_)),
            "dict" => matches!(obj, Value::Dict(_)),
            "set" => matches!(obj, Value::Set(_)),
            "range" => matches!(obj, Value::Range(..)),
            "slice" => matches!(obj, Value::Slice(_)),
            "type" => matches!(obj, Value::Class(_) | Value::Extype(_)),
            "function" => matches!(
                obj,
                Value::Function(_) | Value::Builtin(_) | Value::BoundMethod(_)
            ),
            name if is_exception_type(name) => match obj {
                Value::Exception(e) => {
                    if is_exception_subclass(&e.kind, name) {
                        true
                    } else if let Some(c) = self.known_classes.get(&e.kind) {
                        class_matches_any_name(c, name)
                    } else {
                        false
                    }
                }
                Value::Instance(i) => {
                    let c = i.borrow().class.clone();
                    class_matches_any_name(&c, name)
                }
                _ => false,
            },
            _ => false,
        }
    }

    fn bi_issubclass(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("issubclass", &args, 2, 2)?;
        no_kwargs("issubclass", &kwargs)?;
        let r = self.issubclass_of(&args[0], &args[1])?;
        Ok(Value::Bool(r))
    }

    fn issubclass_of(&self, cls: &Value, info: &Value) -> Result<bool, PyError> {
        match info {
            Value::Tuple(t) => {
                for c in t.iter() {
                    if self.issubclass_of(cls, c)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Value::Extype(t) => match cls {
                Value::Extype(c) => {
                    if *c == *t {
                        return Ok(true);
                    }
                    if *t == "object" {
                        return Ok(true);
                    }
                    if *c == "bool" && *t == "int" {
                        return Ok(true);
                    }
                    Ok(is_exception_type(c) && is_exception_subclass(c, t))
                }
                Value::Class(c) => {
                    if *t == "object" {
                        return Ok(true);
                    }
                    Ok(class_matches_any_name(c, t))
                }
                _ => perr("TypeError", "issubclass() arg 1 must be a class"),
            },
            Value::Class(c) => match cls {
                Value::Class(d) => Ok(class_derives_from(d, c)),
                Value::Extype(_) => Ok(false),
                _ => perr("TypeError", "issubclass() arg 1 must be a class"),
            },
            other => perr(
                "TypeError",
                format!(
                    "issubclass() arg 2 must be a class, a tuple of classes, or a union, not '{}'",
                    type_name(other)
                ),
            ),
        }
    }

    fn bi_repr(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("repr", &args, 1, 1)?;
        no_kwargs("repr", &kwargs)?;
        let s = self.to_repr_value(&args[0])?;
        Ok(Value::Str(Rc::new(s)))
    }

    fn bi_chr(&mut self, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> Result<Value, PyError> {
        check_args("chr", &args, 1, 1)?;
        no_kwargs("chr", &kwargs)?;
        let n = arg_int(&args[0], "chr() arg")?;
        if !(0..=0x10FFFF).contains(&n) {
            return perr("ValueError", "chr() arg not in range(0x110000)");
        }
        match char::from_u32(n as u32) {
            Some(c) => Ok(Value::Str(Rc::new(c.to_string()))),
            None => perr("ValueError", "chr() arg not in range(0x110000)"),
        }
    }

    fn bi_ord(&mut self, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> Result<Value, PyError> {
        check_args("ord", &args, 1, 1)?;
        no_kwargs("ord", &kwargs)?;
        let s = as_str_arg(&args[0], "ord() argument")?;
        let mut it = s.chars();
        match (it.next(), it.next()) {
            (Some(c), None) => Ok(Value::Int(c as i64)),
            _ => perr(
                "TypeError",
                format!(
                    "ord() expected a character, but string of length {} found",
                    s.chars().count()
                ),
            ),
        }
    }

    fn bi_radix(
        &mut self,
        fname: &str,
        base: u32,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args(fname, &args, 1, 1)?;
        no_kwargs(fname, &kwargs)?;
        let n = as_int(&args[0]).ok_or_else(|| {
            PyError::new(
                "TypeError",
                format!("'{fname}' object cannot be interpreted as an integer"),
            )
        })?;
        let prefix = match base {
            16 => "0x",
            2 => "0b",
            _ => "0o",
        };
        let u = n.unsigned_abs();
        let digits = match base {
            16 => format!("{u:x}"),
            2 => format!("{u:b}"),
            _ => format!("{u:o}"),
        };
        let sign = if n < 0 { "-" } else { "" };
        Ok(Value::Str(Rc::new(format!("{sign}{prefix}{digits}"))))
    }

    fn bi_round(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("round", &args, 1, 2)?;
        no_kwargs("round", &kwargs)?;
        let v = &args[0];
        let x = match v {
            Value::Int(i) => *i as f64,
            Value::Bool(b) => *b as i64 as f64,
            Value::Float(x) => *x,
            v @ Value::Instance(_) => {
                if let Some(r) = self.try_dunder(v, "__round__", Vec::new())? {
                    return Ok(r);
                }
                return perr(
                    "TypeError",
                    format!("type {} doesn't define __round__ method", type_name(v)),
                );
            }
            other => {
                return perr(
                    "TypeError",
                    format!("type {} doesn't define __round__ method", type_name(other)),
                )
            }
        };
        let nd = match args.get(1) {
            None | Some(Value::None) => None,
            Some(v) => Some(arg_int(v, "round() ndigits")?),
        };
        match nd {
            None => {
                if matches!(v, Value::Int(_) | Value::Bool(_)) {
                    return Ok(Value::Int(as_int(v).unwrap_or(0)));
                }
                let r = x.round_ties_even();
                if !r.is_finite() {
                    return perr("OverflowError", "cannot convert float to integer");
                }
                Ok(Value::Int(r as i64))
            }
            Some(n) => {
                let r = if n >= 0 {
                    // Decimal formatting rounds the exact binary value
                    // half-to-even, matching CPython's round(x, n).
                    let s = format!("{:.*}", n as usize, x);
                    s.parse::<f64>().unwrap_or(x)
                } else {
                    let factor = 10f64.powi((-n).clamp(0, 308) as i32);
                    (x / factor).round_ties_even() * factor
                };
                if matches!(v, Value::Int(_) | Value::Bool(_)) {
                    Ok(Value::Int(r as i64))
                } else {
                    Ok(Value::Float(r))
                }
            }
        }
    }

    fn bi_pow(&mut self, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> Result<Value, PyError> {
        check_args("pow", &args, 2, 3)?;
        no_kwargs("pow", &kwargs)?;
        if let Some(m) = args.get(2) {
            if !matches!(m, Value::None) {
                let a = arg_int(&args[0], "pow() 1st argument")?;
                let e = arg_int(&args[1], "pow() 2nd argument")?;
                let m = arg_int(m, "pow() 3rd argument")?;
                if m == 0 {
                    return perr("ValueError", "pow() 3rd argument cannot be 0");
                }
                if e < 0 {
                    return perr(
                        "ValueError",
                        "negative exponent with modulus is not supported by pyrs",
                    );
                }
                return Ok(Value::Int(mod_pow(a, e, m)));
            }
        }
        self.binary_op(BinOp::Pow, &args[0], &args[1], false)
    }

    fn bi_divmod(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("divmod", &args, 2, 2)?;
        no_kwargs("divmod", &kwargs)?;
        let q = self.binary_op(BinOp::FloorDiv, &args[0], &args[1], false)?;
        let r = self.binary_op(BinOp::Mod, &args[0], &args[1], false)?;
        Ok(Value::Tuple(Rc::new(vec![q, r])))
    }

    fn bi_id(&mut self, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> Result<Value, PyError> {
        check_args("id", &args, 1, 1)?;
        no_kwargs("id", &kwargs)?;
        let p: usize = match &args[0] {
            Value::Str(x) => Rc::as_ptr(x) as usize,
            Value::List(x) => Rc::as_ptr(x) as usize,
            Value::Tuple(x) => Rc::as_ptr(x) as usize,
            Value::Dict(x) => Rc::as_ptr(x) as usize,
            Value::Set(x) => Rc::as_ptr(x) as usize,
            Value::Function(x) => Rc::as_ptr(x) as usize,
            Value::Class(x) => Rc::as_ptr(x) as usize,
            Value::Instance(x) => Rc::as_ptr(x) as usize,
            Value::Exception(x) => Rc::as_ptr(x) as usize,
            Value::Iter(x) => Rc::as_ptr(x) as usize,
            Value::BoundMethod(x) => Rc::as_ptr(x) as usize,
            Value::Slice(x) => Rc::as_ptr(x) as usize,
            Value::Builtin(n) => (*n).as_ptr() as usize,
            Value::Extype(n) => (*n).as_ptr() as usize,
            Value::None => 0,
            Value::Bool(b) => *b as usize,
            Value::Int(i) => *i as usize,
            Value::Float(f) => f.to_bits() as usize,
            Value::Range(r) => r.start as usize,
        };
        Ok(Value::Int(p as i64))
    }

    fn bi_hash(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("hash", &args, 1, 1)?;
        no_kwargs("hash", &kwargs)?;
        ensure_hashable(&args[0])?;
        if let Value::Instance(_) = &args[0] {
            if let Some(r) = self.try_dunder(&args[0], "__hash__", Vec::new())? {
                return Ok(r);
            }
        }
        let h: i64 = match &args[0] {
            Value::None => 0,
            Value::Bool(b) => *b as i64,
            Value::Int(i) => {
                if *i == -1 {
                    -2
                } else {
                    *i
                }
            }
            Value::Float(f) => {
                if f.is_finite() && f.fract() == 0.0 {
                    let i = *f as i64;
                    if i == -1 {
                        -2
                    } else {
                        i
                    }
                } else {
                    f.to_bits() as i64
                }
            }
            Value::Str(s) => {
                let mut h: i64 = -3750763034362895579;
                for b in s.as_bytes() {
                    h ^= *b as i64;
                    h = h.wrapping_mul(1099511628211);
                }
                h
            }
            Value::Tuple(t) => {
                let mut h: i64 = 0x345678;
                for v in t.iter() {
                    let part: i64 = match v {
                        Value::Int(i) => *i,
                        Value::Str(s) => s.len() as i64,
                        _ => 1,
                    };
                    h = h.wrapping_mul(1000003) ^ part;
                }
                h
            }
            other => match other {
                Value::Class(c) => Rc::as_ptr(c) as usize as i64,
                Value::Instance(i) => Rc::as_ptr(i) as usize as i64,
                _ => 0,
            },
        };
        Ok(Value::Int(h))
    }

    fn bi_callable(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("callable", &args, 1, 1)?;
        no_kwargs("callable", &kwargs)?;
        let c = match &args[0] {
            Value::Function(_)
            | Value::Builtin(_)
            | Value::BoundMethod(_)
            | Value::Class(_)
            | Value::Extype(_) => true,
            Value::Instance(i) => {
                let cls = i.borrow().class.clone();
                self.class_attr(&cls, "__call__").is_some()
            }
            _ => false,
        };
        Ok(Value::Bool(c))
    }

    fn bi_iter(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("iter", &args, 1, 1)?;
        no_kwargs("iter", &kwargs)?;
        let rc = self.iter_obj(&args[0])?;
        Ok(Value::Iter(rc))
    }

    fn bi_next(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("next", &args, 1, 2)?;
        no_kwargs("next", &kwargs)?;
        let default = args.get(1).cloned();
        match &args[0] {
            Value::Iter(rc) => {
                let n = rc.borrow_mut().next_value();
                match n {
                    Some(v) => Ok(v),
                    None => match default {
                        Some(d) => Ok(d),
                        None => perr("StopIteration", ""),
                    },
                }
            }
            v @ Value::Instance(_) => match self.try_dunder(v, "__next__", Vec::new()) {
                Ok(Some(r)) => Ok(r),
                Ok(None) => perr("TypeError", "object is not an iterator"),
                Err(e) if e.kind == "StopIteration" => match default {
                    Some(d) => Ok(d),
                    None => Err(e),
                },
                Err(e) => Err(e),
            },
            other => perr(
                "TypeError",
                format!("'{}' object is not an iterator", type_name(other)),
            ),
        }
    }

    fn bi_getattr(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("getattr", &args, 2, 3)?;
        no_kwargs("getattr", &kwargs)?;
        let name = as_str_arg(&args[1], "attribute name")?.to_string();
        match self.get_attr(&args[0], &name) {
            Ok(v) => Ok(v),
            Err(e) => {
                if e.kind == "AttributeError" {
                    if let Some(d) = args.get(2) {
                        return Ok(d.clone());
                    }
                }
                Err(e)
            }
        }
    }

    fn bi_setattr(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("setattr", &args, 3, 3)?;
        no_kwargs("setattr", &kwargs)?;
        let name = as_str_arg(&args[1], "attribute name")?.to_string();
        self.set_attr(&args[0], &name, args[2].clone())?;
        Ok(Value::None)
    }

    fn bi_hasattr(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("hasattr", &args, 2, 2)?;
        no_kwargs("hasattr", &kwargs)?;
        let name = as_str_arg(&args[1], "attribute name")?.to_string();
        Ok(Value::Bool(self.get_attr(&args[0], &name).is_ok()))
    }

    fn bi_delattr(
        &mut self,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        check_args("delattr", &args, 2, 2)?;
        no_kwargs("delattr", &kwargs)?;
        let name = as_str_arg(&args[1], "attribute name")?.to_string();
        self.del_attr(&args[0], &name)?;
        Ok(Value::None)
    }
}

fn class_matches_any_name(class: &Rc<RefCell<ClassData>>, target: &str) -> bool {
    let name = class.borrow().name.clone();
    if name == target {
        return true;
    }
    if is_exception_type(&name) && is_exception_subclass(&name, target) {
        return true;
    }
    let bases = class.borrow().bases.clone();
    for b in bases {
        if class_matches_any_name(&b, target) {
            return true;
        }
    }
    false
}

fn mod_pow(a: i64, mut e: i64, m: i64) -> i64 {
    let m_abs = m.abs();
    if m_abs == 1 {
        return 0;
    }
    let modulus = m_abs as i128;
    let mut base = a.rem_euclid(m_abs) as i128;
    let mut result: i128 = 1 % modulus;
    while e > 0 {
        if e & 1 == 1 {
            result = result * base % modulus;
        }
        base = base * base % modulus;
        e >>= 1;
    }
    let r = result as i64;
    if m < 0 && r != 0 {
        r + m
    } else {
        r
    }
}
impl Vm {
    pub(crate) fn call_bound_method(
        &mut self,
        name: &str,
        this: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        let (ty, method) = match name.split_once('.') {
            Some(p) => p,
            None => {
                return perr(
                    "RuntimeError",
                    format!("internal: bad method name '{name}'"),
                )
            }
        };
        match ty {
            "str" => self.str_method(method, this, args, kwargs),
            "list" => self.list_method(method, this, args, kwargs),
            "dict" => self.dict_method(method, this, args, kwargs),
            "tuple" => self.tuple_method(method, this, args, kwargs),
            "set" => self.set_method(method, this, args, kwargs),
            "int" => self.int_method(method, this, args, kwargs),
            "float" => self.float_method(method, this, args, kwargs),
            _ => perr(
                "AttributeError",
                format!("'{}' object has no attribute '{}'", ty, method),
            ),
        }
    }

    fn str_method(
        &mut self,
        method: &str,
        this: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        let s = match this {
            Value::Str(s) => s.clone(),
            other => {
                return perr(
                    "TypeError",
                    format!(
                        "descriptor 'str.{}' doesn't apply to '{}' object",
                        method,
                        type_name(other)
                    ),
                )
            }
        };
        no_kwargs(method, &kwargs)?;
        let text: &str = s.as_str();
        let owned = |x: String| -> Result<Value, PyError> { Ok(Value::Str(Rc::new(x))) };
        match method {
            "upper" => {
                check_args(method, &args, 0, 0)?;
                owned(text.to_uppercase())
            }
            "lower" => {
                check_args(method, &args, 0, 0)?;
                owned(text.to_lowercase())
            }
            "swapcase" => {
                check_args(method, &args, 0, 0)?;
                let mut out = String::new();
                for c in text.chars() {
                    if c.is_uppercase() {
                        out.extend(c.to_lowercase());
                    } else {
                        out.extend(c.to_uppercase());
                    }
                }
                owned(out)
            }
            "strip" | "lstrip" | "rstrip" => {
                check_args(method, &args, 0, 1)?;
                let chars: Option<Vec<char>> = match args.first() {
                    None | Some(Value::None) => None,
                    Some(Value::Str(c)) => Some(c.chars().collect()),
                    Some(other) => {
                        return perr(
                            "TypeError",
                            format!("{method} arg must be None or str, not {}", type_name(other)),
                        )
                    }
                };
                let out = match (method, &chars) {
                    ("strip", Some(cs)) => text.trim_matches(|c| cs.contains(&c)),
                    ("lstrip", Some(cs)) => text.trim_start_matches(|c| cs.contains(&c)),
                    ("rstrip", Some(cs)) => text.trim_end_matches(|c| cs.contains(&c)),
                    ("strip", None) => text.trim_matches(char::is_whitespace),
                    ("lstrip", None) => text.trim_start_matches(char::is_whitespace),
                    _ => text.trim_end_matches(char::is_whitespace),
                };
                owned(out.to_string())
            }
            "split" | "rsplit" => {
                check_args(method, &args, 0, 2)?;
                let maxsplit = match args.get(1) {
                    Some(v) => arg_int(v, "maxsplit")?,
                    None => -1,
                };
                let from_right = method == "rsplit";
                let parts: Vec<String> = match args.first() {
                    None | Some(Value::None) => {
                        if maxsplit < 0 {
                            text.split_whitespace().map(|x| x.to_string()).collect()
                        } else {
                            split_ws_words(text, maxsplit as usize, from_right)
                        }
                    }
                    Some(Value::Str(sep)) => {
                        if sep.is_empty() {
                            return perr("ValueError", "empty separator");
                        }
                        if maxsplit < 0 {
                            text.split(sep.as_str()).map(|x| x.to_string()).collect()
                        } else if from_right {
                            let mut v: Vec<String> = text
                                .rsplitn(maxsplit as usize + 1, sep.as_str())
                                .map(|x| x.to_string())
                                .collect();
                            v.reverse();
                            v
                        } else {
                            text.splitn(maxsplit as usize + 1, sep.as_str())
                                .map(|x| x.to_string())
                                .collect()
                        }
                    }
                    Some(other) => {
                        return perr(
                            "TypeError",
                            format!("must be str or None, not {}", type_name(other)),
                        )
                    }
                };
                Ok(Value::List(Rc::new(RefCell::new(
                    parts.into_iter().map(|x| Value::Str(Rc::new(x))).collect(),
                ))))
            }
            "splitlines" => {
                check_args(method, &args, 0, 1)?;
                let out: Vec<Value> = text
                    .lines()
                    .map(|x| Value::Str(Rc::new(x.to_string())))
                    .collect();
                Ok(Value::List(Rc::new(RefCell::new(out))))
            }
            "join" => {
                check_args(method, &args, 1, 1)?;
                let items = self.into_values(&args[0])?;
                let mut parts = Vec::with_capacity(items.len());
                for it in items {
                    match it {
                        Value::Str(x) => parts.push((*x).clone()),
                        other => {
                            return perr(
                                "TypeError",
                                format!(
                                    "sequence item expected str instance, {} found",
                                    type_name(&other)
                                ),
                            )
                        }
                    }
                }
                owned(parts.join(text))
            }
            "replace" => {
                check_args(method, &args, 2, 3)?;
                let old = as_str_arg(&args[0], "replace() argument 1")?;
                let new = as_str_arg(&args[1], "replace() argument 2")?;
                let count = match args.get(2) {
                    Some(v) => arg_int(v, "count")?,
                    None => -1,
                };
                let out = if count < 0 {
                    text.replace(old, new)
                } else {
                    text.replacen(old, new, count as usize)
                };
                owned(out)
            }
            "startswith" | "endswith" => {
                check_args(method, &args, 1, 3)?;
                let (a, b) = str_bounds(text, args.get(1), args.get(2))?;
                let chars: Vec<char> = text.chars().collect();
                let sub: String = chars[a..b].iter().collect();
                let r = affix_match(&args[0], &sub, method == "startswith", method)?;
                Ok(Value::Bool(r))
            }
            "find" | "rfind" | "index" | "rindex" => {
                check_args(method, &args, 1, 3)?;
                let needle = as_str_arg(&args[0], "substring")?;
                let (a, b) = str_bounds(text, args.get(1), args.get(2))?;
                let chars: Vec<char> = text.chars().collect();
                let sub: String = chars[a..b].iter().collect();
                let from_right = method == "rfind" || method == "rindex";
                let pos = if from_right {
                    sub.rfind(needle)
                } else {
                    sub.find(needle)
                };
                match pos {
                    Some(byte_pos) => {
                        let idx = a + sub[..byte_pos].chars().count();
                        Ok(Value::Int(idx as i64))
                    }
                    None => {
                        if method == "index" || method == "rindex" {
                            perr("ValueError", "substring not found")
                        } else {
                            Ok(Value::Int(-1))
                        }
                    }
                }
            }
            "count" => {
                check_args(method, &args, 1, 3)?;
                let needle = as_str_arg(&args[0], "substring")?;
                let (a, b) = str_bounds(text, args.get(1), args.get(2))?;
                let chars: Vec<char> = text.chars().collect();
                let sub: String = chars[a..b].iter().collect();
                let n = if needle.is_empty() {
                    sub.chars().count() + 1
                } else {
                    sub.matches(needle).count()
                };
                Ok(Value::Int(n as i64))
            }
            "isdigit" | "isdecimal" | "isnumeric" => {
                check_args(method, &args, 0, 0)?;
                Ok(Value::Bool(
                    !text.is_empty() && text.chars().all(|c| c.is_numeric()),
                ))
            }
            "isalpha" => {
                check_args(method, &args, 0, 0)?;
                Ok(Value::Bool(
                    !text.is_empty() && text.chars().all(|c| c.is_alphabetic()),
                ))
            }
            "isalnum" => {
                check_args(method, &args, 0, 0)?;
                Ok(Value::Bool(
                    !text.is_empty() && text.chars().all(|c| c.is_alphanumeric()),
                ))
            }
            "isspace" => {
                check_args(method, &args, 0, 0)?;
                Ok(Value::Bool(
                    !text.is_empty() && text.chars().all(|c| c.is_whitespace()),
                ))
            }
            "isupper" => {
                check_args(method, &args, 0, 0)?;
                let has_cased = text.chars().any(|c| c.is_alphabetic());
                let all_upper = text.chars().all(|c| !c.is_alphabetic() || c.is_uppercase());
                Ok(Value::Bool(has_cased && all_upper))
            }
            "islower" => {
                check_args(method, &args, 0, 0)?;
                let has_cased = text.chars().any(|c| c.is_alphabetic());
                let all_lower = text.chars().all(|c| !c.is_alphabetic() || c.is_lowercase());
                Ok(Value::Bool(has_cased && all_lower))
            }
            "title" => {
                check_args(method, &args, 0, 0)?;
                let mut out = String::new();
                let mut prev_alnum = false;
                for c in text.chars() {
                    if c.is_alphanumeric() {
                        if prev_alnum {
                            out.extend(c.to_lowercase());
                        } else {
                            out.extend(c.to_uppercase());
                        }
                        prev_alnum = true;
                    } else {
                        out.push(c);
                        prev_alnum = false;
                    }
                }
                owned(out)
            }
            "capitalize" => {
                check_args(method, &args, 0, 0)?;
                let mut out = String::new();
                let mut it = text.chars();
                if let Some(c) = it.next() {
                    out.extend(c.to_uppercase());
                    for r in it {
                        out.extend(r.to_lowercase());
                    }
                }
                owned(out)
            }
            "zfill" => {
                check_args(method, &args, 1, 1)?;
                let width = arg_int(&args[0], "width")?;
                let count = text.chars().count() as i64;
                if width <= count {
                    return owned(text.to_string());
                }
                let pad = (width - count) as usize;
                let zeros = "0".repeat(pad);
                let out = if let Some(rest) = text.strip_prefix('-') {
                    format!("-{zeros}{rest}")
                } else if let Some(rest) = text.strip_prefix('+') {
                    format!("+{zeros}{rest}")
                } else {
                    format!("{zeros}{text}")
                };
                owned(out)
            }
            "ljust" | "rjust" | "center" => {
                check_args(method, &args, 1, 2)?;
                let width = arg_int(&args[0], "width")?;
                let fill = match args.get(1) {
                    Some(Value::Str(f)) => {
                        let mut it = f.chars();
                        match (it.next(), it.next()) {
                            (Some(c), None) => c,
                            _ => {
                                return perr(
                                    "TypeError",
                                    "The fill character must be exactly one character long",
                                )
                            }
                        }
                    }
                    Some(other) => {
                        return perr(
                            "TypeError",
                            format!("fill character must be str, not {}", type_name(other)),
                        )
                    }
                    None => ' ',
                };
                let count = text.chars().count() as i64;
                if width <= count {
                    return owned(text.to_string());
                }
                let pad = (width - count) as usize;
                let fill_s = fill.to_string();
                let out = match method {
                    "ljust" => format!("{text}{}", fill_s.repeat(pad)),
                    "rjust" => format!("{}{text}", fill_s.repeat(pad)),
                    _ => {
                        let left = pad / 2;
                        let right = pad - left;
                        format!("{}{text}{}", fill_s.repeat(left), fill_s.repeat(right))
                    }
                };
                owned(out)
            }
            "partition" | "rpartition" => {
                check_args(method, &args, 1, 1)?;
                let sep = as_str_arg(&args[0], "separator")?;
                if sep.is_empty() {
                    return perr("ValueError", "empty separator");
                }
                let empty = Value::Str(Rc::new(String::new()));
                let out = if method == "partition" {
                    match text.split_once(sep) {
                        Some((a, b)) => vec![
                            Value::Str(Rc::new(a.to_string())),
                            Value::Str(Rc::new(sep.to_string())),
                            Value::Str(Rc::new(b.to_string())),
                        ],
                        None => vec![Value::Str(s.clone()), empty.clone(), empty],
                    }
                } else {
                    match text.rsplit_once(sep) {
                        Some((a, b)) => vec![
                            Value::Str(Rc::new(a.to_string())),
                            Value::Str(Rc::new(sep.to_string())),
                            Value::Str(Rc::new(b.to_string())),
                        ],
                        None => vec![empty.clone(), empty, Value::Str(s.clone())],
                    }
                };
                Ok(Value::Tuple(Rc::new(out)))
            }
            "removeprefix" | "removesuffix" => {
                check_args(method, &args, 1, 1)?;
                let p = as_str_arg(&args[0], "prefix")?;
                let out = if method == "removeprefix" {
                    text.strip_prefix(p).unwrap_or(text)
                } else {
                    text.strip_suffix(p).unwrap_or(text)
                };
                owned(out.to_string())
            }
            other => perr(
                "AttributeError",
                format!("'str' object has no attribute '{other}'"),
            ),
        }
    }
}

fn affix_match(affix: &Value, sub: &str, starts: bool, method: &str) -> Result<bool, PyError> {
    match affix {
        Value::Tuple(t) => {
            for p in t.iter() {
                if affix_match(p, sub, starts, method)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Value::Str(p) => Ok(if starts {
            sub.starts_with(p.as_str())
        } else {
            sub.ends_with(p.as_str())
        }),
        other => perr(
            "TypeError",
            format!(
                "{method} arg must be str or a tuple of str, not {}",
                type_name(other)
            ),
        ),
    }
}

fn str_bounds(
    text: &str,
    start: Option<&Value>,
    end: Option<&Value>,
) -> Result<(usize, usize), PyError> {
    let len = text.chars().count() as i64;
    let mut a = match start {
        None | Some(Value::None) => 0,
        Some(v) => arg_int(v, "slice index")?,
    };
    let mut b = match end {
        None | Some(Value::None) => len,
        Some(v) => arg_int(v, "slice index")?,
    };
    if a < 0 {
        a += len;
    }
    if a < 0 {
        a = 0;
    } else if a > len {
        a = len;
    }
    if b < 0 {
        b += len;
    }
    if b < 0 {
        b = 0;
    } else if b > len {
        b = len;
    }
    if a > b {
        a = b;
    }
    Ok((a as usize, b as usize))
}
impl Vm {
    fn list_method(
        &mut self,
        method: &str,
        this: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        let list = match this {
            Value::List(l) => l.clone(),
            other => {
                return perr(
                    "TypeError",
                    format!(
                        "descriptor 'list.{}' doesn't apply to '{}' object",
                        method,
                        type_name(other)
                    ),
                )
            }
        };
        match method {
            "append" => {
                check_args(method, &args, 1, 1)?;
                no_kwargs(method, &kwargs)?;
                list.borrow_mut().push(args[0].clone());
                Ok(Value::None)
            }
            "extend" => {
                check_args(method, &args, 1, 1)?;
                no_kwargs(method, &kwargs)?;
                let items = self.into_values(&args[0])?;
                list.borrow_mut().extend(items);
                Ok(Value::None)
            }
            "insert" => {
                check_args(method, &args, 2, 2)?;
                no_kwargs(method, &kwargs)?;
                let mut i = arg_int(&args[0], "insert index")?;
                let len = list.borrow().len() as i64;
                if i < 0 {
                    i += len;
                }
                if i < 0 {
                    i = 0;
                } else if i > len {
                    i = len;
                }
                list.borrow_mut().insert(i as usize, args[1].clone());
                Ok(Value::None)
            }
            "pop" => {
                check_args(method, &args, 0, 1)?;
                no_kwargs(method, &kwargs)?;
                let len = list.borrow().len();
                if len == 0 {
                    return perr("IndexError", "pop from empty list");
                }
                let i = match args.first() {
                    Some(v) => {
                        let mut i = arg_int(v, "pop index")?;
                        if i < 0 {
                            i += len as i64;
                        }
                        if i < 0 || i >= len as i64 {
                            return perr("IndexError", "pop index out of range");
                        }
                        i as usize
                    }
                    None => len - 1,
                };
                let v = list.borrow_mut().remove(i);
                Ok(v)
            }
            "remove" => {
                check_args(method, &args, 1, 1)?;
                no_kwargs(method, &kwargs)?;
                let target = args[0].clone();
                let len = list.borrow().len();
                let mut found = None;
                for i in 0..len {
                    let item = {
                        let b = list.borrow();
                        b[i].clone()
                    };
                    if self.values_equal(&item, &target)? {
                        found = Some(i);
                        break;
                    }
                }
                match found {
                    Some(i) => {
                        list.borrow_mut().remove(i);
                        Ok(Value::None)
                    }
                    None => perr("ValueError", "list.remove(x): x not in list"),
                }
            }
            "clear" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                list.borrow_mut().clear();
                Ok(Value::None)
            }
            "copy" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                let items = list.borrow().clone();
                Ok(Value::List(Rc::new(RefCell::new(items))))
            }
            "reverse" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                list.borrow_mut().reverse();
                Ok(Value::None)
            }
            "count" => {
                check_args(method, &args, 1, 1)?;
                no_kwargs(method, &kwargs)?;
                let target = args[0].clone();
                let items = list.borrow().clone();
                let mut n = 0i64;
                for item in &items {
                    if self.values_equal(item, &target)? {
                        n += 1;
                    }
                }
                Ok(Value::Int(n))
            }
            "index" => {
                check_args(method, &args, 1, 3)?;
                no_kwargs(method, &kwargs)?;
                let target = args[0].clone();
                let items = list.borrow().clone();
                let len = items.len() as i64;
                let mut start = match args.get(1) {
                    Some(v) => arg_int(v, "start")?,
                    None => 0,
                };
                if start < 0 {
                    start += len;
                }
                let start = start.clamp(0, len) as usize;
                let mut end = match args.get(2) {
                    Some(v) => arg_int(v, "end")?,
                    None => len,
                };
                if end < 0 {
                    end += len;
                }
                let end = end.clamp(0, len) as usize;
                let mut found = None;
                for (offset, item) in items[start..end].iter().enumerate() {
                    if self.values_equal(item, &target)? {
                        found = Some(start + offset);
                        break;
                    }
                }
                match found {
                    Some(i) => Ok(Value::Int(i as i64)),
                    None => perr("ValueError", format!("{} is not in list", to_repr(&target))),
                }
            }
            "sort" => {
                check_args(method, &args, 0, 0)?;
                let mut kwargs = kwargs;
                let mut key_fn = take_kw(&mut kwargs, "key");
                if let Some(Value::None) = key_fn {
                    key_fn = None;
                }
                let reverse = match take_kw(&mut kwargs, "reverse") {
                    Some(v) => self.is_truthy(&v)?,
                    None => false,
                };
                no_kwargs(method, &kwargs)?;
                let mut values = list.borrow().clone();
                let mut keys = Vec::with_capacity(values.len());
                for v in &values {
                    let k = match &key_fn {
                        Some(f) => self.call_value(f, vec![v.clone()], Vec::new())?,
                        None => v.clone(),
                    };
                    keys.push(k);
                }
                for i in 1..values.len() {
                    let mut j = i;
                    while j > 0 {
                        let ord = compare_values(&keys[j], &keys[j - 1])?;
                        let swap = if reverse {
                            ord == Ordering::Greater
                        } else {
                            ord == Ordering::Less
                        };
                        if !swap {
                            break;
                        }
                        values.swap(j, j - 1);
                        keys.swap(j, j - 1);
                        j -= 1;
                    }
                }
                *list.borrow_mut() = values;
                Ok(Value::None)
            }
            other => perr(
                "AttributeError",
                format!("'list' object has no attribute '{other}'"),
            ),
        }
    }

    fn tuple_method(
        &mut self,
        method: &str,
        this: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        let items: Vec<Value> = match this {
            Value::Tuple(t) => (**t).clone(),
            other => {
                return perr(
                    "TypeError",
                    format!(
                        "descriptor 'tuple.{}' doesn't apply to '{}' object",
                        method,
                        type_name(other)
                    ),
                )
            }
        };
        no_kwargs(method, &kwargs)?;
        match method {
            "count" => {
                check_args(method, &args, 1, 1)?;
                let target = args[0].clone();
                let mut n = 0i64;
                for item in &items {
                    if self.values_equal(item, &target)? {
                        n += 1;
                    }
                }
                Ok(Value::Int(n))
            }
            "index" => {
                check_args(method, &args, 1, 3)?;
                let target = args[0].clone();
                let len = items.len() as i64;
                let mut start = match args.get(1) {
                    Some(v) => arg_int(v, "start")?,
                    None => 0,
                };
                if start < 0 {
                    start += len;
                }
                let start = start.clamp(0, len) as usize;
                let mut end = match args.get(2) {
                    Some(v) => arg_int(v, "end")?,
                    None => len,
                };
                if end < 0 {
                    end += len;
                }
                let end = end.clamp(0, len) as usize;
                for (offset, item) in items[start..end].iter().enumerate() {
                    if self.values_equal(item, &target)? {
                        return Ok(Value::Int((start + offset) as i64));
                    }
                }
                perr("ValueError", "tuple.index(x): x not in tuple")
            }
            other => perr(
                "AttributeError",
                format!("'tuple' object has no attribute '{other}'"),
            ),
        }
    }

    fn dict_method(
        &mut self,
        method: &str,
        this: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        let d = match this {
            Value::Dict(d) => d.clone(),
            other => {
                return perr(
                    "TypeError",
                    format!(
                        "descriptor 'dict.{}' doesn't apply to '{}' object",
                        method,
                        type_name(other)
                    ),
                )
            }
        };
        match method {
            "keys" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                let keys: Vec<Value> = d.borrow().entries.iter().map(|(k, _)| k.clone()).collect();
                Ok(Value::List(Rc::new(RefCell::new(keys))))
            }
            "values" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                let vals: Vec<Value> = d.borrow().entries.iter().map(|(_, v)| v.clone()).collect();
                Ok(Value::List(Rc::new(RefCell::new(vals))))
            }
            "items" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                let items: Vec<Value> = d
                    .borrow()
                    .entries
                    .iter()
                    .map(|(k, v)| Value::Tuple(Rc::new(vec![k.clone(), v.clone()])))
                    .collect();
                Ok(Value::List(Rc::new(RefCell::new(items))))
            }
            "get" => {
                check_args(method, &args, 1, 2)?;
                no_kwargs(method, &kwargs)?;
                ensure_hashable(&args[0])?;
                let found = d.borrow().get(&args[0]).cloned();
                match found {
                    Some(v) => Ok(v),
                    None => Ok(args.get(1).cloned().unwrap_or(Value::None)),
                }
            }
            "pop" => {
                check_args(method, &args, 1, 2)?;
                no_kwargs(method, &kwargs)?;
                // CPython short-circuits an empty dict before hashing the key.
                if d.borrow().is_empty() {
                    return match args.get(1) {
                        Some(def) => Ok(def.clone()),
                        None => perr("KeyError", to_repr(&args[0])),
                    };
                }
                ensure_hashable(&args[0])?;
                let removed = d.borrow_mut().remove(&args[0]);
                match removed {
                    Some(v) => Ok(v),
                    None => match args.get(1) {
                        Some(def) => Ok(def.clone()),
                        None => perr("KeyError", to_repr(&args[0])),
                    },
                }
            }
            "popitem" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                let item = d.borrow_mut().entries.pop();
                match item {
                    Some((k, v)) => Ok(Value::Tuple(Rc::new(vec![k, v]))),
                    None => perr("KeyError", "popitem(): dictionary is empty"),
                }
            }
            "clear" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                d.borrow_mut().entries.clear();
                Ok(Value::None)
            }
            "copy" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                let copy = d.borrow().clone();
                Ok(Value::Dict(Rc::new(RefCell::new(copy))))
            }
            "setdefault" => {
                check_args(method, &args, 1, 2)?;
                no_kwargs(method, &kwargs)?;
                ensure_hashable(&args[0])?;
                let found = d.borrow().get(&args[0]).cloned();
                if let Some(v) = found {
                    return Ok(v);
                }
                let def = args.get(1).cloned().unwrap_or(Value::None);
                d.borrow_mut().set(args[0].clone(), def.clone());
                Ok(def)
            }
            "update" => {
                check_args(method, &args, 0, 1)?;
                if let Some(arg) = args.first() {
                    match arg {
                        Value::Dict(src) => {
                            let entries = src.borrow().entries.clone();
                            let mut dd = d.borrow_mut();
                            for (k, v) in entries {
                                dd.set(k, v);
                            }
                        }
                        other => {
                            let items = self.into_values(other)?;
                            for item in items {
                                let pair = self.into_values(&item)?;
                                if pair.len() != 2 {
                                    return perr(
                                        "ValueError",
                                        format!(
                                            "dictionary update sequence element has length {}; 2 is required",
                                            pair.len()
                                        ),
                                    );
                                }
                                ensure_hashable(&pair[0])?;
                                d.borrow_mut().set(pair[0].clone(), pair[1].clone());
                            }
                        }
                    }
                }
                for (k, v) in kwargs {
                    d.borrow_mut().set(Value::Str(Rc::new(k)), v);
                }
                Ok(Value::None)
            }
            other => perr(
                "AttributeError",
                format!("'dict' object has no attribute '{other}'"),
            ),
        }
    }

    fn set_method(
        &mut self,
        method: &str,
        this: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        let set = match this {
            Value::Set(s) => s.clone(),
            other => {
                return perr(
                    "TypeError",
                    format!(
                        "descriptor 'set.{}' doesn't apply to '{}' object",
                        method,
                        type_name(other)
                    ),
                )
            }
        };
        match method {
            "add" => {
                check_args(method, &args, 1, 1)?;
                no_kwargs(method, &kwargs)?;
                ensure_hashable(&args[0])?;
                set_add(&set, args[0].clone());
                Ok(Value::None)
            }
            "remove" => {
                check_args(method, &args, 1, 1)?;
                no_kwargs(method, &kwargs)?;
                ensure_hashable(&args[0])?;
                match set_remove(&set, &args[0]) {
                    Some(_) => Ok(Value::None),
                    None => perr("KeyError", to_repr(&args[0])),
                }
            }
            "discard" => {
                check_args(method, &args, 1, 1)?;
                no_kwargs(method, &kwargs)?;
                ensure_hashable(&args[0])?;
                set_remove(&set, &args[0]);
                Ok(Value::None)
            }
            "pop" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                let mut s = set.borrow_mut();
                if s.is_empty() {
                    return perr("KeyError", "pop from an empty set");
                }
                Ok(s.remove(0))
            }
            "clear" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                set.borrow_mut().clear();
                Ok(Value::None)
            }
            "copy" => {
                check_args(method, &args, 0, 0)?;
                no_kwargs(method, &kwargs)?;
                let items = set.borrow().clone();
                Ok(Value::Set(Rc::new(RefCell::new(items))))
            }
            "update" => {
                no_kwargs(method, &kwargs)?;
                for a in &args {
                    let items = self.into_values(a)?;
                    for v in items {
                        ensure_hashable(&v)?;
                        set_add(&set, v);
                    }
                }
                Ok(Value::None)
            }
            "union" | "intersection" | "difference" | "symmetric_difference" => {
                no_kwargs(method, &kwargs)?;
                let mut result: Vec<Value> = set.borrow().clone();
                for a in &args {
                    let other = self.into_values(a)?;
                    for v in &other {
                        ensure_hashable(v)?;
                    }
                    match method {
                        "union" => {
                            for v in other {
                                if !result.iter().any(|e| val_eq(e, &v)) {
                                    result.push(v);
                                }
                            }
                        }
                        "intersection" => {
                            result.retain(|e| other.iter().any(|v| val_eq(e, v)));
                        }
                        "difference" => {
                            result.retain(|e| !other.iter().any(|v| val_eq(e, v)));
                        }
                        _ => {
                            let mut out: Vec<Value> = result
                                .iter()
                                .filter(|e| !other.iter().any(|v| val_eq(e, v)))
                                .cloned()
                                .collect();
                            for v in other {
                                if !result.iter().any(|e| val_eq(e, &v)) {
                                    out.push(v);
                                }
                            }
                            result = out;
                        }
                    }
                }
                Ok(Value::Set(Rc::new(RefCell::new(result))))
            }
            "issubset" => {
                check_args(method, &args, 1, 1)?;
                no_kwargs(method, &kwargs)?;
                let other = self.into_values(&args[0])?;
                for v in &other {
                    ensure_hashable(v)?;
                }
                let ok = set
                    .borrow()
                    .iter()
                    .all(|e| other.iter().any(|v| val_eq(e, v)));
                Ok(Value::Bool(ok))
            }
            "issuperset" => {
                check_args(method, &args, 1, 1)?;
                no_kwargs(method, &kwargs)?;
                let other = self.into_values(&args[0])?;
                for v in &other {
                    ensure_hashable(v)?;
                }
                let ok = other.iter().all(|v| set_contains(&set, v));
                Ok(Value::Bool(ok))
            }
            other => perr(
                "AttributeError",
                format!("'set' object has no attribute '{other}'"),
            ),
        }
    }

    fn int_method(
        &mut self,
        method: &str,
        this: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        no_kwargs(method, &kwargs)?;
        match method {
            "bit_length" => {
                check_args(method, &args, 0, 0)?;
                let n = match this {
                    Value::Int(i) => *i,
                    Value::Bool(b) => *b as i64,
                    _ => return perr("TypeError", "bit_length() requires an int"),
                };
                let bits = 64 - n.unsigned_abs().leading_zeros() as i64;
                Ok(Value::Int(bits))
            }
            other => perr(
                "AttributeError",
                format!("'int' object has no attribute '{other}'"),
            ),
        }
    }

    fn float_method(
        &mut self,
        method: &str,
        this: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyError> {
        no_kwargs(method, &kwargs)?;
        match method {
            "is_integer" => {
                check_args(method, &args, 0, 0)?;
                match this {
                    Value::Float(x) => Ok(Value::Bool(x.is_finite() && x.fract() == 0.0)),
                    Value::Int(_) | Value::Bool(_) => Ok(Value::Bool(true)),
                    _ => perr("TypeError", "is_integer() requires a float"),
                }
            }
            other => perr(
                "AttributeError",
                format!("'float' object has no attribute '{other}'"),
            ),
        }
    }
}

/// Whitespace `str.split(None, maxsplit)` / `str.rsplit(None, maxsplit)`
/// with CPython's remainder rules: the remainder keeps trailing whitespace
/// for split and leading whitespace for rsplit.
fn split_ws_words(text: &str, maxsplit: usize, from_right: bool) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    if !from_right {
        let mut i = 0;
        while i < n && chars[i].is_whitespace() {
            i += 1;
        }
        let mut parts: Vec<String> = Vec::new();
        while parts.len() < maxsplit {
            if i >= n {
                return parts;
            }
            let start = i;
            while i < n && !chars[i].is_whitespace() {
                i += 1;
            }
            parts.push(chars[start..i].iter().collect());
            while i < n && chars[i].is_whitespace() {
                i += 1;
            }
        }
        if i < n {
            parts.push(chars[i..].iter().collect());
        }
        parts
    } else {
        let mut boundary = n;
        while boundary > 0 && chars[boundary - 1].is_whitespace() {
            boundary -= 1;
        }
        let mut rev: Vec<String> = Vec::new();
        while rev.len() < maxsplit {
            let end = boundary;
            while boundary > 0 && chars[boundary - 1].is_whitespace() {
                boundary -= 1;
            }
            if boundary == 0 {
                break;
            }
            while boundary > 0 && !chars[boundary - 1].is_whitespace() {
                boundary -= 1;
            }
            rev.push(chars[boundary..end].iter().collect());
        }
        let mut out: Vec<String> = Vec::new();
        let mut rem_end = boundary;
        while rem_end > 0 && chars[rem_end - 1].is_whitespace() {
            rem_end -= 1;
        }
        if rem_end > 0 {
            out.push(chars[..rem_end].iter().collect());
        }
        rev.reverse();
        out.extend(rev);
        out
    }
}
