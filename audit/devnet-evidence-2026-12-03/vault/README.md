# Devnet evidence, 2026-12-03: the SOL vault

Public devnet (`https://api.devnet.solana.com`), signer `4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn` (the
devnet-only payer and upgrade authority), source commit `553305d`. Every
transaction was fetched again at `finalized`, slots 528,886,612 to 528,886,962.

The program is `examples/hopper-vault`, deployed as `Fp5BvmyKBDSMm44MLKAbx7cRK8CFepwmgvv5p4YFNW4i`
(11,624 bytes, SHA-256 `fcdef2bdbc87af3feabfca0853ab5aada82287d2e71e11617494522685f9aa54`). The dump taken from the
cluster equalled the local ELF before the first transaction and after the
last one (`before-onchain.so`, `after-onchain.so`).

What this run shows: the SOL vault from the README behaves on a live
cluster as it does in the compiled tests. After every step the runner reads
the payer, the authority, both vaults, the outsider and the System program
and compares each with the exact state the step should leave.

A vault is created at a fresh address and at one that was sent lamports
first, where the authority adds only what rent still needs. A deposit and a
withdrawal move 1,000 lamports and the stored balance follows. Each refusal
lands without preflight, so it has a signature, and leaves every account as
it was: a second initialize, a zero amount, an unsigned authority, a
read-only vault, a stranger as authority, a withdrawal above the balance, a
deposit the authority cannot fund, and a deposit sent without the System
program.

19 transactions, 12 of them refusals the run expected.

| Step | Signature | Slot | Result | CU |
| --- | --- | --- | --- | --- |
| `fund-authority` | `AMExQhzj8McpHbCL33XikJiDuQjTFSTSeW4DCSE1A3a5jdKUXiRdoa3fXTjcJgFVjHTxmMZUcEAKXiB6Bdg4Lc3` | 528,886,612 | ok | 150 |
| `fund-outsider` | `3aQr6v61c5MpB9SYa8fSRhiQtDDxfzVZo32NGC7hEKBQEaSPMUF1w6ApzKYwUsbL1RNjhrzaxCMmrdsP4NzEJ9cd` | 528,886,621 | ok | 150 |
| `prefund-vault` | `4dMixdPPxBNuzDq6EMYyBV4ATCnYiXqr19j7fmjcp3JFzR2TxwnE9AsMGUj7EY8P9Ag5aT4f3VAWzGbWiRQFQcbP` | 528,886,632 | ok | 150 |
| `initialize` | `4TiSttZmYT2Bk6JkuFk331iyA8NiBioC42XCVL1mixpE1C3bkS4KaaJwWnY8QECtkiNECxfC6bi3C8pdtf3ufhcJ` | 528,886,723 | ok | 1,453 |
| `initialize-prefunded` | `2JJv3hRZVPFosBbq95SciJr9VCNVHj5R6LyLzHVLENw3b5s5gti3SPMEvkyqRSbTK5EPe6Lr83QrP1pDh5PXr6EP` | 528,886,732 | ok | 1,463 |
| `reinitialize` | `2FgbDnTGfZDxxmYuCg9dB5ZAkSrJy3dn6nqCW8tVKJAXx8Verk1GkNATgMKpYR5dJXjM49mDAkxmhoMfPXh3fhX6` | 528,886,740 | `{"InstructionError": [0, "AccountAlreadyInitialized"]}` | 89 |
| `deposit-zero` | `4mdWEVZy9NaxTq2eDZkkqavsPf69XqAfLsEC24shnXp6qRjjiW6C3db1gXv4tvRKMFQezbhngbgMVTXSVxfQ3oi1` | 528,886,753 | `{"InstructionError": [0, {"Custom": 6002}]}` | 171 |
| `deposit-unsigned` | `zQiqjrN4ADU2nG1iQGMdeNc6a1maxZQxDE2Nqyv8XcbRm8mjHfJozf1zSk2FfiXhjArewiUbANqmA35QeTtqoDk` | 528,886,766 | `{"InstructionError": [0, "MissingRequiredSignature"]}` | 98 |
| `deposit-readonly` | `2w5Z5yKDXfsf4198jxtSk4g2fTsqrfSvAvrhM66tW7Pa2SZ4msqQjvrJha4w2zGTa35g6GTg8cdcC9rauY5qLR7R` | 528,886,779 | `{"InstructionError": [0, "Immutable"]}` | 99 |
| `deposit-wrong-authority` | `4J9pG9girkZQonFRtB433K92EkbX7jfMiVRN4hsWKEWP7m3w4dik7otQoNLRV11dvNDaVXnj9pPEwLSmTiuJZB98` | 528,886,791 | `{"InstructionError": [0, "InvalidAccountData"]}` | 138 |
| `deposit` | `4YjLrm86KghRzngPcu2v9xVyenUxeoYdqWiKzzMoWEstTsLvk8aKokL4MbC2Nvi6FwB9sfa2ZDmaX1JB4k9acWmx` | 528,886,804 | ok | 1,505 |
| `withdraw-zero` | `29xfbbCvM42cNehMRQwNWhU3z33wjJZqD4sUZT4bFp5dJh52CowN25e91Cp82qWEQ5bT1iq1TBkohnBwbpQbJs5q` | 528,886,836 | `{"InstructionError": [0, {"Custom": 6002}]}` | 146 |
| `withdraw-unsigned` | `461TqB9TBVompphUkTXd32svBTEebNqzSjTj9eKhcAcJNJmcUBT8Jhzn7Tp6vAtBmxK67xot8Dkzp6btM4uPWZsH` | 528,886,848 | `{"InstructionError": [0, "MissingRequiredSignature"]}` | 87 |
| `withdraw-readonly` | `3avnM2UKPtWuNJBLgb5r19VvLFdsndzkMfR8cYpbMRtw7dsEYewSNitzhaBLrtDm1d7xEmTA6YVpvP3XMhTR7r2s` | 528,886,861 | `{"InstructionError": [0, "Immutable"]}` | 87 |
| `withdraw-wrong-authority` | `4Ay2akF9pBRHqdnntstcq3HmCVAXL2dLs77bf1ZKea5JucBUrKkM4sgdCdeQmCRL6dzGSeKREFugWv1jwunSPrcV` | 528,886,880 | `{"InstructionError": [0, "InvalidAccountData"]}` | 128 |
| `withdraw-over-balance` | `3SwKS3ALtF92P7qiQva5wRPLWdHVuvERCAHyrKgj76xKC3KXSTafbRy8KGvp6GDm1NnsUYpGyhV8wBfZ7h63DSnt` | 528,886,897 | `{"InstructionError": [0, {"Custom": 6001}]}` | 148 |
| `withdraw` | `2tM1k16fu6dgAeupt3NEUJJtaLBKHNYbL8mjMz23GpPuHftwohxqKAgAKLKXjbW79Ed5wTkgpm5fCwktpgoe4YXS` | 528,886,911 | ok | 198 |
| `deposit-insufficient-funds` | `2cLDDbtkaJCGBjuLPsiZknDZL33BpCbSkF7gFVi73dUf1foNxtCGrDyVjTNYu1nrT39nd5wtjiAV2sErRzosuzpV` | 528,886,918 | `{"InstructionError": [0, {"Custom": 1}]}` | 1,350 |
| `deposit-missing-system` | `3pw2EAXZ5JdAcETd6MUJ4vyzvyUg754yGfe2DJD88WpEWokoJkfqVcY4CMNo8vYNspuA1oNAVrW7R36fKGkM7d64` | 528,886,962 | `{"InstructionError": [0, "NotEnoughAccountKeys"]}` | 74 |

`programs-after.json` is what the loader reported for each program once the run
had finished: the ProgramData address, the slot of the last deployment and the
upgrade authority. It is one reading taken afterwards, not a record that the
authority never changed.

`receipt.json` is the runner's own record; `SHA256SUMS` lists every file here.
