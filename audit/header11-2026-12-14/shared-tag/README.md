# Rejected shared error encoding · December 14, 2026

The [candidate](encoder.patch) used `(tag + 1) << 32` for both built-in
errors and `Custom(0)`. The other custom errors returned their original
low word. The [28-build comparison](flows.json) saved 16 bytes on each
of counter, vault and treasury. All 17 accepted instructions held steady
against [the control](../flows.json). The 565 runtime tests passed.

The [compiled refusals](refusals.json) failed both compute guards. Empty
counter data rose from 16 CU to 20. Vault creation with no permissions
and an empty target rose from 33 to 36 CU. Each suite stopped at its
first increase. The code was discarded. The [toolchain and variants](results.json)
and [build hashes](builds.json) are from the same run.
