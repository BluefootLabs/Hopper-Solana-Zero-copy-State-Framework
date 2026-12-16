# Rejected wrapping increment · December 14, 2026

The [candidate](encoder.patch) subtracted one in a wrapping 32-bit word and
then added one in 64 bits. The wrap maps only custom code zero to 2^32. The [28-build comparison](flows.json) saved 16 bytes on each
of counter, vault and treasury. All 17 accepted instructions held steady
against [the control](../flows.json). Kani verified the encoding for every 32-bit code.

The [compiled refusals](refusals.json) failed both compute guards. Empty
counter data rose from 16 CU to 17. Vault creation with no permissions
and an empty target rose from 33 to 34 CU. Each suite stopped at its
first increase. The code was discarded. The [toolchain and variants](results.json)
and [build hashes](builds.json) are from the same run.
