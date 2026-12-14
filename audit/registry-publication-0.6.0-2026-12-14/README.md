# Hopper 0.6.0 on crates.io

The record of the 0.6.0 upload of December 14, 2026, from commit
`8a8ff82ec5e3485eec4ff40160341e02d5b627e7`.
[Hopper 0.6 validation](../../docs/RELEASE_0_6_VALIDATION.md) is the page
that reads it.

| File | What it holds |
| --- | --- |
| [`registry.json`](registry.json) | The 29 packages: version, size, file count, SHA-256 and the commit each archive names |
| [`docs-rs.json`](docs-rs.json) | The docs.rs page of each package and whether API pages were built |
| [`receipt.json`](receipt.json) | Each check, its command, the commit it ran on and its result |
| [`consumer/`](consumer/Cargo.toml) | The manifest and lock file of the crate that built the counter from the registry alone |

## Check it again

```sh
python scripts/check-published-archives.py audit/registry-publication-0.6.0-2026-12-14/registry.json
```

That downloads every archive and compares it with the record and with the
crates.io index.

To rebuild the counter, copy
`bench/framework-comparison/programs/counter/hopper-seeded-any/src/lib.rs`
next to the two files in `consumer/` and run the command in the receipt
with the profile it lists. The program comes out at 3,160 bytes with the
SHA-256 the receipt gives.

## What is not here

The archives themselves stay on crates.io. Hosted CI did not run for this
commit, so there is no hosted log to keep: the receipt has the three run
ids and the message they stopped with.
