# Devnet evidence, 2026-12-03: token accounts and mints created by `init`

Public devnet (`https://api.devnet.solana.com`), signer `4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn` (the
devnet-only payer and upgrade authority), source commit `553305d`. Every
transaction was fetched again at `finalized`, slots 528,885,273 to 528,886,519.

The program is `bench/token-init/program`, deployed fresh as `8VRdLcBWJx5P5Wq3UchfBfYmxS6qzkSmoVeLsL2ym2LW`
(43,928 bytes, SHA-256 `3269a82a504fb58c321e4fa3a8cad9153f7f1b254517eb6d921b52241b4a30ee`) and dumped from the cluster
before the first transaction and after the last one. Its handlers are empty:
every account below was created by the code `#[derive(Accounts)]` generates
for `init` and `init_if_needed`, when the context binds, against the SPL
Token, Token-2022 and Associated Token Account programs devnet runs.

Each created account was read back and compared field by field with what
creation should leave: the owning token program, the size, the exact rent,
the mint and holder, an empty balance, no delegate and no close authority,
and the Token-2022 extensions. Where the compiled tests edit an account's
bytes to stage a refusal, this run changes the account the way a holder can:
a delegate is approved, a close authority is set, an associated account is
handed to another owner, a mint authority is moved.

What the run checked (from `receipt.json`):

- before the run: the deployed program equals the local ELF byte for byte
- mint with 0 decimals: 82-byte mint under Tokenkeg, 0 decimals, authorities as declared, supply 0, extensions [], rent exact
- mint with 6 decimals: 82-byte mint under Tokenkeg, 6 decimals, authorities as declared, supply 0, extensions [], rent exact
- mint with 9 decimals: 82-byte mint under Tokenkeg, 9 decimals, authorities as declared, supply 0, extensions [], rent exact
- mint-unsigned: refused with {"InstructionError": [0, "MissingRequiredSignature"]}, account unchanged
- plain Token-2022 mint: 82-byte mint under TokenzQd, 6 decimals, authorities as declared, supply 0, extensions [], rent exact
- derived Token-2022 mint: 242-byte mint under TokenzQd, 6 decimals, authorities as declared, supply 0, extensions [3, 9, 12], rent exact
- extended-mint-again: existing account accepted unchanged, the payer paid only the fee
- token account at a signing address: 165 bytes under Tokenkeg, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- token account at a prefunded address: 165 bytes under Tokenkeg, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- vault-create-prefunded: 329600 lamports were there, the payer added the missing 424875
- vault-unsigned: refused with {"InstructionError": [0, "MissingRequiredSignature"]}, account unchanged
- vault-mint-of-other-program: refused with {"InstructionError": [0, "IncorrectProgramId"]}, account unchanged
- vault-exists: refused with {"InstructionError": [0, "AccountAlreadyInitialized"]}, account unchanged
- vault-program-slot: refused with {"InstructionError": [0, "IncorrectProgramId"]}, account unchanged
- ensured token account: 165 bytes under Tokenkeg, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- ensure-vault-existing: existing account accepted unchanged, the payer paid only the fee
- ensure-vault-other-mint: refused with {"InstructionError": [0, "InvalidAccountData"]}, account unchanged
- ensure-vault-other-holder: refused with {"InstructionError": [0, "IncorrectAuthority"]}, account unchanged
- ensure-vault-not-a-token-account: refused with {"InstructionError": [0, "AccountDataTooSmall"]}, account unchanged
- ensure-vault-delegate: refused with {"InstructionError": [0, "IncorrectAuthority"]}, account unchanged
- ensure-vault-revoked: existing account accepted unchanged, the payer paid only the fee
- ensure-vault-close-authority: refused with {"InstructionError": [0, "IncorrectAuthority"]}, account unchanged
- derived token account under token: 165 bytes under Tokenkeg, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- derived token account under token-2022: 165 bytes under TokenzQd, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- derived-wrong-address: refused with {"InstructionError": [0, "InvalidSeeds"]}, account unchanged
- derived-mint-of-other-program: refused with {"InstructionError": [0, "IncorrectProgramId"]}, account unchanged
- derived-not-a-token-program: refused with {"InstructionError": [0, "IncorrectProgramId"]}, account unchanged
- derived token account for the extended mint: 174 bytes under TokenzQd, mint and holder as declared, empty, no delegate or close authority, extensions [7, 13], rent exact
- ensured derived token account: 165 bytes under Tokenkeg, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- ensure-derived-existing: existing account accepted unchanged, the payer paid only the fee
- ensure-derived-other-holder: refused with {"InstructionError": [0, "IncorrectAuthority"]}, account unchanged
- ensure-derived-delegate: refused with {"InstructionError": [0, "IncorrectAuthority"]}, account unchanged
- ensure-derived-close-authority: refused with {"InstructionError": [0, "IncorrectAuthority"]}, account unchanged
- immutable-owner token account under token: 165 bytes under Tokenkeg, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- immutable-owner token account under token-2022: 170 bytes under TokenzQd, mint and holder as declared, empty, no delegate or close authority, extensions [7], rent exact
- associated token account under token: 165 bytes under Tokenkeg, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- associated token account at a prefunded address under token: 165 bytes under Tokenkeg, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- associated token account under token-2022: 170 bytes under TokenzQd, mint and holder as declared, empty, no delegate or close authority, extensions [7], rent exact
- associated token account at a prefunded address under token-2022: 170 bytes under TokenzQd, mint and holder as declared, empty, no delegate or close authority, extensions [7], rent exact
- associated-exists: refused with {"InstructionError": [0, "AccountAlreadyInitialized"]}, account unchanged
- associated-wrong-address: refused with {"InstructionError": [0, "InvalidSeeds"]}, account unchanged
- ensured associated token account: 165 bytes under Tokenkeg, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- ensure-associated-existing: existing account accepted unchanged, the payer paid only the fee
- ensure-associated-with-delegate: existing account accepted unchanged, the payer paid only the fee
- ensure-associated-wrong-address: refused with {"InstructionError": [0, "InvalidSeeds"]}, account unchanged
- ensure-associated-reassigned: refused with {"InstructionError": [0, "IncorrectAuthority"]}, account unchanged
- ensured associated Token-2022 account: 170 bytes under TokenzQd, mint and holder as declared, empty, no delegate or close authority, extensions [7], rent exact
- ensure-associated-token-2022-existing: existing account accepted unchanged, the payer paid only the fee
- associated token account, no program named: 165 bytes under Tokenkeg, mint and holder as declared, empty, no delegate or close authority, extensions [], rent exact
- associated-default-token-2022: refused with {"InstructionError": [0, "IncorrectProgramId"]}, account unchanged
- associated-rogue-program: refused with {"InstructionError": [0, "IncorrectProgramId"]}, account unchanged
- associated-unchecked-mint-of-other-program: refused with {"InstructionError": [0, "IncorrectProgramId"]}, account unchanged
- extended-mint-other-authority: refused with {"InstructionError": [0, "IncorrectAuthority"]}, account unchanged
- after the run: the deployed program equals the local ELF byte for byte

63 transactions, 24 of them refusals the run expected.

| Step | Signature | Slot | Result | CU |
| --- | --- | --- | --- | --- |
| `mint-0` | `Y7XHRxzu3txQKQjZJwaq348wz9hEfRL6p99sccVL6YFU1iqdN2akSiwSExvVewkeqrqqDqiFk1uMrLQUuNM7cZ8` | 528,885,273 | ok | 3,386 |
| `mint-6` | `3Kx9xcktfpx5jxdmmdMiUswTiY54R1HuPRNKSCAs8ADipZARZ3XWvaYAWMG9mV682hVJPYkyDtnDQAiUE6jsLSnw` | 528,885,325 | ok | 3,386 |
| `mint-9` | `4yefQjsLrA7uAJM9yMQDJ5aMXSgxhkyz5Un7ZNsH1xyvDLezVAGhFf6X6c7ocEnR9a7XbRfizUpgqqkHM6sWZDJu` | 528,885,332 | ok | 3,386 |
| `mint-unsigned` | `3FB96sivr685S8dZXcYhNimWbjzPG2wSFGKSP5MaqnpcfWvAkVJPcU3aiJSXiSfwWg3wAoMSGWpnJhN3kHJUG9tk` | 528,885,343 | `{"InstructionError": [0, "MissingRequiredSignature"]}` | 77 |
| `token-2022-mint-allocate` | `2e2YKAzsbe3yNrfADFT6UHdLMBVGGBBwd7fZSn5rUUhMG89Q6H38HN9VRTdbti6bTRab2pULnaen1riCdvhd5mHH` | 528,885,355 | ok | 150 |
| `token-2022-mint-initialize` | `5C3xTXqumrw2JtWWtXY1Hp2X2r2Yb2oFTFoUpRykvqt7gjrUeMZkdGUyydRcNqstVYzP1jRfG3aQJt2wXSrAyZwY` | 528,885,360 | ok | 1,254 |
| `extended-mint-create` | `3kEcDBqED1wvNDnXZ5jGa4NZrpNayZSr7g61PsXw4rn42aeVk6GqgMmw922RWemjpFfjX4mC377719D4khL1wajP` | 528,885,380 | ok | 14,452 |
| `extended-mint-again` | `4gBsoJoptnS8bdKq1TJpbdPTEZQffeynstUxmSRKHA4HUS4nP8HFxq6AqSc5JySNu2VpTSQemQXxHw2nXDGB7upf` | 528,885,392 | ok | 2,436 |
| `vault-create` | `4jPcuqvJj66TBaYN9uhVdig3ZHsBTieTb5CFnBfGwp3Ma191Wgfsx8w6igFQ933HrD6BUcr6QAgvtnwxVwZ18H1i` | 528,885,402 | ok | 2,804 |
| `vault-create-prefunded` | `JuESSwE6ABp2GBiqApzVwhdC71HHmupBJ8wiKz3raS2i9eXX9msNDCdTXkymTswHCdZSXJ1HMrodhRQtkN848Mz` | 528,885,464 | ok | 2,804 |
| `vault-unsigned` | `4VpVAKvd95B8eaFdzsMnwQ7Rgrhg5CoWDAErqdahM77r452kpfM6sSLunAUS5NK9a1SZMqoxESD4kmTUanRCHV61` | 528,885,475 | `{"InstructionError": [0, "MissingRequiredSignature"]}` | 67 |
| `vault-mint-of-other-program` | `5zTMxFaPjJQnLTdEHn2y2pGtxUz6C6BFGunV6WdDYPm7uMGynBf1uadV7EX6YWvQFUiE1ZYhELShB6XqMf7jgt9U` | 528,885,488 | `{"InstructionError": [0, "IncorrectProgramId"]}` | 131 |
| `vault-exists` | `63XBUWPX7QEymRdMUZYYQhT56czaLsbUkjgyT4XR8dmcSsgZJ9292KKLpSsAErD8txpcPGQi5N2pxWJsRZ4taxvK` | 528,885,500 | `{"InstructionError": [0, "AccountAlreadyInitialized"]}` | 65 |
| `vault-program-slot` | `Coe3djpJY3UCtKtaFLoMQkKDak6RktBvAZDfU4n3qNyVpj4hqfJ5goYHYXjjVEXucGB6La5bNqRaBphn9YvEEm3` | 528,885,516 | `{"InstructionError": [0, "IncorrectProgramId"]}` | 70 |
| `ensure-vault-create` | `43k7rovfXSy6mkXZH9T8bXUAGFTWQS6ku13FEDGF47Lt56TLrAtDgWUKHA5hTwWJgNMqXspCRrQmDL3x8d6sBZKZ` | 528,885,528 | ok | 2,805 |
| `ensure-vault-existing` | `2qbbT3AM9N41Ay6JfNyxbzJEEbkZZdTkFCFMsEPXqbmuT8YsMSgsdMFZRnuZ7cqMGvsYAuL9pQcYcv6PNvmccEdi` | 528,885,538 | ok | 195 |
| `ensure-vault-other-mint` | `5nC3sqnyiZ1pLEEu9df6ZwuUBCcw7i9FJszCVSqgHakhxJKnNBPBtgPtUKDatjRgTwaBFvwJvSRo17Wy959Npjsj` | 528,885,548 | `{"InstructionError": [0, "InvalidAccountData"]}` | 132 |
| `ensure-vault-other-holder` | `4USMszDNkEc2zHSs8C7Tm4iXFbnBzZSVrYXTYdAj2Snc9QansDEUYtyJYYu2wzLhm4zaR3bJA1tfGD93HacwWA4J` | 528,885,561 | `{"InstructionError": [0, "IncorrectAuthority"]}` | 146 |
| `ensure-vault-not-a-token-account` | `5W5b263m1L6zjbrEBikXHBqsuCV68EtpnYLXNBJkrASXVg8X865hURwuUeAdZUVxzgksdsdpTWv89joFioMLuiLc` | 528,885,573 | `{"InstructionError": [0, "AccountDataTooSmall"]}` | 119 |
| `ensure-vault-approve` | `5hJ8CfCuoFobXCaAyAmiQNGFcEfHi5JMbWHJQweZRfbmtbJW9LorYjUeVMcGuEtTWrUX5MXXJy8QoDNeJ6YDsppQ` | 528,885,586 | ok | 123 |
| `ensure-vault-delegate` | `5NXuzpTaFF2V7JceByjV2reTGWaSvrdcDuDkcXdjXajixNkKARE2CLRvUmXHtGqF6dYyt1uZNPy4K1yxf7UEtBZu` | 528,885,595 | `{"InstructionError": [0, "IncorrectAuthority"]}` | 158 |
| `ensure-vault-revoke` | `3ZPFZ8kbVL8bhtTH7WppQULUDrxdiqXGYQtHhV1nJUWGNjyWzUktETzb7con9NqsLtb2fbLKmfmcBvKrfZ3edpdQ` | 528,885,619 | ok | 102 |
| `ensure-vault-revoked` | `5DmbxZzB1S8ZEWftQaDbqVTXbMrrjLpL5mzhkEJGMQo15gXEgMfsVxihJR3zy3FxPD4H6x4grzbjTYy63zvq62jr` | 528,885,669 | ok | 195 |
| `ensure-vault-set-close-authority` | `nAAEYAoBiRo4rpL1iEUZ2rrf7DrnGc2pJBbqMMPWQYnd3BfKzdBjasaPYa7eXrh1TFfEBAPk7TioeSPZbUida4m` | 528,885,676 | ok | 133 |
| `ensure-vault-close-authority` | `4DjERm625TGYmodTA3nYXRpn54sNX3aRac1yrZVUjLQ656SL72KcRmy4w4Px34wZXYNAGeLjwAGHsfBEtn1cjs7Y` | 528,885,684 | `{"InstructionError": [0, "IncorrectAuthority"]}` | 160 |
| `derived-token-create` | `4PojkZpFHLzckAA7hzzRpg1yAwLZDjMpJTG6SogJF6DmAyLhbXxLZwzs3ZLD6VUJq5fTBon9hLobdgp4rUpmFoNw` | 528,885,696 | ok | 3,213 |
| `derived-token-2022-create` | `5uNipgGfrL9swnCJzRcJ8XDsqFJPjC2zNaAK9X4UyChBxVn3geSLgsdAZYBe5ca2H1uH85Smi3S7B79JKF3rTQ9U` | 528,885,705 | ok | 4,502 |
| `derived-wrong-address` | `24TWpS9hoLsTxeQ2C6VVzfxq4jWzSn2mm8hgQ7Wn22RKv4bRUsDbbYZdqHZ8kDMX8mBEvt4Q1D1eu5zbaXCKSpoL` | 528,885,766 | `{"InstructionError": [0, "InvalidSeeds"]}` | 750 |
| `derived-mint-of-other-program` | `3zYYhhCtbM6hCSSXN7Dt67WP8Wa6judpgd5ybR5Cgkdf4WrwxuypSNdkA3z7zP3sHzYh8GbsKiPWwQenZVgHzdHB` | 528,885,777 | `{"InstructionError": [0, "IncorrectProgramId"]}` | 865 |
| `derived-not-a-token-program` | `4gtvizuRmuNT1GfGLUwV822KYMQdTfX4t8kFKAcFe4sZ3JX2dA7ykNqS4LXd14AZHrFg344QXnPU7pLkETeMrkuq` | 528,885,790 | `{"InstructionError": [0, "IncorrectProgramId"]}` | 766 |
| `derived-extended-create` | `2c4R7jyGg2dVHzeKW7m6Ae1R4jPzcXwFgJApt96qQKpeSwohpnQgbC54u7Nb6f6LK69eDLqpfDyra68vdzJEhWXs` | 528,885,802 | ok | 9,580 |
| `ensure-derived-create` | `5rQq2L8rL39gFWtrRgn7WirA6Rb9XdbvLFNFHzraBZryHktAj8WPgWPfxzDyUj5xnxDt4QM71pHfGvaQ2CvQ5hTL` | 528,885,812 | ok | 3,215 |
| `ensure-derived-existing` | `2ncGyHDtGZ6TRJ7NUQprN9Mv7K6zZ13JNxFG2q8oFvjWjXwPD61G9aVC4Ai8g5vpYcHNrv694ksGdssU9YC8CnT7` | 528,885,823 | ok | 589 |
| `ensure-derived-other-holder` | `sVszb1sEdjVE6tu7YHAGDc1BzzbEEfDAne8SeTv9vKxeCkRKdzfGcWjTztAxUbXngd31fY9keuv2ttD55j1qv94` | 528,885,833 | `{"InstructionError": [0, "IncorrectAuthority"]}` | 529 |
| `ensure-derived-approve` | `3W2VZArMy1dWFFoehwob3XCo7VKjNRTXzGJkPVbZkdB3sFktWepHGxJBQoPkaM3GPc3TtjwmqnGSwiJyT1WYgUTn` | 528,885,851 | ok | 123 |
| `ensure-derived-delegate` | `47yMiuVthnnthJoLYBg3JxP2zSymxRAHWWt4dGWbWAvnmarMbTEkMhxGvSmFzf1WMDNts9ss5bxYvvE2dh6k5hqP` | 528,885,860 | `{"InstructionError": [0, "IncorrectAuthority"]}` | 541 |
| `ensure-derived-revoke` | `4Rfxys4CagDGPZtzTHnqiSEefPtWXieuJV2wzUHWTidFYcdENG9PdEfnmU19oVsTmmghqi4Y73Siqszhc3soytm4` | 528,885,872 | ok | 102 |
| `ensure-derived-set-close-authority` | `2ACa5vbDSSix8LyeRkMSdeifrmXEtQJFA2P7ujss1KA158ZTERp8PZmRDPWWQVse2AseX6bT3Y6LGh5RaCCLXYHH` | 528,885,898 | ok | 133 |
| `ensure-derived-close-authority` | `P1SRt96oDmcvTN7Pbpa8NiB1ArknQQ9B9X8JjHFEFim2hsoR2VWKri5T2fj8mKSU52oSHeZtWeXLHgDewhM38x8` | 528,885,911 | `{"InstructionError": [0, "IncorrectAuthority"]}` | 543 |
| `immutable-token-create` | `2HA51NkXPTo6oUkGWZEmLtj3bqKotKaG5aHyvzXgmpvFccTqYSfbS8VFYpTnJz6R54XkorZFKbrK6cW3mPMeJXP` | 528,885,933 | ok | 3,870 |
| `immutable-token-2022-create` | `4CJ1ss7mUhMFAfN4SJvvRkLCCy4BGrGiSAAPP1h6ySJ57LvehT58uFFqSWnSrjefe88JnfiXE28NmP3xoV4dHcVg` | 528,885,942 | ok | 7,888 |
| `associated-token-create` | `S5Y3iZeLeqB324i62Uwahes78FYwwgnpcMxGDEWk2Psnj242x2aDp4Zt2ijjAB4Cp6gByLFAXF41189AKfP6EZE` | 528,885,951 | ok | 16,432 |
| `associated-token-create-prefunded` | `5ZiNpEJ28N3e7bRjg66RvMHfqHGs3FpVmWszAsUga1PyribfiRkU8Zxi2VWXdSdvYibwyUKCZBdJ1gN1i95Y8sJR` | 528,886,008 | ok | 18,013 |
| `associated-token-2022-create` | `5z6phff1FWFUHU4rSRAxHmDCn1gVk1GzctP9ZtQDF56wgNAUhD3sxsDLweqcMzFFk8KKRvinWhgS2zBWETwsdjRt` | 528,886,016 | ok | 17,361 |
| `associated-token-2022-create-prefunded` | `4AvQ8zhEwPB3dGPDTE8Cop6HVqGCuE99dbq1xqbSKydim2hACYFeE9X44e1LPFbrvMgktYsrvfVzUW4tQmkucK2t` | 528,886,045 | ok | 24,942 |
| `associated-exists` | `w5VYnMhT3h1onGs4k5mH56czyL4dm1d1ZviPBmjgTdt8aZNCyaSyRDsTNmaAM87UkgGeUb4MS55U7iqCKWLTpqr` | 528,886,056 | `{"InstructionError": [0, "AccountAlreadyInitialized"]}` | 63 |
| `associated-wrong-address` | `5jJXiC3d2kuCJjdarHTbk3Ei4XeW67x4D28kheXmawoneBF3zcuniS26KmVx4PzqFr2FcG4HBgidFFnfuEjPxSJx` | 528,886,068 | `{"InstructionError": [0, "InvalidSeeds"]}` | 4,992 |
| `ensure-associated-create` | `7x4SgJVhyj4cKLpaJcPNTtotHbqENjAiPauPV1WJdAmv9MEexThUp2aCMx3zfu6rHKuf1gLwRJdVHaX9TSV1fuA` | 528,886,080 | ok | 14,939 |
| `ensure-associated-existing` | `35bp1qAjwgWhqtsvWgU2pbWUSSnEndfHDTo11ZqrruRjMqKSk4KLhZ7H4LtT3tsCZmLqtwN2PmLFxmEAiud5ofYv` | 528,886,091 | ok | 613 |
| `ensure-associated-approve` | `5hd6t9Jvb8J37vyxMerwxFXWCj8ogoEujSYtSz6bvrE7Qa19DJvgrDJjhSNESmourZKdqy6yXr2RjLRUUwnb8Dm` | 528,886,099 | ok | 123 |
| `ensure-associated-with-delegate` | `SBUU3nVo3ZLdvY3RaypD9nFuJ4qX7uYxw1x1CkUP3ebVMkeVifevgwAsGpJrx7xKcmb3nN11p15f4JrQJ85jEAs` | 528,886,149 | ok | 613 |
| `associated-elsewhere-create` | `31dBPeKNFJmvtD12h7RnvVbJXYBPCrjcHes1hvVxM9ZSAY9iSTAZQr1m6UXUkSH1RtbAEipshPec6xPRkrmb3Xzs` | 528,886,157 | ok | 2,804 |
| `ensure-associated-wrong-address` | `56aDnQj3RioksyT6Vxo4BR5xFWL3ioRYDEiL4oC9EoS7f7KEjuWWAreTdvpEUiVHrGkrravxk5BRMZsuWk1Wrr7D` | 528,886,165 | `{"InstructionError": [0, "InvalidSeeds"]}` | 435 |
| `ensure-associated-reassign` | `4wgrQWfbvNfvJe44X6VBRgvyDJnWeY8JAJG9bx9gyYsJTs6aACJzR5zVK3xT6RhPwuwcXq8nYqoVEATyDE3SEbPj` | 528,886,177 | ok | 118 |
| `ensure-associated-reassigned` | `5BptMnZZHYcbqz4mFRH9g6G5qxq2fbmL3KVxgbTe99GqVEibb1RepHaoQDhTmWGyMdTGuP1jD6uQqw5ta6KDZhjk` | 528,886,186 | `{"InstructionError": [0, "IncorrectAuthority"]}` | 543 |
| `ensure-associated-token-2022-create` | `2S8gxeWrdaX84nMvCWchnzTJotac1223iAJCQJp5SqoJGN8LszNYc4qjZTpPmsA88r1EYNEXwNpVtQA4R8RPx72x` | 528,886,408 | ok | 18,868 |
| `ensure-associated-token-2022-existing` | `3gAjSzmi5qbghp5eXBFDDikdZ53jEqXDxJkExaV88icTTBjpBsYycPVCaEsDnkJ5icxasyHjWaPHGdCh6NtzBnDy` | 528,886,417 | ok | 961 |
| `associated-default-create` | `5DRbMkHmeovJhLdbPadNBVyn1CGbm8qAgMc6wPP7owfm2tJfN6X4JYRGqtfgEd6ViSYLZXFUsJrP8kn47NQ1QuoH` | 528,886,425 | ok | 16,433 |
| `associated-default-token-2022` | `2tvzZwDaWAojWPr5voNwQ9ihMi3j5pnGkwQxxvjvWKdig1KLiYJ9yLQjUNiKys7F4BWr5D2LcKPyXgMhyzk7AfpX` | 528,886,433 | `{"InstructionError": [0, "IncorrectProgramId"]}` | 118 |
| `associated-rogue-program` | `2b6RNyzMj6xgw3sAoRj6fasC7sr2EbRiTh6KhnST74RiJVoHkw7gZWuGBbg3UmXFEiyLNingW56v9ivDX6qoePgp` | 528,886,487 | `{"InstructionError": [0, "IncorrectProgramId"]}` | 106 |
| `associated-unchecked-mint-of-other-program` | `2rdk1iJomPexpYpRZjVvUVPzpasBQsGL6jhsxWVRS8dt5FvoTJUd4dEGn39rZzAVKnnx5R9J6XkLQUDYoCpjVVE9` | 528,886,499 | `{"InstructionError": [0, "IncorrectProgramId"]}` | 118 |
| `extended-mint-move-authority` | `4YK6GZnzrfV5K1fMSuN7xbWf1nFGLhQjYw5DzqVoKBNzLY6RPB63NTv7j6WwecQmMV4YfUj2sPPqNa3Htf3BtWPX` | 528,886,512 | ok | 1,484 |
| `extended-mint-other-authority` | `395sTFpMB27qukGJ6UpYCzoaeG7ehtfyWhN5iqgT3ZzWVoVhPvsMUpbb2UfDbDMJ6U34JpUMVUvptSnYqoGyuKcQ` | 528,886,519 | `{"InstructionError": [0, "IncorrectAuthority"]}` | 515 |

`programs-after.json` is what the loader reported for each program once the run
had finished: the ProgramData address, the slot of the last deployment and the
upgrade authority. It is one reading taken afterwards, not a record that the
authority never changed.

`receipt.json` is the runner's own record; `SHA256SUMS` lists every file here.
