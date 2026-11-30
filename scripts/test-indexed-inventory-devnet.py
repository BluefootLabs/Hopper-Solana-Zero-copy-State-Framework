"""Check manifest-routed inventory updates against the deployed ELF and finalized bytes."""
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


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("program", "payer", "elf", "manifest", "hopper", "loom", "out"):
        parser.add_argument("--" + arg, required=True)
    parser.add_argument("--resume", action="store_true")
    args = parser.parse_args()
    for tool in ("hopper", "loom"):
        name = getattr(args, tool)
        setattr(args, tool, str(Path(shutil.which(name) or name).resolve(strict=True)))
    out = Path(args.out).resolve()
    check(ROOT / "target" in out.parents, "private fixtures belong under target")
    check(rpc("getGenesisHash", []) == H["GENESIS"], "wrong cluster")
    out.mkdir(parents=True, exist_ok=args.resume)
    merchant = run(["solana-keygen", "pubkey", args.payer]).strip()
    elf = Path(args.elf).read_bytes()
    manifest = Path(args.manifest).read_bytes()
    layout = next(l for l in json.loads(manifest)["layouts"] if l["name"] == "Inventory")
    identity = dict(program=args.program, merchant=merchant, elfSha256=hashlib.sha256(elf).hexdigest(),
                    manifestSha256=hashlib.sha256(manifest).hexdigest())
    if args.resume:
        check(json.loads((out / "identity.json").read_text()) == identity, "different run identity")
    else:
        (out / "identity.json").write_text(json.dumps(identity))

    def verify_elf(label):
        dumped = out / (label + ".so")
        run(["solana", "program", "dump", args.program, str(dumped), "--keypair", args.payer,
             "--url", H["RPC"], "--commitment", "finalized"])
        check(dumped.read_bytes() == elf, "deployed binary differs from local ELF")

    verify_elf("before")
    other_key = str(out / "other-keypair.json")
    if not Path(other_key).exists():
        run(["solana-keygen", "new", "--silent", "--no-bip39-passphrase", "--outfile", other_key])
    other = run(["solana-keygen", "pubkey", other_key]).strip()
    routes = {}
    for id in [0, 4, 17, 1, 2**64-1]:
        route = json.loads(run([args.loom, "index-route", args.manifest, "Inventory", args.program, merchant, str(id)]))
        block, slot = divmod(id, 16)
        number = block ^ (slot % 4)
        check((int(route["number"]), route["slot"]) == (number, slot), "incorrect client location")
        routes[id] = route

    steps = {}
    def send(label, metas, payload, signers=(), refused=False):
        sig = H["submit"](out, args.hopper, label, args.program, metas, payload, signers, args.payer, refused)
        print(label, sig, flush=True)
        result = H["finalize"](sig)
        err = result["meta"]["err"]
        check(err == ({"InstructionError": [0, "InvalidSeeds"]} if refused else None), f"{label}: {err}")
        steps[label] = dict(signature=sig, slot=result["slot"], err=err, cu=result["meta"]["computeUnitsConsumed"])

    pages = {}
    for id, quantity in [(0, 3), (4, 11), (17, 5), (1, 7), (2**64-1, 13), (0, 2)]:
        address = routes[id]["page"]
        if address not in pages:
            send(f"open-{id}", ["payer:sw", address+":w", H["SYSTEM"]], struct.pack("<BQ", 0, id))
            pages[address] = [0] * 16
        send(f"add-{id}-{quantity}", ["payer:sw", address+":w"], struct.pack("<BQQ", 1, id, quantity))
        pages[address][routes[id]["slot"]] += quantity
    payload = struct.pack("<BQQ", 1, 0, 101)
    send("wrong-page", ["payer:sw", routes[1]["page"]+":w"], payload, refused=True)
    send("wrong-merchant", [other+":s", routes[0]["page"]+":w"], payload, [other_key], refused=True)
    snap = rpc("getMultipleAccounts", [list(pages), {"encoding":"base64", "commitment":"finalized",
               "minContextSlot":max(s["slot"] for s in steps.values())}])
    header = struct.pack("<BBH", layout["disc"], layout["version"], 0) + bytes.fromhex(layout["layoutId"]) + struct.pack("<I", 1)
    for cells, account in zip(pages.values(), snap["value"], strict=True):
        check(account["owner"] == args.program and base64.b64decode(account["data"][0]) == header + struct.pack("<16Q", *cells),
              "unexpected finalized page contents")
    verify_elf("after")
    evidence = dict(**identity, cluster="devnet", genesis=H["GENESIS"], snapshotSlot=snap["context"]["slot"],
                    index=json.loads(manifest)["indexes"][0], routes=routes, cells=pages, steps=steps)
    (out / "evidence.json").write_text(json.dumps(evidence, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
