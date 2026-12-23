//! Tokenizer for Python source.
//!
//! Produces a flat token stream with explicit `Newline`, `Indent` and `Dedent`
//! tokens (the same contract CPython's tokenizer gives its parser), handles
//! implicit line joining inside brackets, line continuations, comments, numbers,
//! strings (including raw and triple-quoted), and all core operators.

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Name(String),
    Int(i64),
    Float(f64),
    Str(String),
    Op(&'static str),
    Newline,
    Indent,
    Dedent,
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

const OPS: &[&str] = &[
    "**=", "//=", "<<=", ">>=", "==", "!=", "<=", ">=", "->", ":=", "+=", "-=", "*=", "/=", "%=",
    "&=", "|=", "^=", "**", "//", "<<", ">>", "(", ")", "[", "]", "{", "}", ",", ":", ".", ";",
    "+", "-", "*", "/", "%", "&", "|", "^", "~", "<", ">", "=", "@",
];

pub fn lex(src: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = src.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    let mut line = 1u32;
    let mut depth: i32 = 0;
    let mut indents: Vec<usize> = vec![0];
    let mut out: Vec<Token> = Vec::new();
    let mut at_line_start = true;
    let mut pending_newline = false;

    while i < n {
        // --- indentation handling at the start of a logical line ---
        if at_line_start && depth == 0 {
            let mut col = 0usize;
            while i < n && (chars[i] == ' ' || chars[i] == '\t') {
                if chars[i] == '\t' {
                    col = (col / 8 + 1) * 8;
                } else {
                    col += 1;
                }
                i += 1;
            }
            if i >= n {
                break;
            }
            if chars[i] == '\n' {
                i += 1;
                line += 1;
                continue; // blank line
            }
            if chars[i] == '#' {
                while i < n && chars[i] != '\n' {
                    i += 1;
                }
                continue; // comment-only line
            }
            let top = *indents.last().unwrap();
            if col > top {
                indents.push(col);
                out.push(Token {
                    tok: Tok::Indent,
                    line,
                });
            } else if col < top {
                while let Some(&t) = indents.last() {
                    if t > col {
                        indents.pop();
                        out.push(Token {
                            tok: Tok::Dedent,
                            line,
                        });
                    } else {
                        break;
                    }
                }
                if *indents.last().unwrap() != col {
                    return Err(format!("line {line}: inconsistent dedent"));
                }
            }
            at_line_start = false;
            continue;
        }

        let c = chars[i];

        if c == ' ' || c == '\t' || c == '\r' {
            i += 1;
            continue;
        }
        if c == '\\' && i + 1 < n && chars[i + 1] == '\n' {
            i += 2;
            line += 1;
            continue;
        }
        if c == '#' {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '\n' {
            i += 1;
            line += 1;
            if depth == 0 {
                if pending_newline {
                    out.push(Token {
                        tok: Tok::Newline,
                        line: line - 1,
                    });
                    pending_newline = false;
                }
                at_line_start = true;
            }
            continue;
        }

        pending_newline = true;
        let tok_line = line;

        if c.is_ascii_digit() || (c == '.' && i + 1 < n && chars[i + 1].is_ascii_digit()) {
            let tok = lex_number(&chars, &mut i, tok_line)?;
            out.push(Token {
                tok,
                line: tok_line,
            });
            continue;
        }

        if c == '_' || c.is_alphabetic() {
            let start = i;
            while i < n && (chars[i] == '_' || chars[i].is_alphanumeric()) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if i < n && (chars[i] == '\'' || chars[i] == '"') && is_string_prefix(&word) {
                let lower = word.to_ascii_lowercase();
                if lower.contains('f') {
                    return Err(format!(
                        "line {tok_line}: f-strings are not supported by pyrs"
                    ));
                }
                if lower.contains('b') {
                    return Err(format!(
                        "line {tok_line}: bytes literals are not supported by pyrs"
                    ));
                }
                let raw = lower.contains('r');
                let s = lex_string(&chars, &mut i, &mut line, raw)?;
                out.push(Token {
                    tok: Tok::Str(s),
                    line: tok_line,
                });
                continue;
            }
            out.push(Token {
                tok: Tok::Name(word),
                line: tok_line,
            });
            continue;
        }

        if c == '\'' || c == '"' {
            let s = lex_string(&chars, &mut i, &mut line, false)?;
            out.push(Token {
                tok: Tok::Str(s),
                line: tok_line,
            });
            continue;
        }

        let mut matched = false;
        for op in OPS {
            let len = op.chars().count();
            if i + len <= n && chars[i..i + len].iter().copied().eq(op.chars()) {
                if *op == "(" || *op == "[" || *op == "{" {
                    depth += 1;
                } else if *op == ")" || *op == "]" || *op == "}" {
                    depth -= 1;
                    if depth < 0 {
                        return Err(format!("line {tok_line}: unmatched '{op}'"));
                    }
                }
                out.push(Token {
                    tok: Tok::Op(op),
                    line: tok_line,
                });
                i += len;
                matched = true;
                break;
            }
        }
        if !matched {
            return Err(format!("line {tok_line}: unexpected character '{c}'"));
        }
    }

    if depth != 0 {
        return Err(format!("line {line}: unclosed bracket at end of file"));
    }
    if pending_newline {
        out.push(Token {
            tok: Tok::Newline,
            line,
        });
    }
    while indents.len() > 1 {
        indents.pop();
        out.push(Token {
            tok: Tok::Dedent,
            line,
        });
    }
    out.push(Token {
        tok: Tok::Eof,
        line,
    });
    Ok(out)
}

fn is_string_prefix(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "r" | "b" | "f" | "rb" | "br" | "fr" | "rf"
    )
}

fn lex_number(chars: &[char], i: &mut usize, line: u32) -> Result<Tok, String> {
    let n = chars.len();
    let start = *i;

    if chars[*i] == '0' && *i + 1 < n && matches!(chars[*i + 1], 'x' | 'X' | 'o' | 'O' | 'b' | 'B')
    {
        let radix = match chars[*i + 1].to_ascii_lowercase() {
            'x' => 16,
            'o' => 8,
            _ => 2,
        };
        *i += 2;
        let ds = *i;
        while *i < n && (chars[*i].is_digit(radix) || chars[*i] == '_') {
            *i += 1;
        }
        if *i == ds {
            return Err(format!("line {line}: invalid integer literal"));
        }
        let s: String = chars[ds..*i].iter().filter(|c| **c != '_').collect();
        let v = i64::from_str_radix(&s, radix).map_err(|_| {
            format!(
                "line {line}: invalid integer literal '0{}{}'",
                chars[start + 1],
                s
            )
        })?;
        return Ok(Tok::Int(v));
    }

    let mut is_float = false;
    if chars[*i] == '.' {
        is_float = true;
        *i += 1;
        while *i < n && (chars[*i].is_ascii_digit() || chars[*i] == '_') {
            *i += 1;
        }
    } else {
        while *i < n && (chars[*i].is_ascii_digit() || chars[*i] == '_') {
            *i += 1;
        }
        if *i < n && chars[*i] == '.' {
            is_float = true;
            *i += 1;
            while *i < n && (chars[*i].is_ascii_digit() || chars[*i] == '_') {
                *i += 1;
            }
        }
    }
    if *i < n && (chars[*i] == 'e' || chars[*i] == 'E') {
        is_float = true;
        *i += 1;
        if *i < n && (chars[*i] == '+' || chars[*i] == '-') {
            *i += 1;
        }
        let es = *i;
        while *i < n && (chars[*i].is_ascii_digit() || chars[*i] == '_') {
            *i += 1;
        }
        if *i == es {
            return Err(format!("line {line}: invalid float literal"));
        }
    }
    let s: String = chars[start..*i].iter().filter(|c| **c != '_').collect();
    if is_float {
        let v: f64 = s
            .parse()
            .map_err(|_| format!("line {line}: invalid float literal '{s}'"))?;
        Ok(Tok::Float(v))
    } else {
        let v: i64 = s
            .parse()
            .map_err(|_| format!("line {line}: invalid integer literal '{s}'"))?;
        Ok(Tok::Int(v))
    }
}

fn lex_string(chars: &[char], i: &mut usize, line: &mut u32, raw: bool) -> Result<String, String> {
    let n = chars.len();
    let q = chars[*i];
    let triple = *i + 2 < n && chars[*i + 1] == q && chars[*i + 2] == q;
    *i += if triple { 3 } else { 1 };
    let mut out = String::new();
    loop {
        if *i >= n {
            return Err(format!("line {}: unterminated string literal", *line));
        }
        let c = chars[*i];
        if c == q {
            if triple {
                if *i + 2 < n && chars[*i + 1] == q && chars[*i + 2] == q {
                    *i += 3;
                    break;
                }
                out.push(c);
                *i += 1;
                continue;
            }
            *i += 1;
            break;
        }
        if c == '\n' {
            if !triple {
                return Err(format!("line {}: unterminated string literal", *line));
            }
            *line += 1;
            out.push('\n');
            *i += 1;
            continue;
        }
        if c == '\\' {
            if raw {
                // In raw strings the backslash stays, but still shields the next char.
                out.push('\\');
                *i += 1;
                if *i < n {
                    if chars[*i] == '\n' {
                        *line += 1;
                    }
                    out.push(chars[*i]);
                    *i += 1;
                }
                continue;
            }
            *i += 1;
            if *i >= n {
                return Err(format!("line {}: unterminated string literal", *line));
            }
            let e = chars[*i];
            *i += 1;
            match e {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '\\' => out.push('\\'),
                '\'' => out.push('\''),
                '"' => out.push('"'),
                '0' => out.push('\0'),
                'a' => out.push('\x07'),
                'b' => out.push('\x08'),
                'f' => out.push('\x0c'),
                'v' => out.push('\x0b'),
                '\n' => {
                    *line += 1;
                }
                'x' => {
                    let h = take_hex(chars, i, 2, line)?;
                    out.push(char::from_u32(h).unwrap_or('\u{fffd}'));
                }
                'u' => {
                    let h = take_hex(chars, i, 4, line)?;
                    out.push(char::from_u32(h).unwrap_or('\u{fffd}'));
                }
                'U' => {
                    let h = take_hex(chars, i, 8, line)?;
                    out.push(char::from_u32(h).unwrap_or('\u{fffd}'));
                }
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            continue;
        }
        out.push(c);
        *i += 1;
    }
    Ok(out)
}

fn take_hex(chars: &[char], i: &mut usize, count: usize, line: &u32) -> Result<u32, String> {
    if *i + count > chars.len() {
        return Err(format!("line {line}: truncated escape sequence"));
    }
    let s: String = chars[*i..*i + count].iter().collect();
    let v = u32::from_str_radix(&s, 16)
        .map_err(|_| format!("line {line}: invalid escape sequence '\\x{s}'"))?;
    *i += count;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<Tok> {
        lex(src).unwrap().into_iter().map(|t| t.tok).collect()
    }

    #[test]
    fn operators_and_numbers() {
        let t = kinds("x = 1 + 2.5 * 0xff // 3 ** 2\n");
        assert_eq!(
            t,
            vec![
                Tok::Name("x".into()),
                Tok::Op("="),
                Tok::Int(1),
                Tok::Op("+"),
                Tok::Float(2.5),
                Tok::Op("*"),
                Tok::Int(255),
                Tok::Op("//"),
                Tok::Int(3),
                Tok::Op("**"),
                Tok::Int(2),
                Tok::Newline,
                Tok::Eof
            ]
        );
    }

    #[test]
    fn indentation() {
        let t = kinds("if x:\n    a = 1\n    if y:\n        b = 2\nc = 3\n");
        let indents = t.iter().filter(|k| **k == Tok::Indent).count();
        let dedents = t.iter().filter(|k| **k == Tok::Dedent).count();
        assert_eq!(indents, 2);
        assert_eq!(dedents, 2);
    }

    #[test]
    fn strings_and_escapes() {
        let t = kinds("s = 'a\\nb' + \"c\"\n");
        assert!(t.contains(&Tok::Str("a\nb".into())));
        assert!(t.contains(&Tok::Str("c".into())));
    }

    #[test]
    fn brackets_join_lines() {
        let t = kinds("x = (1 +\n     2)\n");
        assert_eq!(t.iter().filter(|k| **k == Tok::Newline).count(), 1);
    }

    #[test]
    fn rejects_bad_dedent() {
        assert!(lex("if x:\n    a = 1\n  b = 2\n").is_err());
    }
}
