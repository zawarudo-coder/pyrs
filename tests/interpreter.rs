//! End-to-end interpreter tests: compile + run snippets and check what the
//! VM prints or which exception escapes.

use pyrs::value::Value;
use pyrs::{run, run_capture};

fn out(src: &str) -> String {
    match run_capture(src) {
        Ok((_, s)) => s,
        Err(e) => panic!("pyrs failed on:\n{src}\nerror:\n{}", e.display()),
    }
}

fn err_kind(src: &str) -> String {
    match run(src) {
        Ok(_) => panic!("expected an error for:\n{src}"),
        Err(e) => e.kind,
    }
}

#[test]
fn arithmetic_and_comparisons() {
    assert_eq!(
        out("print(7 // 2, -7 // 2, 7 % -3, -7 % -3, 2 ** 10, 7 / 2)"),
        "3 -4 -2 -1 1024 3.5\n"
    );
    assert_eq!(
        out("print(divmod(17, 5), divmod(-17, 5))"),
        "(3, 2) (-4, 3)\n"
    );
    assert_eq!(
        out("print(1 < 2 < 3, 1 < 2 > 3, 10 == 10.0, 2 ** -1)"),
        "True False True 0.5\n"
    );
    assert_eq!(
        out("print(abs(-5), min(3, 1, 2), max([4, 9, 2]), round(2.5), round(3.5))"),
        "5 1 9 2 4\n"
    );
    assert_eq!(
        out("print(hex(255), bin(5), oct(8), hex(-10), int('ff', 16))"),
        "0xff 0b101 0o10 -0xa 255\n"
    );
    assert_eq!(
        out("print(1 | 2, 5 & 3, 5 ^ 1, 1 << 4, -8 >> 1, ~5)"),
        "3 1 4 16 -4 -6\n"
    );
}

#[test]
fn strings_and_slices() {
    assert_eq!(
        out("s = '  Hello World  '\nprint(repr(s.strip()), s.upper(), s.lower())"),
        "'Hello World'   HELLO WORLD     hello world  \n"
    );
    assert_eq!(
        out("print('a,b,c'.split(','), 'a b  c'.split(), 'a,b,c'.split(',', 1))"),
        "['a', 'b', 'c'] ['a', 'b', 'c'] ['a', 'b,c']\n"
    );
    assert_eq!(
        out("print('-'.join(['a', 'b']), 'abc'.replace('b', 'X'), 'hello'.find('l'), 'hello'.rfind('l'))"),
        "a-b aXc 2 3\n"
    );
    assert_eq!(
        out("print('a=b=c'.partition('='), 'a=b=c'.rpartition('='), '42'.zfill(5))"),
        "('a', '=', 'b=c') ('a=b', '=', 'c') 00042\n"
    );
    assert_eq!(
        out("print('hello'[1], 'hello'[-1], 'hello'[1:4], 'hello'[::-1], 'hello'[::2])"),
        "e o ell olleh hlo\n"
    );
    assert_eq!(
        out("print('%s has %d items, %.2f' % ('cart', 3, 1.5))"),
        "cart has 3 items, 1.50\n"
    );
}

#[test]
fn lists_dicts_sets_comprehensions() {
    assert_eq!(
        out("xs = [3, 1, 2]\nxs.append(4); xs.extend([5, 6]); xs.insert(0, 0)\nprint(xs, xs.pop(), xs.pop(0), xs)"),
        "[3, 1, 2, 4, 5] 6 0 [3, 1, 2, 4, 5]\n"
    );
    assert_eq!(
        out("print([1, 2, 3] + [4], [0] * 3, [1, 2, 3][::-1], [1, 2, 3, 4][1:3])"),
        "[1, 2, 3, 4] [0, 0, 0] [3, 2, 1] [2, 3]\n"
    );
    assert_eq!(
        out("print([x * x for x in range(6) if x % 2 == 0])"),
        "[0, 4, 16]\n"
    );
    assert_eq!(
        out("print([x + y for x in range(2) for y in range(3)])"),
        "[0, 1, 2, 1, 2, 3]\n"
    );
    assert_eq!(
        out("a, *b, c = [1, 2, 3, 4, 5]\nprint(a, b, c)"),
        "1 [2, 3, 4] 5\n"
    );
    assert_eq!(
        out("d = {'a': 1}\nd['b'] = 2; d.update({'c': 3}, d=4)\nprint(d, d.get('a'), d.get('z', 9), sorted(d))"),
        "{'a': 1, 'b': 2, 'c': 3, 'd': 4} 1 9 ['a', 'b', 'c', 'd']\n"
    );
    assert_eq!(
        out("print(sorted({1, 2} | {2, 3}), sorted({1, 2} & {2, 3}), sorted({1, 2} - {2, 3}), sorted({1, 2} ^ {2, 3}))"),
        "[1, 2, 3] [2] [1] [1, 3]\n"
    );
    assert_eq!(
        out("print(dict(a=1, b=2), {k: v for k, v in [('a', 1)]})"),
        "{'a': 1, 'b': 2} {'a': 1}\n"
    );
    assert_eq!(
        out("a = list(range(10))\nprint(a[2:8:2], a[8:2:-1], a[5:1], a[5:5])"),
        "[2, 4, 6] [8, 7, 6, 5, 4, 3] [] []\n"
    );
    assert_eq!(
        out("b = list(range(6))\nb[1:3] = [7, 8, 9]\nprint(b)"),
        "[0, 7, 8, 9, 3, 4, 5]\n"
    );
}

#[test]
fn functions_closures_and_scoping() {
    assert_eq!(
        out("def add(a, b=10): return a + b\nprint(add(1), add(1, 2), add(b=5, a=1))"),
        "11 3 6\n"
    );
    assert_eq!(
        out("def fact(n):\n    if n <= 1: return 1\n    return n * fact(n - 1)\nprint(fact(10))"),
        "3628800\n"
    );
    assert_eq!(
        out("def make():\n    n = 0\n    def inc():\n        nonlocal n\n        n += 1\n        return n\n    return inc\nc = make()\nprint(c(), c(), c())"),
        "1 2 3\n"
    );
    assert_eq!(
        out("g = 5\ndef bump():\n    global g\n    g += 1\nbump()\nprint(g)"),
        "6\n"
    );
    assert_eq!(
        out("def outer(a):\n    def mid(b):\n        def inner(c):\n            return a + b + c\n        return inner\n    return mid(10)(100)\nprint(outer(5))"),
        "115\n"
    );
    assert_eq!(
        out("print((lambda x: x * x)(7), (lambda a, b=2: a + b)(3))"),
        "49 5\n"
    );
    assert_eq!(
        out("n = 100\nprint([n for n in range(3)], n)"),
        "[0, 1, 2] 100\n"
    );
    assert_eq!(
        out("def defaults(x, acc=[]):\n    acc.append(x)\n    return acc\nprint(defaults(1), defaults(2))"),
        "[1, 2] [1, 2]\n"
    );
}

#[test]
fn classes_inheritance_and_dunders() {
    let src = "\
class Point:
    kind = 'pt'
    def __init__(self, x, y=0):
        self.x = x
        self.y = y
    def norm(self):
        return self.x * self.x + self.y * self.y
    def __str__(self):
        return 'P(%d,%d)' % (self.x, self.y)
    def __len__(self):
        return 2
    def __getitem__(self, i):
        return [self.x, self.y][i]
p = Point(3, 4)
print(p, p.norm(), len(p), p[1], p.kind, Point.kind)
print(isinstance(p, Point), isinstance(p, object), isinstance(1, (str, int)), issubclass(Point, object))
print(type(p).__name__)
";
    assert_eq!(
        out(src),
        "P(3,4) 25 2 4 pt pt\nTrue True True True\nPoint\n"
    );
    let src2 = "\
class Base:
    def greet(self): return 'base'
class Child(Base):
    def greet(self): return 'child:' + Base.greet(self)
print(Child().greet())

class Vec:
    def __init__(self, n): self.n = n
    def __add__(self, other): return Vec(self.n + other.n)
    def __eq__(self, other): return self.n == other.n
    def __call__(self, k): return self.n * k
print((Vec(2) + Vec(3)).n, Vec(1) == Vec(1), Vec(4)(5))

class Countdown:
    def __init__(self, n): self.n = n
    def __iter__(self): return iter(list(range(self.n)))
print(list(Countdown(4)))
";
    assert_eq!(out(src2), "child:base\n5 True 20\n[0, 1, 2, 3]\n");
    assert_eq!(
        out("class Box:\n    def __init__(self, xs): self.xs = list(xs)\n    def __len__(self): return len(self.xs)\n    def __contains__(self, v): return v in self.xs\n    def __repr__(self): return 'Box(%r)' % (self.xs,)\nb = Box([1, 2])\nprint(b, len(b), 2 in b, 3 in b, bool(b))"),
        "Box([1, 2]) 2 True False True\n"
    );
}

#[test]
fn exceptions_and_finally() {
    let src = "\
def f(x):
    try:
        if x == 1: raise ValueError('one')
        if x == 2: return 1 / 0
        return 100 / x
    except ValueError as e:
        return 'value:' + str(e)
    except ZeroDivisionError:
        return 'zero'
print(f(1), f(2), f(4))

def retry():
    try:
        return 'try'
    finally:
        print('finally ran')
print(retry())

try:
    try:
        raise RuntimeError('inner')
    finally:
        print('cleanup')
except RuntimeError as e:
    print('outer', str(e))

def f3():
    try:
        return 1
    finally:
        return 2
print(f3())

class MyErr(Exception):
    pass
try:
    raise MyErr('custom')
except MyErr as e:
    print('custom', str(e))
try:
    raise MyErr
except Exception as e:
    print('base caught', str(e))
try:
    raise ValueError('v')
except TypeError:
    print('wrong')
except Exception:
    print('fell through')
";
    assert_eq!(
        out(src),
        "value:one zero 25.0\nfinally ran\ntry\ncleanup\nouter inner\n2\ncustom custom\nbase caught \nfell through\n"
    );
    assert_eq!(
        out("class E1(Exception): pass\nclass E2(E1): pass\ntry:\n    raise E2('deep')\nexcept E1:\n    print('caught')\n"),
        "caught\n"
    );
    assert_eq!(
        out("try:\n    assert 1 == 2, 'boom'\nexcept AssertionError as e:\n    print('assert', str(e))"),
        "assert boom\n"
    );
}

#[test]
fn loops_and_control_flow() {
    assert_eq!(
        out("for i in range(3):\n    if i == 1: continue\n    print('loop', i)\nelse:\n    print('for else')"),
        "loop 0\nloop 2\nfor else\n"
    );
    assert_eq!(
        out("n = 0\nwhile n < 3:\n    n += 1\n    if n == 2: break\nelse:\n    print('while else')\nprint('n', n)"),
        "n 2\n"
    );
    assert_eq!(
        out("for i in range(3):\n    for j in range(3):\n        if j == 1:\n            break\n    print('i', i)"),
        "i 0\ni 1\ni 2\n"
    );
    assert_eq!(
        out("def f():\n    for i in range(5):\n        try:\n            if i == 2:\n                break\n        finally:\n            print('fin', i)\n    return i\nprint(f())"),
        "fin 0\nfin 1\nfin 2\n2\n"
    );
}

#[test]
fn builtins() {
    assert_eq!(
        out("print(list(enumerate('ab', 1)), list(zip([1, 2], [3, 4])))"),
        "[(1, 'a'), (2, 'b')] [(1, 3), (2, 4)]\n"
    );
    assert_eq!(
        out("print(list(map(lambda x: x * 2, [1, 2, 3])), list(filter(lambda x: x > 1, [1, 2, 3])))"),
        "[2, 4, 6] [2, 3]\n"
    );
    assert_eq!(
        out(
            "print(any([0, '', 3]), all([1, 2, 0]), sum([1, 2, 3], 10), list(reversed([1, 2, 3])))"
        ),
        "True False 16 [3, 2, 1]\n"
    );
    assert_eq!(
        out("print(sorted([3, 1, 2]), sorted([3, 1, 2], reverse=True), sorted(['bb', 'a'], key=len))"),
        "[1, 2, 3] [3, 2, 1] ['a', 'bb']\n"
    );
    assert_eq!(
        out("print(chr(65), ord('A'), pow(2, 10), pow(2, 10, 1000), divmod(7, 2))"),
        "A 65 1024 24 (3, 1)\n"
    );
    assert_eq!(
        out("print(int(-3.9), float(2), str(3.0), bool([]), bool([0]), repr('x'))"),
        "-3 2.0 3.0 False True 'x'\n"
    );
    assert_eq!(
        out("print(hasattr([], 'append'), hasattr([], 'nope'), callable(len), callable(3), isinstance(True, int))"),
        "True False True False True\n"
    );
    assert_eq!(
        out("it = iter([7, 8])\nprint(next(it), next(it, 'd'), next(iter([]), 'empty'))"),
        "7 8 empty\n"
    );
    assert_eq!(
        out("print(1 in range(5), 10 in range(5), 'a' in 'cat', 'z' not in 'cat')"),
        "True False True True\n"
    );
    assert_eq!(
        out("print(min('bca'), max((3, 7, 1)), min([1, 2], key=lambda x: -x))"),
        "a 7 2\n"
    );
}

#[test]
fn error_kinds() {
    assert_eq!(err_kind("1 / 0"), "ZeroDivisionError");
    assert_eq!(err_kind("1 % 0"), "ZeroDivisionError");
    assert_eq!(err_kind("x = 1\nprint(y)"), "NameError");
    assert_eq!(err_kind("print('a' + 1)"), "TypeError");
    assert_eq!(err_kind("print([1][3])"), "IndexError");
    assert_eq!(err_kind("print({}['k'])"), "KeyError");
    assert_eq!(err_kind("print((1).nope)"), "AttributeError");
    assert_eq!(err_kind("int('abc')"), "ValueError");
    assert_eq!(
        err_kind("def f():\n    x = 1\n    del x\n    return x\nf()"),
        "UnboundLocalError"
    );
    assert_eq!(err_kind("raise KeyError('k')"), "KeyError");
    assert_eq!(
        err_kind("def f(n): return f(n + 1)\nf(0)"),
        "RecursionError"
    );
    assert_eq!(err_kind("assert False"), "AssertionError");
}

#[test]
fn run_returns_value() {
    assert!(matches!(run("x = [1, 2]"), Ok(Value::None)));
    assert!(matches!(run("None"), Ok(Value::None)));
    let (v, printed) = run_capture("print('hi')").unwrap();
    assert_eq!(printed, "hi\n");
    assert!(matches!(v, Value::None));
    assert!(run("raise ValueError('bad')").is_err());
}

#[test]
fn cli_disassembles() {
    let code = pyrs::compile("x = 1\nprint(x + 2)").unwrap();
    let dis = code.dis();
    assert!(dis.contains("STORE_NAME x"));
    assert!(dis.contains("CALL 1"));
}

#[test]
fn type_objects_compare_equal() {
    assert_eq!(
        out("print(int == int, type(1) == int, type(1) is int if False else True)"),
        "True True True\n"
    );
    assert_eq!(
        out("e = ValueError('x')\nprint(type(e).__name__, type(e) == ValueError, isinstance(e, ValueError))"),
        "ValueError True True\n"
    );
    assert_eq!(
        out("class E(Exception): pass\ne = E('m')\nprint(type(e).__name__, isinstance(e, Exception))"),
        "E True\n"
    );
}

#[test]
fn container_repr_uses_instance_dunders() {
    let src = "\
class P:
    def __repr__(self): return 'P()'
p = P()
print(p, [p, (p,)], {'k': p}, {p}, [[p]])
";
    assert_eq!(out(src), "P() [P(), (P(),)] {'k': P()} {P()} [[P()]]\n");
}

#[test]
fn self_referential_repr_is_bounded() {
    assert_eq!(
        out("a = []\na.append(a)\ns = repr(a)\nprint(s.startswith('['), s.endswith(']'), len(s) > 2)"),
        "True True True\n"
    );
    assert_eq!(
        out("d = {}\nd['k'] = d\ns = repr(d)\nprint(s.startswith('{'), s.endswith('}'))"),
        "True True\n"
    );
}

#[test]
fn custom_iterator_protocol() {
    let src = "\
class Countdown:
    def __init__(self, n): self.n = n
    def __iter__(self): return self
    def __next__(self):
        if self.n == 0: raise StopIteration
        self.n -= 1
        return self.n
print(list(Countdown(3)))
for x in Countdown(2): print('x', x)
print(sum(Countdown(4)), 2 in Countdown(3), list(enumerate(Countdown(2))))
a, b, c = Countdown(3)
print(a, b, c)
";
    assert_eq!(
        out(src),
        "[2, 1, 0]\nx 1\nx 0\n6 True [(0, 1), (1, 0)]\n2 1 0\n"
    );
    assert_eq!(err_kind("for x in 5: pass"), "TypeError");
}

#[test]
fn range_and_slice_semantics() {
    assert_eq!(
        out("print(range(0, 10, 2) == range(0, 9, 2), range(0) == range(5, 5), slice(1, 2) == slice(1, 2))"),
        "True True True\n"
    );
    assert_eq!(out("x = slice(1)\nprint(x is x)"), "True\n");
    assert_eq!(
        out("r = range(2, 8, 2)\nprint(r.start, r.stop, r.step)"),
        "2 8 2\n"
    );
}

#[test]
fn unhashable_keys_raise_type_error() {
    assert_eq!(err_kind("x = {[1]: 2}"), "TypeError");
    assert_eq!(err_kind("x = {[1]}"), "TypeError");
    assert_eq!(err_kind("print([] in {})"), "TypeError");
    assert_eq!(err_kind("print([] in {1})"), "TypeError");
    assert_eq!(err_kind("hash([])"), "TypeError");
    assert_eq!(err_kind("s = set()\ns.add([])"), "TypeError");
    assert_eq!(err_kind("d = {}\nd[[1]] = 2"), "TypeError");
    // hashable nested tuples still work
    assert_eq!(
        out("d = {(1, ('a',)): 'ok'}\nprint(d[(1, ('a',))])"),
        "ok\n"
    );
}

#[test]
fn percent_formatting_mapping_rule() {
    assert_eq!(
        out("print('abc' % [1, 2], 'abc' % {'a': 1}, '%s' % 5, '%s' % [1, 2])"),
        "abc abc 5 [1, 2]\n"
    );
    assert_eq!(err_kind("'abc' % 5"), "TypeError");
    assert_eq!(err_kind("'abc' % (1,)"), "TypeError");
    assert_eq!(out("print('%%' % ())"), "%\n");
}

#[test]
fn membership_in_iterators() {
    assert_eq!(
        out("print(2 in reversed([1, 2, 3]), 9 in reversed([1, 2, 3]), {} in reversed((1, 2, 3)))"),
        "True False False\n"
    );
    assert_eq!(
        out("print('a' in iter('abc'), 'z' in iter('abc'))"),
        "True False\n"
    );
}

#[test]
fn finally_runs_for_break_and_continue_in_same_try() {
    // Regression: compiling one break/continue inside try/finally must not
    // consume the try entry for the next break/continue in the same block.
    let src = "\
def f():
    out = []
    for i in range(4):
        try:
            if i == 1:
                continue
            if i == 3:
                break
            out.append(i)
        finally:
            out.append(-i)
    return out
print(f())
";
    assert_eq!(out(src), "[0, 0, -1, 2, -2, -3]\n");
}

#[test]
fn percent_flags_c_and_mapping_keys() {
    assert_eq!(
        out("print('%+d|%+d|% d|%05.1f|%-6.2f|' % (5, -5, 5, 3.5, 2.5))"),
        "+5|-5| 5|003.5|2.50  |\n"
    );
    assert_eq!(
        out("print('%c%c' % (65, 66), '%c' % 'Z', '%d' % 3.9)"),
        "AB Z 3\n"
    );
    assert_eq!(
        out("print('%(a)s-%(b)03d' % {'a': 'x', 'b': 7}, '%(x).2f' % {'x': 1.234})"),
        "x-007 1.23\n"
    );
}

#[test]
fn unhashable_dict_and_set_lookups() {
    assert_eq!(err_kind("x = {}\nx.get([])"), "TypeError");
    assert_eq!(err_kind("x = {}\nx.setdefault([])"), "TypeError");
    assert_eq!(err_kind("x = {}\nx.update([([1], 2)])"), "TypeError");
    assert_eq!(err_kind("x = {1}\nx.issubset([[1]])"), "TypeError");
    assert_eq!(err_kind("x = {1: 2}\nx.pop([], 1)"), "TypeError");
    assert_eq!(err_kind("x = {}\nx.pop([])"), "KeyError");
    assert_eq!(out("print({}.pop([], 1))"), "1\n");
}

#[test]
fn range_slicing_uses_range_arithmetic() {
    assert_eq!(
        out("print(range(10)[::3], range(10)[5:1], range(10)[::-2], range(2, 20, 3)[1:4])"),
        "range(0, 10, 3) range(5, 1) range(9, -1, -2) range(5, 14, 3)\n"
    );
    assert_eq!(
        out("print(range(10)[::3] == range(0, 10, 3), list(range(10)[::3]))"),
        "True [0, 3, 6, 9]\n"
    );
}

#[test]
fn reversed_protocol() {
    let rev = "\
class R:
    def __init__(self): self.xs = [1, 2, 3]
    def __len__(self): return len(self.xs)
    def __getitem__(self, i): return self.xs[i]
print(list(reversed(R())))
";
    assert_eq!(out(rev), "[3, 2, 1]\n");
    let only_iter = "\
class Cd:
    def __iter__(self): return self
    def __next__(self): raise StopIteration
reversed(Cd())
";
    assert_eq!(err_kind(only_iter), "TypeError");
}

#[test]
fn float_repr_formatting() {
    assert_eq!(
        out("print(1e16, 1e15, 1e-5, 0.0001, 1.0, -0.0, 2.5e-7, 123456789012345.0)"),
        "1e+16 1000000000000000.0 1e-05 0.0001 1.0 -0.0 2.5e-07 123456789012345.0\n"
    );
    assert_eq!(
        out("print(float('inf'), float('-inf'), 0.1 + 0.2)"),
        "inf -inf 0.30000000000000004\n"
    );
}

#[test]
fn split_whitespace_maxsplit_matches_cpython() {
    assert_eq!(
        out("print('  a  b  '.split(None, 0), '  a  b  '.split(None, 1), '  a  b  '.rsplit(None, 1), 'a'.split(None, 5))"),
        "['a  b  '] ['a', 'b  '] ['  a', 'b'] ['a']\n"
    );
}

#[test]
fn nested_finally_return_unwinds_outer_tries() {
    let src = r#"
def g():
    try:
        try:
            return "x"
        finally:
            return "inner"
    finally:
        print("outer finally")
print(g())
"#;
    assert_eq!(out(src), "outer finally\ninner\n");
}

#[test]
fn superinstruction_fusions_preserve_semantics() {
    let src = r#"
s = 0
i = 0
while i < 5:
    s += i
    i += 1
print(s, i)

xs = [1, 2, 3]
xs[1] += 10
xs[0] = 7
print(xs)

d = {"a": 1}
d["a"] += 4
print(d["a"])

def f(a):
    a += 5
    return a
print(f(1))

def outer():
    c = 10
    def inner():
        nonlocal c
        c += 1
    inner()
    inner()
    return c
print(outer())

g = 1
def bump():
    global g
    g += 2
bump()
print(g)

print([v for v in range(6) if v != 3], 5 if 2 < 3 else 9)

class W:
    def __lt__(self, other):
        return 0
if W() < 1:
    print("truthy")
else:
    print("falsy")
"#;
    assert_eq!(
        out(src),
        "10 5\n[7, 12, 3]\n5\n6\n12\n3\n[0, 1, 2, 4, 5] 5\nfalsy\n"
    );
}

#[test]
fn method_call_resolution_matches_cpython() {
    let src = r#"
class C:
    def __init__(self, v):
        self.v = v
    def add(self, x, y=1):
        return self.v + x + y
c = C(10)
print(c.add(1), c.add(1, 2), c.add(1, y=5))
m = c.add
print(m(2), m(2, y=3))
c.f = lambda: 7
print(c.f())
try:
    c.nope(print("bad"))
except AttributeError as e:
    print("err", e)
s = [1]
s.append(2)
print(s, "a,b".split(","))
"#;
    assert_eq!(
        out(src),
        "12 13 16\n13 15\n7\nerr 'C' object has no attribute 'nope'\n[1, 2] ['a', 'b']\n"
    );
}

#[test]
fn value_stays_compact() {
    assert!(std::mem::size_of::<Value>() <= 24);
}

#[test]
fn oop_attribute_and_method_semantics() {
    let src = r#"
class Counter:
    total = 0
    def __init__(self, start):
        self.n = start
    def inc(self, by=1):
        self.n += by
        return self.n
c = Counter(10)
c.extra = 5
print(c.inc(), c.inc(3), c.n, c.extra, c.total)
c.total = 7
print(c.total, Counter.total)
del c.extra
print(hasattr(c, "extra"), hasattr(c, "n"))
class Base:
    def who(self):
        return "base"
class Child(Base):
    pass
print(Child().who())
class Pair:
    def __init__(self, a, b):
        self.a = a
        self.b = b
    def __eq__(self, other):
        return self.a == other.a and self.b == other.b
    def __add__(self, other):
        return Pair(self.a + other.a, self.b + other.b)
    def __repr__(self):
        return "Pair(%r, %r)" % (self.a, self.b)
print(Pair(1, 2) == Pair(1, 2), Pair(1, 2) == Pair(2, 1), repr(Pair(1, 2) + Pair(3, 4)))
"#;
    assert_eq!(
        out(src),
        "11 14 14 5 0\n7 0\nFalse True\nbase\nTrue False Pair(4, 6)\n"
    );
}

#[test]
fn attr_inline_cache_is_safe_across_vms() {
    use pyrs::compile;
    use pyrs::vm::Vm;

    // One compiled `read_x` function and one compiled runner, executed in two
    // VMs whose classes give the shared attribute-load site different layouts.
    let defs = compile("def read_x(o):\n    return o.x\n").expect("compile defs");
    let setup_a = compile("class A:\n    pass\na = A()\na.x = 10\na.y = 20\n").expect("setup A");
    let setup_b = compile("class B:\n    pass\nb = B()\nb.y = 30\nb.x = 40\n").expect("setup B");
    let runner = compile("print(read_x(obj))").expect("compile runner");

    let mut vm_a = Vm::new();
    let out_a = vm_a.capture_output();
    vm_a.run_module(defs.clone()).expect("defs in vm_a");
    let read_x = vm_a
        .globals
        .borrow()
        .get("read_x")
        .cloned()
        .expect("read_x defined");
    vm_a.run_module(setup_a).expect("setup A");
    {
        let mut g = vm_a.globals.borrow_mut();
        let obj = g.get("a").cloned().expect("a defined");
        g.insert("obj".to_string(), obj);
        g.insert("read_x".to_string(), read_x.clone());
    }
    vm_a.run_module(runner.clone()).expect("runner in vm_a");
    let printed_a = String::from_utf8_lossy(&out_a.borrow()).into_owned();
    assert_eq!(printed_a, "10\n");

    let mut vm_b = Vm::new();
    let out_b = vm_b.capture_output();
    vm_b.run_module(setup_b).expect("setup B");
    {
        let mut g = vm_b.globals.borrow_mut();
        let obj = g.get("b").cloned().expect("b defined");
        g.insert("obj".to_string(), obj);
        g.insert("read_x".to_string(), read_x.clone());
    }
    vm_b.run_module(runner).expect("runner in vm_b");
    let printed_b = String::from_utf8_lossy(&out_b.borrow()).into_owned();
    assert_eq!(printed_b, "40\n");
}
