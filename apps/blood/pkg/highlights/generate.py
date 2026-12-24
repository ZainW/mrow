"""Translate @pierre/highlights' lexers into Blood: python3 generate.py /path/to/rune/crates.

@pierre/highlights 0.7.0 (Apache-2.0) ships its lexers as one WebAssembly module. Rune translates
that module into Rust; this does the same into Blood, so each lexer is compiled like any other code.

- Every wasm function `highlight` can reach becomes a Blood function `f<index>`. Its locals are
  locals, and the operand stack is folded back into expressions.
- Linear memory is one `mut [u8]` slice, and the module's globals are the fields of `Globals`.
- Blood has no labelled breaks. A function's branches become a graph of blocks, and the graph is
  written back as nested `if`, `match` and `loop` from its dominator tree (Ramsey, "Beyond
  Relooper", 2022). A block several paths join follows a `loop { .. break }` they break out of; a
  jump out of more than one loop names its target in `go`, which each loop on the way checks.
- Every function entry and loop iteration spends one unit of `Globals.fuel`, as Rune's do. A trap
  (memory out of bounds, a division by zero, `unreachable`) spends all of it, and a function that
  finds none left returns, so a lexer that fails or never ends unwinds to `run`, which answers no
  highlights.

Only the instructions this module uses are known; another one stops the script.
"""
from pathlib import Path
import hashlib
import re
import struct
import sys

sys.setrecursionlimit(100000)

SHA256 = '522209e3b15305ec34483a671a7b6771f3597460aff473048b64dd7377f0c4d4'
FILE_BYTES = 90_000
RESULTS = {'i': 'u32', 'l': 'u64', 'v': 'simd<u8, 16>'}
ZERO = {'i': '0', 'l': '0', 'v': 'std.simd.u8x16.splat(0)'}
VALTYPE = {0x7f: 'i', 0x7e: 'l', 0x7b: 'v'}
# Imports 0 and 1 classify a character; the others are hooks for lexers written in JavaScript,
# which answer 0 when there are none.
IMPORTS = [b'is_id_start', b'is_id_continue', b'fence_language', b'fence_lex', b'lex_line']


class Reader:
    def __init__(self, data):
        self.data, self.at = data, 0

    def more(self):
        return self.at < len(self.data)

    def byte(self):
        self.at += 1
        return self.data[self.at - 1]

    def read(self, n):
        self.at += n
        return self.data[self.at - n:self.at]

    def number(self, signed=False):
        n = shift = 0
        while True:
            b = self.byte()
            n |= (b & 127) << shift
            shift += 7
            if b < 128:
                return n - (1 << shift) if signed and b & 64 else n

    def string(self):
        return self.read(self.number())

    def const(self):
        assert self.byte() in (65, 66)
        n = self.number(True)
        assert self.byte() == 11
        return n


class Module:
    def __init__(self, wasm):
        assert hashlib.sha256(wasm).hexdigest() == SHA256
        r = Reader(wasm)
        r.read(8)
        sec = {}
        while r.more():
            tag = r.byte()
            sec[tag] = Reader(r.string())
        r = sec[1]
        self.types = []
        for _ in range(r.number()):
            assert r.byte() == 0x60
            self.types.append(tuple(''.join(VALTYPE[b] for b in r.string()) for _ in range(2)))
        r = sec[2]
        self.funcs = []
        for name in IMPORTS[:r.number()]:
            assert (r.string(), r.string(), r.byte()) == (b'env', name, 0)
            self.funcs.append(r.number())
        r = sec[3]
        self.funcs += [r.number() for _ in range(r.number())]
        r = sec[6]
        self.globals = []
        for _ in range(r.number()):
            ty = VALTYPE[r.byte()]
            r.byte()
            self.globals.append((ty, r.const()))
        r = sec[7]
        self.exports = {}
        for _ in range(r.number()):
            name = r.string()
            r.byte()
            self.exports[name] = r.number()
        r = sec[9]
        self.table = {}
        for _ in range(r.number()):
            assert r.byte() == 0
            at = r.const()
            for i in range(r.number()):
                self.table[at + i] = r.number()
        r = sec[11]
        self.memory = bytearray(self.globals[self.exports[b'inputPtr']][1])
        for _ in range(r.number()):
            assert r.byte() == 0
            at = r.const()
            data = r.string()
            self.memory[at:at + len(data)] = data
        r = sec[10]
        self.bodies = {}
        for i in range(r.number()):
            self.bodies[len(IMPORTS) + i] = r.string()

    def sig(self, f):
        return self.types[self.funcs[f]]


class Value:
    """An expression not yet written: its text, type and what it reads. Types `b` and `m` are a
    `bool` and a lane mask, which become numbers only where the code needs a number."""

    def __init__(self, text, ty, reads=frozenset(), atom=False, const=None):
        self.text, self.ty, self.reads, self.atom, self.const = text, ty, reads, atom, const

    def __str__(self):
        return self.text

    def arg(self):
        return self.text if self.atom else f'({self.text})'


def number(n, ty):
    n &= 0xffffffff if ty == 'i' else 0xffffffffffffffff
    return Value(str(n), ty, atom=True, const=n)


def plain(v):
    """`v` as the wasm type it stands for."""
    if v.ty == 'b':
        return Value(f'bit({v})', 'i', v.reads, True)
    if v.ty == 'm':
        return Value(f'std.simd.boolx16.select_u8({v}, 255, 0)', 'v', v.reads, True)
    return v


def kept(v):
    """Whether `v` is already in a variable of its own that lasts past this block."""
    return re.fullmatch(r's\d+', v.text)


def typed(v):
    """`v` where nothing else says what type a literal has."""
    return f'{v}{RESULTS[v.ty]}' if v.const is not None else v.arg()


def truth(v):
    if v.ty == 'b':
        return v
    return compare(typed(v), ' != ', '0', v.reads)


NEGATED = {' == ': ' != ', ' != ': ' == ', ' < ': ' >= ', ' >= ': ' < ', ' > ': ' <= ', ' <= ': ' > '}


def negate(v):
    v = truth(v)
    if v.text.startswith('!') and v.atom:
        return Value(v.text[1:], 'b', v.reads, v.text.endswith(')'))
    if hasattr(v, 'parts'):
        a, op, b = v.parts
        return compare(a, NEGATED[op], b, v.reads)
    return Value('!' + v.arg(), 'b', v.reads, True)


def compare(a, op, b, reads):
    v = Value(a + op + b, 'b', reads)
    v.parts = (a, op, b)
    return v


class Node:
    """A basic block: statements, then one way on."""

    def __init__(self):
        self.code = []
        self.end = None

    def next(self):
        kind = self.end[0]
        if kind == 'jump':
            return [self.end[1]]
        if kind == 'if':
            return [self.end[2], self.end[3]]
        if kind == 'match':
            return [n for n in self.end[2]] + [self.end[3]]
        return []

    def retarget(self, f):
        e = self.end
        if e[0] == 'jump':
            self.end = ('jump', f(e[1]))
        elif e[0] == 'if':
            a, b = f(e[2]), f(e[3])
            self.end = ('jump', a) if a is b else ('if', e[1], a, b)
        elif e[0] == 'match':
            arms, rest = {}, f(e[3])
            for n, keys in e[2].items():
                if f(n) is not rest:
                    arms.setdefault(f(n), []).extend(keys)
            self.end = ('match', e[1], arms, rest) if arms else ('jump', rest)


class Label:
    def __init__(self, kind, target, height, result, slot):
        self.kind, self.target, self.height, self.result, self.slot = kind, target, height, result, slot


BINARY = {106: '+', 107: '-', 108: '*', 113: '&', 114: '|', 115: '^', 116: '<<', 118: '>>',
          125: '-', 126: '*', 131: '&', 132: '|', 133: '^', 134: '<<', 136: '>>'}
UNSIGNED = {70: ' == ', 71: ' != ', 73: ' < ', 75: ' > ', 77: ' <= ', 79: ' >= ',
            81: ' == ', 82: ' != ', 84: ' < ', 86: ' > ', 88: ' <= ', 90: ' >= '}
SIGNED = {72: ' < ', 74: ' > ', 76: ' <= ', 78: ' >= '}
LOADS = {40: ('i', 'load32'), 41: ('l', 'load64'), 45: ('i', 'load8'), 46: ('i', 'load16s'), 47: ('i', 'load16')}
STORES = {54: 'store32', 55: 'store64', 58: 'store8', 59: 'store16'}
LANES = {35: '==', 36: '!=', 39: '>', 42: '<=', 44: '>='}


class Function:
    def __init__(self, module, index, recursive):
        self.m, self.index, self.recursive = module, index, recursive
        self.params, self.result = module.sig(index)
        r = Reader(module.bodies[index])
        self.locals = self.params
        for _ in range(r.number()):
            n = r.number()
            self.locals += VALTYPE[r.byte()] * n
        self.assigned = set()
        self.vars = {}
        self.temps = 0
        self.calls = set()
        self.indirect = set()
        self.used_globals = set()
        self.read(r)

    def temp(self, v):
        """Works `v` out now, for use later in the same block."""
        v = plain(v)
        name = f't{self.temps}'
        self.temps += 1
        self.cur.code.append(['let', name, v.ty, v.text])
        return Value(name, v.ty, atom=True)

    def slot(self, ty):
        """A variable that lives across blocks."""
        name = f's{len(self.vars)}'
        self.vars[name] = ty
        return name

    def set(self, name, v):
        code = self.cur.code
        if code and code[-1][0] == 'let' and code[-1][1] == v.text:
            v = Value(code.pop()[3], v.ty)
        code.append(['set', name, plain(v).text])

    def forget(self, what):
        """Works out every waiting value that reads something `what` names, before it changes."""
        for i, v in enumerate(self.stack):
            if v.reads & what:
                self.stack[i] = self.temp(v)

    def settle(self):
        """Keeps waiting values in variables, as the block ends here."""
        for i, v in enumerate(self.stack):
            if v.const is None and not kept(v):
                v = plain(v)
                name = self.slot(v.ty)
                self.set(name, v)
                self.stack[i] = Value(name, v.ty, frozenset([name]), True)

    def pop(self):
        assert len(self.stack) > self.labels[-1].height
        return self.stack.pop()

    def number(self):
        return plain(self.pop())

    def jump_to(self, label):
        if label.result:
            v = plain(self.stack[-1])
            if label.kind == 'function':
                return
            if v.const is None and not v.atom:
                v = self.stack[-1] = self.temp(v)
            if v.text != label.slot:
                self.forget({label.slot})
                self.set(label.slot, self.stack[-1])
                self.stack[-1] = v if v.const is not None else Value(label.slot, v.ty, frozenset([label.slot]), True)

    def leave(self):
        """The node for returning from here."""
        n = Node()
        n.end = ('return', plain(self.stack[-1]) if self.result else None)
        return n

    def target(self, label):
        return self.leave() if label.kind == 'function' else label.target

    def result_type(self, r):
        b = r.byte()
        return '' if b == 0x40 else VALTYPE[b]

    def call(self, text, result):
        self.forget({'memory', 'globals'})
        if result:
            self.stack.append(self.temp(Value(text, result)))
        else:
            self.cur.code.append(['do', text])

    def read(self, r):
        self.start = self.cur = Node()
        self.stack = []
        self.labels = [Label('function', None, 0, self.result, None)]
        self.cur.code.append(['tick'])
        dead = 0
        while r.more():
            op = r.byte()
            if dead:
                if op in (2, 3, 4):
                    dead += 1
                elif op == 11 or (op == 5 and dead == 1):
                    dead -= 1
                if dead or op not in (5, 11):
                    self.skip(op, r)
                    continue
                self.cur = None
            if self.step(op, r):
                dead = 1

    def skip(self, op, r):
        if op in (2, 3, 4):
            r.byte()
        elif op in (12, 13, 16) or 32 <= op <= 36:
            r.number()
        elif op == 14:
            for _ in range(r.number() + 1):
                r.number()
        elif op == 17 or 40 <= op <= 62:
            r.number()
            r.number()
        elif op in (63, 64):
            r.byte()
        elif op in (65, 66):
            r.number(True)
        elif op == 252:
            r.read(2 if r.number() == 10 else 1)
        elif op == 253:
            if r.number() in (0, 11):
                r.number()
                r.number()

    def step(self, op, r):
        """Reads one instruction. True when what follows it can't run."""
        stack = self.stack
        if op in (2, 3):
            self.settle()
            result = self.result_type(r)
            target = Node()
            if op == 3:
                self.cur.end = ('jump', target)
                self.cur = target
                target.code.append(['tick'])
            self.labels.append(Label('loop' if op == 3 else 'block', target, len(stack), '' if op == 3 else result, self.slot(result) if result and op == 2 else None))
            self.labels[-1].keeps = result
        elif op == 4:
            c = truth(self.pop())
            if stack:
                c = truth(self.temp(c))
            self.settle()
            result = self.result_type(r)
            yes, no = Node(), Node()
            self.cur.end = ('if', c, yes, no)
            label = Label('if', Node(), len(stack), result, self.slot(result) if result else None)
            label.keeps, label.no = result, no
            self.labels.append(label)
            self.cur = yes
        elif op == 5:
            label = self.labels[-1]
            if self.cur:
                self.jump_to(label)
                self.cur.end = ('jump', label.target)
            del stack[label.height:]
            self.cur, label.no = label.no, None
        elif op == 11:
            label = self.labels[-1]
            if label.kind == 'loop':
                self.labels.pop()
                if self.cur is None:
                    del stack[label.height:]
                    return bool(self.labels)
                return False
            if self.cur:
                self.jump_to(label)
                self.cur.end = ('return', plain(stack[-1]) if self.result else None) if label.kind == 'function' else ('jump', label.target)
            self.labels.pop()
            if label.kind == 'function':
                return False
            if getattr(label, 'no', None):
                assert not label.result
                label.no.end = ('jump', label.target)
                label.target.reached = True
            del stack[label.height:]
            if label.result:
                stack.append(Value(label.slot, label.result, frozenset([label.slot]), True))
            self.cur = label.target
        elif op == 12:
            label = self.labels[-1 - r.number()]
            self.jump_to(label)
            self.cur.end = ('jump', self.target(label))
            return True
        elif op == 13:
            label = self.labels[-1 - r.number()]
            c = truth(self.pop())
            if label.result and label.kind != 'function':
                c = truth(self.temp(c))
                self.jump_to(label)
            elif any(v.const is None and not kept(v) for v in stack):
                c = truth(self.temp(c))
            self.settle()
            on = Node()
            self.cur.end = ('if', c, self.target(label), on)
            self.cur = on
        elif op == 14:
            at = self.number()
            labels = [self.labels[-1 - r.number()] for _ in range(r.number() + 1)]
            if labels[-1].result:
                at = self.temp(at)
                for label in dict.fromkeys(labels):
                    self.jump_to(label)
            nodes = {label: self.target(label) for label in labels}
            arms = {}
            for k, label in enumerate(labels[:-1]):
                if label is not labels[-1]:
                    arms.setdefault(nodes[label], []).append(k)
            rest = nodes[labels[-1]]
            self.cur.end = ('match', at, arms, rest) if arms else ('jump', rest)
            return True
        elif op == 15:
            self.cur.end = ('return', plain(stack[-1]) if self.result else None)
            return True
        elif op == 0:
            self.cur.code.append(['do', 'trap(mut g)'])
            self.cur.end = ('return', Value(ZERO[self.result], self.result) if self.result else None)
            return True
        elif op == 16:
            f = r.number()
            params, result = self.m.sig(f)
            args = [self.number() for _ in params][::-1]
            if f < 2:
                name = ('is_id_start', 'is_id_continue')[f]
                stack.append(Value(f'{name}({args[0]}, {args[1]}, mem)', 'b', self.reads(args) | {'memory'}, True))
            elif f < len(IMPORTS):
                stack.append(number(0, 'i'))
            else:
                self.calls.add(f)
                self.call(f'f{f}(' + ', '.join([str(a) for a in args] + ['mut mem', 'mut g']) + ')', result)
        elif op == 17:
            t = r.number()
            assert r.number() == 0
            self.indirect.add(t)
            params, result = self.m.types[t]
            at = self.number()
            args = [self.number() for _ in params][::-1]
            self.call(f'table{t}(' + ', '.join([str(at)] + [str(a) for a in args] + ['mut mem', 'mut g']) + ')', result)
        elif op == 26:
            self.pop()
        elif op == 27:
            c = truth(self.pop())
            b, a = self.number(), self.number()
            if c.text == a.text or a.text == b.text:
                stack.append(a)
            else:
                stack.append(Value(f'if {c} {{ {typed(a)} }} else {{ {typed(b)} }}', a.ty, self.reads([a, b, c])))
        elif op == 32:
            i = r.number()
            stack.append(Value(f'l{i}', self.locals[i], frozenset([f'l{i}']), True))
        elif op in (33, 34):
            i = r.number()
            name = f'l{i}'
            v = self.pop()
            if v.text != name:
                self.forget({name})
                self.assigned.add(i)
                self.set(name, v)
            if op == 34:
                stack.append(Value(name, self.locals[i], frozenset([name]), True))
        elif op == 35:
            i = r.number()
            self.used_globals.add(i)
            stack.append(Value(f'g.g{i}', self.m.globals[i][0], frozenset(['globals', f'g{i}']), True))
        elif op == 36:
            i = r.number()
            v = self.number()
            self.used_globals.add(i)
            self.forget({f'g{i}'})
            self.set(f'g.g{i}', v)
        elif op in LOADS or op == 253:
            self.lanes_or_load(op, r)
        elif op in STORES:
            r.number()
            offset = r.number()
            v, at = self.number(), self.number()
            self.forget({'memory'})
            self.cur.code.append(['do', f'{STORES[op]}({at}, {offset}, {v}, mut mem, mut g)'])
        elif op == 63:
            r.byte()
            stack.append(Value('pages(mem)', 'i', atom=True))
        elif op == 64:
            r.byte()
            self.call(f'grow({self.number()}, mem, mut g)', 'i')
        elif op == 252:
            sub = r.number()
            r.read(2 if sub == 10 else 1)
            n, b, a = self.number(), self.number(), self.number()
            self.forget({'memory'})
            self.cur.code.append(['do', f'{ {10: "copy", 11: "fill"}[sub]}({a}, {b}, {n}, mut mem, mut g)'])
        elif op == 65:
            stack.append(number(r.number(True), 'i'))
        elif op == 66:
            stack.append(number(r.number(True), 'l'))
        elif op != 1:
            self.arithmetic(op)
        return False

    def reads(self, values):
        return frozenset().union(*(v.reads for v in values))

    def lanes_or_load(self, op, r):
        stack = self.stack
        sub = r.number() if op == 253 else None
        if sub is None or sub == 0:
            if sub is None:
                ty, name = LOADS[op]
                r.number()
            else:
                ty, name = 'v', 'load128'
                r.number()
            offset = r.number()
            at = self.number()
            stack.append(Value(f'{name}({at}, {offset}, mem, mut g)', ty, at.reads | {'memory'}, True))
        elif sub == 11:
            r.number()
            offset = r.number()
            v, at = self.number(), self.number()
            self.forget({'memory'})
            self.cur.code.append(['do', f'store128({at}, {offset}, {v}, mut mem, mut g)'])
        elif sub == 15:
            v = self.number()
            byte = str(v.const & 255) if v.const is not None else f'{v.arg()}.to_u8()'
            stack.append(Value(f'std.simd.u8x16.splat({byte})', 'v', v.reads, True))
        elif sub in (83, 100):
            v = self.pop()
            if v.ty != 'm' and sub == 83:
                v = Value(f'{v.arg()} != std.simd.u8x16.splat(0)', 'm', v.reads)
            elif v.ty != 'm':
                v = Value(f'{v.arg()} >= std.simd.u8x16.splat(128)', 'm', v.reads)
            mask = Value(f'{v.arg()}.bitmask()', 'i', v.reads, True)
            stack.append(truth(mask) if sub == 83 else mask)
        else:
            b, a = self.pop(), self.pop()
            reads = self.reads([a, b])
            if sub in (78, 80, 81):
                if a.ty != b.ty:
                    a, b = plain(a), plain(b)
                stack.append(Value(f'{a.arg()} {"&|^"[(78, 80, 81).index(sub)]} {b.arg()}', a.ty, reads))
                return
            a, b = plain(a), plain(b)
            if sub == 39:
                a, b = (f'({v.arg()} ^ std.simd.u8x16.splat(128))' for v in (a, b))
            else:
                a, b = a.arg(), b.arg()
            if sub == 113:
                stack.append(Value(f'{a} - {b}', 'v', reads))
            else:
                stack.append(Value(f'{a} {LANES[sub]} {b}', 'm', reads))

    def arithmetic(self, op):
        stack = self.stack
        if op in (69, 80):
            stack.append(negate(self.pop()))
            return
        if op in (103, 104, 105, 167, 173):
            whole = self.pop()
            v = plain(whole)
            name = {103: 'leading_zeros', 104: 'trailing_zeros', 105: 'popcount', 167: 'to_u32', 173: 'to_u64'}[op]
            if v.const is not None:
                assert op in (167, 173)
                stack.append(number(v.const, 'i' if op == 167 else 'l'))
            else:
                stack.append(Value(f'{v.arg()}.{name}()', 'l' if op == 173 else 'i', v.reads, True))
                if op == 103:
                    stack[-1].zeros = whole
            return
        b, a = self.pop(), self.pop()
        reads = self.reads([a, b])
        if op == 118 and b.const == 5 and hasattr(a, 'zeros'):
            stack.append(negate(a.zeros))
            return
        if a.ty == b.ty == 'b' and op in (113, 114):
            stack.append(Value(f'{a.arg()} {"&&" if op == 113 else "||"} {b.arg()}', 'b', reads))
            return
        a, b = plain(a), plain(b)
        ty = a.ty
        if op in UNSIGNED:
            if a.const is not None and b.const is None and op in (70, 71, 81, 82):
                a, b = b, a
            stack.append(compare(typed(a), UNSIGNED[op], b.arg(), reads))
        elif op in SIGNED:
            x, y = (str(v.const - (v.const >> 31 << 32)) if v.const is not None else f'{v.arg()}.to_i32()' for v in (a, b))
            if a.const is not None:
                x += 'i32'
            stack.append(compare(x, SIGNED[op], y, reads))
        elif op in (110, 112):
            sign = '/' if op == 110 else '%'
            if b.const:
                stack.append(Value(f'{typed(a)} {sign} {b}', ty, reads))
            else:
                stack.append(Value(f'{"divide" if op == 110 else "remainder"}({a}, {b}, mut g)', ty, reads, True))
        elif op == 117:
            by = str(b.const & 31) if b.const is not None else f'{b.arg()}.to_i32()'
            stack.append(Value(f'({typed(a)}.to_i32() >> {by}).to_u32()', ty, reads, True))
        elif op in (119, 137):
            stack.append(Value(f'{typed(a)}.rotate_left({b})', ty, reads, True))
        else:
            sign = BINARY[op]
            if sign in ('+', '-') and b.const is not None and b.const >> (31 if ty == 'i' else 63):
                sign, b = '-' if sign == '+' else '+', number(-b.const, ty)
            if a.const is not None and b.const is not None and sign in '+-':
                stack.append(number(a.const + b.const if sign == '+' else a.const - b.const, ty))
                return
            if sign in ('<<', '>>') and b.const is not None:
                b = number(b.const & (31 if ty == 'i' else 63), ty)
            stack.append(Value(f'{typed(a)} {sign} {b.arg()}', ty, reads))

    def reachable(self):
        """The nodes in reverse postorder, numbered."""
        seen, order = set(), []
        work = [(self.start, iter(self.start.next()))]
        seen.add(self.start)
        while work:
            n, it = work[-1]
            for t in it:
                if t not in seen:
                    seen.add(t)
                    work.append((t, iter(t.next())))
                    break
            else:
                order.append(n)
                work.pop()
        order.reverse()
        for i, n in enumerate(order):
            n.order = i
            n.before = []
        for n in order:
            for t in dict.fromkeys(n.next()):
                t.before.append(n)
        return order

    def tidy(self):
        def through(n):
            while not n.code and n.end[0] == 'jump' and n.end[1] is not n:
                n = n.end[1]
            return n

        changed = True
        while changed:
            changed = False
            nodes = self.reachable()
            for n in nodes:
                n.retarget(through)
            nodes = self.reachable()
            for n in nodes:
                if n.end[0] == 'jump':
                    t = n.end[1]
                    if t.end[0] == 'return' and not t.code:
                        v = t.end[1]
                        if v and n.code and n.code[-1][0] == 'set' and n.code[-1][1] == v.text:
                            v = Value(n.code.pop()[2], v.ty)
                        n.end = ('return', v)
                        changed = True
                    elif len(t.before) == 1 and t is not self.start and t is not n:
                        n.code += t.code
                        n.end = t.end
                        changed = True
                        break
                elif n.end[0] == 'if':
                    _, c, yes, no = n.end
                    for t, other, op in ((no, yes, '||'), (yes, no, '&&')):
                        if t is n or t.code or t.end[0] != 'if' or len(t.before) != 1:
                            continue
                        _, c2, yes2, no2 = t.end
                        if op == '||' and other in (yes2, no2):
                            c2, rest = (c2, no2) if yes2 is other else (negate(c2), yes2)
                            n.end = ('if', Value(f'{group(c, "||")} || {group(c2, "||")}', 'b'), other, rest)
                        elif op == '&&' and other in (yes2, no2):
                            c2, rest = (c2, yes2) if no2 is other else (negate(c2), no2)
                            n.end = ('if', Value(f'{group(c, "&&")} && {group(c2, "&&")}', 'b'), rest, other)
                        else:
                            continue
                        n.end[1].joined = op
                        changed = True
                        break
                    if changed:
                        break
        for n in self.reachable():
            n.retarget(lambda t: copy_return(t) if t.end[0] == 'return' and not t.code else t)
        return self.reachable()

    def structure(self):
        nodes = self.tidy()
        idom = {self.start: self.start}

        def meet(a, b):
            while a is not b:
                while a.order > b.order:
                    a = idom[a]
                while b.order > a.order:
                    b = idom[b]
            return a
        changed = True
        while changed:
            changed = False
            for n in nodes[1:]:
                new = None
                for p in n.before:
                    if p in idom:
                        new = p if new is None else meet(p, new)
                if idom.get(n) is not new:
                    idom[n] = new
                    changed = True
        loops = {n: [] for n in nodes}
        for h in nodes:
            back = [p for p in h.before if p.order >= h.order]
            h.header = bool(back)
            if back:
                body, work = {h}, back
                while work:
                    n = work.pop()
                    if n not in body:
                        body.add(n)
                        work += n.before
                for n in body:
                    loops[n].append(h)
        for n in nodes:
            n.inside, n.after = [], []
            n.placed = len([p for p in n.before if p.order < n.order]) > 1
        for n in nodes[1:]:
            p = idom[n]
            left = [h for h in loops[p] if h not in loops[n]]
            if left:
                if n.end[0] == 'return' and not n.placed and len(n.code) < 3:
                    continue
                n.placed = True
                left[0].after.append(n)
            elif n.placed:
                p.inside.append(n)
        return self.tree(self.start)

    def tree(self, n):
        body = self.within(n, sorted(n.inside, key=lambda x: -x.order))
        if n.header:
            body = Tree('loop', n, body)
            for y in sorted(n.after, key=lambda x: x.order):
                body = Tree('block', y, body, self.tree(y))
        return body

    def within(self, n, ys):
        t = self.ending(n)
        for y in reversed(ys):
            t = Tree('block', y, t, self.tree(y))
        return t

    def ending(self, n):
        e = n.end
        if e[0] == 'jump':
            return Tree('code', n, self.branch(n, e[1]))
        if e[0] == 'if':
            return Tree('if', n, self.branch(n, e[2]), self.branch(n, e[3]))
        if e[0] == 'match':
            return Tree('match', n, *[self.branch(n, t) for t in e[2]], self.branch(n, e[3]))
        return Tree('return', n)

    def branch(self, n, t):
        if t.order <= n.order or t.placed:
            return Tree('exit', t)
        return self.tree(t)

    def write(self):
        tree = self.structure()
        self.gos = False
        lines, _ = Writer(self).put(tree, None, [])
        zero = ZERO[self.result] if self.result else None
        if lines[-1].startswith('return '):
            lines[-1] = lines[-1][len('return '):]
        elif lines[-1] == 'return':
            lines.pop()
        elif self.result:
            lines.append(zero)
        lines = without_unread(lines)
        text = '\n'.join(lines)
        used = set(re.findall(r'\b[lts]\d+\b', text))
        head, moved = [], []
        for i, ty in enumerate(self.locals):
            name = f'l{i}'
            if i < len(self.params):
                if i in self.assigned:
                    head.append(f'p{i}: {RESULTS[ty]}')
                    moved.append(f'let {name} = p{i}')
                else:
                    head.append((name if name in used else f'_{name}') + f': {RESULTS[ty]}')
            elif name in used:
                moved.append(f'let {name}: {RESULTS[ty]} = {ZERO[ty]}')
        for name, ty in self.vars.items():
            if name in used:
                moved.append(f'let {name}: {RESULTS[ty]} = {ZERO[ty]}')
        if self.gos:
            moved.append('let go: u32 = 0')
        lines = moved + lines
        out, depth = [], 1
        for line in lines:
            if line.startswith('}'):
                depth -= 1
            out.append('    ' * depth + line)
            if line.endswith('{'):
                depth += 1
        assert depth == 1
        args = ', '.join(head + ['mut mem: [u8]', 'mut g: Globals'])
        back = f' -> {RESULTS[self.result]}' if self.result else ''
        return f'@overflow(wrap)\npriv fn f{self.index}({args}){back} {{\n' + '\n'.join(out) + '\n}\n'


def without_unread(lines):
    """`lines` without the variables nothing reads; what a call or a load does stays."""
    while True:
        count = {}
        for line in lines:
            line = re.sub(r'^([lst]\d+) = ', '', line)
            for name in re.findall(r'\b[lst]\d+\b', re.sub(r'^let t\d+', '', line)):
                count[name] = count.get(name, 0) + 1
        out = []
        for line in lines:
            m = re.match(r'(?:let (t\d+): .*?|([ls]\d+)) = (.*)', line)
            if m and not count.get(m[1] or m[2]):
                if 'mem' in m[3]:
                    out.append(f'let _ = {m[3]}')
            else:
                out.append(line)
        if out == lines:
            break
        lines = out
    words = re.findall(r'\bt\d+\b', '\n'.join(lines))
    return [re.sub(r'\{ let (t\d+): [^=]+ = ', lambda m: '{ let _ = ' if words.count(m[1]) == 1 else m[0], line)
            for line in lines]


def group(v, op):
    """`v` as one side of `op`."""
    joined = getattr(v, 'joined', None)
    if joined and joined != op or not joined and (' || ' in v.text or ' && ' in v.text or v.text.startswith('if ')):
        return f'({v})'
    return v.text


def copy_return(t):
    n = Node()
    n.end = t.end
    return n


class Tree:
    """Nested code. `ends` holds the nodes a branch at its end goes to, and `leaps` those reached
    from anywhere else, which take a `break`."""

    def __init__(self, kind, node, *parts):
        self.kind, self.node, self.parts = kind, node, parts
        self.wrap = False
        if kind == 'exit':
            self.ends, self.leaps, self.depth = {node}, set(), 0
        elif kind == 'block':
            body, rest = parts
            self.ends, self.leaps = set(rest.ends), body.leaps | rest.leaps
            self.depth = max(body.depth, rest.depth)
            if body.kind == 'loop':
                self.ends |= body.ends
            elif node in body.leaps or body.depth > 6:
                self.wrap = True
                self.depth = max(2, rest.depth)
                self.ends |= body.ends | body.leaps
                self.leaps = set(rest.leaps)
            else:
                self.leaps |= body.ends
            self.ends.discard(node)
            self.leaps.discard(node)
        elif kind == 'loop':
            body, = parts
            self.ends, self.leaps, self.depth = (body.ends | body.leaps) - {node}, set(), 2
        else:
            self.ends = set().union(*(p.ends for p in parts))
            self.leaps = set().union(*(p.leaps for p in parts))
            self.depth = max([p.depth for p in parts], default=0) + (kind != 'code')


class Frame:
    """A Blood loop being written: where `break` and `continue` go."""

    def __init__(self, out, again):
        self.out, self.again, self.broke, self.escapes = out, again, False, {}


class Writer:
    def __init__(self, function):
        self.f = function

    def jump(self, t, fall, frames, hard=False):
        """The lines that go to `t`, and whether control falls off their end."""
        if t is fall and not hard:
            return [], True
        if frames:
            frame = frames[-1]
            if t is frame.out:
                frame.broke = True
                return ['break'], False
            if t is frame.again:
                return ['continue'], False
            frame.broke = True
            frame.escapes[t] = True
            self.f.gos = True
            return [f'go = {t.order}', 'break'], False
        raise AssertionError(f'f{self.f.index}: no loop to leave')

    def code(self, n):
        out = []
        for c in n.code:
            if c[0] == 'tick':
                zero = f' {ZERO[self.f.result]}' if self.f.result else ''
                out.append(f'if tick(mut g) {{ return{zero} }}')
            elif c[0] == 'let':
                out.append(f'let {c[1]}: {RESULTS[c[2]]} = {c[3]}')
            elif c[0] == 'set':
                out.append(f'{c[1]} = {c[2]}')
            else:
                out.append(c[1])
        return out

    def put(self, t, fall, frames):
        kind, n = t.kind, t.node
        if kind == 'exit':
            return self.jump(n, fall, frames)
        if kind == 'block':
            return self.block(t, fall, frames)
        if kind == 'loop':
            lines, frame = self.loop(t.parts[0], fall, n, n, frames)
            back = self.landings(frame, fall, frames)
            return lines + back[0], frame.broke and not back[2]
        lines = self.code(n)
        if kind == 'return':
            v = n.end[1]
            return lines + [f'return {v}' if v else 'return'], False
        if kind == 'code':
            more, falls = self.put(t.parts[0], fall, frames)
            return lines + more, falls
        if kind == 'if':
            return self.choice(lines, n.end[1], t, fall, frames)
        lines.append(f'match {typed(n.end[1])} {{')
        falls = False
        for keys, part in zip(list(n.end[2].values()) + ['_'], t.parts):
            more, on = self.put(part, fall, frames)
            falls |= on
            keys = ' | '.join(map(str, keys))
            lines += [f'{keys} => {{'] + more + ['}'] if more else [f'{keys} => {{}}']
        return lines + ['}'], falls

    def choice(self, lines, c, t, fall, frames):
        (yes, on), (no, off) = (self.put(p, fall, frames) for p in t.parts)
        if frames and fall and fall in (frames[-1].out, frames[-1].again):
            if not yes and len(no) > 3:
                yes, on = self.jump(fall, fall, frames, True)
            elif not no and len(yes) > 3:
                no, off = self.jump(fall, fall, frames, True)
        if not on and (off or len(yes) <= len(no)):
            return lines + self.when(c, yes) + no, off
        if not off:
            return lines + self.when(negate_joined(c), no) + yes, on
        if yes and no:
            return lines + [f'if {c} {{'] + yes + ['} else {'] + no + ['}'], True
        if yes:
            return lines + self.when(c, yes), True
        if no:
            return lines + self.when(negate_joined(c), no), True
        return lines, True

    def when(self, c, body):
        if len(body) == 1 and not body[0].endswith(('{', '}')):
            return [f'if {c} {{ {body[0]} }}']
        return [f'if {c} {{'] + body + ['}']

    def loop(self, body, out, again, fall, frames):
        frame = Frame(out, again)
        lines, falls = self.put(body, fall, frames + [frame])
        if again is None and falls:
            frame.broke = True
            lines.append('break')
        head = ['go = 0'] if frame.escapes else []
        return head + ['loop {'] + lines + ['}'], frame

    def landings(self, frame, fall, frames):
        """Sends on the jumps that left `frame` for somewhere further out: the lines, whether one
        of them goes where control falls anyway, and whether nothing falls past them."""
        lines, falls = [], None
        for t in sorted(frame.escapes, key=lambda x: x.order):
            more, on = self.jump(t, fall, frames)
            if on:
                falls = t
            elif len(more) == 2 and more[0] == f'go = {t.order}':
                lines.append(f'if go == {t.order} {{ break }}')
            else:
                lines += self.when(Value(f'go == {t.order}', 'b'), more)
        return lines, falls, False

    def block(self, t, fall, frames):
        body, rest = t.parts
        if body.kind == 'loop':
            lines, frame = self.loop(body.parts[0], t.node, body.node, body.node, frames)
        elif t.wrap:
            lines, frame = self.loop(body, t.node, None, t.node, frames)
        else:
            lines, _ = self.put(body, t.node, frames)
            more, falls = self.put(rest, fall, frames)
            return lines + more, falls
        back, skips, _ = self.landings(frame, fall, frames)
        more, falls = self.put(rest, fall, frames)
        if skips:
            more = [f'if go != {skips.order} {{'] + more + ['}']
            falls = True
        return lines + back + more, falls


def negate_joined(v):
    return Value(f'!({v})', 'b') if getattr(v, 'joined', None) else negate(v)


def recursive(calls):
    """The functions that can end up calling themselves."""
    out = set()
    for f in calls:
        seen, work = set(), list(calls[f])
        while work:
            x = work.pop()
            if x == f:
                out.add(f)
                break
            if x not in seen:
                seen.add(x)
                work += calls.get(x, ())
    return out


def main():
    rune = Path(sys.argv[1]) / 'rune-highlights'
    here = Path(sys.argv[2]) if len(sys.argv) > 2 else Path(__file__).parent
    m = Module((rune / 'vendor/highlights.wasm').read_bytes())
    # Rune turns off four lexers that never return on some text, here inside Markdown too.
    starts = struct.unpack_from('<20H', m.memory, 6976)
    for n in range(19):
        for i in range(6976 + starts[n], 6976 + starts[n + 1], n + 1):
            if m.memory[i] in (9, 80, 105, 143):
                m.memory[i] = 0
    first = m.exports[b'highlight']
    functions, work, tables = {}, [first], set()
    while work:
        f = work.pop()
        if f in functions:
            continue
        functions[f] = fn = Function(m, f, False)
        for t in fn.indirect:
            tables.add(t)
            fn.calls |= {x for x in m.table.values() if m.sig(x) == m.types[t]}
        work += fn.calls
    deep = recursive({f: fn.calls for f, fn in functions.items()})
    print(len(functions), 'functions,', len(deep), 'recursive')
    made = 'Generated by generate.py from @pierre/highlights 0.7.0 (Apache-2.0, see LICENSE.md): don\'t edit.'
    out = here / 'lexers'
    out.mkdir(exist_ok=True)
    for old in out.glob('*.blood'):
        old.unlink()
    texts, size = [], 0

    def flush():
        nonlocal texts, size
        if texts:
            (out / f'l{texts[0][0]:04}.blood').write_text(f'// {made}\nnamespace highlights\n\n' + '\n'.join(t for _, t in texts))
        texts, size = [], 0
    for f in sorted(functions):
        text = functions[f].write()
        if f in deep:
            text = nest(text, functions[f])
        if size + len(text) > FILE_BYTES:
            flush()
        texts.append((f, text))
        size += len(text)
    flush()
    used = sorted(set().union(*(fn.used_globals for fn in functions.values())))
    with (here / 'module.blood').open('w') as o:
        print(f'// {made}\nnamespace highlights\n', file=o)
        print('// The module\'s own globals, and what a run has left to spend.\npriv struct Globals {', file=o)
        print('    fuel: i64 = 0\n    depth: u32 = 0\n    short: bool = false', file=o)
        for i in used:
            ty, v = m.globals[i]
            print(f'    g{i}: {RESULTS[ty]} = {number(v, ty)}', file=o)
        print('}\n', file=o)
        for t in sorted(tables):
            params, result = m.types[t]
            args = ''.join(f'a{i}: {RESULTS[p]}, ' for i, p in enumerate(params))
            back = f' -> {RESULTS[result]}' if result else ''
            print(f'priv fn table{t}(at: u32, {args}mut mem: [u8], mut g: Globals){back} {{\n    match at {{', file=o)
            by = {}
            for at, f in sorted(m.table.items()):
                if m.sig(f) == m.types[t]:
                    by.setdefault(f, []).append(at)
            passed = ''.join(f'a{i}, ' for i in range(len(params)))
            for f, ats in by.items():
                print(f'        {" | ".join(map(str, ats))} => f{f}({passed}mut mem, mut g),', file=o)
            if result:
                print(f'        _ => {{\n            trap(mut g)\n            {ZERO[result]}\n        }}', file=o)
            else:
                print('        _ => trap(mut g)', file=o)
            print('    }\n}\n', file=o)
        text = ''.join(chr(x) if 32 <= x < 127 and x not in (34, 92) else f'\\x{x:02x}' for x in m.memory)
        print(f'// What memory starts as: the lexers\' own tables. The source goes after it.\npriv const MEMORY: [u8; {len(m.memory)}] = b"{text}"', file=o)
        print(f'\npriv fn start(mut mem: [u8], mut g: Globals) {{ f{first}(mut mem, mut g) }}', file=o)


def nest(text, fn):
    """A function that can reach itself counts how deep it is, so no source overflows the stack."""
    head, body = text.split('{\n', 1)
    name = f'f{fn.index}('
    inner = head.replace(name, f'd{fn.index}(') + '{\n' + body
    params = ''.join(f'a{i}, ' for i in range(len(fn.params)))
    args = ''.join(f'a{i}: {RESULTS[p]}, ' for i, p in enumerate(fn.params))
    back = f' -> {RESULTS[fn.result]}' if fn.result else ''
    out = f'priv fn {name}{args}mut mem: [u8], mut g: Globals){back} {{\n'
    zero = f' {ZERO[fn.result]}' if fn.result else ''
    out += f'    if deeper(mut g) {{ return{zero} }}\n'
    call = f'd{fn.index}({params}mut mem, mut g)'
    if fn.result:
        out += f'    let r = {call}\n    g.depth -= 1\n    r\n}}\n'
    else:
        out += f'    {call}\n    g.depth -= 1\n}}\n'
    return out + '\n' + inner


if __name__ == '__main__':
    main()
