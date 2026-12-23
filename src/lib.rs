//! pyrs — a Python compiler and bytecode VM written in Rust.
//!
//! Pipeline: source -> lexer -> parser -> AST -> compiler -> bytecode ->
//! stack-machine VM.

pub mod ast;
pub mod builtins;
pub mod bytecode;
pub mod compiler;
pub mod lexer;
pub mod parser;
pub mod value;
pub mod vm;

use std::rc::Rc;

use bytecode::CodeObject;

/// Lexes, parses and compiles a module to bytecode.
pub fn compile(src: &str) -> Result<Rc<CodeObject>, String> {
    let body = parser::parse(src)?;
    compiler::compile_module(&body)
}

/// Runs Python source in a fresh interpreter, discarding printed output.
pub fn run(src: &str) -> Result<value::Value, value::PyError> {
    let (v, _) = run_capture(src)?;
    Ok(v)
}

/// Runs Python source in a fresh interpreter and returns its printed output.
pub fn run_capture(src: &str) -> Result<(value::Value, String), value::PyError> {
    let code = compile(src).map_err(|e| value::PyError::new("SyntaxError", e))?;
    let mut vm = vm::Vm::new();
    let out = vm.capture_output();
    let v = vm.run_module(code)?;
    let text = String::from_utf8_lossy(&out.borrow()).into_owned();
    Ok((v, text))
}
