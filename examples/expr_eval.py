class Token:
    def __init__(self, kind, value):
        self.kind = kind
        self.value = value

    def __repr__(self):
        return "Token(%r, %r)" % (self.kind, self.value)


def tokenize(text):
    tokens = []
    i = 0
    while i < len(text):
        ch = text[i]
        if ch == " ":
            i += 1
        elif ch.isdigit():
            j = i
            while j < len(text) and text[j].isdigit():
                j += 1
            tokens.append(Token("num", int(text[i:j])))
            i = j
        elif ch in "+-*/()":
            tokens.append(Token(ch, ch))
            i += 1
        else:
            raise ValueError("bad character: " + ch)
    tokens.append(Token("eof", None))
    return tokens


class Parser:
    def __init__(self, tokens):
        self.tokens = tokens
        self.pos = 0

    def peek(self):
        return self.tokens[self.pos]

    def eat(self, kind):
        tok = self.peek()
        if tok.kind != kind:
            raise ValueError("expected %s, got %s" % (kind, tok.kind))
        self.pos += 1
        return tok

    def expr(self):
        value = self.term()
        while self.peek().kind in ("+", "-"):
            op = self.peek().kind
            self.pos += 1
            rhs = self.term()
            if op == "+":
                value += rhs
            else:
                value -= rhs
        return value

    def term(self):
        value = self.factor()
        while self.peek().kind in ("*", "/"):
            op = self.peek().kind
            self.pos += 1
            rhs = self.factor()
            if op == "*":
                value *= rhs
            else:
                value /= rhs
        return value

    def factor(self):
        tok = self.peek()
        if tok.kind == "num":
            self.pos += 1
            return tok.value
        if tok.kind == "-":
            self.pos += 1
            return -self.factor()
        if tok.kind == "(":
            self.pos += 1
            value = self.expr()
            self.eat(")")
            return value
        raise ValueError("unexpected token: " + tok.kind)


def evaluate(text):
    parser = Parser(tokenize(text))
    value = parser.expr()
    parser.eat("eof")
    return value


for line in ["1 + 2 * 3", "(1 + 2) * 3", "10 / 4", "-3 + 5", "2 * (3 + 4) - 5", "8 / 2 / 2"]:
    print(line, "=", evaluate(line))

for text in ["1 +", "2 $ 3", "(1 + 2", "", "1 + (2 * )"]:
    try:
        print(evaluate(text))
    except ValueError as e:
        print("error:", str(e))
