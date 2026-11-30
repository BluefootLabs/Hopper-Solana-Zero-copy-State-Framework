"""Verify one receive instruction against changing feed contents on public Solana devnet."""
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
run, rpc = H["run"], H["rpc"]


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("program", "elf", "manifest", "hopper", "loom", "payer", "out"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--resume", action="store_true")
    args = parser.parse_args()
    for name in ("hopper", "loom"):
        arg = getattr(args, name)
        setattr(args, name, str(Path(shutil.which(arg) or arg).resolve(strict=True)))
    out = Path(args.out).resolve()
    check(ROOT / "target" in out.parents, "private test fixture belongs under target")
    check(rpc("getGenesisHash", []) == H["GENESIS"], "unexpected cluster")
    out.mkdir(parents=True, exist_ok=args.resume)
    elf = Path(args.elf).read_bytes()
    manifest = Path(args.manifest).read_bytes()
    layout = next(x for x in json.loads(manifest)["layouts"] if x["name"] == "StockPage")
    merchant = run(["solana-keygen", "pubkey", args.payer]).strip()
    feed_key = out / "feed-keypair.json"
    if not feed_key.exists():
        run(["solana-keygen", "new", "--silent", "--no-bip39-passphrase", "--outfile", str(feed_key)])
    feed = run(["solana-keygen", "pubkey", str(feed_key)]).strip()
    identity = dict(program=args.program, merchant=merchant, feed=feed,
                    elfSha256=hashlib.sha256(elf).hexdigest(), manifestSha256=hashlib.sha256(manifest).hexdigest())
    identity_path = out / "identity.json"
    if args.resume:
        check(json.loads(identity_path.read_bytes()) == identity, "different run identity")
    else:
        identity_path.write_text(json.dumps(identity), encoding="utf-8")

    def verify_binary(name):
        path = out / (name + ".so")
        run(["solana", "program", "dump", args.program, str(path), "--url", H["RPC"],
             "--keypair", args.payer, "--commitment", "finalized"])
        check(path.read_bytes() == elf, "deployed ELF differs from tested build")

    verify_binary("before")
    routes = {}
    for record in (0, 1, 4):
        route = json.loads(run([args.loom, "index-route", args.manifest, "StockPage", args.program,
                                merchant, str(record)]))
        check((int(route["number"]), route["slot"]) == (record % 4, record), "unexpected layout")
        routes[record] = route
    page0, page1 = (routes[i]["page"] for i in (0, 1))
    check(page0 != page1 and routes[4]["page"] == page0, "expected distinct pages and a shared-page control")
    steps = {}

    def send(label, target, accounts, data, signers=(), error=None):
        sig = H["submit"](out, args.hopper, label, target, accounts, data, signers, args.payer, error is not None)
        tx = H["finalize"](sig)
        expected = None if error is None else {"InstructionError": [0, error]}
        check(tx["meta"]["err"] == expected, f"{label} {sig}: {tx['meta']['err']}")
        message = tx["transaction"]["message"]
        ix, = message["instructions"]
        keys = message["accountKeys"]
        instruction = dict(program=keys[ix["programIdIndex"]], accounts=[keys[i] for i in ix["accounts"]],
                           dataBase58=ix["data"], header=message["header"], accountKeys=keys)
        check(instruction["program"] == target, "unexpected program in finalized instruction")
        steps[label] = dict(signature=sig, slot=tx["slot"], error=expected, cu=tx["meta"]["computeUnitsConsumed"],
                            instruction=instruction)
        print(label, sig, flush=True)
        return tx

    rent = rpc("getMinimumBalanceForRentExemption", [8])
    send("create-feed", H["SYSTEM"], ["payer:sw", feed + ":sw"],
         struct.pack("<IQQ", 0, rent, 8) + H["pubkey_bytes"](args.program), [str(feed_key)])
    for i, address in enumerate((page0, page1)):
        send(f"open-{i}", args.program, ["payer:sw", address + ":w", H["SYSTEM"]], struct.pack("<BQ", 2, i))
    receive = struct.pack("<BQQQ", 1, 0, 1, 13)
    metas = ["payer:s", args.program, feed, page0 + ":w", page1 + ":w"]
    cells = [[0] * 16, [0] * 16]
    header = struct.pack("<BBH", layout["disc"], layout["version"], 0) + bytes.fromhex(layout["layoutId"]) + struct.pack("<I", 1)
    snapshots = {}
    first = None
    for label, selected, error in [("receive-zero", 0, None), ("receive-one", 1, None),
                                   ("missing-selected-page", 1, "NotEnoughAccountKeys"),
                                   ("unlisted-same-page", 4, "InvalidInstructionData")]:
        missing = label == "missing-selected-page"
        send("publish-" + label, args.program, [feed + ":sw"], struct.pack("<BQ", 3, selected), [str(feed_key)])
        tx = send(label, args.program, metas[:-1] if missing else metas, receive, error=error)
        keys = tx["transaction"]["message"]["accountKeys"]
        inner, = tx["meta"]["innerInstructions"]
        call, = inner["instructions"]
        check(inner["index"] == 0 and keys[call["programIdIndex"]] == args.program
              and call["data"] == "1" and [keys[i] for i in call["accounts"]] == [feed],
              "expected a provider CPI reading only the feed")
        steps[label]["innerInstruction"] = dict(program=args.program, accounts=[feed], dataBase58=call["data"])
        if not missing:
            ix = steps[label]["instruction"]
            if first is None:
                first = ix
            check(first == ix, "signed instruction, keys or privileges differ")
        if error is None:
            cells[selected][selected] += 13
        path = out / (label + "-snapshot.json")
        if path.exists() and args.resume:
            snap = json.loads(path.read_bytes())
        else:
            snap = rpc("getMultipleAccounts", [[feed, page0, page1], {"encoding": "base64",
                       "commitment": "finalized", "minContextSlot": tx["slot"]}])
            path.write_text(json.dumps(snap), encoding="utf-8")
        check(snap["context"]["slot"] >= tx["slot"], "snapshot predates instruction")
        expected = [struct.pack("<Q", selected)] + [header + struct.pack("<16Q", *row) for row in cells]
        for value, body in zip(snap["value"], expected, strict=True):
            check(value["owner"] == args.program and base64.b64decode(value["data"][0]) == body,
                  f"{label}: unexpected account state")
        snapshots[label] = dict(slot=snap["context"]["slot"], feedValue=selected, cells=[row.copy() for row in cells])
    verify_binary("after")
    evidence = dict(**identity, cluster="devnet", genesis=H["GENESIS"], receiveDataHex=receive.hex(),
                    routes=routes, steps=steps, snapshots=snapshots)
    (out / "evidence.json").write_text(json.dumps(evidence, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
