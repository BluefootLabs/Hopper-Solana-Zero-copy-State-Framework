# Devnet evidence, 2026-12-03: the framework-comparison fixtures

Public devnet (`https://api.devnet.solana.com`), signer `4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn` (the
devnet-only payer and upgrade authority), source commit `553305d`. Every
transaction was fetched again at `finalized`, slots 528,884,136 to 528,884,657.

The programs are the seven sBPF v3 Hopper fixtures
`scripts/bench-framework-comparison.py` measures. Each local ELF was checked
against the SHA-256 `bench/framework-comparison/results/results.json` records
(built from a clean tree at `5ae9dd7`), deployed fresh, and dumped
from the cluster before the first transaction and after the last one
(`before-*-onchain.so`, `after-*-onchain.so`).

- Hello world, raw layer: `BLXKwQuyShYiEdfGKno1tvmJ1WpSMDX1hKDnfTnfacZW`, 592 bytes, SHA-256
  `ca5eb7d1dfc81b79cbdb107e384a5219e25b79b9a13efa26bbefccdff950181a`.
- Hello world, `#[program]`: `81gaDYPAq9reD5R9X23EcbmvkpWsmVZdgE2Uz9AT87e3`, 824 bytes, SHA-256
  `fdfc550244e89c0bd5af1be829c65bf20976cfc5685e8403da66ebea6c07c5a5`.
- PDA counter, raw layer: `5myM7GFCy2bpmWPmamRYDsv8rphhyqiGjZoiYv8jHqQG`, 4,880 bytes, SHA-256
  `e3702fe09ca9b1ed4c2a3c6e1d342615d72e6e5b6983321246b213dfce93e1f2`.
- PDA counter, address hashed: `HHFg5YkEcygjwzSWe43njMpAzG9ixxipFfLXLSURvQTF`, 4,776 bytes, SHA-256
  `8db3dd090c21bc3ac93a6c025423dfe8fe7797b833c7092a56a231b50c782361`.
- PDA counter, seeds on the account, canonical bump: `EnnWmiE7AVDb78byFYMLTz4rb4xi2c928BSoiwmAgRjx`, 5,168 bytes, SHA-256
  `0e683b2f4929937c514068ec9853cc8ae991ea6c2ae531f15ab6a308525f9e4c`.
- PDA counter, seeds on the account, any bump: `GbvnQstvfgJBnvNtv55DeS4rQAWSQ8AUnWHgMZbnTjWh`, 4,648 bytes, SHA-256
  `6b39da795b37d78ec16eb5a1e0ec442e4644bdf51178f9c3515d2f7a8561146e`.
- PDA counter, seeds on the account, any bump, balance quoted: `FSdbeqxzVUU5gNQBhL1A7zpiDJ72YVCVzzZvmLi16aYc`, 4,432 bytes, SHA-256
  `826600eed9d952151dc8730cc130e5bad4ac8730173daafc0f72d11db83ecd12`.

Hello runs once on each program. Each counter is created and incremented
twice, and its account is read back after every step. The refusals are
landed without preflight so each has a signature, and the account each one
names is compared before and after.

Three checks here need a cluster. A quoted balance one lamport below rent
exemption passes the program and is refused by the runtime when the
transaction ends (`counter-quoted-create-quote-short`). An address that was
sent lamports first is still created, and the payer adds only what is
missing (`counter-seeded-prefund`, then `counter-seeded-create`). A version 1
transaction runs the increment for the same compute units
(`counter-seeded-any-increment-v1`).

| Step | Devnet CU | Mollusk CU (results.json) |
|---|---:|---:|
| `hello-raw` | 105 | 105 |
| `hello-framework` | 113 | 113 |
| `counter-raw-create` | 1,480 | 1,480 |
| `counter-raw-increment-1` | 338 | 338 |
| `counter-raw-increment-2` | 338 | 338 |
| `counter-hashed-create` | 1,479 | 1,479 |
| `counter-hashed-increment-1` | 353 | 353 |
| `counter-hashed-increment-2` | 353 | 353 |
| `counter-seeded-create` | 1,508 | 3,160 |
| `counter-seeded-increment-1` | 185 | 185 |
| `counter-seeded-increment-2` | 185 | 185 |
| `counter-seeded-any-create` | 1,488 | 1,488 |
| `counter-seeded-any-increment-1` | 185 | 185 |
| `counter-seeded-any-increment-2` | 185 | 185 |
| `counter-seeded-any-increment-v1` | 185 | 185 |
| `counter-quoted-create` | 1,363 | 1,363 |
| `counter-quoted-increment-1` | 185 | 185 |
| `counter-quoted-increment-2` | 185 | 185 |

Hello, every increment and every creation that takes its bump from the
client cost what Mollusk measured for the same ELF. The canonical row is the
one that differs, and it should: that program searches for the bump, so
creation costs what the search costs for this payer under this program. Here
the first bump tried (255) is the canonical one and creation costs 1,508 CU.
Mollusk's payer pays 3,160.

What the run checked (from `receipt.json`):

- before the run: every deployed program equals the ELF results.json measured
- hello-raw: logged `Hello, Solana!`
- hello-raw hello: 105 CU, the Mollusk figure
- hello-framework: logged `Hello, Solana!`
- hello-framework hello: 113 CU, the Mollusk figure
- counter-raw create: 10 bytes, discriminator 0x01, bump 255, count 0, 355350 lamports
- counter-raw create: 1480 CU, the Mollusk figure
- counter-raw increment 1: 10 bytes, discriminator 0x01, bump 255, count 1, 355350 lamports
- counter-raw increment 1: 338 CU, the Mollusk figure
- counter-raw increment 2: 10 bytes, discriminator 0x01, bump 255, count 2, 355350 lamports
- counter-raw increment 2: 338 CU, the Mollusk figure
- counter-raw-increment-stranger: refused with {"InstructionError": [0, "InvalidSeeds"]}, account unchanged
- counter-hashed create: 25 bytes, discriminator 0x01, bump 254, count 0, 393975 lamports
- counter-hashed create: 1479 CU, the Mollusk figure
- counter-hashed increment 1: 25 bytes, discriminator 0x01, bump 254, count 1, 393975 lamports
- counter-hashed increment 1: 353 CU, the Mollusk figure
- counter-hashed increment 2: 25 bytes, discriminator 0x01, bump 254, count 2, 393975 lamports
- counter-hashed increment 2: 353 CU, the Mollusk figure
- counter-hashed-increment-stranger: refused with {"InstructionError": [0, "InvalidSeeds"]}, account unchanged
- counter-hashed-create-again: refused with {"InstructionError": [0, "AccountAlreadyInitialized"]}, account unchanged
- counter-seeded-create-below-canonical: refused with {"InstructionError": [0, "InvalidSeeds"]}, account unchanged
- counter-seeded: 329600 lamports sent to the counter's address before it exists, 146775 left for the payer to add
- counter-seeded create: 57 bytes, discriminator 0x5d, bump 255, count 0, stored authority is the payer, 476375 lamports
- counter-seeded create: 1508 CU on devnet, 3160 in Mollusk (creation reads the cluster's rent and bump)
- counter-seeded increment 1: 57 bytes, discriminator 0x5d, bump 255, count 1, stored authority is the payer, 476375 lamports
- counter-seeded increment 1: 185 CU, the Mollusk figure
- counter-seeded increment 2: 57 bytes, discriminator 0x5d, bump 255, count 2, stored authority is the payer, 476375 lamports
- counter-seeded increment 2: 185 CU, the Mollusk figure
- counter-seeded-increment-stranger: refused with {"InstructionError": [0, "InvalidSeeds"]}, account unchanged
- counter-seeded-create-again: refused with {"InstructionError": [0, "AccountAlreadyInitialized"]}, account unchanged
- counter-seeded-any create: 57 bytes, discriminator 0x5d, bump 253, count 0, stored authority is the payer, 476375 lamports
- counter-seeded-any create: 1488 CU, the Mollusk figure
- counter-seeded-any increment 1: 57 bytes, discriminator 0x5d, bump 253, count 1, stored authority is the payer, 476375 lamports
- counter-seeded-any increment 1: 185 CU, the Mollusk figure
- counter-seeded-any increment 2: 57 bytes, discriminator 0x5d, bump 253, count 2, stored authority is the payer, 476375 lamports
- counter-seeded-any increment 2: 185 CU, the Mollusk figure
- counter-seeded-any-increment-stranger: refused with {"InstructionError": [0, "InvalidSeeds"]}, account unchanged
- counter-seeded-any-create-again: refused with {"InstructionError": [0, "AccountAlreadyInitialized"]}, account unchanged
- counter-seeded-any create at a lower bump: 57 bytes, discriminator 0x5d, bump 252, count 0, stored authority is the payer, 476375 lamports
- counter-seeded-any increment in a version 1 transaction: 57 bytes, discriminator 0x5d, bump 253, count 3, stored authority is the payer, 476375 lamports
- counter-seeded-any increment in a version 1 transaction: 185 CU, the Mollusk figure
- counter-quoted-create-quote-zero: refused with {"InstructionError": [0, "AccountNotRentExempt"]}, account unchanged
- counter-quoted: a quote one lamport below the minimum is refused by the runtime, nothing is created
- counter-quoted create: 57 bytes, discriminator 0x5d, bump 253, count 0, stored authority is the payer, 476375 lamports
- counter-quoted create: 1363 CU, the Mollusk figure
- counter-quoted increment 1: 57 bytes, discriminator 0x5d, bump 253, count 1, stored authority is the payer, 476375 lamports
- counter-quoted increment 1: 185 CU, the Mollusk figure
- counter-quoted increment 2: 57 bytes, discriminator 0x5d, bump 253, count 2, stored authority is the payer, 476375 lamports
- counter-quoted increment 2: 185 CU, the Mollusk figure
- counter-quoted-increment-stranger: refused with {"InstructionError": [0, "InvalidSeeds"]}, account unchanged
- counter-quoted-create-again: refused with {"InstructionError": [0, "AccountAlreadyInitialized"]}, account unchanged
- after the run: every deployed program equals the ELF results.json measured

32 transactions, 12 of them refusals the run expected.

| Step | Signature | Slot | Result | CU |
| --- | --- | --- | --- | --- |
| `hello-raw` | `5FEd2dzvm2Y9bWPGKMxtKomT8EfRxBRdGtSR9iKD3vYsDuhVVqjXnZUab1Sysp6GETcDtg5ioqCnjSbnUyD5zejg` | 528,884,136 | ok | 105 |
| `hello-framework` | `u6n58uNEXgDW5LV3MFTKFDAGGXaRVZigd256WJAdE1NfBsUmd3URTgAgqX6QqQgP7VWm4bwqxtvGE1jWi8m3uaJ` | 528,884,144 | ok | 113 |
| `counter-raw-create` | `3XRF6dfsJGafkCuSAyGHNyKVLGLA1Y5xvUuH1puW3JrsKeHgRMFNncAPEDozp2ZT5qS56HL2NPaNEUayibmPtRSh` | 528,884,196 | ok | 1,480 |
| `counter-raw-increment-1` | `2uaGRascgQrEYwqaMj8JD3Rxt5gCRdzGaccGJyTcLbBTEheuufftEEwkrgYEgdQ5HjPoDPZAU9344UHRWgEof52N` | 528,884,204 | ok | 338 |
| `counter-raw-increment-2` | `5cNj8QSgf8hH4NSjRSvHyLFYSiKjqbQaUXU8V4zHScDzak6ibjCz1cdVBKvu3fRsuJh3wzE9hFoQBqs2Cpyx9AX4` | 528,884,212 | ok | 338 |
| `counter-raw-increment-stranger` | `ih4BWSKWMhMrh4F3fj5H33vffPYD2FaL63vQgXAZAh9hAdvUHfvBzNyhHQjfiLHazVdQCVqQ9h3VUEKr31d9wJJ` | 528,884,222 | `{"InstructionError": [0, "InvalidSeeds"]}` | 229 |
| `counter-hashed-create` | `4eh6AXnDdJDkRPrUWLNXxWpszgUfdbpoPdAJZ8Tn1yjNHLvp5sfSissDi1aTZN7Bg6U5va4UkYwhi4k2fuQfbb1x` | 528,884,236 | ok | 1,479 |
| `counter-hashed-increment-1` | `2M4Q6jr4D7o4cALBLbxyab62hx2wHzEWK1TNy4mrmWQTCYbQSDmMsWjPiR66NZM8Fx9vVgMQN1VTy1ZGJj1uR6Up` | 528,884,244 | ok | 353 |
| `counter-hashed-increment-2` | `4oHAEcWcqZydMBKjMXXu51bdkszwvnL9HixpC8Wxm2etpw7EwASPrxfYqku5f1uWDUv4HK8UdmhU7Qpg6a4Rastn` | 528,884,296 | ok | 353 |
| `counter-hashed-increment-stranger` | `2RiXgGBNCGVCT1BZyBGBiEr8KwtBGdjhu6CtiU7FSUHD9jXdkWqi9bSB5MG5iTfLRV6VPENEjaVUEUDWbQnw5vD2` | 528,884,304 | `{"InstructionError": [0, "InvalidSeeds"]}` | 238 |
| `counter-hashed-create-again` | `2m4UPNkuopEhb6svfUL6Kqep8w2ViXgS4E3fCTyPdg3r85Ry3kdkCxzYAyTrmnRBePV69MKm17RiEFJHKxHoJUzB` | 528,884,316 | `{"InstructionError": [0, "AccountAlreadyInitialized"]}` | 47 |
| `counter-seeded-create-below-canonical` | `1ZH3aXBT2rK7VDQBRVfnAdFhnGXekmtkDt22DuMaRxB86irEYHXx7ALnJU1UYHvLYDMrPcMMRqeyjrt7KMLffCK` | 528,884,328 | `{"InstructionError": [0, "InvalidSeeds"]}` | 430 |
| `counter-seeded-prefund` | `3i2CCf91C5HChbLi3bAjnGtD7Rvn128cCexn4LHqAD8y88dZY1YcgF11CWcfgBzhGpq4aYQtC3fbHqEhNPNJSLw6` | 528,884,341 | ok | 150 |
| `counter-seeded-create` | `4pBFEhn8QEtAeb96yKVdJyUAbpt3vpnJtojWArqgcXC9wHfCxDknpfvqwtbRZ8koQLEaeB9gybN7D8r3JhwPPntQ` | 528,884,346 | ok | 1,508 |
| `counter-seeded-increment-1` | `28JKayyuSTBUwAs6kKkdf2o85tBiSNksozF545z4FpShDGHamsViDA8nji1HKCFVHDoq2M78RPRxW1BTQsQP7KkH` | 528,884,396 | ok | 185 |
| `counter-seeded-increment-2` | `xU9bS7NJC4oo7sgzWh4xrBgsGcaBR9sgrotKSyRDkWnwUGYUEYG1uQvoo2QoMK5iN6UJdriwPodcyx5aijcMXoU` | 528,884,402 | ok | 185 |
| `counter-seeded-increment-stranger` | `2TwTqDLyu2B8arMEenWgqBkKTyStVAgF4iFa1Vu4GHSzWb6YAnxjDzSwNt95nDYpAVk4kgWgE9hwVpPULqFWxJcA` | 528,884,412 | `{"InstructionError": [0, "InvalidSeeds"]}` | 68 |
| `counter-seeded-create-again` | `4rCEi1sEDLtJ9s9NqSkDyMkyqyGTrkKRfAyZscY8AqtLQGYbwWmKRUkK9CVhoFu6yNJGAU8aHotdEmV6rbZVMqib` | 528,884,424 | `{"InstructionError": [0, "AccountAlreadyInitialized"]}` | 47 |
| `counter-seeded-any-create` | `BbTxR5KShSBTYU17Yctne5JqajWaApzeiHnmPkhRZ4UcxvAz2sphjuBiqxuaNqvyYo9Y6CRshf8LxHRUhc28BEe` | 528,884,437 | ok | 1,488 |
| `counter-seeded-any-increment-1` | `4HLTERYuC2awb59GcV1MSWbxMLv5eNRFVr4NJ4Fjyuj9zT7nWFPAWEHyY4Ty8HPz2TFvSHXCv3scEF9UpK8F1juV` | 528,884,444 | ok | 185 |
| `counter-seeded-any-increment-2` | `2nt2A1tMRjAoYKobo8st63h8mSNEiUr9fzV5khMuBpfB3bny81HuhGnbEWt2ETKcYcMCVVSNedagoKt63pgEtJ8Z` | 528,884,452 | ok | 185 |
| `counter-seeded-any-increment-stranger` | `5WkbS7S4TrLfi83t6Fn9SaBbtY7F8UbYpeWroFwRctZDXJ3QZrGFngg71eeNLBDxhh1f5LRDZfXKvkTZqbCSP6cB` | 528,884,504 | `{"InstructionError": [0, "InvalidSeeds"]}` | 68 |
| `counter-seeded-any-create-again` | `2wDKgyY3es7CfoUz7WttEZctobgSCKknr2QwQcMWkTxGmwv9mpzX69FL5QcAwD1DuGLkFR2h2H6iM8wXFpNp4RiG` | 528,884,527 | `{"InstructionError": [0, "AccountAlreadyInitialized"]}` | 47 |
| `counter-seeded-any-create-lower-bump` | `46khHVMf1GE3kCv1emARFButon1ZHATDJJHM87p6x2vBDKWkjZc9CHqRGxuxt173AkLwW5NnaWdDfu8nExtuWsAD` | 528,884,539 | ok | 1,488 |
| `counter-seeded-any-increment-v1` | `2UVtapbFPTZCd3m5yKdBRjhVivB6WjwAnFM59igWQwsDagEEHA7Q8bAMadu1VfSPz7izQ8SxR1iC6fvqSH1cQYny` | 528,884,544 | ok | 185 |
| `counter-quoted-create-quote-zero` | `22cJh9JRZbeL7g2LSN74XCK87yYSXqM6kLnfnQian8W1LT9zf7p3UmKZyHHFGShobcDgbJfWch2MeEq9TkMBvyP9` | 528,884,552 | `{"InstructionError": [0, "AccountNotRentExempt"]}` | 78 |
| `counter-quoted-create-quote-short` | `2nSsWjT5AZXu3zUYqjy86dQqahqnnxJ5h72KfRhgLqdug5CbMum4B2gMoJteo6WtW4tW7CQbowN6s1SxRZw4H5qo` | 528,884,566 | `{"InsufficientFundsForRent": {"account_index": 1}}` | 1,363 |
| `counter-quoted-create` | `21qsvzqAmtPnY3LD2QsWQnCjx5jR3nfW92BJZfrABTQ8NduL4rNkXiJ3ppWG5aNok7C3AR39v285Q2WQePcjDuFi` | 528,884,578 | ok | 1,363 |
| `counter-quoted-increment-1` | `2y1XLqU8uu1TUZhdM4aqZrhKvowAAscmFxWem6rG5bjJ39ULzhBvqeySbwPYgUNkcPN211N8G3SpsdQaNSqV6282` | 528,884,587 | ok | 185 |
| `counter-quoted-increment-2` | `8xRyAfVAoFtDTfWSjJnB9e2UL8wqf9W8BDJgRGm52dwALzf5TTpQAXkcV9SPNjpHNrVe9NRF3F9UxDp7CYNFbMN` | 528,884,593 | ok | 185 |
| `counter-quoted-increment-stranger` | `5xaY3cHvE1mix6n35NWrMpXcwKBpkDdi6B9ypKPkYzJZ9Q1WzuZaJy8hJLrcopDPLj5hXqzEbqmUcWafqDL2uwsG` | 528,884,644 | `{"InstructionError": [0, "InvalidSeeds"]}` | 68 |
| `counter-quoted-create-again` | `39UDodEARWQbdQJWJNY9dXfcghFRZE3vcYg8GFAi72rZyC4ywUhA4i3cvCD29uNaVn26aM6TEXwcXtZ1CZJnB6u8` | 528,884,657 | `{"InstructionError": [0, "AccountAlreadyInitialized"]}` | 49 |

`programs-after.json` is what the loader reported for each program once the run
had finished: the ProgramData address, the slot of the last deployment and the
upgrade authority. It is one reading taken afterwards, not a record that the
authority never changed.

`receipt.json` is the runner's own record; `SHA256SUMS` lists every file here.
