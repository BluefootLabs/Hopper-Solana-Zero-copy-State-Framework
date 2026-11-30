"""Exercise a freshly deployed serial namespace on public devnet and record finalized evidence."""
import argparse
import base64
import hashlib
import json
import runpy
import shutil
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
H = runpy.run_path(str(ROOT / "scripts/test-runtime-gate-devnet.py"))
rpc, run, finalize, public_bytes = (H[key] for key in ("rpc", "run", "finalize", "pubkey_bytes"))
RPC, GENESIS, SYSTEM = (H[key] for key in ("RPC", "GENESIS", "SYSTEM"))


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("program", "payer", "elf", "manifest", "out", "hopper", "loom"):
        parser.add_argument("--" + flag, required=True)
    parser.add_argument("--resume", action="store_true", help="reuse this run's keys and submitted signatures")
    args = parser.parse_args()
    for tool in ("hopper", "loom"):
        supplied = getattr(args, tool)
        binary = Path(shutil.which(supplied) or supplied).resolve(strict=True)
        setattr(args, tool, str(binary))
    out = Path(args.out).resolve()
    check((ROOT / "target") in out.parents, "use a fresh directory under target for private test keys")
    check(rpc("getGenesisHash", []) == GENESIS, "unexpected cluster")
    elf = Path(args.elf).read_bytes()
    layout, = json.loads(Path(args.manifest).read_text(encoding="utf-8"))["layouts"]
    check(layout["totalSize"] == 96 and layout["version"] == 1, "expected serial namespace layout v1")
    header = (struct.pack("<BBH", layout["disc"], 1, 0) + bytes.fromhex(layout["layoutId"])
              + struct.pack("<I", 1))
    out.mkdir(parents=True, exist_ok=args.resume)
    def write(name, value):
        (out / name).write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")

    def dump(label):
        path = out / (label + ".so")
        run(["solana", "program", "dump", args.program, str(path), "--keypair", args.payer,
             "--url", RPC, "--commitment", "finalized"])
        check(path.read_bytes() == elf, "deployed program differs from supplied ELF")

    payer = run(["solana-keygen", "pubkey", args.payer]).strip()
    identity = dict(program=args.program, elf=hashlib.sha256(elf).hexdigest(), payer=payer)
    if args.resume:
        check(json.loads((out / "run.json").read_text()) == identity, "different deployment or payer")
    else:
        write("run.json", identity)
    dump("before")
    def fresh(label):
        path = str(out / (label + "-keypair.json"))
        if not Path(path).exists():
            run(["solana-keygen", "new", "--silent", "--no-bip39-passphrase", "--outfile", path])
        return run(["solana-keygen", "pubkey", path]).strip(), path

    root, root_key = fresh("root")
    left, left_key = fresh("left")
    right, right_key = fresh("right")
    operator, operator_key = fresh("operator")
    records = []
    def send(name, program, metas, data, keys=(), fee_payer=None, error=None, receipt=None):
        sig = H["submit"](out, args.hopper, name, program, metas, data, keys,
                     fee_payer or args.payer, error is not None)
        records.append((name, sig, error, receipt))
        print(f"{name}: {sig}", flush=True)

    def issue(name, account, start, count, fee_payer, error=None):
        send(name, args.program, ["payer:s", account + ":w"],
             bytes([2]) + public_bytes(root) + struct.pack("<QQ", start, count),
             fee_payer=fee_payer, error=error,
             receipt=None if error else (start, start + count))

    send("fund-operator", SYSTEM, ["payer:sw", operator + ":w"], struct.pack("<IQ", 2, 1_500_000))
    send("open", args.program, ["payer:sw", root + ":sw", SYSTEM], bytes([0]) + struct.pack("<Q", 12), [root_key])
    for name, child, key, end, count, delegate in [
        ("split-right", right, right_key, 12, 4, operator),
        ("split-left", left, left_key, 8, 8, payer),
    ]:
        send(name, args.program, ["payer:sw", root + ":w", child + ":sw", SYSTEM],
             bytes([1]) + struct.pack("<QQ", end, count) + public_bytes(delegate), [key])
    refill = bytes([3]) + struct.pack("<QQQ", 8, 12, 3)
    roles = ["payer:s", operator + ":s", left + ":w", right + ":w"]
    send("refuse-nonempty", args.program, roles, refill, [operator_key], error=7904)
    issue("issue-right-first", right, 8, 4, operator_key)
    send("refuse-wrong-receiver", args.program, ["payer:s", "payer:s", left + ":w", right + ":w"],
         refill, error=7905)
    send("refill", args.program, roles, refill, [operator_key])
    issue("issue-left", left, 0, 5, args.payer)
    issue("issue-right-refilled", right, 5, 3, operator_key)
    issue("refuse-retry", right, 5, 3, operator_key, error=7902)

    steps = {}
    receipts = []
    for name, sig, error, interval in records:
        tx = finalize(sig)
        write(name + ".transaction.json", tx)
        meta = tx["meta"]
        expected = None if error is None else {"InstructionError": [0, {"Custom": error}]}
        check(meta["err"] == expected, f"{name}: unexpected execution result {meta['err']}")
        steps[name] = dict(signature=sig, slot=tx["slot"], error=meta["err"], cu=meta["computeUnitsConsumed"])
        if interval is not None:
            ret = meta["returnData"]
            check(ret["programId"] == args.program and ret["data"][1] == "base64", "wrong receipt producer or encoding")
            check(base64.b64decode(ret["data"][0]) == public_bytes(root) + struct.pack("<QQ", *interval),
                  f"{name}: incorrect issued range")
            steps[name]["issued"] = interval
            receipts.extend(range(*interval))
        if name in ("issue-left", "issue-right-refilled", "refill"):
            params = [sig, {"encoding": "jsonParsed", "commitment": "finalized", "maxSupportedTransactionVersion": 1}]
            parsed = rpc("getTransaction", params)
            check(root not in [a["pubkey"] for a in parsed["transaction"]["message"]["accountKeys"]],
                  f"{name}: root included in message")
            write(name + ".json", {"jsonrpc": "2.0", "id": 1, "result": parsed})
    check(sorted(receipts) == list(range(12)), "missing or duplicated serials")
    overlap = json.loads(run([args.loom, "overlap", str(out / "issue-left.json"), str(out / "issue-right-refilled.json")]))
    check(overlap == [], "unexpected shared writer")
    slot = max(step["slot"] for step in steps.values())
    snapshot = rpc("getMultipleAccounts", [[root, left, right], {
        "commitment": "finalized", "encoding": "base64", "minContextSlot": slot}])
    for account, authority, boundary in zip(snapshot["value"], [payer, payer, operator], [0, 5, 8]):
        expected = header + public_bytes(root) + public_bytes(authority) + struct.pack("<QQ", boundary, boundary)
        check(account["owner"] == args.program and base64.b64decode(account["data"][0]) == expected,
              "incorrect final account owner or bytes")
    dump("after")
    write("evidence.json", dict(cluster="devnet", genesis=GENESIS, program=args.program,
          elfSha256=hashlib.sha256(elf).hexdigest(), elfBytes=len(elf), namespace=root,
          left=left, right=right, finalAccountSlot=snapshot["context"]["slot"], sharedWriters=overlap,
          steps=steps))
    print(out / "evidence.json")


if __name__ == "__main__":
    main()
