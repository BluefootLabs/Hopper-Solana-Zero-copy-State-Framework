# Devnet evidence, 2026-12-03: seeded creation and typed reads

Public devnet (`https://api.devnet.solana.com`), signer `4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn` (the
devnet-only payer and upgrade authority), source commit `553305d`. Every
transaction was fetched again at `finalized`, slots 528,888,131 to 528,888,223.

The program is `bench/canonical-pda/program`, deployed as `EmBeyHT9d63GbViY9LrrzxNgm4B5zUQhncmcxkQLJUbE`
(10,568 bytes, SHA-256 `bb7c4f720c090764caaf3e3252ba111221362697ea0e9acc00d32853cd33f3b2`). The dump taken from the
cluster equalled the local ELF before the first transaction and after the
last one (`before-onchain.so`, `after-onchain.so`).

What this run shows: a seeded account created by `init` keeps the bump the
context validated, and typed reads of it check that bump afterwards. The
config address under this program held nothing before the run.

Creation with a bump that is not the canonical one is refused with
`InvalidSeeds` and leaves no account. Creation with the canonical bump
succeeds and the stored byte is that bump. A second creation is refused
with `AccountAlreadyInitialized`. The three typed bindings (modes 5, 6 and
7: inferred seeds, the typed seed helper, and the bump read from the
account) each accept the canonical bump and refuse any other. Every refusal
was checked against full account snapshots taken before and after.

9 transactions, 5 of them refusals the run expected.

| Step | Signature | Slot | Result | CU |
| --- | --- | --- | --- | --- |
| `wrong-init-bump` | `xefZh768AxKhrYeZTCEePD4fbhCRHvVTztcsdY2dhEvg6i9J7B6XhhePP3X3RNEdd9MReJdKYg4jWuoZPy7VhAe` | 528,888,131 | `{"InstructionError": [0, "InvalidSeeds"]}` | 1,815 |
| `initialize` | `4bKA15no4BoHC969GpXR6ynU4PMPe9qAngwMufj6xjKqNypS17UVVCwhiE2pECcgbSTYiW11vufMDv4YCeAXuT5V` | 528,888,144 | ok | 1,839 |
| `reinitialize` | `2Bw69s5MY34XtYnZRkcPsZcpGrrphWZGgZjjMCff2BGXK5ALKFSFieyXKJ3bmnw39PR8CPBynkaacRahHg2qcEFt` | 528,888,154 | `{"InstructionError": [0, "AccountAlreadyInitialized"]}` | 85 |
| `typed-5` | `262ccaA9Cf23vhekQsh5RF6sNsX3pESpxbtiU24tQ4gBb5eXwMpKo3QF28ek5DBb9chtXwTLXxav3mwswJQNnqB6` | 528,888,168 | ok | 464 |
| `typed-5-wrong-argument` | `3LKJzyk4JHDqBpkn6SUULkj1b9wM8CwxrDWYyJCjUcSjaYpKjmgLqCSg9bxAJC6P82CS7gFTmeT5QPvWCX56XqDL` | 528,888,178 | `{"InstructionError": [0, "InvalidSeeds"]}` | 467 |
| `typed-6` | `31LK4BP59fB9VUzUPewn6YEbr27VPsFe6iMnLSFKXNA933ktp4SQemkiyH5kkNFrE5F99ggH1nGNXnpPt1oJp2w6` | 528,888,191 | ok | 463 |
| `typed-6-wrong-argument` | `58CSiEFmCqTQTVLmhEg8Gzp4h79GH3ETofoznPS1AmeTgv3SAeqhCegWVETVts5f8sSygDBRoySFCUNZkxtW64bh` | 528,888,200 | `{"InstructionError": [0, "InvalidSeeds"]}` | 466 |
| `typed-7` | `5tUM6eU93zWnPkCjhXajPNHzihmWjD2g5kiSRqeqXeMtmDUYCUa7qCATKAuMdLe7HHQ54sMD5CoPAXm3sUmzs45F` | 528,888,212 | ok | 286 |
| `typed-7-wrong-argument` | `5YHegvZXYbWj2eGBwKoEyFqktFEepy8361jfVc7hbsfmGcRmU1i5B3jAHp7N6xnUKdXjURcragtBWUot1nsuEpf6` | 528,888,223 | `{"InstructionError": [0, "InvalidSeeds"]}` | 289 |

`programs-after.json` is what the loader reported for each program once the run
had finished: the ProgramData address, the slot of the last deployment and the
upgrade authority. It is one reading taken afterwards, not a record that the
authority never changed.

`receipt.json` is the runner's own record; `SHA256SUMS` lists every file here.
