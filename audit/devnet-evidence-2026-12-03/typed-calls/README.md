# Devnet evidence, 2026-12-03: calls generated from a manifest

Public devnet (`https://api.devnet.solana.com`), signer `4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn` (the
devnet-only payer and upgrade authority), source commit `553305d`. Every
transaction was fetched again at `finalized`, slots 528,884,900 to 528,885,180.

The programs are `bench/typed-calls/desk` and `bench/typed-calls/client`.
The client calls the desk through the `cpi` module `declare_program!`
generates from the desk's manifest, and hands each result back as its own
return data, which this run reads from the finalized transaction.

- The desk, at the address the client declares: `AiBfWkJ5frntMhX8GqH8Ca1WdvtzobbfNBvuDtDac5Z3`, 4,456 bytes, SHA-256
  `6bd9b4aba2778a1585aec04861c4bf9f5921a646e3c5b65aaef77afa55e61854`.
- A second deployment of the desk: `GHmw6iaHqaJJTYu2Px9MTSF4oTpTnwagByEuXTBVeGeF`, 4,456 bytes, SHA-256
  `6bd9b4aba2778a1585aec04861c4bf9f5921a646e3c5b65aaef77afa55e61854`.
- The client: `L1MNn9RTqLm8Q8Erov7bMgXPXZPKBdfJtjXHfPSGPSx`, 22,208 bytes, SHA-256
  `80696a4e7e629e2392106c8471bdf2d39f5fcd886824ca948c9e7838fd2bbfef`.

The client's ledger `ES4feXP4jtqrX5t2yzRvfHJviJSeQw3AQVGBTWrv9ZDn` was created by the client itself and
then lent to two calls while it was held: read-only to one, released to one
that takes it writable.

What the run checked (from `receipt.json`):

- before the run: the desk, its second deployment and the client equal their local ELFs
- price: a u64 through a generated call: 3 x 14
- open-funded: a bool: the book holds lamports
- open-empty: a bool: the book holds none
- keeper: an address: the book's own
- terms: a struct read into the client's own type: lot 6 at price 42
- touch: a call that returns nothing
- pinned-other-deployment: `Program<'info, desk::Id>` given another deployment of the same code, refused with {"InstructionError": [0, "IncorrectProgramId"]}
- price-at: `invoke_on` calls the address it is given
- open-ledger: 24 bytes owned by the client, discriminator 7, empty, rent exact
- held: a held account lent to two calls: the quote plus the lamports the desk weighed
- held: the client wrote the quote into the ledger once it held it again
- tip-with-jar: an optional role filled in
- tip-without-jar: an optional role left out
- drifted-touch: the interface says a value comes back and the desk sets none, refused with {"InstructionError": [0, "InvalidAccountData"]}
- drifted-relay: the value was set by a program the desk called, refused with {"InstructionError": [0, "IncorrectProgramId"]}
- drifted-level: four bytes where eight are declared, refused with {"InstructionError": [0, "AccountDataTooSmall"]}
- drifted-flag: a byte that is not a bool, refused with {"InstructionError": [0, "InvalidAccountData"]}
- drifted-quote: eight bytes where four are declared, refused with {"InstructionError": [0, "InvalidAccountData"]}
- after the run: the desk, its second deployment and the client equal their local ELFs

17 transactions, 6 of them refusals the run expected.

| Step | Signature | Slot | Result | CU |
| --- | --- | --- | --- | --- |
| `price` | `41nbdn6iUUJ6QN2uo8q5mhYfcSV5vHdBUaYRYrnePiqGvyo3KpRcSuZAMTzuw6Dj43uwRSKdLZLwfjmE8h2x1S9g` | 528,884,900 | ok | 1,609 |
| `open-funded` | `4VtvSJzvYnJDpGM951KG8uk5KA6RtGGQjckTfiAVGBXBg6EeCfsBoYESjU411kHpyyFxmgdYmGpomwLt2FzXiXSz` | 528,884,948 | ok | 1,541 |
| `open-empty` | `3B2oMrpNU1Ks8Ahzha3cr9fXnL5Q7V3j6ekuafnQSNcXaQoYbyZJUZRT1MR5P91aDzWkxQA1Md7X7nBW5nsMAq1Z` | 528,884,956 | ok | 1,542 |
| `keeper` | `3H2J1BfGW8Tt8y9NJEhEsMTKqs7BRwRz1xNneDkPuhCbnWtVqhpvHVYXYgg9QTWyivCbMHjh2io5eUZcUavDRiq1` | 528,884,964 | ok | 1,557 |
| `terms` | `UrhYP4PqFC5Lyf2UscCKMX7TLipbw96ADMuCogCuVDdsP9zquvKyuRKBuUMBEj2R6ifxthUkvkM49CBh2vF8odA` | 528,884,970 | ok | 1,582 |
| `touch` | `3WPmPeJH5rHKXeCgsGZEm53obtf18gygdigPe3sZm9nYsKYZ3kLnHcH3zkSEoZ8AxLkM4LUXKm7QDBNrwFy3ZZbt` | 528,884,978 | ok | 1,191 |
| `pinned-other-deployment` | `2i1AaKBaeA6rHn8dcVkQ43cR3VrbiL2pSJm7CbA1dmEaJessvBaiKCimafnrVYEkC6tv7UurU1aYaiXoZQxas8AA` | 528,885,026 | `{"InstructionError": [0, "IncorrectProgramId"]}` | 62 |
| `price-at` | `wgcmgJZAWFtPui8bWgDjkqXHzdqUp2SjYXrJe4gvBDQKQbpNc3ncbDN66H1ca3yMZi7qPks7j5hV3uYzSJjSjrb` | 528,885,040 | ok | 1,597 |
| `open-ledger` | `4nnsnZhG2KtRKL3mhTcjWGxsSyp312aG3PESwe9ybmxZZPnsVif5Udbb7FjW9PncW3kXt6vaeSWM8fcunrWpFvCG` | 528,885,048 | ok | 1,392 |
| `held` | `3soFKrs5tKvMZai2yG2mAMXkGL41ADQTVooxsWzzALiWeL7Qxs5hQjx3vndGs7ys485susEn7dzqoyubSqoWPHZA` | 528,885,062 | ok | 3,067 |
| `tip-with-jar` | `5cYWSkPQpM24hjj653kPhBF4B2CJcnAitvbPpzCBzBePkgZmGJJ5swpkkBLiNQsGA7XZ5mLtRMQQox4FayWXemjF` | 528,885,070 | ok | 1,659 |
| `tip-without-jar` | `3WXEYqvUzdYGDWbR8PvcHwZAYpohfbwFVQokAiYcCM3JMzBjK2Ef2DGnX5vcFJnKDv9ttm9LCi4vYCC2BqSSRoCT` | 528,885,122 | ok | 1,668 |
| `drifted-touch` | `4Rhnbv5mqT1ePJ9PdqcJttmwSRH84mkGApSMgn6PGAkC45hBE4mS26XnuTJ32fSdjHJHnrPnhAwwXvCLMBR2UyQc` | 528,885,131 | `{"InstructionError": [0, "InvalidAccountData"]}` | 1,306 |
| `drifted-relay` | `3LsT73jAToRusLqSKtV5M87u7CcuErpnVA4CBF3Xu5ayQZWWZaRmiunpAfh3ahaZaUvEfEQy374KCWAgZNZeEVZy` | 528,885,142 | `{"InstructionError": [0, "IncorrectProgramId"]}` | 2,599 |
| `drifted-level` | `HzTgajSXjQKdo7ocExHgzMTQgwCsdYEwDFCt61bWQCw2zKDEoyVezs1YGra23ivba8vpyHmE3hpFxdQsm545grT` | 528,885,153 | `{"InstructionError": [0, "AccountDataTooSmall"]}` | 1,432 |
| `drifted-flag` | `29VsmuCNFJZ3vB9aYzsQkwXSJEgAPXsJM5uzAMwJeRCWyQEQaX5VVKsyT6xqxhWh4vJAF2jqffh9xnyeunDYLT45` | 528,885,169 | `{"InstructionError": [0, "InvalidAccountData"]}` | 1,435 |
| `drifted-quote` | `5mBjZxpkowJfmecJLXCvo6zEQNZnMUca4K4cLgWG7vTrwCv8vJycPNvBdAv6MKfW5izBqQVMvqE6xvAfWnq89z3U` | 528,885,180 | `{"InstructionError": [0, "InvalidAccountData"]}` | 1,499 |

`programs-after.json` is what the loader reported for each program once the run
had finished: the ProgramData address, the slot of the last deployment and the
upgrade authority. It is one reading taken afterwards, not a record that the
authority never changed.

`receipt.json` is the runner's own record; `SHA256SUMS` lists every file here.
