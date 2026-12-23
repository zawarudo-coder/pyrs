# pyrs

A Python-subset compiler and bytecode virtual machine written in Rust. Zero dependencies.

```
source → lexer → parser → AST → compiler → bytecode → stack-machine VM
```

## Build & run

```bash
cargo build --release

./target/release/pyrs -c 'print("hello", 1 + 2 * 3)'
./target/release/pyrs script.py
echo 'print(sum(range(101)))' | ./target/release/pyrs
./target/release/pyrs -d script.py    # disassemble instead of running
```

Errors print a Python-style traceback to stderr and exit with status 1;
syntax errors exit with `SyntaxError: line N: ...`.

## Library

```rust
let code = pyrs::compile("print(1 + 2)")?;      // -> Rc<CodeObject>
let value = pyrs::run("1 + 2")?;                 // fresh interpreter, returns last value (None for modules)
let (value, printed) = pyrs::run_capture("print('hi')")?;
```

`vm::Vm` is the full interpreter: `Vm::new()`, `capture_output()`, `run_module(code)`.

## Module map

| File | Role |
|---|---|
| `src/lexer.rs` | Tokenizer: indentation (`Indent`/`Dedent`), numbers, strings/escapes, operators |
| `src/ast.rs` | Expression and statement nodes |
| `src/parser.rs` | Recursive-descent parser over CPython's grammar shape |
| `src/compiler.rs` | Scope analysis (`locals`/`globals`/`nonlocals`) + bytecode emitter |
| `src/bytecode.rs` | `Instr` instruction set, `Constant`, `CodeObject` (+ disassembler) |
| `src/value.rs` | Runtime values, `PyError`, comparison/repr/iteration helpers |
| `src/vm.rs` | Frames, name resolution, calls, classes & dunders, exceptions, operators |
| `src/builtins.rs` | Builtin functions, type constructors, exception hierarchy, methods |

## Supported language

- Literals: int, float, str (no f-strings), bool, `None`; list/tuple/dict/set displays;
  list/set/dict comprehensions; `lambda`; ternary; chained comparisons; `and`/`or`/`not`.
- Operators: `+ - * / // % **`, bitwise `| ^ & << >> ~`, comparisons, `in`/`not in`,
  `is`/`is not`, augmented assignments, slicing (including steps and negative steps),
  starred unpacking (`a, *b, c = ...`).
- Statements: assignment (chained, tuple unpacking, subscript/attribute targets), `del`,
  `if`/`elif`/`else`, `while`/`else`, `for`/`else`, `break`, `continue`, `pass`,
  `def` (defaults, keyword args, closures, recursion, `global`/`nonlocal`), `class`
  (single/multiple bases, methods, class attributes), `return`, `raise` (bare and typed),
  `assert`, `try`/`except`/`else`/`finally`, `except (A, B) as e`.
- Runtime: classes with MRO attribute lookup, `__init__`, `__str__`, `__repr__`, `__len__`,
  `__getitem__`/`__setitem__`, `__iter__`/`__next__` (custom iterator protocol),
  `__reversed__`, `__contains__`, `__bool__`, `__call__`, `__hash__`, operator dunders
  (`__add__`, `__eq__`, `__lt__`, …), unhashable dict keys / set elements raising
  `TypeError`, cycle-safe container repr, exceptions with inheritance and tracebacks.
- `%` string formatting: flags (`-`, `+`, ` `, `0`), width, precision, `%s %r %d %i %f
  %e %x %X %o %c %%`, and mapping keys (`%(name)s` with a dict).
- Builtins: `print`, `len`, `abs`, `min`, `max`, `sum`, `sorted`, `reversed`, `enumerate`,
  `zip`, `map`, `filter`, `any`, `all`, `isinstance`, `issubclass`, `repr`, `chr`, `ord`,
  `hex`, `bin`, `oct`, `round`, `pow`, `divmod`, `id`, `hash`, `callable`, `iter`, `next`,
  `getattr`, `setattr`, `hasattr`, `delattr`; type constructors `int`, `float`, `bool`,
  `str`, `list`, `tuple`, `dict`, `set`, `range`, `slice`, `type`, `object`;
  exception types (`BaseException`, `Exception`, `ValueError`, `TypeError`, `KeyError`,
  `IndexError`, `LookupError`, `ArithmeticError`, `ZeroDivisionError`, `NameError`,
  `UnboundLocalError`, `AttributeError`, `RuntimeError`, `RecursionError`,
  `StopIteration`, `AssertionError`, `OSError` + friends, and more).
- Methods: full practical set on `str` (`split`, `join`, `strip`, `replace`, `find`,
  `startswith`, `partition`, case/character predicates, padding…), `list` (`append`,
  `extend`, `insert`, `pop`, `remove`, `sort`, `index`, `count`, `copy`…), `dict`
  (`keys`, `values`, `items`, `get`, `pop`, `popitem`, `update`, `setdefault`…),
  `set` (set algebra, `update`, `issubset`…), `tuple`, `int.bit_length`,
  `float.is_integer`.

## Known limits

- Parser rejects `import`, `with`, f-strings, `*args`/`**kwargs`, generators, `async`,
  decorators, walrus `:=`, `yield` — with a `SyntaxError`.
- `dict.keys()/values()/items()` return lists (not views); `map`/`filter` are eager lists;
  set iteration is insertion order.
- Integers are 64-bit; overflow raises `OverflowError`. No complex numbers.
- Call recursion is capped at 64 frames (raises `RecursionError`) to stay inside the
  native stack.
- `super()`, `staticmethod`, `classmethod`, `property` and `str.format` are not
  implemented; call base methods through the class (`Base.method(self)`).
- `%` formatting takes dict/list/range mapping operands like CPython; default object repr
  is `<ClassName object>` (no module name or address), and `hash(None)` / per-process
  hash randomization are not reproduced.
- Exception tracebacks record function names and line numbers, not source lines.

## Tests

```bash
cargo test
```

- Unit tests inside `lexer.rs` and `parser.rs`.
- `tests/interpreter.rs` — 27 end-to-end interpreter suites covering arithmetic,
  strings/slices, containers/comprehensions, closures/scoping, classes/dunders,
  iterators, exceptions/finally, loops, formatting, hashability, builtins, error kinds,
  `run_capture`, and the disassembler.
- `tests/examples.rs` + `examples/*.py` — 8 realistic programs (bank account, expression
  evaluator, fizzbuzz, game of life, linked list, sorting, word count, and a sieve/matrix/
  class workload soak test) whose golden `.out` files were produced by CPython; `cargo test`
  fails on any output drift.

## License

MIT
