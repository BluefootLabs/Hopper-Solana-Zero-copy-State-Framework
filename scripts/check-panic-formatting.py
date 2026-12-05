#!/usr/bin/env python3
"""Say which built programs link Rust's number formatting, and why.

A program's panic handler aborts and prints nothing. The panic entry points
in `core` still build their message before they call it, and a message that
holds a number holds a pointer to the code that prints one. The linker
cannot drop that code. So one index the compiler could not prove in range,
`slot[at]` where `slot.get(at)` would do, links about 5 KB: the integer
formatter, its padding and the character count behind the padding.

A release ELF keeps the text of every panic message it can raise, and the
two-digit table of the integer formatter when that is linked. This reads
both out of each file.

    check-panic-formatting.py <program.so or directory> ...
    check-panic-formatting.py --allow hopper_runtime_lab target/deploy

Exits 1 when a program that is not allowed links the formatter.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

# The lookup table `core` formats integers two digits at a time from.
FORMATTER = b"0001020304050607080910111213"

# Panic messages that print a number, and what in the source raises them.
PRINTS_A_NUMBER = [
    (b"index out of bounds: the len is", "an index, `x[i]`"),
    (b"out of range for slice of length", "a range, `x[a..b]`"),
    (b"slice index starts at", "a range whose ends may cross, `x[a..b]`"),
    (b"source slice length (", "`copy_from_slice` on lengths that may differ"),
    (b"byte index ", "a `str` cut by byte index"),
    (b"called `Result::unwrap()` on an `Err` value", "`unwrap` on a `Result`"),
]

# Panics with a fixed message. They cost a few dozen bytes each.
FIXED_MESSAGE = [
    (b"attempt to add with overflow", "checked `+`"),
    (b"attempt to subtract with overflow", "checked `-`"),
    (b"attempt to multiply with overflow", "checked `*`"),
    (b"attempt to divide by zero", "division"),
    (b"called `Option::unwrap()` on a `None` value", "`unwrap` on an `Option`"),
    (b"mid > len", "`split_at`"),
]


def programs(arguments: list[str]) -> list[Path]:
    found: list[Path] = []
    for argument in arguments:
        path = Path(argument)
        if path.is_dir():
            found.extend(sorted(path.rglob("*.so")))
        elif path.is_file():
            found.append(path)
        else:
            raise SystemExit(f"{argument}: not a file or a directory")
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("paths", nargs="+", help="a built program or a directory of them")
    parser.add_argument(
        "--allow",
        action="append",
        default=[],
        metavar="NAME",
        help="a program that may link the formatter, by file name without .so",
    )
    parser.add_argument("--quiet", action="store_true", help="print only programs that fail")
    args = parser.parse_args()

    files = programs(args.paths)
    if not files:
        raise SystemExit("no .so files found")
    failed = 0
    for path in files:
        data = path.read_bytes()
        linked = FORMATTER in data
        causes = [why for needle, why in PRINTS_A_NUMBER if needle in data]
        fixed = [why for needle, why in FIXED_MESSAGE if needle in data]
        allowed = path.stem in args.allow
        if linked and not allowed:
            failed += 1
            print(f"FORMATTER  {len(data):>8} B  {path}")
            for why in causes or ["a formatted message of the program's own"]:
                print(f"           from {why}")
        elif not args.quiet:
            mark = "allowed  " if linked else "clean    "
            note = f"  fixed-message panics: {', '.join(fixed)}" if fixed else ""
            print(f"{mark}  {len(data):>8} B  {path.name}{note}")
    if failed:
        print(f"{failed} of {len(files)} programs link number formatting", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
