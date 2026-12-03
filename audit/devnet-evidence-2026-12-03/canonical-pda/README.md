# Devnet evidence, 2026-12-03: canonical PDA validation

Public devnet (`https://api.devnet.solana.com`), signer `4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn` (the
devnet-only payer and upgrade authority), source commit `553305d`. Every
transaction was fetched again at `finalized`, slots 528,888,251 to 528,888,555.

The program is `bench/canonical-pda/program`, deployed as `EmBeyHT9d63GbViY9LrrzxNgm4B5zUQhncmcxkQLJUbE`
(10,568 bytes, SHA-256 `bb7c4f720c090764caaf3e3252ba111221362697ea0e9acc00d32853cd33f3b2`). The dump taken from the
cluster equalled the local ELF before the first transaction and after the
last one (`before-onchain.so`, `after-onchain.so`).

What this run shows: the five read-only validation modes of the canonical
PDA fixture, against the config account the initialization run created.

For each of modes 0 to 4 (a runtime canonical search, a build-time
constant, the generated binding, validation followed by binding, and the
public per-field validation) the run sends the canonical bump, a wrong
bump, a wrong address, malformed data and a transaction with the account
missing. The canonical case succeeds and the other four are refused with
the error the compiled tests pin. Full account snapshots are unchanged
across every transaction.

25 transactions, 20 of them refusals the run expected.

| Step | Signature | Slot | Result | CU |
| --- | --- | --- | --- | --- |
| `mode-0-canonical` | `5d2R8qXTqyxMuL4h8zBwGWYYy5QRLK2FiiB3NG6SLzJbnP11csNBGoxmo4rMMZoqXkQd44j9AJ4xt4Bcg8roJovd` | 528,888,251 | ok | 424 |
| `mode-0-wrong-bump` | `LvH2KBUgVv6h5B4tLibBxbkGgsHKVyZV3N6T5WuGD6pdxSyJTLZqvJcrKtQCjJhTB5CKxUqi3MArazf2ZnaMKpJ` | 528,888,263 | `{"InstructionError": [0, "InvalidSeeds"]}` | 427 |
| `mode-0-wrong-address` | `2oUJ5BwyiU865H2Yz5bwzwabBkfHCSVMK3YzJNmHnU24QgoQK2gaJiQbWowxwCUHasA1rrTqxkzbErJuPHBr78yS` | 528,888,277 | `{"InstructionError": [0, "InvalidSeeds"]}` | 413 |
| `mode-0-malformed-data` | `3BEuS7HDRiM7APXDy7MypFXb2RQ5uqKEXTbdPVKBAdEsiWegtx52YAftZcmTKL5vUepdKSeg6wKg5HScWwevSX38` | 528,888,290 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 37 |
| `mode-0-missing-account` | `57Nk16c7eV2rfRTXyAFukFT6DmZCd1PCRUXcYBE7cUu8MWSGRhkCYmEHUMusbFR3VbbPU5rcdScJmGuQr1NZuxGY` | 528,888,305 | `{"InstructionError": [0, "NotEnoughAccountKeys"]}` | 37 |
| `mode-1-canonical` | `2B2sgxAxwisbZTn7cnX1BmFRvjKNm1FmoEKXX1sqqG131eXYyWEE8suoC6mFFSvvE3HrcNcWSasFSVRfemWYcvVz` | 528,888,320 | ok | 64 |
| `mode-1-wrong-bump` | `L2YupTwRej19JimGZemNTaxwwRSiCzkDT6M5FQSaisjScDQt9ZmC8gyDRDVajo46eJ6sT69R8GEoNMwK15amac4` | 528,888,330 | `{"InstructionError": [0, "InvalidSeeds"]}` | 67 |
| `mode-1-wrong-address` | `5RkQx8msTvv5Jf5PXo567vKdW2jD9RVngU9KVbi1yPdp5v7S3H5AZZE2irif5Xas81wSEaQijCZi2YSk3DxcvgMh` | 528,888,343 | `{"InstructionError": [0, "InvalidSeeds"]}` | 52 |
| `mode-1-malformed-data` | `2bRpDHBoQqSxQ3xR9vJ5Y8tWT9w8swo4pnUTW3pyxYWrerNhQLZyft721Brut3n2fXoxTf8jyEC5u663Rh3wFUZs` | 528,888,356 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 37 |
| `mode-1-missing-account` | `2JN3XTYC5KGNai6d9MjZqa6SE2nJLxG68VWKCYz2uu8R3KmY6wq6c3561XYMer2yQTH3R3JpQqgDXf13xE7GFD4D` | 528,888,368 | `{"InstructionError": [0, "NotEnoughAccountKeys"]}` | 37 |
| `mode-2-canonical` | `5s2vU88c6Fu9HwcxXzNhB9Xr9KKuyR1hQGb9fxcQt9ATu1RbPonKbErBk4dBhnuj2aiC2ZLUQ9EAab9ZemfrXKip` | 528,888,382 | ok | 440 |
| `mode-2-wrong-bump` | `3PdFhqCQ2pbTK3wisxsLeg4hHzUYRFdeqveQHzRHmDZB8DrUt5g1MmJBZq1GMKMY58uWtckXN68i13JLe6mSkmUz` | 528,888,392 | `{"InstructionError": [0, "InvalidSeeds"]}` | 443 |
| `mode-2-wrong-address` | `3XX6sdLLxhQ8NzZp4Lbm19Z9Ca1WBDX4V4FEJhfi8Q7L11M9X8DqxgPFECPmAmMbu1TdTQkybdStSo62DN5bEYk3` | 528,888,405 | `{"InstructionError": [0, "InvalidSeeds"]}` | 430 |
| `mode-2-malformed-data` | `bmyGr66nxPh4NRiebQhR12bXbPCvqyn8ZeUdQ7FBodXYcQcYKjPpEiJUPws3GGT9cYAyL41HE5owfc1W1ffisTG` | 528,888,417 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 37 |
| `mode-2-missing-account` | `4WXXMKpcwL435ySJ3fU2F2PKpsQTCCEvgFkm76wZfRF6jXJv9X6cUtmzqSAKtrB2rDXJbaToVM7vq3hENRpbfeJF` | 528,888,429 | `{"InstructionError": [0, "NotEnoughAccountKeys"]}` | 37 |
| `mode-3-canonical` | `2A8fDiifD2nJtuWQj33PjwTWV2wbpFudAULKrxdKjc5pT2Zd5k7k2hMKzz8o2omxFT4AjjsS2R8vwtG5YVA9oSWb` | 528,888,447 | ok | 807 |
| `mode-3-wrong-bump` | `bhEK4YzayBKrbWf4ucDNxiaDhTiHsgUQeg89HZLNNbgbao5SJGbydyo9qnJ6urDa9Ntp2SGNzPePJUtme51aEB4` | 528,888,454 | `{"InstructionError": [0, "InvalidSeeds"]}` | 810 |
| `mode-3-wrong-address` | `4o6JWiZnceJYeoet7AqgYbRsHnp4nRxKqPvqp15hMCqnPQwoy49jMGW5WN4oPGeHSU5ai4Aq3VZN64QHuKjR5Xz3` | 528,888,468 | `{"InstructionError": [0, "InvalidSeeds"]}` | 421 |
| `mode-3-malformed-data` | `3ugWCKf196A3Vab4ZJY5iD97hWkTW2SYC52Aoi2q1jq2XJd3vJhrxzGHqHgunhhmAyxxWT4k35JzZxTMvEhw8nBt` | 528,888,480 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 37 |
| `mode-3-missing-account` | `5xv4fCj4q97Tdqicsxr9Qxkkn66LE2KdqrcSpfQBdhb2KyiGHpF7gcx4WjVJ5HEADtpBKsrBvvP5E2pdSVgfaRZ4` | 528,888,497 | `{"InstructionError": [0, "NotEnoughAccountKeys"]}` | 37 |
| `mode-4-canonical` | `343UP9YRQXbnbqXtuPbuhtTQEeWmb7scr7sicKkM9yzieAFshA9nrghQGBrPNmGEm8yLAQneDUQSfHP2Tbd3LxAr` | 528,888,509 | ok | 429 |
| `mode-4-wrong-bump` | `3nfzJzGuMHAHxENbJeWLexLsoQwkhSEm1uSUJcgwyZX28dZCi4FxvhrGwEx7aYf5THB9BVfJZFbzH4qKRWFeTFCv` | 528,888,517 | `{"InstructionError": [0, "InvalidSeeds"]}` | 432 |
| `mode-4-wrong-address` | `29QSe7bjZxpx1KdN4WXyMmVLJnfwTuGYgDvSBTE8svF28UdVokVr7yGeEhRH8pcYLWJ9znt4EQEYxFHEZcbPTmid` | 528,888,529 | `{"InstructionError": [0, "InvalidSeeds"]}` | 418 |
| `mode-4-malformed-data` | `5siH9CVSSKLr4Pkjn4XqfLNrRk1ZpFAGLna4ivPX2Xq4P4UcLEbbyHZ6sEkHyXNhq3fkgEh9D8gZP98AdJeZbVe6` | 528,888,541 | `{"InstructionError": [0, "InvalidInstructionData"]}` | 37 |
| `mode-4-missing-account` | `3E7YR2XtTFei2VgmoghKoc9ad66dvUtjazmjspZtM1ANEyAqTHb3oydDyBKz2czpvQCuMHYqeuMQKSUdxHZC2DTZ` | 528,888,555 | `{"InstructionError": [0, "NotEnoughAccountKeys"]}` | 37 |

`programs-after.json` is what the loader reported for each program once the run
had finished: the ProgramData address, the slot of the last deployment and the
upgrade authority. It is one reading taken afterwards, not a record that the
authority never changed.

`receipt.json` is the runner's own record; `SHA256SUMS` lists every file here.
