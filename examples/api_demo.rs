//! Embedding demo: drive pyrs from Rust through its library API.
//!
//! Run with: `cargo run --release --example api_demo`

use std::time::Instant;

use pyrs::value::to_repr;
use pyrs::vm::Vm;

const SIEVE: &str = r#"
def primes_below(n):
    sieve = [True] * (n + 1)
    sieve[0] = False
    sieve[1] = False
    i = 2
    while i * i <= n:
        if sieve[i]:
            j = i * i
            while j <= n:
                sieve[j] = False
                j += i
        i += 1
    return [k for k in range(n + 1) if sieve[k]]

ps = primes_below(20000)
total = 0
for p in ps:
    total += p
print("count", len(ps), "sum", total)
"#;

fn main() {
    // 1. compile() -> Rc<CodeObject> with a disassembler.
    let code = pyrs::compile("x = 1 + 2\nprint(x * 10)").expect("compile");
    println!("[compile] module: {} instructions", code.code.len());
    print!("{}", code.dis());

    // 2. run_capture() -> (return value, printed output).
    let (value, printed) = pyrs::run_capture("print('hello from pyrs')").expect("run");
    println!(
        "[run_capture] printed={printed:?} value={}",
        to_repr(&value)
    );

    // 3. run() -> Result<Value, PyError>; errors keep kind + traceback.
    let value = pyrs::run("def sq(n): return n * n\n[sq(i) for i in range(5)]").expect("run");
    println!("[run] module result = {}", to_repr(&value));
    let err = pyrs::run("x = 0\ndef f():\n    return 1 / x\nf()").unwrap_err();
    println!("[run] error kind={} msg={}", err.kind, err.msg);
    println!("{}", err.display());

    // 4. Drive the VM directly: run a module, then read its globals.
    let code = pyrs::compile("answer = 6 * 7\nname = 'pyrs'").expect("compile");
    let mut vm = Vm::new();
    let out = vm.capture_output();
    vm.run_module(code).expect("run");
    let answer = vm
        .globals
        .borrow()
        .get("answer")
        .cloned()
        .map(|v| to_repr(&v))
        .unwrap_or_else(|| "?".to_string());
    let printed = String::from_utf8_lossy(&out.borrow()).into_owned();
    println!("[vm] globals.answer={answer} printed={printed:?}");

    // 5. In-process benchmark: compile once, execute N times in fresh VMs.
    let code = pyrs::compile(SIEVE).expect("compile sieve");
    let runs = 5;
    let start = Instant::now();
    let mut first_output = String::new();
    for i in 0..runs {
        let mut vm = Vm::new();
        let out = vm.capture_output();
        vm.run_module(code.clone()).expect("sieve");
        if i == 0 {
            first_output = String::from_utf8_lossy(&out.borrow()).trim().to_string();
        }
    }
    let elapsed = start.elapsed();
    println!("[bench] sieve(20000): {first_output}");
    println!(
        "[bench] {runs} runs in {elapsed:?} ({:.1} ms/run)",
        elapsed.as_secs_f64() * 1000.0 / runs as f64
    );
}
