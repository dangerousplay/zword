# A32 golden vectors

`vectors.json.gz` holds 10,368 one-instruction cases: 216 A32 encoding forms, 6 words per form, 8 states per word. They were run on an ARM926EJ-S (ARMv5TE) under QEMU user mode. `src/emulate/arm32_golden.rs` lifts each word and evaluates its IR from the same state. Every exact lift must agree with the recorded result.

The forms are:

- data processing: all 16 opcodes, with and without `S`, with immediate, register-shift and register-register operands, plus conditional variants;
- multiplies: `mul`, `mla`, `umull`, `umlal`, `smull`, `smlal`;
- the ARMv5TE DSP instructions: `clz`, `qadd`, `smulxy`, and related forms;
- word and byte transfers: offset, pre-indexed and post-indexed, with immediate and register offsets;
- halfword, signed and doubleword transfers;
- `ldm`/`stm` in all four modes, with and without writeback;
- `swp` and `swpb`.

Register values mix uniform random words with edge values (0, 1, 0x7fffffff, 0x80000000, 0xffffffff, shift counts 31 to 33, …). Base registers point into the memory window.

## Format

The header records:

- the schema;
- the CPU (`arm926`) and the QEMU version;
- `code_address`: the instruction's address, so PC reads `code_address + 8`;
- the memory window's `memory_base` and `memory_size`;
- the number of cases dropped because they faulted.

Each case records:

- `form` and `word`;
- `in`: r0 to r14;
- `nzcv`: N=8, Z=4, C=2, V=1;
- `seed`: the memory window's initial bytes are the low bytes of successive xorshift32 states from this seed;
- `out`: the registers that changed, NZCV, the sticky Q flag, and the memory bytes that changed, as `[offset, byte]`.

## Regenerating

The vectors are reproducible byte for byte from:

- `runner/`: a static ARMv5TE runner. It maps the instruction at a fixed address, loads the state, runs the instruction, saves the state, and catches faults.
- `gen.py`: chooses words and states, runs them through the runner, and writes the file.

```sh
${ARMV5_GCC55_PREFIX}gcc -O1 -static -march=armv5te -marm \
    -o arm32-runner runner/runner.c runner/tramp.S
python3 gen.py ./arm32-runner vectors.json.gz        # needs qemu-arm-static on PATH
```

The vectors were built with:

- GCC 5.5.0 for `arm-buildroot-linux-uclibcgnueabi` (Buildroot 2018.02.7);
- `qemu-arm` 11.1.3;
- the default seed, 20261207.

The SHA-256 of `vectors.json.gz` is `20c844f68c7c94c0818c5c5b050855f430f8dc4c39375d998766626712e73e1b`. `--words-file` runs other instruction words, for example words taken from a binary under study, through the same runner.

## Reading the test

`cargo test --release arm32_golden -- --nocapture` prints one row per form with these counts:

- `agree`: the case agrees with the recorded result;
- `disagree`: the case disagrees, which fails the test and shows the differing state;
- `not exact`: the lift is partial or opaque;
- `unmodeled`: the evaluator stopped on an effect it does not model;
- `undefined flag`: the lift leaves a flag undefined.

Set `ZWORD_ARM32_GOLDEN_REPORT=path` to also write the table to a file. Q is recorded, but the evaluator does not model it yet.
