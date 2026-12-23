"""Exact-rational test vectors for F80 (independent of the Zig reference).

Usage: gen_oracle.py X87_ROUND.PY > f80_oracle.txt
Lines: op operand-bits... = result-bits (80-bit patterns; R8/R4 for stores and py.*).
"""
import importlib.util, math, random, struct, sys
from fractions import Fraction as F
spec = importlib.util.spec_from_file_location('x87_round', sys.argv[1])
sys.dont_write_bytecode = True
xr = importlib.util.module_from_spec(spec); spec.loader.exec_module(xr)
R = random.Random(20261223)

def fit(v, p, emin, emax):
    """|v| -> (integer, unit exponent) rounded half-even to p bits with gradual underflow."""
    e = v.numerator.bit_length() - v.denominator.bit_length()
    if v < F(2) ** e: e -= 1
    u = max(e, emin) - p + 1
    n = round(v / F(2) ** u)
    if n >> p: n >>= 1; u += 1
    return None if n and u + n.bit_length() - 1 > emax else (n, u)
def enc80(v, neg):
    s = neg << 79
    if not v: return s
    r = fit(v, 64, -16382, 16383)
    if r is None: return s | 0x7fff << 64 | 1 << 63
    n, u = r
    return s | ((u + 63 + 16383 if n >> 63 else 0) << 64) | n
def dec80(b):
    e, m = b >> 64 & 0x7fff, b & (1 << 64) - 1
    v = F(m) * F(2) ** (max(e, 1) - 16383 - 63)
    return -v if b >> 79 else v
def quad(v):
    if not v: return v
    n, u = fit(abs(v), 113, -16382, 16383)
    return (-1 if v < 0 else 1) * n * F(2) ** u
def sig():
    k = R.randrange(6)
    if k == 0: return 1 << 63
    if k == 1: return (1 << 64) - 1 - R.randrange(3)
    if k == 2: return 1 << 63 | 1 << R.randrange(63)
    if k == 3: return 1 << 63 | R.getrandbits(53) << 11
    return 1 << 63 | R.getrandbits(63)
def reg(lo=16383 - 80, hi=16383 + 80):
    k = R.randrange(12)
    if k == 0: return R.getrandbits(1) << 79 | (R.getrandbits(R.randrange(1, 64)))     # subnormal
    if k == 1: lo, hi = 1, 200
    if k == 2: lo, hi = 0x7ffe - 200, 0x7ffe
    return R.getrandbits(1) << 79 | R.randint(lo, hi) << 64 | sig()
out = []
def emit(op, args, b, w=20): out.append('%s %s = %0*x' % (op, ' '.join('%020x' % a for a in args), w, b))
for i in range(12000):
    a, b, c = reg(), reg(), reg()
    if i % 3 == 0: b = b & ~(0x7fff << 64) | max(1, min(0x7ffe, (a >> 64 & 0x7fff) + R.randint(-66, 66))) << 64 | 1 << 63
    if i % 5 == 0: b = a ^ (R.getrandbits(1) << 79) ^ R.getrandbits(3)
    x, y = dec80(a), dec80(b)
    emit('add', (a, b), enc80(abs(x + y), (x + y < 0) if x + y else (a >> 79 & b >> 79 if not x and not y else 0)))
    emit('mul', (a, b), enc80(abs(x * y), (a ^ b) >> 79))
    if y: emit('div', (a, b), enc80(abs(x / y), (a ^ b) >> 79))
    if x > 0:                                   # sqrt through integer square root
        n, d = x.numerator, x.denominator       # d is a power of two
        k = d.bit_length() - 1
        s = 400 + (k & 1)
        t = n << s; r = math.isqrt(t); r = r * 2 + (r * r != t)
        emit('sqrt', (a,), enc80(F(r, 2) * F(2) ** (-(k + s) // 2), 0))
    # fused step: exact -> binary128 -> register; c sits near the product half of the time
    if x and y and 40 < (a >> 64 & 0x7fff) + (b >> 64 & 0x7fff) - 16383 < 0x7f00:
        if i % 2:
            e = (a >> 64 & 0x7fff) + (b >> 64 & 0x7fff) - 16383 + R.choice([R.randint(-3, 3), R.randint(-140, 140)])
            c = R.getrandbits(1) << 79 | max(1, min(0x7f00, e)) << 64 | sig()
            if i % 7 == 1: c = enc80(abs(x * y), 1 ^ (a ^ b) >> 79)
        z = dec80(c); v = x * y + z
        if z and abs(v) < F(2) ** 16000:
            q = quad(v)
            emit('fma', (a, b, c), enc80(abs(q), v < 0))
    for name, p, emin, emax, eb, width in (('r8', 53, -1022, 1023, 11, 16), ('r4', 24, -126, 127, 8, 8)):
        g = R.getrandbits(1) << 79 | R.randint(16383 + emin - p - 3, 16383 + emax + 2) << 64 | sig()
        if i % 2: g = g & ~((1 << 64 - p) - 1) | R.choice([1 << 63 - p, (1 << 63 - p) - 1, (1 << 63 - p) + 1])
        r = fit(abs(dec80(g)), p, emin, emax)
        if r is None: bits = ((1 << eb) - 1) << p - 1
        else:
            n, u = r
            bits = ((u + p - 1 + emax if n >> p - 1 else 0) << p - 1) + (n & (1 << p - 1) - 1)
        emit(name, (g,), bits | (g >> 79) << width * 4 - 1, width)
d2 = lambda v: struct.unpack('>Q', struct.pack('>d', v))[0]
def f(lo=-40, hi=40): return math.ldexp(R.choice([-1, 1]) * (1 + R.getrandbits(52) / 2 ** 52), R.randint(lo, hi))
for i in range(6000):
    r = (-1000, 500) if i % 10 == 0 else (-40, 40)
    a, b = f(*r), f(*r)
    if i % 2:       # exact sums, products and quotients crowded around R8 midpoints
        a = math.ldexp(R.choice([-1, 1]) * (1 + R.getrandbits(52) / 2 ** 52), 0)
        b = math.ldexp(R.choice([-1, 1]) * (1 + R.choice([0, 1, 2 ** 51, R.getrandbits(52)]) / 2 ** 52), -53 - R.choice([0, 0, 1, 12]))
    for n in 'add', 'sub', 'mul', 'div':
        emit('py.' + n, (d2(a), d2(b)), d2(getattr(xr, n)(a, b)), 16)
    emit('py.sum_squares', (d2(a), d2(b)), d2(xr.sum_squares(a, b)), 16)
    emit('py.sqrt', (d2(abs(a)),), d2(xr.sqrt(abs(a))), 16)
    n, d, e = R.getrandbits(R.randint(1, 128)), R.getrandbits(R.randint(1, 128)) | 1, R.randint(-300, 300)
    if i % 4 == 0: n, d = R.getrandbits(66) | 1, 1 << R.randrange(100)
    out.append('py.round_p64 %x %x %d = %016x' % (n, d, e, d2(xr.round_p64(F(n, d) * F(2) ** e))))
print('\n'.join(out))
