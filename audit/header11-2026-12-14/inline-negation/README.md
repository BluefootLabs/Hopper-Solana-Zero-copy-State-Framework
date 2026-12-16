# Rejected inline conversion · December 14, 2026

Subtracting the 32-bit additive inverse from 2^32 returns the original
nonzero custom error code and maps zero to 2^32. The [change](encoder.patch)
applied to every conversion, including inline calls. The [full grid](flows.json)
saved eight bytes each on counter, vault and treasury. All accepted CU
values in those 28 builds matched [the control](../flows.json).

The [separate raw counter](regressions.json) grew from 4,680 to 4,768
bytes. Its initialization rose from 1,469 to 1,472 CU. The driver refused
to publish the local table. The inline change was discarded.
[Build hashes](builds.json) · [Toolchain and profile](../results.json)
