
# sieve of Eratosthenes
n = 50000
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
primes = [i for i in range(n + 1) if sieve[i]]
print("primes", len(primes), sum(primes), primes[-1])

# memoized fibonacci
memo = {0: 0, 1: 1}
def fib(k):
    if k not in memo:
        memo[k] = fib(k - 1) + fib(k - 2)
    return memo[k]
print("fib", fib(40), fib(60))

# matrix multiply
def matmul(a, b):
    n = len(a)
    out = [[0] * n for _ in range(n)]
    for i in range(n):
        for k in range(n):
            aik = a[i][k]
            if aik:
                for j in range(n):
                    out[i][j] += aik * b[k][j]
    return out
size = 25
m = [[(i * 7 + j * 3) % 11 for j in range(size)] for i in range(size)]
r = matmul(m, m)
print("mat", sum(r[0]) + sum(r[-1]), r[3][4], r[10][10])

# anagram grouping
words = ["listen", "silent", "enlist", "rat", "tar", "art", "evil", "vile", "live", "abc"]
groups = {}
for w in words:
    key = "".join(sorted(w))
    if key not in groups:
        groups[key] = []
    groups[key].append(w)
for key in sorted(groups):
    print(key, sorted(groups[key]))

# polynomial class
class Poly:
    def __init__(self, coeffs):
        self.c = list(coeffs)
    def __add__(self, other):
        n = max(len(self.c), len(other.c))
        out = []
        for i in range(n):
            a = self.c[i] if i < len(self.c) else 0
            b = other.c[i] if i < len(other.c) else 0
            out.append(a + b)
        return Poly(out)
    def __mul__(self, other):
        out = [0] * (len(self.c) + len(other.c) - 1)
        for i, a in enumerate(self.c):
            for j, b in enumerate(other.c):
                out[i + j] += a * b
        return Poly(out)
    def eval(self, x):
        total = 0
        for coef in reversed(self.c):
            total = total * x + coef
        return total
    def __repr__(self):
        return "Poly(%r)" % (self.c,)
p = Poly([1, 2, 3])
q = Poly([0, 1])
print(repr(p + q), repr(p * q), (p * q).eval(3), (p + q).eval(2))

# exception-driven control flow
class Retry(Exception):
    pass
def attempt(n):
    if n < 3:
        raise Retry(n)
    return n * 10
total = 0
for k in range(5):
    try:
        total += attempt(k)
    except Retry as e:
        total += 1
print("retry total", total)

# dict / string processing
freq = {}
for w in "the quick brown fox jumps over the lazy dog the end".split():
    freq[w] = freq.get(w, 0) + 1
print(sorted(freq.items(), key=lambda kv: (-kv[1], kv[0]))[:3])
print(len(set("abcabcabc")), "".join(reversed("hello")))
print("done")
