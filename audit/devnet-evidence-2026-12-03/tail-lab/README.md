# Devnet evidence, 2026-12-03: the tail lab

Public devnet (`https://api.devnet.solana.com`), signer `4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn` (the
devnet-only payer and upgrade authority), source commit `553305d`. Every
transaction was fetched again at `finalized`, slots 528,887,007 to 528,887,200.

The program is `examples/hopper-tail-lab`, deployed as `8B5nGZZ573hyg2wrpEhMWDRjPSDZGaBQerp1HCWJ5v1o`
(21,016 bytes, SHA-256 `4e95af86ee44b0294dbc309a8829b2a67bbec626abe43557d25b0f918a1b7980`). The dump taken from the
cluster equalled the local ELF before the first transaction and after the
last one (`before-onchain.so`, `after-onchain.so`).

What this run shows: the in-place tail setters and a `#[check]` value rule
on a live cluster. The runner keeps a model of each account's tail and
compares the account with it byte for byte after every instruction.

The reviewer list is filled to its bound in place and one more reviewer is
refused. The label and the body are rewritten shorter, to their longest, and
with multi-byte text. A rewrite with an empty body is refused, and one
signed by someone else is refused by `has_one`. A blob is written to its
longest, and a write and a creation with a tag outside the rule are both
refused with `Custom(6702)`, the first with the account unchanged and the
second with no account left behind.

15 transactions, 6 of them refusals the run expected.

| Step | Signature | Slot | Result | CU |
| --- | --- | --- | --- | --- |
| `init-note` | `DDrMdiuhYF4wL3R5Xb9kezy8JkgqCM4PQLeY4EGtFCJHs3BG74aNGn6VjHXvK5VarhhVfAR2H43dDYXxDSziq1o` | 528,887,007 | ok | 2,248 |
| `add-reviewer-0` | `4imKxwcLvcd926o1R8iEjuf5cizNGZji7z6Dcy5SjHS4qRRX6nbPbXFB2MVsxcKjuDmf8BqpP2NLXDnmd53jU75r` | 528,887,056 | ok | 426 |
| `add-reviewer-1` | `4kZbZtD8zqvVVD2F6fPKb5LdHu4SsrfjqixcZ2aGpcjuCxFS1QiT1cZyr1iZVrU5fhrZ4cVzxL4oeJPAk6rEtH8A` | 528,887,064 | ok | 431 |
| `add-reviewer-2` | `4x5eCFtd7qoprWnxmCbFqXpFNfVDuWB3TNGq8FHBzBsDiDctYXMCXv88y5DL16zKfaiKeCDrpqRiuCeeHxHpeBF4` | 528,887,075 | ok | 436 |
| `add-reviewer-when-full` | `5qduBzhPw8d4Pg1i41D4tTiH3L5ahdrW8EEMYZUUdTa1QEWyXXqUeRimR91FmofgHsnD7VELrtAKMAS62fxUr8QW` | 528,887,082 | `{"InstructionError": [0, "AccountDataTooSmall"]}` | 368 |
| `rewrite-note-shorter` | `wg2RZuqZWHvVwgSducxS3WSn5w4GuMZNE2TpszWCqWh3yf3pvobAQP6A7xunfq85ffJHjVqnJqCk3JUmB2uGMsj` | 528,887,094 | ok | 1,155 |
| `rewrite-note-longest` | `2rrcJoo2v5hFepvz6k5NefTwpnJMYNtP532VjpwVjBcoP8zFkXN6w8TX5eHcAaEfbQ2L3zoU7M7wTchA9kW6oXww` | 528,887,108 | ok | 1,198 |
| `rewrite-note-utf8` | `3JEPzc2WowioGjYpBT37VNvEfNXdWdZ6pFHHKj77VEViZj4kkeiFsizUJJSG2CSm8drrwWQXANEREkq23p24fbyH` | 528,887,116 | ok | 3,279 |
| `rewrite-note-empty-body` | `2tCmorJjFq7a8kbpjAER1dgQNxKz7EsheZXC1iYBU71ke2qUUiGVxpxrep1sHMJSgB1ztcNGzhQfmMLiyf2sBRNK` | 528,887,126 | `{"InstructionError": [0, {"Custom": 6700}]}` | 468 |
| `rewrite-note-by-stranger` | `31TY7tfHSBopa8PCgZ9y8v1RxtshmYW7h1eHraNoK86BCQzvrjvaj4wNnuEys2xzMv5UGWfbuwDf3UShGMNYgzwa` | 528,887,143 | `{"InstructionError": [0, "InvalidAccountData"]}` | 540 |
| `init-blob` | `4bXucPBdMXq9ASTSEAujaZebH9yNMjtwL3LJTVUSfJYrv6gqrGVNWvhsVUYEiimcPYfANZoRpmYbquF8t7kshwvi` | 528,887,156 | ok | 1,686 |
| `write-blob-longest` | `4UBn5G77jvXHVTG2666CfyqnodbAEVCrFe4wKXg4XXWAL87FU6FDG6LczmhnfCicwVukofuGh4w1H64fZn1MPCCK` | 528,887,165 | ok | 1,595 |
| `write-blob-tag-out-of-range` | `66464zxwTRfpqZ8EvjJNP3PWmg639Gv3Ns3BdWE3xSpA3mB5DPw7T7dAfiZPYNzToadsrSsdv2L9HH9yHCsNeBjB` | 528,887,172 | `{"InstructionError": [0, {"Custom": 6702}]}` | 323 |
| `write-blob-empty` | `CQhMGTvr5nv2eEnfsKX7NC1Qd5EJUteW3Ht7oYTR3EB3o3j3X9gxCQLmNKN9xznTafsLBWzWpYTgu35YS3CeVxj` | 528,887,186 | `{"InstructionError": [0, {"Custom": 6701}]}` | 274 |
| `init-blob-tag-out-of-range` | `3UsTbdZU7SYKhwdDWmGGmXRsgRefW1AW9jMrjgptYVNsTZ19gZoR4HVjcR4kyWkZYg7zt7FjccX4t4e3dssL9XRw` | 528,887,200 | `{"InstructionError": [0, {"Custom": 6702}]}` | 1,608 |

`programs-after.json` is what the loader reported for each program once the run
had finished: the ProgramData address, the slot of the last deployment and the
upgrade authority. It is one reading taken afterwards, not a record that the
authority never changed.

`receipt.json` is the runner's own record; `SHA256SUMS` lists every file here.
