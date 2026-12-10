# What the framework costs over the raw tier

Re-measured on December 8, 2026 at commit `cf7b1ba` with a clean tree. The
point of the run is not a new number. It is to say exactly what the extra
compute units and bytes buy, so the next cut is aimed at a check that costs
more than it should rather than at the framework's margin.

## Provenance

- rustc 1.96.0 (ac68faa20 2026-05-25)
- cargo-build-sbf 4.5.0, platform-tools v1.57
- Mollusk 0.15.1, one run per instruction
- `scripts/bench-framework-comparison.py --out /tmp/base1`
- Treasury built alone with `cargo build-sbf --arch v3 --lto`

The committed table was built with cargo-build-sbf 4.4.0. Every row below
landed on the same number on 4.5.0, byte for byte where ELF hashes were
compared, so the toolchain bump moved nothing.

## What reproduced

| Row | Committed | This run |
|---|---:|---:|
| Hopper hello, raw tier | 105 CU, 1,232 B | 105 CU, 1,232 B |
| Hopper hello, framework | 113 CU, 1,464 B | 113 CU, 1,464 B |
| Hopper counter create, framework | 1,477 CU | 1,477 CU |
| Hopper counter update, framework | 350 CU | 350 CU |
| Hopper counter update, raw tier | 338 CU | 338 CU |
| Hopper counter update, stored seeds | 181 CU | 181 CU |
| Treasury, framework | 25,384 B | 25,384 B |

## The hello program, instruction by instruction

On sBPF v0 the successful raw path executes five disassembled instructions.
It loads the string pointer and length, calls the log syscall, sets the
return value and exits. The framework's successful path executes thirteen.
The four loads and four comparisons ahead of the same log check the following
conditions. The double-width immediate counts as one decoded instruction in both paths.

| Instruction | What it checks |
|---|---|
| load data length, branch on zero | an instruction with no discriminator is refused |
| load `data[0]`, branch on non-zero | only the handler the tag names runs |
| load account count, branch if it differs from one | the context's exact account count |
| load the account's signer flag, branch on clear | the `Signer` field |
| log, return zero, exit | the handler |

The successful paths differ by eight instructions and eight compute units. Four of the eight are
checks the raw tier does not make at all, and the other four are the loads
those checks read. There is no bookkeeping in the gap to remove.

## The counter update

The raw tier's account is 10 bytes and its update is 338. The framework's is
25 bytes and its update is 350. The 12 units cover the 16-byte header read
and its layout fingerprint, the exclusive hold, the arbiter that refuses a
second borrow or a close while the handler runs, and the write gate. The
raw tier does none of those, so the two numbers are not the same program
under the same rules. For a row where both tiers make the same checks, read
the stored-seed counter: 181 units, where the next lowest row in the table
is 338.

## What the off-chain lever does not do

`#[program(builders = false)]` on the treasury produced a byte-identical
program. The generated `ix` builders, the manifest descriptors and the
client helpers are already dropped by link-time optimization, because
nothing the program's entrypoint reaches names them. The 1,984-byte gap to
Pina's treasury is code in the ten dispatch paths, not metadata shipped
from the off-chain tier.

## Where the next cut has to come from

1. Treasury size, 25,384 against Pina's 23,400. The ten contexts generate
   their checks once per handler on purpose, so the gap is duplicated
   validation, and any fix has to keep the per-site bounds that make a
   shared context cheap to call.
2. `set_paused`, 83 against Quasar's 65. Hopper checks the header, takes
   the write gate and holds the borrow. Quasar's program does none of the
   three. Cutting this row means making one of those cheaper, not removing
   one.
3. `deposit`, 1,241 against Quasar's 1,217, and `init_treasury`, 1,454
   against 1,423 and 1,437. Both are dominated by the System CPI that every
   row pays.
4. The counter, hello and vault rows are at the floor the log syscall sets.
   Further gains there need a heavier workload where the checks Hopper
   makes are the ones the program would have written by hand anyway.

The December 8 performance PR benchmarks a later runtime at `c1605e1c`. Its default counter measured 340 CU per update, its canonical stored-seed counter measured 171 CU, and its treasury occupied 22,856 bytes. The table above records the earlier `cf7b1ba` build. [Later benchmark and toolchain](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/ce2092f2aeced2eb8d37f2fc285912117b5428cf/bench/framework-comparison/results/RESULTS.txt)
