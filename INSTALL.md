# Installation

`pyrs` is a single Rust crate with **zero third-party dependencies**. Building it
produces one ~1.5 MB static-style binary (`pyrs`) plus the library for embedding.

## 1. Prerequisites

- A Rust toolchain (edition 2021, `rustc` 1.65+). Install with
  [rustup](https://rustup.rs):

  ```bash
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

  or with your distro package manager (`pacman -S rustup` / `apt install rustup`).
- `git` to clone the repository.

Check the toolchain:

```bash
rustc --version
cargo --version
```

Works on Linux, macOS and Windows (standard library only; no OS-specific code).

## 2. Build from source

```bash
git clone git@github.com:zawarudo-coder/pyrs.git   # or https://github.com/zawarudo-coder/pyrs.git
cd pyrs
cargo build --release
```

The binary lands at `./target/release/pyrs`. The build pulls **no crates**
(`Cargo.lock` contains only the root package).

## 3. Install the CLI

Either let Cargo install it into `~/.cargo/bin`:

```bash
cargo install --path .
```

or copy the release binary somewhere on your `PATH`:

```bash
install -m 755 target/release/pyrs ~/.local/bin/pyrs
```

Verify:

```bash
pyrs -c 'print("hello", 1 + 2 * 3)'   # prints: hello 7
```

## 4. Use the CLI

```bash
pyrs script.py                       # run a file
pyrs -c 'print(sum(range(101)))'     # run inline code
echo 'print(2 ** 10)' | pyrs         # read from stdin
pyrs -d script.py                    # disassemble bytecode instead of running
```

Runtime and syntax errors go to stderr with a Python-style traceback and exit
status `1`; successful runs exit `0`.

## 5. Use as a Rust library

Add it to your `Cargo.toml`:

```toml
[dependencies]
pyrs = { git = "https://github.com/zawarudo-coder/pyrs" }
# or, for a local checkout: pyrs = { path = "../pyrs" }
```

```rust
use pyrs::vm::Vm;

fn main() {
    // One-shot helpers
    let code = pyrs::compile("print(1 + 2)").expect("compile");
    let (value, printed) = pyrs::run_capture("print('hi')").expect("run");
    let v = pyrs::run("6 * 7").expect("run");           // module result (None for modules)

    // Full control: drive the VM yourself
    let mut vm = Vm::new();
    let out = vm.capture_output();
    vm.run_module(code).expect("run");
    let answer = vm.globals.borrow().get("answer").cloned();
    println!("printed={:?} answer={:?} value={:?}", out.borrow(), answer, v);
}
```

A full embedding demo (disassembly, errors with tracebacks, globals access,
in-process benchmark) lives in `examples/api_demo.rs`:

```bash
cargo run --release --example api_demo
```

## 6. Run the tests

```bash
cargo test
```

Expected: **42 tests pass** — 9 lexer/parser unit tests, 32 end-to-end
interpreter suites, and 1 golden-output test that runs the 9 programs in
`examples/` and compares against CPython's output (`examples/*.out`).

You can diff any example yourself:

```bash
./target/release/pyrs examples/oop.py | diff - examples/oop.out && echo same
```

Optional lint pass:

```bash
cargo clippy --all-targets    # 0 warnings expected
cargo fmt --check
```

## 7. Benchmarks

Compare against CPython on this machine:

```bash
time ./target/release/pyrs examples/soak.py
time python3 examples/soak.py

cargo run --release --example api_demo   # in-process sieve benchmark
```

Measured on the development laptop (CPU time, min of 9 runs, pinned core):

| benchmark | pyrs | CPython 3.14 | result |
|---|---:|---:|---|
| startup (`-c pass`) | 1.4 ms | 10.0 ms | **7× faster** |
| `examples/oop.py` (classes, dunders, inheritance) | 1.5 ms | 11.1 ms | **7× faster** |
| sieve(20k) | 6.5 ms | 13.9 ms | **2.1× faster** |
| sieve(50k) | 13.9 ms | 17.8 ms | **1.3× faster** |
| tight `while` loop (200k) | 15.0 ms | 25.1 ms | **1.7× faster** |
| `examples/soak.py` (8 mixed workloads) | 18.4 ms | 20.5 ms | **1.1× faster** |
| method-call micro (30k iterations, 90k calls) | 21.1 ms | 16.5 ms | CPython faster |

`pyrs` wins on startup, numeric loops and mixed scripts (mainly because the
process starts ~7× faster and the bytecode executes fewer instructions per
loop); CPython's specializing interpreter is still faster on a pure
method-call micro-benchmark. Numbers are single-machine; rerun locally.

## 8. Troubleshooting

- **`cargo: command not found`** — install rustup (step 1) and restart the shell
  or `source ~/.cargo/env`.
- **`RecursionError: maximum recursion depth exceeded`** — calls are capped at
  64 frames to stay inside the native stack by design.
- **`SyntaxError`** for `import`, `with`, f-strings, generators, decorators,
  `*args`/`**kwargs`, `yield`, `async` — pyrs implements a Python subset; see the
  *Known limits* section of the README.
- **Debug build stack** — `[profile.dev] opt-level = 1` is set in `Cargo.toml` so
  unoptimized frames stay small enough for the 64-frame recursion limit; release
  uses `opt-level = 3`.
- **`cargo tree`** — prints only `pyrs`, confirming the zero-dependency build.

## 9. Repository layout

```
src/lexer.rs      tokenizer (indentation, numbers, strings, operators)
src/ast.rs        expression / statement nodes
src/parser.rs     recursive-descent parser over CPython's grammar shape
src/compiler.rs   scope analysis, bytecode emitter, superinstruction peephole
src/bytecode.rs   instruction set, constants, CodeObject + disassembler
src/value.rs      runtime values, PyError, comparison/repr/iteration helpers
src/vm.rs         frames, calls, classes & dunders, exceptions, operators
src/builtins.rs   builtins, type constructors, exception hierarchy, methods
src/lib.rs        library entry points (compile / run / run_capture)
src/main.rs       CLI
tests/            interpreter.rs (32 suites), examples.rs (golden outputs)
examples/         runnable .py programs + .out goldens + api_demo.rs
```

Saving a change:

```bash
cargo fmt && cargo clippy --all-targets && cargo test
git commit -m "type: short description"
```
