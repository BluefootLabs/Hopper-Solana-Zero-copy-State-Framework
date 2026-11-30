"""Compare finalized messages and page bytes for alternative placements of the same nonce workload."""
import argparse
import base64
import hashlib
import itertools
import json
import runpy
import shutil
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
H = runpy.run_path(str(ROOT / "scripts/test-runtime-gate-devnet.py"))
RPC, GENESIS, SYSTEM = (H[k] for k in ("RPC", "GENESIS", "SYSTEM"))
run, rpc, public = (H[k] for k in ("run", "rpc", "pubkey_bytes"))


def check(value, message):
    if not value:
        raise RuntimeError(message)


def placement(nonce, lanes, folded=False):
    # Independent arithmetic oracle for the on-chain bit permutation.
    if folded:
        page, bit = divmod(nonce, 256)
        return page ^ (bit % lanes), bit
    block, offset = divmod(nonce, 256 * lanes)
    bit, lane = divmod(offset, lanes)
    return block * lanes + lane, bit


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("program", "payer", "elf", "manifest", "hopper", "loom", "out"):
        parser.add_argument("--" + arg, required=True)
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--folded", action="store_true", help="compare the best striped and folded placements")
    args = parser.parse_args()
    for tool in ("hopper", "loom"):
        setattr(args, tool, str(Path(shutil.which(getattr(args, tool)) or getattr(args, tool)).resolve(strict=True)))
    out = Path(args.out).resolve()
    check((ROOT / "target") in out.parents, "use a fresh output directory under target")
    check(rpc("getGenesisHash", []) == GENESIS, "wrong cluster")
    out.mkdir(parents=True, exist_ok=args.resume)

    def write(name, value):
        (out / name).write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")

    elf = Path(args.elf).read_bytes()
    payer = run(["solana-keygen", "pubkey", args.payer]).strip()
    identity = {"program": args.program, "payer": payer, "elfSha256": hashlib.sha256(elf).hexdigest()}
    if args.folded:
        identity["folded"] = True
    if args.resume:
        check(json.loads((out / "run.json").read_text()) == identity, "different run identity")
    else:
        write("run.json", identity)

    def dump(label):
        path = out / (label + ".so")
        run(["solana", "program", "dump", args.program, str(path), "--keypair", args.payer,
             "--url", RPC, "--commitment", "finalized"])
        check(path.read_bytes() == elf, "deployed ELF mismatch")

    def fresh(label):
        path = str(out / (label + "-keypair.json"))
        if not Path(path).exists():
            run(["solana-keygen", "new", "--silent", "--no-bip39-passphrase", "--outfile", path])
        return run(["solana-keygen", "pubkey", path]).strip(), path

    dump("before")
    trace_path = ROOT / "examples/hopper-once/workload.json"
    windows = json.loads(trace_path.read_text())["windows"]
    plan = json.loads(run([args.loom, "once-plan", str(trace_path)]))
    check(plan["selectedLanes"] == 2, "unexpected placement for mixed trace")
    layouts = [(n, False) for n in (1, 2, 4)]
    if args.folded:
        write("workload.json", {**json.loads(trace_path.read_text()), "allowFolded": True})
        plan = json.loads(run([args.loom, "once-plan", str(out / "workload.json")]))
        check((plan["selectedPlacement"], plan["selectedLanes"]) == ("folded", 4), "unexpected folded plan")
        layouts = [(2, False), (4, True)]
    headers = {}
    for layout in json.loads(Path(args.manifest).read_text())["layouts"]:
        headers[layout["name"]] = (struct.pack("<BBH", layout["disc"], layout["version"], 0)
                                   + bytes.fromhex(layout["layoutId"]) + struct.pack("<I", 1))
    queued = []
    def send(label, metas, payload, *, signers=(), sponsor=None, program=None, error=None):
        sig = H["submit"](out, args.hopper, label, program or args.program, metas, payload,
                          signers, sponsor or args.payer, expect_failure=error is not None)
        queued.append((label, sig, error))
        print(label, sig, flush=True)

    authority, auth_key = fresh("authority")
    sponsors = [(payer, args.payer)] + [fresh(f"sponsor-{i}") for i in range(1, 4)]
    for i, (address, _) in enumerate(sponsors[1:], 1):
        send(f"fund-{i}", ["payer:sw", address + ":w"], struct.pack("<IQ", 2, 1_500_000), program=SYSTEM)
    expected = {}
    labels = {}
    books = {}
    for lanes, folded in layouts:
        name = f"folded-{lanes}" if folded else str(lanes)
        book, book_key = fresh(f"book-{name}")
        books[name] = book
        send(f"open-{name}", ["payer:sw", book + ":sw", SYSTEM],
             bytes([3 if folded else 0]) + public(authority) + struct.pack("<H", lanes), signers=[book_key])
        bits = bytes([(lanes.bit_length() - 1) | (128 if folded else 0)])
        expected[book] = headers["NonceBook"] + public(authority) + bits
        pages = {}
        labels[name] = []
        for w, window in enumerate(windows):
            group = []
            for i, nonce in enumerate(window):
                number, bit = placement(nonce, lanes, folded)
                if number not in pages:
                    address = json.loads(run(["solana", "find-program-derived-address", args.program,
                        "string:once-page-v1", "pubkey:" + book, "u64le:" + str(number), "--output", "json"]))["address"]
                    send(f"prepare-{name}-{number}", ["payer:sw", book, address + ":w", SYSTEM],
                         bytes([1]) + struct.pack("<Q", number))
                    pages[number] = address
                    expected[address] = bytearray(headers["NoncePage"] + public(book) + public(authority)
                                                  + struct.pack("<Q", number) + bits + bytes(32))
                address = pages[number]
                label = f"consume-{name}-{nonce}"
                send(label, [authority + ":s", address + ":w"], bytes([2]) + public(book) + struct.pack("<Q", nonce),
                     signers=[auth_key], sponsor=sponsors[i][1])
                expected[address][89 + bit // 8] |= 1 << (bit % 8)
                group.append((label, address, sponsors[i][0], nonce))
            labels[name].append(group)
        if lanes == 4:
            def refuse(label, domain, number, nonce, code):
                send(label, [authority + ":s", pages[number] + ":w"], bytes([2]) + public(domain) + struct.pack("<Q", nonce),
                     signers=[auth_key], error=code)
            refuse("refuse-replay", book, 0, 0, 7953)
            refuse("refuse-wrong-page", book, 1, 0, 7952)
            refuse("refuse-wrong-book", next(iter(books.values())), 0, 0, 7951)

    steps = {}
    for label, sig, error in queued:
        tx = H["finalize"](sig)
        meta = tx["meta"]
        check(meta["err"] == (None if error is None else {"InstructionError": [0, {"Custom": error}]}),
              f"{label}: unexpected result {meta['err']}")
        steps[label] = {"signature": sig, "slot": tx["slot"], "cu": meta["computeUnitsConsumed"], "err": meta["err"]}
    comparisons = {}
    for lanes, folded in layouts:
        name = f"folded-{lanes}" if folded else str(lanes)
        counts = []
        page_keys = set()
        for group in labels[name]:
            for label, address, sponsor, nonce in group:
                route = json.loads(run([args.loom, "once-route", args.program, books[name], str(lanes), str(nonce)]
                                       + (["--folded"] if folded else [])))
                number, bit = placement(nonce, lanes, folded)
                check((route["page"], int(route["number"]), route["bit"]) == (address, number, bit), "client route mismatch")
                sig = steps[label]["signature"]
                parsed = rpc("getTransaction", [sig, {"encoding": "jsonParsed", "commitment": "finalized",
                                                     "maxSupportedTransactionVersion": 1}])
                keys = parsed["transaction"]["message"]["accountKeys"]
                check({k["pubkey"] for k in keys if k["writable"]} == {address, sponsor}, "incorrect writers")
                check({k["pubkey"] for k in keys} == {args.program, authority, address, sponsor}, "unexpected key")
                page_keys.add(address)
                write(label + ".json", {"jsonrpc": "2.0", "id": 1, "result": parsed})
            overlaps = [json.loads(run([args.loom, "overlap", str(out / (a[0]+".json")), str(out / (b[0]+".json"))]))
                        for a, b in itertools.combinations(group, 2)]
            counts.append(sum(bool(overlap) for overlap in overlaps))
        mode = "folded" if folded else "striped"
        candidate = next(c for c in plan["candidates"] if c["lanes"] == lanes and c.get("placement", "striped") == mode)
        check(len(page_keys) == candidate["pages"] and sum(counts) == candidate["conflictingPairs"], "planner mismatch")
        comparisons[name] = {"pages": len(page_keys), "conflictingPairsByWindow": counts}
    snap = rpc("getMultipleAccounts", [list(expected), {"encoding": "base64", "commitment": "finalized",
               "minContextSlot": max(s["slot"] for s in steps.values())}])
    balances = {}
    for (key, data), account in zip(expected.items(), snap["value"], strict=True):
        check(account["owner"] == args.program and base64.b64decode(account["data"][0]) == data, "account mismatch: " + key)
        balances[len(data)] = account["lamports"]
    dump("after")
    write("evidence.json", dict(cluster="devnet", genesis=GENESIS, program=args.program, elfSha256=identity["elfSha256"],
          elfBytes=len(elf), books=books, snapshotSlot=snap["context"]["slot"], plan=plan, windows=windows,
          observed=comparisons, lamportsByAccountSize=balances, steps=steps))
    print(out / "evidence.json")


if __name__ == "__main__":
    main()
