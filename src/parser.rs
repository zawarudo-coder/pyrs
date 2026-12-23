//! Recursive-descent parser for the supported Python grammar.
//!
//! Mirrors the shape of CPython's grammar: statements list, compound vs simple
//! statements, expression precedence ladder, atom/trailer postfix parsing and
//! comprehension clauses.

use crate::ast::*;
use crate::lexer::{lex, Tok, Token};

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
}

pub fn parse(src: &str) -> Result<Vec<Stmt>, String> {
    let toks = lex(src)?;
    let mut p = Parser::new(toks);
    p.parse_module()
}

impl Parser {
    pub fn new(toks: Vec<Token>) -> Self {
        Parser { toks, pos: 0 }
    }

    // ---- token helpers -------------------------------------------------

    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }

    fn peek_n(&self, n: usize) -> &Tok {
        let i = (self.pos + n).min(self.toks.len() - 1);
        &self.toks[i].tok
    }

    fn line(&self) -> u32 {
        self.toks[self.pos.min(self.toks.len() - 1)].line
    }

    fn advance(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek(), Tok::Eof)
    }

    fn at_newline(&self) -> bool {
        matches!(self.peek(), Tok::Newline)
    }

    fn at_op(&self, op: &str) -> bool {
        matches!(self.peek(), Tok::Op(o) if *o == op)
    }

    fn at_name(&self, name: &str) -> bool {
        matches!(self.peek(), Tok::Name(s) if s == name)
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if self.at_op(op) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn eat_name(&mut self, name: &str) -> bool {
        if self.at_name(name) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect_op(&mut self, op: &str) -> Result<(), String> {
        if self.eat_op(op) {
            Ok(())
        } else {
            self.err(format!("expected '{op}', found {:?}", self.peek()))
        }
    }

    fn expect_kw(&mut self, name: &str) -> Result<(), String> {
        if self.eat_name(name) {
            Ok(())
        } else {
            self.err(format!("expected '{name}', found {:?}", self.peek()))
        }
    }

    fn expect_name(&mut self) -> Result<String, String> {
        match self.peek().clone() {
            Tok::Name(n) => {
                self.advance();
                Ok(n)
            }
            other => self.err(format!("expected a name, found {other:?}")),
        }
    }

    fn err<T>(&self, msg: impl Into<String>) -> Result<T, String> {
        Err(format!("line {}: {}", self.line(), msg.into()))
    }

    fn expect_stmt_end(&mut self) -> Result<(), String> {
        if self.at_newline() {
            self.advance();
            Ok(())
        } else if self.at_eof() {
            Ok(())
        } else {
            self.err(format!(
                "unexpected token {:?} after statement",
                self.peek()
            ))
        }
    }

    // ---- module / statements -------------------------------------------

    fn parse_module(&mut self) -> Result<Vec<Stmt>, String> {
        let mut out = Vec::new();
        loop {
            if self.at_eof() {
                break;
            }
            if self.at_newline() {
                self.advance();
                continue;
            }
            if matches!(self.peek(), Tok::Indent) || matches!(self.peek(), Tok::Dedent) {
                return self.err("unexpected indentation");
            }
            self.parse_statement(&mut out)?;
        }
        Ok(out)
    }

    fn parse_statement(&mut self, out: &mut Vec<Stmt>) -> Result<(), String> {
        let line = self.line();
        if let Tok::Name(kw) = self.peek().clone() {
            match kw.as_str() {
                "if" => {
                    let s = self.parse_if(line)?;
                    out.push(s);
                    return Ok(());
                }
                "while" => {
                    let s = self.parse_while(line)?;
                    out.push(s);
                    return Ok(());
                }
                "for" => {
                    let s = self.parse_for(line)?;
                    out.push(s);
                    return Ok(());
                }
                "def" => {
                    let s = self.parse_def(line)?;
                    out.push(s);
                    return Ok(());
                }
                "class" => {
                    let s = self.parse_class(line)?;
                    out.push(s);
                    return Ok(());
                }
                "try" => {
                    let s = self.parse_try(line)?;
                    out.push(s);
                    return Ok(());
                }
                "with" | "import" | "from" | "async" => {
                    return self.err(format!("'{kw}' statements are not supported by pyrs"));
                }
                _ => {}
            }
        }
        self.parse_simple_line(out)
    }

    fn parse_simple_line(&mut self, out: &mut Vec<Stmt>) -> Result<(), String> {
        loop {
            self.parse_small_stmt(out)?;
            if self.eat_op(";") {
                if self.at_newline() || self.at_eof() {
                    break;
                }
                continue;
            }
            break;
        }
        self.expect_stmt_end()
    }

    fn parse_small_stmt(&mut self, out: &mut Vec<Stmt>) -> Result<(), String> {
        let line = self.line();
        if let Tok::Name(kw) = self.peek().clone() {
            match kw.as_str() {
                "pass" => {
                    self.advance();
                    out.push(Stmt {
                        line,
                        kind: StmtKind::Pass,
                    });
                    return Ok(());
                }
                "break" => {
                    self.advance();
                    out.push(Stmt {
                        line,
                        kind: StmtKind::Break,
                    });
                    return Ok(());
                }
                "continue" => {
                    self.advance();
                    out.push(Stmt {
                        line,
                        kind: StmtKind::Continue,
                    });
                    return Ok(());
                }
                "return" => {
                    self.advance();
                    let v = if self.at_stmt_end() {
                        None
                    } else {
                        Some(self.parse_testlist()?)
                    };
                    out.push(Stmt {
                        line,
                        kind: StmtKind::Return(v),
                    });
                    return Ok(());
                }
                "raise" => {
                    self.advance();
                    let v = if self.at_stmt_end() {
                        None
                    } else {
                        Some(self.parse_expr()?)
                    };
                    out.push(Stmt {
                        line,
                        kind: StmtKind::Raise(v),
                    });
                    return Ok(());
                }
                "global" | "nonlocal" => {
                    self.advance();
                    let mut names = vec![self.expect_name()?];
                    while self.eat_op(",") {
                        names.push(self.expect_name()?);
                    }
                    let kind = if kw == "global" {
                        StmtKind::Global(names)
                    } else {
                        StmtKind::Nonlocal(names)
                    };
                    out.push(Stmt { line, kind });
                    return Ok(());
                }
                "del" => {
                    self.advance();
                    let target = self.parse_testlist()?;
                    let targets = match target {
                        Expr::Tuple(elts) => elts,
                        other => vec![other],
                    };
                    out.push(Stmt {
                        line,
                        kind: StmtKind::Delete(targets),
                    });
                    return Ok(());
                }
                "assert" => {
                    self.advance();
                    let test = self.parse_expr()?;
                    let msg = if self.eat_op(",") {
                        Some(self.parse_expr()?)
                    } else {
                        None
                    };
                    out.push(Stmt {
                        line,
                        kind: StmtKind::Assert { test, msg },
                    });
                    return Ok(());
                }
                "yield" => {
                    return self.err("'yield' and generators are not supported by pyrs");
                }
                _ => {}
            }
        }

        let first = self.parse_testlist()?;
        if self.at_op("=") {
            let mut targets = vec![first];
            self.check_target(&targets[0])?;
            while self.eat_op("=") {
                let e = self.parse_testlist()?;
                if self.at_op("=") {
                    self.check_target(&e)?;
                    targets.push(e);
                } else {
                    out.push(Stmt {
                        line,
                        kind: StmtKind::Assign { targets, value: e },
                    });
                    return Ok(());
                }
            }
            return self.err("expected expression after '='");
        }
        if let Tok::Op(op) = self.peek().clone() {
            if let Some(binop) = aug_op(op) {
                self.check_aug_target(&first)?;
                self.advance();
                let value = self.parse_testlist()?;
                out.push(Stmt {
                    line,
                    kind: StmtKind::AugAssign {
                        target: first,
                        op: binop,
                        value,
                    },
                });
                return Ok(());
            }
        }
        out.push(Stmt {
            line,
            kind: StmtKind::Expr(first),
        });
        Ok(())
    }

    fn at_stmt_end(&self) -> bool {
        matches!(self.peek(), Tok::Newline | Tok::Eof) || self.at_op(";")
    }

    fn parse_if(&mut self, line: u32) -> Result<Stmt, String> {
        self.expect_kw("if")?;
        self.parse_if_tail(line)
    }

    fn parse_if_tail(&mut self, line: u32) -> Result<Stmt, String> {
        let test = self.parse_expr()?;
        self.expect_op(":")?;
        let body = self.parse_suite()?;
        let orelse = if self.eat_name("elif") {
            vec![self.parse_if_tail(line)?]
        } else if self.eat_name("else") {
            self.expect_op(":")?;
            self.parse_suite()?
        } else {
            Vec::new()
        };
        Ok(Stmt {
            line,
            kind: StmtKind::If { test, body, orelse },
        })
    }

    fn parse_else_clause(&mut self) -> Result<Vec<Stmt>, String> {
        if self.eat_name("else") {
            self.expect_op(":")?;
            self.parse_suite()
        } else {
            Ok(Vec::new())
        }
    }

    fn parse_while(&mut self, line: u32) -> Result<Stmt, String> {
        self.expect_kw("while")?;
        let test = self.parse_expr()?;
        self.expect_op(":")?;
        let body = self.parse_suite()?;
        let orelse = self.parse_else_clause()?;
        Ok(Stmt {
            line,
            kind: StmtKind::While { test, body, orelse },
        })
    }

    fn parse_for(&mut self, line: u32) -> Result<Stmt, String> {
        self.expect_kw("for")?;
        let target = self.parse_target_list()?;
        self.expect_kw("in")?;
        let iter = self.parse_testlist()?;
        self.expect_op(":")?;
        let body = self.parse_suite()?;
        let orelse = self.parse_else_clause()?;
        Ok(Stmt {
            line,
            kind: StmtKind::For {
                target,
                iter,
                body,
                orelse,
            },
        })
    }

    fn parse_target_list(&mut self) -> Result<Expr, String> {
        let first = self.parse_simple_target()?;
        if !self.at_op(",") {
            return Ok(first);
        }
        let mut elts = vec![first];
        while self.eat_op(",") {
            if self.at_op("=")
                || self.at_name("in")
                || self.at_op(":")
                || self.at_op(")")
                || self.at_op("]")
            {
                break;
            }
            elts.push(self.parse_simple_target()?);
        }
        Ok(Expr::Tuple(elts))
    }

    fn parse_simple_target(&mut self) -> Result<Expr, String> {
        if self.eat_op("*") {
            let inner = self.parse_simple_target()?;
            return Ok(Expr::Starred(Box::new(inner)));
        }
        if self.eat_op("(") {
            let t = self.parse_target_list()?;
            self.expect_op(")")?;
            return Ok(t);
        }
        if self.eat_op("[") {
            let first = self.parse_simple_target()?;
            if self.at_op(",") {
                let mut elts = vec![first];
                while self.eat_op(",") {
                    if self.at_op("]") {
                        break;
                    }
                    elts.push(self.parse_simple_target()?);
                }
                self.expect_op("]")?;
                return Ok(Expr::List(elts));
            }
            self.expect_op("]")?;
            return Ok(Expr::List(vec![first]));
        }
        let name = self.expect_name()?;
        Ok(Expr::Name(name))
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, String> {
        self.expect_op("(")?;
        let mut params: Vec<Param> = Vec::new();
        let mut seen_default = false;
        if !self.at_op(")") {
            loop {
                if self.at_op("*") || self.at_op("**") {
                    return self.err("*args and **kwargs are not supported by pyrs");
                }
                let name = self.expect_name()?;
                if params.iter().any(|p| p.name == name) {
                    return self.err(format!("duplicate parameter '{name}'"));
                }
                let default = if self.eat_op("=") {
                    seen_default = true;
                    Some(self.parse_expr()?)
                } else {
                    if seen_default {
                        return self.err("non-default argument follows default argument");
                    }
                    None
                };
                params.push(Param { name, default });
                if !self.eat_op(",") {
                    break;
                }
                if self.at_op(")") {
                    break;
                }
            }
        }
        self.expect_op(")")?;
        Ok(params)
    }

    fn parse_def(&mut self, line: u32) -> Result<Stmt, String> {
        self.expect_kw("def")?;
        let name = self.expect_name()?;
        let params = self.parse_params()?;
        self.expect_op(":")?;
        let body = self.parse_suite()?;
        Ok(Stmt {
            line,
            kind: StmtKind::Def { name, params, body },
        })
    }

    fn parse_class(&mut self, line: u32) -> Result<Stmt, String> {
        self.expect_kw("class")?;
        let name = self.expect_name()?;
        let mut bases = Vec::new();
        if self.eat_op("(") {
            if !self.at_op(")") {
                loop {
                    bases.push(self.parse_expr()?);
                    if !self.eat_op(",") {
                        break;
                    }
                    if self.at_op(")") {
                        break;
                    }
                }
            }
            self.expect_op(")")?;
        }
        self.expect_op(":")?;
        let body = self.parse_suite()?;
        Ok(Stmt {
            line,
            kind: StmtKind::Class { name, bases, body },
        })
    }

    fn parse_try(&mut self, line: u32) -> Result<Stmt, String> {
        self.expect_kw("try")?;
        self.expect_op(":")?;
        let body = self.parse_suite()?;
        let mut handlers = Vec::new();
        while self.eat_name("except") {
            let typ = if self.at_op(":") {
                None
            } else {
                Some(self.parse_expr()?)
            };
            let name = if self.eat_name("as") {
                Some(self.expect_name()?)
            } else {
                None
            };
            self.expect_op(":")?;
            let hbody = self.parse_suite()?;
            handlers.push(ExceptHandler {
                typ,
                name,
                body: hbody,
            });
        }
        let orelse = self.parse_else_clause()?;
        let finalbody = if self.eat_name("finally") {
            self.expect_op(":")?;
            self.parse_suite()?
        } else {
            Vec::new()
        };
        if handlers.is_empty() && finalbody.is_empty() {
            return self.err("try statement must have except or finally");
        }
        if let Some(pos) = handlers.iter().position(|h| h.typ.is_none()) {
            if pos + 1 != handlers.len() {
                return self.err("default 'except:' must be last");
            }
        }
        Ok(Stmt {
            line,
            kind: StmtKind::Try {
                body,
                handlers,
                orelse,
                finalbody,
            },
        })
    }

    fn parse_suite(&mut self) -> Result<Vec<Stmt>, String> {
        if self.at_newline() {
            self.advance();
            if matches!(self.peek(), Tok::Dedent) {
                return self.err("expected an indented block");
            }
            if !matches!(self.peek(), Tok::Indent) {
                return self.err(format!(
                    "expected an indented block, found {:?}",
                    self.peek()
                ));
            }
            self.advance();
            let mut body = Vec::new();
            loop {
                if matches!(self.peek(), Tok::Dedent) {
                    self.advance();
                    break;
                }
                if self.at_eof() {
                    break;
                }
                if self.at_newline() {
                    self.advance();
                    continue;
                }
                self.parse_statement(&mut body)?;
            }
            Ok(body)
        } else {
            let mut body = Vec::new();
            self.parse_simple_line(&mut body)?;
            Ok(body)
        }
    }

    // ---- expressions ---------------------------------------------------

    fn parse_testlist(&mut self) -> Result<Expr, String> {
        let first = self.parse_element()?;
        if !self.at_op(",") {
            return Ok(first);
        }
        let mut elts = vec![first];
        while self.eat_op(",") {
            if self.at_testlist_end() {
                break;
            }
            elts.push(self.parse_element()?);
        }
        Ok(Expr::Tuple(elts))
    }

    fn at_testlist_end(&self) -> bool {
        matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::Dedent)
            || matches!(
                self.peek(),
                Tok::Op("=")
                    | Tok::Op(":")
                    | Tok::Op(")")
                    | Tok::Op("]")
                    | Tok::Op("}")
                    | Tok::Op(";")
            )
    }

    /// One element of a list / tuple / call argument list; allows `*expr`.
    fn parse_element(&mut self) -> Result<Expr, String> {
        if self.eat_op("*") {
            let inner = self.parse_expr()?;
            return Ok(Expr::Starred(Box::new(inner)));
        }
        self.parse_expr()
    }

    fn parse_expr(&mut self) -> Result<Expr, String> {
        if self.at_name("lambda") {
            return self.parse_lambda();
        }
        let body = self.parse_or()?;
        if self.at_name("if") {
            self.advance();
            let test = self.parse_or()?;
            self.expect_kw("else")?;
            let orelse = self.parse_expr()?;
            return Ok(Expr::Ternary {
                test: Box::new(test),
                then: Box::new(body),
                orelse: Box::new(orelse),
            });
        }
        Ok(body)
    }

    fn parse_lambda(&mut self) -> Result<Expr, String> {
        self.expect_kw("lambda")?;
        let mut params: Vec<Param> = Vec::new();
        let mut seen_default = false;
        if !self.at_op(":") {
            loop {
                if self.at_op("*") || self.at_op("**") {
                    return self.err("*args and **kwargs are not supported by pyrs");
                }
                let name = self.expect_name()?;
                let default = if self.eat_op("=") {
                    seen_default = true;
                    Some(self.parse_expr()?)
                } else {
                    if seen_default {
                        return self.err("non-default argument follows default argument");
                    }
                    None
                };
                params.push(Param { name, default });
                if !self.eat_op(",") {
                    break;
                }
                if self.at_op(":") {
                    break;
                }
            }
        }
        self.expect_op(":")?;
        let body = self.parse_expr()?;
        Ok(Expr::Lambda {
            params,
            body: Box::new(body),
        })
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let first = self.parse_and()?;
        if !self.at_name("or") {
            return Ok(first);
        }
        let mut values = vec![first];
        while self.eat_name("or") {
            values.push(self.parse_and()?);
        }
        Ok(Expr::BoolOp {
            op: BoolOp::Or,
            values,
        })
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let first = self.parse_not()?;
        if !self.at_name("and") {
            return Ok(first);
        }
        let mut values = vec![first];
        while self.eat_name("and") {
            values.push(self.parse_not()?);
        }
        Ok(Expr::BoolOp {
            op: BoolOp::And,
            values,
        })
    }

    fn parse_not(&mut self) -> Result<Expr, String> {
        if self.eat_name("not") {
            let operand = self.parse_not()?;
            return Ok(Expr::Unary {
                op: UnOp::Not,
                operand: Box::new(operand),
            });
        }
        self.parse_comparison()
    }

    fn peek_cmp(&self) -> Option<(CmpOp, usize)> {
        match self.peek() {
            Tok::Op("==") => Some((CmpOp::Eq, 1)),
            Tok::Op("!=") => Some((CmpOp::NotEq, 1)),
            Tok::Op("<") => Some((CmpOp::Lt, 1)),
            Tok::Op(">") => Some((CmpOp::Gt, 1)),
            Tok::Op("<=") => Some((CmpOp::LtEq, 1)),
            Tok::Op(">=") => Some((CmpOp::GtEq, 1)),
            Tok::Name(s) if s == "in" => Some((CmpOp::In, 1)),
            Tok::Name(s) if s == "is" => {
                if matches!(self.peek_n(1), Tok::Name(n) if n == "not") {
                    Some((CmpOp::IsNot, 2))
                } else {
                    Some((CmpOp::Is, 1))
                }
            }
            Tok::Name(s) if s == "not" => {
                if matches!(self.peek_n(1), Tok::Name(n) if n == "in") {
                    Some((CmpOp::NotIn, 2))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn parse_comparison(&mut self) -> Result<Expr, String> {
        let left = self.parse_bitor()?;
        let mut ops = Vec::new();
        let mut comparators = Vec::new();
        while let Some((op, n)) = self.peek_cmp() {
            for _ in 0..n {
                self.advance();
            }
            ops.push(op);
            comparators.push(self.parse_bitor()?);
        }
        if ops.is_empty() {
            Ok(left)
        } else {
            Ok(Expr::Compare {
                left: Box::new(left),
                ops,
                comparators,
            })
        }
    }

    fn parse_bitor(&mut self) -> Result<Expr, String> {
        let mut e = self.parse_bitxor()?;
        while self.eat_op("|") {
            let r = self.parse_bitxor()?;
            e = Expr::Binary {
                op: BinOp::BitOr,
                left: Box::new(e),
                right: Box::new(r),
            };
        }
        Ok(e)
    }

    fn parse_bitxor(&mut self) -> Result<Expr, String> {
        let mut e = self.parse_bitand()?;
        while self.eat_op("^") {
            let r = self.parse_bitand()?;
            e = Expr::Binary {
                op: BinOp::BitXor,
                left: Box::new(e),
                right: Box::new(r),
            };
        }
        Ok(e)
    }

    fn parse_bitand(&mut self) -> Result<Expr, String> {
        let mut e = self.parse_shift()?;
        while self.eat_op("&") {
            let r = self.parse_shift()?;
            e = Expr::Binary {
                op: BinOp::BitAnd,
                left: Box::new(e),
                right: Box::new(r),
            };
        }
        Ok(e)
    }

    fn parse_shift(&mut self) -> Result<Expr, String> {
        let mut e = self.parse_arith()?;
        loop {
            let op = if self.eat_op("<<") {
                BinOp::Shl
            } else if self.eat_op(">>") {
                BinOp::Shr
            } else {
                break;
            };
            let r = self.parse_arith()?;
            e = Expr::Binary {
                op,
                left: Box::new(e),
                right: Box::new(r),
            };
        }
        Ok(e)
    }

    fn parse_arith(&mut self) -> Result<Expr, String> {
        let mut e = self.parse_term()?;
        loop {
            let op = if self.eat_op("+") {
                BinOp::Add
            } else if self.eat_op("-") {
                BinOp::Sub
            } else {
                break;
            };
            let r = self.parse_term()?;
            e = Expr::Binary {
                op,
                left: Box::new(e),
                right: Box::new(r),
            };
        }
        Ok(e)
    }

    fn parse_term(&mut self) -> Result<Expr, String> {
        let mut e = self.parse_factor()?;
        loop {
            let op = if self.eat_op("*") {
                BinOp::Mul
            } else if self.eat_op("/") {
                BinOp::Div
            } else if self.eat_op("//") {
                BinOp::FloorDiv
            } else if self.eat_op("%") {
                BinOp::Mod
            } else {
                break;
            };
            let r = self.parse_factor()?;
            e = Expr::Binary {
                op,
                left: Box::new(e),
                right: Box::new(r),
            };
        }
        Ok(e)
    }

    fn parse_factor(&mut self) -> Result<Expr, String> {
        if self.eat_op("+") {
            let operand = self.parse_factor()?;
            return Ok(Expr::Unary {
                op: UnOp::Pos,
                operand: Box::new(operand),
            });
        }
        if self.eat_op("-") {
            let operand = self.parse_factor()?;
            return Ok(Expr::Unary {
                op: UnOp::Neg,
                operand: Box::new(operand),
            });
        }
        if self.eat_op("~") {
            let operand = self.parse_factor()?;
            return Ok(Expr::Unary {
                op: UnOp::Invert,
                operand: Box::new(operand),
            });
        }
        self.parse_power()
    }

    fn parse_power(&mut self) -> Result<Expr, String> {
        let base = self.parse_atom_expr()?;
        if self.eat_op("**") {
            let exp = self.parse_factor()?;
            return Ok(Expr::Binary {
                op: BinOp::Pow,
                left: Box::new(base),
                right: Box::new(exp),
            });
        }
        Ok(base)
    }

    fn parse_atom_expr(&mut self) -> Result<Expr, String> {
        let mut e = self.parse_atom()?;
        loop {
            if self.at_op("(") {
                self.advance();
                let mut args = Vec::new();
                let mut kwargs: Vec<(String, Expr)> = Vec::new();
                if !self.at_op(")") {
                    loop {
                        if let Tok::Name(nm) = self.peek().clone() {
                            if matches!(self.peek_n(1), Tok::Op("=")) {
                                self.advance();
                                self.advance();
                                let v = self.parse_expr()?;
                                kwargs.push((nm, v));
                                if !self.eat_op(",") {
                                    break;
                                }
                                if self.at_op(")") {
                                    break;
                                }
                                continue;
                            }
                        }
                        args.push(self.parse_element()?);
                        if !self.eat_op(",") {
                            break;
                        }
                        if self.at_op(")") {
                            break;
                        }
                    }
                }
                self.expect_op(")")?;
                e = Expr::Call {
                    func: Box::new(e),
                    args,
                    kwargs,
                };
            } else if self.at_op("[") {
                self.advance();
                let mut items = vec![self.parse_subscript_item()?];
                while self.eat_op(",") {
                    if self.at_op("]") {
                        break;
                    }
                    items.push(self.parse_subscript_item()?);
                }
                self.expect_op("]")?;
                let index = if items.len() == 1 {
                    items.pop().unwrap()
                } else {
                    Expr::Tuple(items)
                };
                e = Expr::Subscript {
                    obj: Box::new(e),
                    index: Box::new(index),
                };
            } else if self.at_op(".") {
                self.advance();
                let name = self.expect_name()?;
                e = Expr::Attr {
                    obj: Box::new(e),
                    name,
                };
            } else {
                break;
            }
        }
        Ok(e)
    }

    fn parse_subscript_item(&mut self) -> Result<Expr, String> {
        let start = if self.at_op(":") {
            None
        } else {
            Some(Box::new(self.parse_expr()?))
        };
        if !self.at_op(":") {
            return Ok(*start.unwrap());
        }
        self.advance();
        let stop = if self.at_op(":") || self.at_op("]") || self.at_op(",") {
            None
        } else {
            Some(Box::new(self.parse_expr()?))
        };
        let step = if self.eat_op(":") {
            if self.at_op("]") || self.at_op(",") {
                None
            } else {
                Some(Box::new(self.parse_expr()?))
            }
        } else {
            None
        };
        Ok(Expr::Slice { start, stop, step })
    }

    fn parse_comp_clauses(&mut self) -> Result<Vec<CompClause>, String> {
        let mut clauses = Vec::new();
        while self.at_name("for") {
            self.advance();
            let target = self.parse_target_list()?;
            self.expect_kw("in")?;
            let iter = self.parse_or()?;
            let mut conds = Vec::new();
            while self.eat_name("if") {
                conds.push(self.parse_or()?);
            }
            clauses.push(CompClause {
                target,
                iter,
                conds,
            });
        }
        Ok(clauses)
    }

    fn parse_atom(&mut self) -> Result<Expr, String> {
        match self.peek().clone() {
            Tok::Int(v) => {
                self.advance();
                Ok(Expr::Int(v))
            }
            Tok::Float(v) => {
                self.advance();
                Ok(Expr::Float(v))
            }
            Tok::Str(mut s) => {
                self.advance();
                // adjacent string literal concatenation
                while let Tok::Str(more) = self.peek().clone() {
                    self.advance();
                    s.push_str(&more);
                }
                Ok(Expr::Str(s))
            }
            Tok::Name(n) => {
                self.advance();
                match n.as_str() {
                    "True" => Ok(Expr::Bool(true)),
                    "False" => Ok(Expr::Bool(false)),
                    "None" => Ok(Expr::None),
                    "lambda" => {
                        self.pos -= 1;
                        self.parse_lambda()
                    }
                    "await" | "yield" => self.err(format!(
                        "'{n}' is not supported by pyrs (no async/generators)"
                    )),
                    _ => Ok(Expr::Name(n)),
                }
            }
            Tok::Op("(") => {
                self.advance();
                if self.eat_op(")") {
                    return Ok(Expr::Tuple(Vec::new()));
                }
                let first = self.parse_element()?;
                if self.at_name("for") {
                    return self.err("generator expressions are not supported by pyrs");
                }
                if self.eat_op(",") {
                    let mut elts = vec![first];
                    while !self.at_op(")") {
                        elts.push(self.parse_element()?);
                        if !self.eat_op(",") {
                            break;
                        }
                    }
                    self.expect_op(")")?;
                    return Ok(Expr::Tuple(elts));
                }
                self.expect_op(")")?;
                Ok(first)
            }
            Tok::Op("[") => {
                self.advance();
                if self.eat_op("]") {
                    return Ok(Expr::List(Vec::new()));
                }
                let first = self.parse_element()?;
                if self.at_name("for") {
                    let clauses = self.parse_comp_clauses()?;
                    self.expect_op("]")?;
                    return Ok(Expr::ListComp {
                        elt: Box::new(first),
                        clauses,
                    });
                }
                let mut elts = vec![first];
                while self.eat_op(",") {
                    if self.at_op("]") {
                        break;
                    }
                    elts.push(self.parse_element()?);
                }
                self.expect_op("]")?;
                Ok(Expr::List(elts))
            }
            Tok::Op("{") => {
                self.advance();
                if self.eat_op("}") {
                    return Ok(Expr::Dict(Vec::new()));
                }
                let first = self.parse_expr()?;
                if self.eat_op(":") {
                    let first_val = self.parse_expr()?;
                    if self.at_name("for") {
                        let clauses = self.parse_comp_clauses()?;
                        self.expect_op("}")?;
                        return Ok(Expr::DictComp {
                            key: Box::new(first),
                            value: Box::new(first_val),
                            clauses,
                        });
                    }
                    let mut pairs = vec![(first, first_val)];
                    while self.eat_op(",") {
                        if self.at_op("}") {
                            break;
                        }
                        let k = self.parse_expr()?;
                        self.expect_op(":")?;
                        let v = self.parse_expr()?;
                        pairs.push((k, v));
                    }
                    self.expect_op("}")?;
                    return Ok(Expr::Dict(pairs));
                }
                if self.at_name("for") {
                    let clauses = self.parse_comp_clauses()?;
                    self.expect_op("}")?;
                    return Ok(Expr::SetComp {
                        elt: Box::new(first),
                        clauses,
                    });
                }
                let mut elts = vec![first];
                while self.eat_op(",") {
                    if self.at_op("}") {
                        break;
                    }
                    elts.push(self.parse_expr()?);
                }
                self.expect_op("}")?;
                Ok(Expr::Set(elts))
            }
            other => self.err(format!("unexpected token {other:?} in expression")),
        }
    }

    // ---- target validation ---------------------------------------------

    fn check_target(&self, e: &Expr) -> Result<(), String> {
        match e {
            Expr::Name(_) | Expr::Attr { .. } | Expr::Subscript { .. } => Ok(()),
            Expr::Tuple(elts) | Expr::List(elts) => {
                for el in elts {
                    self.check_target_in_pattern(el)?;
                }
                Ok(())
            }
            Expr::Starred(_) => self.err("starred assignment target must be in a list or tuple"),
            _ => self.err("cannot assign to expression"),
        }
    }

    fn check_target_in_pattern(&self, e: &Expr) -> Result<(), String> {
        match e {
            Expr::Starred(inner) => match &**inner {
                Expr::Name(_) => Ok(()),
                _ => self.err("starred assignment target must be a name"),
            },
            _ => self.check_target(e),
        }
    }

    fn check_aug_target(&self, e: &Expr) -> Result<(), String> {
        match e {
            Expr::Name(_) | Expr::Attr { .. } | Expr::Subscript { .. } => Ok(()),
            _ => self.err("illegal expression for augmented assignment"),
        }
    }
}

fn aug_op(op: &str) -> Option<BinOp> {
    Some(match op {
        "+=" => BinOp::Add,
        "-=" => BinOp::Sub,
        "*=" => BinOp::Mul,
        "/=" => BinOp::Div,
        "//=" => BinOp::FloorDiv,
        "%=" => BinOp::Mod,
        "**=" => BinOp::Pow,
        "|=" => BinOp::BitOr,
        "^=" => BinOp::BitXor,
        "&=" => BinOp::BitAnd,
        "<<=" => BinOp::Shl,
        ">>=" => BinOp::Shr,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(src: &str) -> Vec<Stmt> {
        match parse(src) {
            Ok(s) => s,
            Err(e) => panic!("parse failed: {e}\n{src}"),
        }
    }

    #[test]
    fn precedence() {
        let s = ok("x = 1 + 2 * 3 ** 2 - -4\n");
        match &s[0].kind {
            StmtKind::Assign { value, .. } => match value {
                Expr::Binary { op: BinOp::Sub, .. } => {}
                other => panic!("unexpected {other:?}"),
            },
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_compound() {
        let s = ok("def f(a, b=2):\n    if a:\n        return b\n    for i in range(3):\n        print(i)\n    return None\n");
        assert_eq!(s.len(), 1);
        match &s[0].kind {
            StmtKind::Def { name, params, body } => {
                assert_eq!(name, "f");
                assert_eq!(params.len(), 2);
                assert_eq!(body.len(), 3);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_comprehension() {
        let s = ok("x = [i * i for i in range(5) if i % 2 == 0]\n");
        match &s[0].kind {
            StmtKind::Assign { value, .. } => match value {
                Expr::ListComp { clauses, .. } => assert_eq!(clauses.len(), 1),
                other => panic!("unexpected {other:?}"),
            },
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn rejects_bad_syntax() {
        assert!(parse("x = = 1").is_err());
        assert!(parse("if x\n    pass\n").is_err());
        assert!(parse("def f(:\n").is_err());
        assert!(parse("import os\n").is_err());
    }
}
