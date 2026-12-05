#!/usr/bin/env python3
"""Name the source lines that make a program link number formatting.

    python scripts/find-panic-sites.py <unstripped program .so> [...]

`check-panic-formatting.py` says that a program links the formatter. This
says where from. It disassembles the program, finds every call to a panic
helper whose message holds a number (an index, a range, a length), and asks
a symbolizer for the chain of inlined calls at that address. Frames of the
standard library are dropped, so the first line printed for a site is the
line of your code, or of the framework's, that indexes.

It needs a program built with debug info, sBPF v3, and not the stripped copy
in `target/deploy`:

    CARGO_PROFILE_RELEASE_DEBUG=2 cargo build-sbf --arch v3
    python scripts/find-panic-sites.py target/sbpfv3-solana-solana/release/my_program.so

Two tools are used. `llvm-objdump` comes with the Solana platform tools and
is found under `~/.cache/solana`. `llvm-symbolizer` does not: it is taken
from `--symbolizer`, from `LLVM_SYMBOLIZER`, from `PATH`, or from an Android
NDK when one is installed. Without it the script still lists each site by
the function it was compiled into, which is enough when little was inlined.

Exits 1 when any program has such a site, 0 when none does.
"""

import argparse
import collections
import glob
import os
import re
import shutil
import subprocess
import sys

# Helpers whose message formats a number. One call to any of them links
# the integer formatter into the program.
COSTLY = (
    "panic_bounds_check",
    "slice_index_fail",
    "slice_start_index_len_fail",
    "slice_end_index_len_fail",
    "slice_index_order_fail",
    "len_mismatch_fail",
    "slice_error_fail",
    "str_index_overflow_fail",
    "unwrap_failed",
)
# Functions that are panic machinery themselves: a call made inside one of
# them is not a site of the program's.
MACHINERY = COSTLY + (
    "panic_fmt",
    "panic_const",
    "rust_begin_unwind",
    "panic_nounwind",
    "panic_cannot_unwind",
    "assert_failed",
    "panic_display",
    "panic_explicit",
)

HEAD = re.compile(r"^([0-9a-f]{8,16}) <(.+)>:\s*$")
INSN = re.compile(r"^\s*([0-9a-f]+):\s+(.*)$")
CALL = re.compile(r"call (-?0x[0-9a-f]+)")
STD = re.compile(r"[\\/](library[\\/](core|alloc|std)|rustc[\\/][0-9a-f]{40})[\\/]")


def exe(name):
    return name + ".exe" if os.name == "nt" else name


def find_objdump(given):
    if given:
        return given
    if os.environ.get("LLVM_OBJDUMP"):
        return os.environ["LLVM_OBJDUMP"]
    home = os.path.expanduser("~")
    found = glob.glob(
        os.path.join(home, ".cache", "solana", "*", "platform-tools", "llvm", "bin", exe("llvm-objdump"))
    )
    if found:
        return sorted(found, key=version_key)[-1]
    return shutil.which("llvm-objdump")


def find_symbolizer(given):
    if given:
        return given
    if os.environ.get("LLVM_SYMBOLIZER"):
        return os.environ["LLVM_SYMBOLIZER"]
    on_path = shutil.which("llvm-symbolizer")
    if on_path:
        return on_path
    home = os.path.expanduser("~")
    roots = [
        os.environ.get("ANDROID_NDK_HOME"),
        os.environ.get("ANDROID_NDK_ROOT"),
    ]
    for sdk in (
        os.environ.get("ANDROID_HOME"),
        os.environ.get("ANDROID_SDK_ROOT"),
        os.path.join(os.environ.get("LOCALAPPDATA", ""), "Android", "Sdk"),
        os.path.join(home, "Android", "Sdk"),
        os.path.join(home, "Library", "Android", "sdk"),
    ):
        if sdk:
            roots.extend(sorted(glob.glob(os.path.join(sdk, "ndk", "*")), key=version_key))
    found = []
    for root in roots:
        if root:
            found.extend(
                glob.glob(
                    os.path.join(root, "toolchains", "llvm", "prebuilt", "*", "bin", exe("llvm-symbolizer"))
                )
            )
    return found[-1] if found else None


def version_key(path):
    return [int(part) for part in re.findall(r"\d+", path)]


def short_path(location):
    location = "/" + location.replace("\\", "/").lstrip("/")
    cuts = [
        location.index(mark)
        for mark in ("/crates/", "/examples/", "/bench/", "/programs/", "/src/")
        if mark in location
    ]
    if cuts:
        return location[min(cuts) + 1 :]
    return "/".join(location.split("/")[-3:])


def short_name(function):
    # A frame with no symbol of its own comes back as a compiler label.
    if not function.strip() or function.startswith(".L") or function == "??":
        return ""
    function = re.sub(r"<[^<>]*>", "", function)
    return "::".join(function.split("::")[-2:])[:60]


def frame(function, location):
    name = short_name(function)
    return f"{short_path(location)} ({name})" if name else short_path(location)


def call_sites(objdump, path):
    listing = subprocess.run(
        [objdump, "-d", "--no-show-raw-insn", path],
        capture_output=True,
        text=True,
        errors="replace",
    )
    if listing.returncode != 0:
        raise SystemExit(f"{path}: llvm-objdump failed: {listing.stderr.strip()[:300]}")
    functions = {}
    instructions = []
    current = None
    for line in listing.stdout.split("\n"):
        head = HEAD.match(line)
        if head:
            current = head.group(2)
            functions[int(head.group(1), 16)] = current
            continue
        insn = INSN.match(line)
        if insn and current is not None:
            instructions.append((int(insn.group(1), 16), insn.group(2).strip(), current))
    targets = {
        address: name for address, name in functions.items() if any(k in name for k in COSTLY)
    }
    sites = []
    for pc, body, owner in instructions:
        call = CALL.match(body)
        if not call:
            continue
        # An sBPF v3 call names its target as a count of instructions from
        # the one after it.
        target = pc + 8 + int(call.group(1), 16) * 8
        if target in targets and not any(m in owner for m in MACHINERY):
            kind = next(k for k in COSTLY if k in targets[target])
            sites.append((pc, kind, owner))
    return sites


def chains(symbolizer, path, sites):
    feed = "\n".join(hex(pc) for pc, _, _ in sites) + "\n"
    out = subprocess.run(
        [symbolizer, "--inlines", "--demangle", "--obj=" + path],
        input=feed,
        capture_output=True,
        text=True,
        errors="replace",
    ).stdout
    blocks = [block for block in out.split("\n\n") if block.strip()]
    result = []
    for block in blocks:
        lines = [line for line in block.split("\n") if line.strip()]
        frames = list(zip(lines[0::2], lines[1::2]))
        ours = [(name, where) for name, where in frames if not STD.search(where)]
        result.append(ours)
    return result


def report(path, objdump, symbolizer, depth):
    sites = call_sites(objdump, path)
    name = os.path.basename(path)
    if not sites:
        print(f"clean  {name}")
        return 0
    print(f"{name}: {len(sites)} call(s) that format a number")
    counted = collections.Counter()
    order = []
    if symbolizer:
        resolved = chains(symbolizer, path, sites)
        if len(resolved) != len(sites):
            resolved = [[] for _ in sites]
        for (_, kind, owner), frames in zip(sites, resolved):
            if frames:
                where = " <- ".join(frame(fn, loc) for fn, loc in frames[:depth])
            else:
                where = f"in {owner[:90]} (no line information: build with debug info)"
            key = (kind, where)
            if key not in counted:
                order.append(key)
            counted[key] += 1
    else:
        for _, kind, owner in sites:
            key = (kind, f"in {owner[:110]}")
            if key not in counted:
                order.append(key)
            counted[key] += 1
    for kind, where in order:
        print(f"  {counted[(kind, where)]:>2}x {kind:<22} {where}")
    return len(sites)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("programs", nargs="+", help="unstripped sBPF v3 program files")
    parser.add_argument("--objdump", help="path to llvm-objdump")
    parser.add_argument("--symbolizer", help="path to llvm-symbolizer")
    parser.add_argument(
        "--depth", type=int, default=3, help="frames of the inline chain to print (default 3)"
    )
    args = parser.parse_args()

    objdump = find_objdump(args.objdump)
    if not objdump:
        raise SystemExit(
            "llvm-objdump not found: install the Solana platform tools "
            "(cargo build-sbf does) or pass --objdump"
        )
    symbolizer = find_symbolizer(args.symbolizer)
    if not symbolizer:
        print(
            "llvm-symbolizer not found: sites are listed by function, without lines. "
            "Pass --symbolizer or set LLVM_SYMBOLIZER.",
            file=sys.stderr,
        )
    total = 0
    for path in args.programs:
        total += report(path, objdump, symbolizer, args.depth)
    return 1 if total else 0


if __name__ == "__main__":
    sys.exit(main())
