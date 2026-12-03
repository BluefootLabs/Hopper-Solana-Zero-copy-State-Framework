# Devnet evidence, 2026-12-03: byte allowances

Public devnet (`https://api.devnet.solana.com`), signer `4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn` (the
devnet-only payer and upgrade authority), source commit `553305d`. Every
transaction was fetched again at `finalized`, slots 528,887,300 to 528,887,972.

The program is `examples/hopper-byte-allowance`, deployed as `AHBw3nNbUuwB3XnnmLqcqu3z5jzyKtuEtcXg8aG5e9mW`
(22,712 bytes, SHA-256 `7ec005f420977b44751fe6dcae5926ae7153dcfdb99c67f319f0ef56569d8ec6`). The dump taken from the
cluster equalled the local ELF before the first transaction and after the
last one (`before-onchain.so`, `after-onchain.so`).

What this run shows: per-delegate allowances kept as fixed cells in one
account, with every write checked against the cell's revision. After every
step the runner compares each account it touched with the exact state the
step should leave.

Creation is refused seven ways before it succeeds: an unsigned authority,
an unsigned book, a read-only book, the wrong System program, the payer
passed as the book, and instruction data that is one byte short or one byte
long. Each of the four cells is then consumed from, given a new limit and
spent to that limit. The refusals after that leave the book as it was: the
wrong delegate, a neighbouring cell's delegate, a stale revision, an amount
over the limit, a zero amount, a cell index out of bounds, the wrong admin,
a limit below what is already spent, an unsigned delegate, a read-only book,
the delegate passed as the book, malformed data, and a second initialize. A
limit change sent with an extra account still succeeds, which is the
documented behaviour of the bounded entrypoint.

40 transactions, 24 of them refusals the run expected.

| Step | Signature | Slot | Result | CU |
| --- | --- | --- | --- | --- |
| `fund-delegate0` | `VtpuqSjpzsAAjKGqyRUgpHeaj9rgNNa2AMuNFm49HoNUJzSGCUnPLvCqoVCZ5WGmKjbDXxUhJ28iNWnAbjaz5B4` | 528,887,300 | ok | 150 |
| `fund-delegate1` | `3UKSw3a87CfRxPDJtq8ASLpEhBVJuApLvjxqc35fB4pK1WzmfBkhd3nrWAwq2DpBX8NvWdgEUwRnUkY55sUxNQSE` | 528,887,340 | ok | 150 |
| `init-unsigned-authority` | `4F6GPajfXd7bZ7tnFdFBhD83tAj4ybczNqCNbts2cdfEB7fRSMtFtNDCU6AuTPsNpR2hzowVMxqZzyVR2DA8QLdL` | 528,887,348 | `{"InstructionError": [0, "MissingRequiredSignature"]}` | 128 |
| `init-unsigned-book` | `63EMgpjQZn7zZkd6d5vc7oPmo4E81QGodpYpMrZuHGofcsLXQHdc2eM3CK8VpB3scnthwaev4APtpQ8wwLCg1ff7` | 528,887,375 | `{"InstructionError": [0, "PrivilegeEscalation"]}` | 1,281 |
| `init-readonly-book` | `4ig1x73t5EEiJMzKUhkWcBv7xof6JdDU3rQXRXLYYUrXziajJVCMekE97MbJtJuLzMFPgobLnZ7CT7SDVf4SS8KT` | 528,887,388 | `{"InstructionError": [0, "Immutable"]}` | 126 |
| `init-wrong-system` | `5tN4WNGerHJPMrbkEE1dwCyucpqMqj2PkxuxQT8DuFKkU7LWLGjaov7n1TrpKuswT2CXkuiVmwdwBJX8ZzpjxMQf` | 528,887,400 | `{"InstructionError": [0, "IncorrectProgramId"]}` | 132 |
| `init-payer-book-alias` | `3Emzn1JiXDAXXrdzpZ9te7zoHEQuc9hmu2Wt8gvWM5BHZE6dHSmBCNLK3gtsYrGmgGcsYiuCuQqshzCynJYwuuAF` | 528,887,412 | `{"InstructionError": [0, {"Custom": 45058}]}` | 119 |
| `init-truncated` | `5bQLwkgQYZjYktmRYNB4C4fxjR185FGurjBXaEkw3F48jHjkqfez2CXkH9ANqJTEa6pajdcVqAgXcWh9xB2qHVXo` | 528,887,435 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 98 |
| `init-trailing` | `4H2f4XYDoGzz3i1WqYm1B3XRFYkG5cHfxNq1Coz1szCfkXmZ1DAZiYe3RKe3oVnRS8HZXENxHLfeVDpWSfCYxWGn` | 528,887,448 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 99 |
| `initialize` | `4t36s7urfNED8tEoUnvigw6ufkhe3YN8F9DXhzFmA2usBqsCd3NSBsifjuhvKiNpYpcZenHL9uNFSUVdfwtdAcPQ` | 528,887,468 | ok | 1,560 |
| `consume-0` | `5EfSQ9TxMK6DusM9ZS74LwdTFUyTfTU2MBw2dswzqJNEtGbUatsKnQWQQhoseEHmLXuWE1uWbMifsCrc7uyDQcb9` | 528,887,482 | ok | 803 |
| `limit-0` | `4PCCcnQCQXEdGXcdKY3M3sitjFtfkSEzHVyewXUEyXRit4b2bbUvT9nhvNdnmoVt8HF9Fa7mButpvHZ7p9p9wpWC` | 528,887,496 | ok | 777 |
| `exhaust-0` | `4avNScoXVdH62mZqFqCUbgdsLnCUZDRuFsTcVJd1d9T38dfcURAbwyNVuFL8AbLcZAAEmzxtkybu87KiuQEW5R2Q` | 528,887,505 | ok | 803 |
| `consume-1` | `32woRykEUL3rwhMCLaRUPKYyu2TbL99EMWjzmUz8sf2BFag2dZfttQhKDgtPnD1XpS4kjAMHtPXpqu7BkB93Xmqk` | 528,887,513 | ok | 803 |
| `limit-1` | `Fw2Up79w2zT4Lz6HgYunz13V197BGzVc26yv3cC6EeDb66u1YqwPEQscZiJYW6MTtLEyb9MidBkbNiUNb6VPA7R` | 528,887,520 | ok | 777 |
| `exhaust-1` | `2STCbj8u2S4QhqVpjjVEegFv5UPm37zgcHTeesYHC7w1W1eEoh2Jk6QamrLbQppDcm6YBQ7L3QEw3znRujwvwYMd` | 528,887,571 | ok | 803 |
| `consume-2` | `uf18dQxgcUuPN6N66HiusQbFp6Gdv1NsyaW49WajQWw51GjCvPn7FmbXTHgHkv63YCWrrWcpeBdpAFBDwGQkoxK` | 528,887,582 | ok | 803 |
| `limit-2` | `47bAfEqzJ63rRDDiXhgoXsKPaaA7eQzN65HD5q1zPhVTbBmFo8L6P7ZXuCaRdQVtVj2tDaB6Y4QvJ8wobmKi3yEG` | 528,887,596 | ok | 777 |
| `exhaust-2` | `LU2MXS32xa1GiveNrrjzjp5BfErHtJPaSfGvSgAyVhcE4XJL2BAb4LU3Uh9fqTy43PpY8nGnbaqpXeE2GhDP5Jr` | 528,887,622 | ok | 803 |
| `consume-3` | `2fz36fzgaaS8ShVu8xfsRynBnMr6byPX25b2ErMZTE3JN62zst8ZaGDnsHkS91XKAtCv7k9tmcvmihhRg3WhxXeu` | 528,887,642 | ok | 803 |
| `limit-3` | `38ohBFGob7dJfb9cSKNDuEPMexkK7pKAN1Fn159Lxyzm6buwBWGzHgE1rF9E6HYniU7k63PLzCzmYcscJgjqxfet` | 528,887,667 | ok | 777 |
| `exhaust-3` | `5neEBKhzi9QVALgfPtWDyRUjFcMeevxpCxqeTZd4WdBdPNZRAPBRtEnJoACCwUAPgKhtVhwHi7xmXdznRJfpvGWZ` | 528,887,676 | ok | 803 |
| `wrong-delegate` | `4eH33gAc2ZdFAU1W2PkecHtdJsJuB2kYxGNTHaKz6ZKfA554NcPTz7JdF2oJfERvYFgfHtYFVnvHTCsYCf9NmHad` | 528,887,703 | `{"InstructionError": [0, {"Custom": 7800}]}` | 361 |
| `neighbor-delegate-at-zero` | `5YGT9GHY4Q1xFyCjrsP1zkRmPsfdYvMRE8DRxQGr26WfpfwVY5h5WbvLSobHoPNKduDyqk5vihVC3na4x4myXrdF` | 528,887,732 | `{"InstructionError": [0, {"Custom": 7800}]}` | 361 |
| `neighbor-delegate-at-one` | `5pBVRHFQNQcFfM1ppgfGgWpn2ZqCk2tLMVG938cQNoErEDe76ZaofAkRvNHDFQwZZn43VrwV5qrwy5CddeTHDTqR` | 528,887,749 | `{"InstructionError": [0, {"Custom": 7800}]}` | 361 |
| `stale-revision` | `3vJcg1miJLLYiENDyKzaoB1r6UymsEmgekhUhADV8BR972mFCA3LjWZ2QkM6QEzJeWicd2JgQtw9JfeZoKKLhnxA` | 528,887,762 | `{"InstructionError": [0, {"Custom": 7801}]}` | 378 |
| `limit-exceeded` | `39m4FyH7z9tTcmQDASR8KfAZ8hByfXwL6gwLJDPWoGEUxgZwLa7gWuPKsknZUqeeE9vTsKrm8PYGwhmuHUXtwtfZ` | 528,887,781 | `{"InstructionError": [0, {"Custom": 7802}]}` | 402 |
| `zero-amount` | `2NXQw4Asp9BThPNZrDdrJ6wwu5K5j1bTXKzQf17gBJ7epdbwromgzYXcJkZ3aiYTqD4LZ1tG4S2vjt1d5dPVwk1J` | 528,887,804 | `{"InstructionError": [0, {"Custom": 7803}]}` | 327 |
| `out-of-bounds` | `5Hf7ffusL18isVUymAsHJiTLMNXBNrNxueigSJNSakpa51robTXod8esSvbDcxaGcAdJZAN2WCnaEEzCXM88Nbr9` | 528,887,821 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 328 |
| `max-selector` | `57SQbQXnEJ4mYDvPYk1fsftSMeeoDaML4TkqkZHRiEXx3Yfya4ngnKrqrSDGroezTqyVMuAUcAuxbh8b3SSd3hcE` | 528,887,846 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 328 |
| `wrong-admin` | `4VSpuKmaMrFh2JKn2Q3KRsHDxRukEHR2U6UeqUEvGPxrqgezWnfDxhmX7cMg7ybMCf4SvWoi3RotSivRoG47Pvcy` | 528,887,858 | `{"InstructionError": [0, "InvalidAccountData"]}` | 108 |
| `stale-admin-revision` | `Uk8XPah82SD72MM4T7tXhwH82qrkF1Shis22aC21LpEKfBjpUGPeq2kXRZaqpWB3WxUpb5V9Pofimq7UyhYmZAo` | 528,887,872 | `{"InstructionError": [0, {"Custom": 7801}]}` | 395 |
| `limit-below-spent` | `5p3xAAoKYzW3S423zBdBYDTzEpv4Z2RgvK8hUHJVyVi7ne3ZZZQFWUdwxDxiZZiqCUkNtriwRTf2vmGktMHmqnun` | 528,887,884 | `{"InstructionError": [0, {"Custom": 7804}]}` | 399 |
| `consume-unsigned-delegate` | `5TjwKS4RbVkCJuv6hmZVeT8wQFuPvJg3yZGSUaQ4GGWVvhzYWgie9hJjpzw44jYQYqYLoFXuqViKCS5oD3uiu7iq` | 528,887,897 | `{"InstructionError": [0, "MissingRequiredSignature"]}` | 56 |
| `consume-readonly-book` | `iC2wsy2iZwqo315toRENXuTpER9vRUfbg7o5YVFMY91r4rfGD8Jy6jctvsoifBp5KDUQ8StMBWXJAydzn5cZeV8` | 528,887,910 | `{"InstructionError": [0, "Immutable"]}` | 60 |
| `consume-delegate-book-alias` | `He27pP8URk6BzTBsCwj5UeSTTqpegeDJAP6VpDVojT9ESfHgjf84bxqZ4NjmqbJuxtB3kkVSdedLW5eKqQY4u51` | 528,887,923 | `{"InstructionError": [0, {"Custom": 7800}]}` | 361 |
| `consume-truncated` | `5rZHu7CE9K7vTWZtW3Fa84Cf4ooSHm8f5TFZBWoKJhwMjKkrYSooEoDaetuXPcXjcJpMrNvYpdr1PLaQBTAMX94p` | 528,887,936 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 46 |
| `consume-trailing` | `4ZEHzZ7BTMCvRmRhGZjgjVvn2EKu3epg4KsQcSWmn8ke9yhzbRh7xdh7SRpWigyncWhj1XwdckJXjCX7W23ycRjt` | 528,887,949 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 47 |
| `set-limit-extra-account` | `3PSaEeKx3XGEmHzKQGqcD6N5XQMR4hftStuyX8drkfC7caCowvpECZXQGeKy9o1dbkxDiyC1QNBpkoTY4KAsUhBt` | 528,887,962 | ok | 830 |
| `reinitialize` | `44GCCMhytgPP1bsgJeHVYFXR5Ru6KVQ2ZeRRZmeAJJa8EwTP8j3Pv29TLB8gMh9K6r5N6E8QHNdw5HUgRPZcQNfu` | 528,887,972 | `{"InstructionError": [0, "AccountAlreadyInitialized"]}` | 128 |

`programs-after.json` is what the loader reported for each program once the run
had finished: the ProgramData address, the slot of the last deployment and the
upgrade authority. It is one reading taken afterwards, not a record that the
authority never changed.

`receipt.json` is the runner's own record; `SHA256SUMS` lists every file here.
