#!/usr/bin/env python3
"""Generate A32 golden vectors: run instruction words on random states under
qemu-arm (ARM926EJ-S) and record the resulting registers, NZCV and memory.

usage: gen.py RUNNER OUT.json.gz [--words N] [--states N] [--seed N] [--words-file F]

RUNNER is runner/ built as a static ARMv5TE executable (see README.md).
--words-file takes extra instruction words, one hex word per line with an
optional form label after whitespace, instead of the built-in forms.
Faulting cases are dropped and counted.
"""
import argparse
import gzip
import json
import random
import struct
import subprocess
import sys

CODE_ADDRESS = 0x00A00004  # the instruction slot of the runner's trampoline
MEMORY_BASE = 0x00B00000
MEMORY_SIZE = 512
WINDOW_MID = MEMORY_BASE + 0x100
SPECIAL = [0, 1, 2, 0x7F, 0x80, 0xFF, 0x7FFF, 0x8000, 0xFFFF, 0x7FFFFFFF, 0x80000000,
           0x80000001, 0xFFFFFFFE, 0xFFFFFFFF, 31, 32, 33, 0x100]


def xorshift_bytes(seed, count):
    """Memory contents; src/emulate/arm32_golden.rs regenerates them the same way."""
    x, out = seed, bytearray()
    for _ in range(count):
        x ^= (x << 13) & 0xFFFFFFFF
        x ^= x >> 17
        x ^= (x << 5) & 0xFFFFFFFF
        out.append(x & 0xFF)
    return bytes(out)


class Form:
    """One instruction form: makes words, and the constraints on each state."""

    def __init__(self, name, make, memory=None):
        self.name, self.make, self.memory = name, make, memory


def reg(rng, exclude=(), allow_sp=False):
    choices = [r for r in range(15 if allow_sp else 13) if r not in exclude and r != 13] + (
        [13] if allow_sp and 13 not in exclude else [])
    return rng.choice(choices)


def cond(rng, conditional):
    return rng.randrange(14) if conditional else 14


# Data processing ----------------------------------------------------------------

DP = {0: "and", 1: "eor", 2: "sub", 3: "rsb", 4: "add", 5: "adc", 6: "sbc", 7: "rsc",
      8: "tst", 9: "teq", 10: "cmp", 11: "cmn", 12: "orr", 13: "mov", 14: "bic", 15: "mvn"}


def dp_form(opcode, s, operand, conditional):
    def make(rng):
        test = 8 <= opcode <= 11
        flags = 1 if test else s
        rd = 0 if test else reg(rng)
        rn = 0 if opcode in (13, 15) else reg(rng)
        if operand == "imm":
            op2 = (1 << 25) | (rng.randrange(16) << 8) | rng.randrange(256)
        elif operand == "reg":
            op2 = (rng.randrange(32) << 7) | (rng.randrange(4) << 5) | reg(rng)
        else:  # register-shifted register
            op2 = (reg(rng) << 8) | (rng.randrange(4) << 5) | 0x10 | reg(rng)
        return (cond(rng, conditional) << 28) | (opcode << 21) | (flags << 20) | (rn << 16) | (rd << 12) | op2, {}
    name = f"{DP[opcode]}{'s' if s and not 8 <= opcode <= 11 else ''}{'<c>' if conditional else ''} {operand}"
    return Form(name, make)


# Multiplies -------------------------------------------------------------------------

def mul_form(kind, conditional):
    def make(rng):
        c = cond(rng, conditional) << 28
        if kind in ("mul", "mla"):
            rd = reg(rng)
            rm = reg(rng, (rd,))
            rs, rn = reg(rng), reg(rng)
            a = 1 if kind == "mla" else 0
            return c | (a << 21) | (rd << 16) | ((rn if a else 0) << 12) | (rs << 8) | 0x90 | rm, {}
        op = {"umull": 4, "umlal": 5, "smull": 6, "smlal": 7}[kind]
        hi = reg(rng)
        lo = reg(rng, (hi,))
        rm = reg(rng, (hi, lo))
        rs = reg(rng)
        return c | (op << 21) | (hi << 16) | (lo << 12) | (rs << 8) | 0x90 | rm, {}
    return Form(f"{kind}{'<c>' if conditional else ''}", make)


def dsp_form(kind):
    def make(rng):
        rd, rn, rs, rm = reg(rng), reg(rng), reg(rng), reg(rng)
        x, y = rng.randrange(2), rng.randrange(2)
        if kind == "clz":
            return 0xE16F0F10 | (rd << 12) | rm, {}
        if kind in ("qadd", "qsub", "qdadd", "qdsub"):
            op = {"qadd": 0, "qsub": 1, "qdadd": 2, "qdsub": 3}[kind]
            return 0xE1000050 | (op << 21) | (rn << 16) | (rd << 12) | rm, {}
        if kind == "smulxy":
            return 0xE1600080 | (rd << 16) | (rs << 8) | (y << 6) | (x << 5) | rm, {}
        if kind == "smlaxy":
            return 0xE1000080 | (rd << 16) | (rn << 12) | (rs << 8) | (y << 6) | (x << 5) | rm, {}
        if kind == "smulwy":
            return 0xE12000A0 | (rd << 16) | (rs << 8) | (y << 6) | rm, {}
        if kind == "smlawy":
            return 0xE1200080 | (rd << 16) | (rn << 12) | (rs << 8) | (y << 6) | rm, {}
        if kind == "smlalxy":
            hi = reg(rng)
            lo = reg(rng, (hi,))
            return 0xE1400080 | (hi << 16) | (lo << 12) | (rs << 8) | (y << 6) | (x << 5) | rm, {}
        raise ValueError(kind)
    return Form(kind, make)


# Loads and stores -------------------------------------------------------------------

def word_transfer(kind, index, operand, conditional):
    """LDR/STR/LDRB/STRB. index: offset | pre | post."""
    size = 1 if kind.endswith("b") else 4
    load = kind.startswith("ldr")

    def make(rng):
        p, w = {"offset": (1, 0), "pre": (1, 1), "post": (0, 0)}[index]
        u = rng.randrange(2)
        rn = reg(rng, allow_sp=True)
        rt = reg(rng, (rn,) if index != "offset" or load else ())
        word = (cond(rng, conditional) << 28) | (1 << 26) | (p << 24) | (u << 23) | ((size == 1) << 22) \
            | (w << 21) | (load << 20) | (rn << 16) | (rt << 12)
        if operand == "imm":
            offset = rng.randrange(0, 64 // size) * size
            word |= offset
            return word, {"base": rn, "size": size}
        rm = reg(rng, (rn, rt))
        shift = rng.randrange(3)
        word |= (1 << 25) | (shift << 7) | rm
        return word, {"base": rn, "size": size, "index_reg": rm, "index_shift": shift}
    return Form(f"{kind}{'<c>' if conditional else ''} {index} {operand}", make)


def misc_transfer(kind, index, operand):
    """LDRH/STRH/LDRSB/LDRSH/LDRD/STRD."""
    load, sh, size = {"ldrh": (1, 1, 2), "strh": (0, 1, 2), "ldrsb": (1, 2, 1), "ldrsh": (1, 3, 2),
                      "ldrd": (0, 2, 8), "strd": (0, 3, 8)}[kind]

    def make(rng):
        p, w = {"offset": (1, 0), "pre": (1, 1), "post": (0, 0)}[index]
        u = rng.randrange(2)
        rn = reg(rng, allow_sp=True)
        if size == 8:
            rt = rng.choice([r for r in (0, 2, 4, 6, 8, 10) if r not in (rn, rn - 1)])
        else:
            rt = reg(rng, (rn,) if index != "offset" or not load else ())
        word = 0xE0000090 | (p << 24) | (u << 23) | (w << 21) | (load << 20) | (rn << 16) | (rt << 12) | (sh << 5)
        if operand == "imm":
            offset = rng.randrange(0, 8) * size
            word |= (1 << 22) | ((offset >> 4) << 8) | (offset & 0xF)
            return word, {"base": rn, "size": size}
        rm = reg(rng, (rn, rt, rt + 1 if size == 8 else rt))
        word |= rm
        return word, {"base": rn, "size": size, "index_reg": rm, "index_shift": 0}
    return Form(f"{kind} {index} {operand}", make)


def block_transfer(load, mode, writeback):
    def make(rng):
        p, u = {"ia": (0, 1), "ib": (1, 1), "da": (0, 0), "db": (1, 0)}[mode]
        rn = reg(rng, allow_sp=True)
        pool = [r for r in range(15) if r != 13 and not (writeback and r == rn)]
        if not load:
            pool = [r for r in pool if r != rn] if writeback else pool
        regs = rng.sample(pool, rng.randrange(1, 7))
        mask = sum(1 << r for r in regs)
        word = 0xE8000000 | (p << 24) | (u << 23) | (writeback << 21) | (load << 20) | (rn << 16) | mask
        return word, {"base": rn, "size": 4, "block": True}
    return Form(f"{'ldm' if load else 'stm'}{mode}{'!' if writeback else ''}", make)


def swap_form(byte):
    def make(rng):
        rn = reg(rng)
        rt = reg(rng, (rn,))
        rt2 = reg(rng, (rn,))
        return 0xE1000090 | (byte << 22) | (rn << 16) | (rt << 12) | rt2, {"base": rn, "size": 1 if byte else 4,
                                                                            "no_offset": True}
    return Form("swpb" if byte else "swp", make)


def apcs_form(name, base_reg, preindex, up, writeback, load, required, pc_slot):
    """An APCS frame transfer: `required` registers plus a random r4-r10 subset.

    A load that includes PC returns: `pc_slot` patches the loaded PC word
    with the trampoline's continuation (CODE_ADDRESS + 4), so the run goes on
    as if the instruction had fallen through.
    """
    def make(rng):
        extra = [r for r in range(4, 11) if rng.random() < 0.4]
        mask = sum(1 << r for r in set(extra) | set(required))
        word = (0xE8000000 | (preindex << 24) | (up << 23) | (writeback << 21) | (load << 20)
                | (base_reg << 16) | mask)
        constraints = {"base": base_reg, "size": 4, "apcs": True}
        if pc_slot:
            count = bin(mask).count("1")
            # The PC is the highest register: the last word of the block.
            constraints["pc_word"] = 4 * (count - 1) if up else -4
        return word, constraints
    return Form(name, make)


APCS_FORMS = [
    # push {..., fp, ip, lr, pc}: stmdb sp!, the APCS prologue.
    apcs_form("push apcs", 13, 1, 0, 1, 0, (11, 12, 14, 15), False),
    # ldm sp, {..., fp, sp, pc}: the APCS return.
    apcs_form("ldm sp apcs return", 13, 0, 1, 0, 1, (11, 13, 15), True),
    # ldm sp, {..., fp, sp, lr}: the APCS epilogue before a tail call.
    apcs_form("ldm sp apcs", 13, 0, 1, 0, 1, (11, 13, 14), False),
    # ldmdb fp, {..., fp, sp, pc}: the APCS return through the frame pointer.
    apcs_form("ldmdb fp apcs return", 11, 1, 0, 0, 1, (11, 13, 15), True),
]


def forms():
    out = []
    for opcode in DP:
        for s in ((1,) if 8 <= opcode <= 11 else (0, 1)):
            for operand in ("imm", "reg", "regshift"):
                out.append(dp_form(opcode, s, operand, False))
            out.append(dp_form(opcode, s, "reg", True))
    for kind in ("mul", "mla", "umull", "umlal", "smull", "smlal"):
        out += [mul_form(kind, False), mul_form(kind, True)]
    for kind in ("clz", "qadd", "qsub", "qdadd", "qdsub", "smulxy", "smlaxy", "smulwy", "smlawy", "smlalxy"):
        out.append(dsp_form(kind))
    for kind in ("ldr", "str", "ldrb", "strb"):
        for index in ("offset", "pre", "post"):
            for operand in ("imm", "reg"):
                out.append(word_transfer(kind, index, operand, False))
        out.append(word_transfer(kind, "offset", "imm", True))
    for kind in ("ldrh", "strh", "ldrsb", "ldrsh", "ldrd", "strd"):
        for index in ("offset", "pre", "post"):
            for operand in ("imm", "reg"):
                out.append(misc_transfer(kind, index, operand))
    for load in (0, 1):
        for mode in ("ia", "ib", "da", "db"):
            for wb in (0, 1):
                out.append(block_transfer(load, mode, wb))
    out += [swap_form(0), swap_form(1)]
    return out


def state_for(rng, constraints):
    regs = [rng.choice(SPECIAL) if rng.random() < 0.35 else rng.getrandbits(32) for _ in range(15)]
    if constraints.get("apcs"):
        # Room for a full block on either side of the base.
        regs[constraints["base"]] = WINDOW_MID + rng.randrange(-4, 4) * 4
        return regs
    if "base" in constraints:
        align = 8 if constraints["size"] == 8 else max(1, constraints["size"])
        base = WINDOW_MID + rng.randrange(-8, 8) * max(align, 4)
        regs[constraints["base"]] = base
        if "index_reg" in constraints:
            regs[constraints["index_reg"]] = rng.randrange(0, 8) * max(align, 1)
    return regs


def initial_memory(case):
    """The window's bytes: xorshift from the seed, then the case's patches."""
    memory = bytearray(xorshift_bytes(case["seed"], MEMORY_SIZE))
    for offset, word in case.get("patch", []):
        memory[offset:offset + 4] = struct.pack("<I", word)
    return bytes(memory)


def run(runner, cases):
    data = b"".join(struct.pack("<I15II", c["word"], *c["in"], c["nzcv"] << 28) + initial_memory(c)
                    for c in cases)
    proc = subprocess.run(["qemu-arm-static", "-cpu", "arm926", runner], input=data, capture_output=True, check=True)
    record = 4 + 64 + MEMORY_SIZE
    if len(proc.stdout) != record * len(cases):
        sys.exit(f"runner returned {len(proc.stdout)} bytes for {len(cases)} cases: {proc.stderr.decode()}")
    for i, c in enumerate(cases):
        raw = proc.stdout[i * record:(i + 1) * record]
        signal, *values = struct.unpack("<I15II", raw[:68])
        before = initial_memory(c)
        after = raw[68:]
        c["signal"] = signal
        c["out"] = {
            "regs": {str(r): values[r] for r in range(15) if values[r] != c["in"][r]},
            "nzcv": values[15] >> 28,
            "q": (values[15] >> 27) & 1,
            "memory": [[o, after[o]] for o in range(MEMORY_SIZE) if after[o] != before[o]],
        }
    return cases


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("runner")
    ap.add_argument("out")
    ap.add_argument("--words", type=int, default=6, help="words per form")
    ap.add_argument("--states", type=int, default=8, help="states per word")
    ap.add_argument("--seed", type=int, default=20261207)
    ap.add_argument("--words-file")
    args = ap.parse_args()
    rng = random.Random(args.seed)

    plan = []
    if args.words_file:
        for line in open(args.words_file):
            parts = line.split(None, 1)
            if parts:
                plan.append((parts[1].strip() if len(parts) > 1 else "external", int(parts[0], 16), {}))
    else:
        for form in forms():
            for _ in range(args.words):
                word, constraints = form.make(rng)
                plan.append((form.name, word, constraints))

    def add_cases(plan, rng):
        for name, word, constraints in plan:
            for _ in range(args.states):
                case = {"form": name, "word": f"{word:08x}", "word_int": word,
                        "in": state_for(rng, constraints), "nzcv": rng.randrange(16),
                        "seed": rng.getrandbits(32) | 1}
                if "pc_word" in constraints:
                    slot = case["in"][constraints["base"]] + constraints["pc_word"] - MEMORY_BASE
                    case["patch"] = [[slot, CODE_ADDRESS + 4]]
                cases.append(case)

    cases = []
    add_cases(plan, rng)
    if not args.words_file:
        # Forms added later draw from their own generator, so the cases
        # above keep their words and states.
        apcs_rng = random.Random(args.seed + 1)
        apcs_plan = []
        for form in APCS_FORMS:
            for _ in range(args.words):
                word, constraints = form.make(apcs_rng)
                apcs_plan.append((form.name, word, constraints))
        add_cases(apcs_plan, apcs_rng)
    for c in cases:
        c["word"] = c.pop("word_int")
    run(args.runner, cases)
    kept = [c for c in cases if c["signal"] == 0]
    for c in kept:
        c["word"] = f"{c['word']:08x}"
        del c["signal"]
    qemu = subprocess.run(["qemu-arm-static", "--version"], capture_output=True, text=True).stdout.splitlines()[0]
    doc = {"schema": 1, "cpu": "arm926", "qemu": qemu, "code_address": CODE_ADDRESS,
           "memory_base": MEMORY_BASE, "memory_size": MEMORY_SIZE, "faulted": len(cases) - len(kept),
           "cases": kept}
    # No file name or time in the gzip header: the output is reproducible.
    with open(args.out, "wb") as raw, gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as fh:
        fh.write(json.dumps(doc, separators=(",", ":")).encode())
    print(f"{len(kept)} cases ({len(cases) - len(kept)} faulted) in {len(set(c['form'] for c in kept))} forms")


if __name__ == "__main__":
    main()
