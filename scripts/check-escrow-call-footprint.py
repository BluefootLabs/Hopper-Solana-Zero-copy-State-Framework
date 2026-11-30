"""Check a modeled Hopper escrow take and cancel against archived legacy devnet messages.

The classic SPL Token IDL comes from github.com/solana-program/token at
38de8d10be18f0d58d764aba768258c697a9984b. Its Rust interface marks the
authority a signer when the multisig member list is empty, as in these calls.

Export the ordinary escrow manifest with:
  hopper compile --emit manifest --package hopper-escrow --out escrow.json
Run the checker with:
  python scripts/check-escrow-call-footprint.py --topology hopper-topology
      --escrow-manifest escrow.json --token-idl /path/to/spl-token/idl.json

RPC records the transaction-wide header and inner account positions. The per-CPI
privileges come from the SPL interface. The signer seeds and bump come from the
escrow source and the planner's canonical derivation.
"""
import argparse
import copy
import hashlib
import json
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
ARCHIVE = ROOT / "audit/devnet-evidence-2026-09-30/escrow-round12"
ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def require(value, message):
    if not value:
        raise ValueError(message)


def b58decode(encoded):
    n = 0
    for char in encoded:
        n = n * 58 + ALPHABET.index(char)
    return bytes(len(encoded) - len(encoded.lstrip("1"))) + n.to_bytes((n.bit_length() + 7) // 8, "big")


def token_manifest(idl, token):
    data = idl.read_bytes().replace(b"\r\n", b"\n")
    blob = b"blob " + str(len(data)).encode() + b"\0" + data
    require(hashlib.sha1(blob).hexdigest() == "1efdf396daaecd3e673b8c007e636f1a2e80f333", "expected pinned classic Token IDL")
    program = json.loads(data)["program"]
    require(program["publicKey"] == token, "different token program")
    rows = []
    for ix in program["instructions"]:
        if ix["name"] not in ("transferChecked", "closeAccount"):
            continue
        roles = []
        for account in ix["accounts"]:
            signer = account["isSigner"]
            if signer == "either":
                # SPL single-authority form uses the fixed role as signer.
                signer = True
            require(type(signer) is bool, "unknown SPL signer form")
            roles.append(dict(name=account["name"], signer=signer, writable=account["isWritable"]))
        rows.append(dict(name=ix["name"], accounts=roles))
    return {"instructions": rows}


def scenario(program, keys, lane):
    escrow, vault, authority = (keys[x + "_" + lane] for x in ("escrow", "vault", "authority"))
    shared = dict(maker=keys["maker"], escrow=escrow, vault_authority=authority, vault=vault,
                  mint_a=keys["mint_a"], maker_refund=keys["maker_a"], token_program=keys["token"])
    if lane == "take":
        shared.update(taker=keys["taker"], mint_b=keys["mint_b"], taker_receive=keys["taker_a"],
                      taker_source=keys["taker_b"], maker_receive=keys["maker_b"])
    entry = dict(program=program, instruction=lane, bindings=[dict(role=k, keys=[v]) for k, v in shared.items()])
    pda = dict(pdaSeeds=[list(b"escrow-vault"), list(b58decode(escrow))])

    def call(name, **bindings):
        return dict(program=keys["token"], instruction=name, bindings=[
            dict(role=role, **(v if isinstance(v, dict) else dict(keys=[v]))) for role, v in bindings.items()
        ])

    def transfer(source, mint, destination, signer):
        return call("transferChecked", source=source, mint=mint, destination=destination, authority=signer)

    calls = []
    amounts = []
    if lane == "take":
        calls.append(transfer(keys["taker_b"], keys["mint_b"], keys["maker_b"], keys["taker"]))
        calls.append(transfer(vault, keys["mint_a"], keys["taker_a"], pda))
        amounts.extend([2000, 1000])
    calls.append(transfer(vault, keys["mint_a"], keys["maker_a"], pda))
    amounts.append(37 if lane == "take" else 1037)
    calls.append(call("closeAccount", account=vault, destination=keys["maker"], owner=pda))
    payloads = [struct.pack("<BQB", 12, amount, 6) for amount in amounts] + [bytes([9])]
    request = dict(caller=program, feePayer=keys["payer"], maxAccounts=64, entry=entry, calls=calls)
    return request, payloads, authority


def ordered_keys(site):
    for role in site["roles"]:
        require(len(role["keys"]) == 1, "archive requires one key per role")
    return [role["keys"][0] for role in site["roles"]]


def compare_local_executions(trace, tx):
    """Compare actual Mollusk CPIs to the archived funded take, independently of the planner."""
    message = tx["transaction"]["message"]
    keys = message["accountKeys"]
    entry, = message["instructions"]
    observed_entry_keys = [role["key"] for role in trace["outerAccounts"]]
    require(keys[entry["programIdIndex"]] == trace["program"] and
            [keys[i] for i in entry["accounts"]] == observed_entry_keys and
            b58decode(entry["data"]) == bytes(trace["takeData"]), "Mollusk entry differs")
    inner, = tx["meta"]["innerInstructions"]
    recorded = [dict(program=keys[c["programIdIndex"]], stackHeight=c["stackHeight"],
                     accounts=[keys[i] for i in c["accounts"]], data=list(b58decode(c["data"])))
                for c in inner["instructions"]]
    require(len(recorded) == 4 and bytes(recorded[2]["data"]) == struct.pack("<BQB", 12, 37, 6),
            "expected the third recorded CPI to refund the donated tokens")
    require([r["donation"] for r in trace["executions"]] == [0, 37], "expected both funded runs")
    for run in trace["executions"]:
        expected = recorded if run["donation"] else recorded[:2] + recorded[3:]
        require(run["innerInstructions"] == expected, "local CPI order, payload, destination or stack height differs")
    return "same outer instruction; both observed VM call sequences match the corresponding recorded transfers and close"


def verify(lane, forecast, tx, payloads, authority):
    require(tx["version"] == "legacy" and tx["meta"]["err"] is None, "expected successful legacy transaction")
    msg = tx["transaction"]["message"]
    keys = msg["accountKeys"]
    hdr = msg["header"]
    signers = hdr["numRequiredSignatures"]
    rights = {key: (i < signers, (i < signers - hdr["numReadonlySignedAccounts"] if i < signers
                    else i < len(keys) - hdr["numReadonlyUnsignedAccounts"])) for i, key in enumerate(keys)}
    predicted = {a["pubkey"]: (a["signer"], a["writable"]) for a in forecast["accounts"]}
    require(predicted == rights and len(keys) == len(predicted), f"{lane}: message-wide privileges or key set differ")
    outer, = msg["instructions"]
    entry = forecast["entry"]
    require(entry["program"] == keys[outer["programIdIndex"]] and ordered_keys(entry) == [keys[i] for i in outer["accounts"]],
            "outer role order differs from current Hopper manifest")
    expected_data = struct.pack("<BQQ", 1, 1000, 2000) if lane == "take" else bytes([2])
    require(b58decode(outer["data"]) == expected_data and keys[0] == forecast["feePayer"], "unexpected entry arguments or payer")
    frame, = tx["meta"]["innerInstructions"]
    require(frame["index"] == 0, "unexpected outer index")
    pda_bumps = []
    for site, encoded, payload in zip(forecast["calls"], frame["instructions"], payloads, strict=True):
        require(encoded["stackHeight"] == 2 and keys[encoded["programIdIndex"]] == site["program"], "callee or stack height differs")
        require(b58decode(encoded["data"]) == payload, "SPL instruction tag, amount or decimals differ")
        require(ordered_keys(site) == [keys[i] for i in encoded["accounts"]], "SPL role order differs")
        for role in site["roles"]:
            if role["keys"] == [authority]:
                require(role["signer"] and not rights[authority][0], "PDA must sign CPI without a transaction signature")
                signer = role["signerSource"]
                require(signer["kind"] == "callerPda", "wrong modeled PDA signer source")
                pda_bumps.append(signer["bump"])
    require(len(pda_bumps) == (3 if lane == "take" else 2) and len(set(pda_bumps)) == 1,
            "unexpected canonical vault authority derivation")
    return dict(signature=tx["transaction"]["signatures"][0], slot=tx["slot"], accounts=len(keys),
                transactionSigners=signers, writable=sum(w for _, w in rights.values()), entryRoles=len(entry["roles"]),
                calls=[c["instruction"] for c in forecast["calls"]], vaultAuthority=authority,
                canonicalBump=pda_bumps[0], modeledPdaSignatures=len(pda_bumps))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--topology", required=True)
    parser.add_argument("--escrow-manifest", type=Path, required=True)
    parser.add_argument("--token-idl", type=Path, required=True)
    parser.add_argument("--local-traces", type=Path, help="also compare the Mollusk zero- and 37-surplus executions")
    args = parser.parse_args()
    keys = json.loads((ARCHIVE / "accounts.json").read_bytes())
    program = json.loads((ARCHIVE / "deploy.json").read_bytes())["programId"]
    report = {
        "archive": ARCHIVE.relative_to(ROOT).as_posix(),
        "historicEscrowSourceCommit": json.loads((ARCHIVE / "receipt.json").read_bytes())["sourceCommit"],
        "currentEscrowManifestSha256": hashlib.sha256(args.escrow_manifest.read_bytes()).hexdigest(),
        "tokenIdlCommit": "38de8d10be18f0d58d764aba768258c697a9984b",
        "comparison": "Legacy transaction header privileges and ordered outer/inner program IDs, account positions and payloads.",
        "cpiPrivileges": "Per-CPI signer/writable flags and PDA signer seeds are modeled from interfaces and escrow source; the RPC inner instructions do not record them.",
    }
    with tempfile.TemporaryDirectory() as temp:
        token = Path(temp) / "classic-token.json"
        token.write_text(json.dumps(token_manifest(args.token_idl, keys["token"])), encoding="utf-8")
        executable = Path(shutil.which(args.topology) or args.topology).resolve(strict=True)
        command = [str(executable), "call-footprint", "-", f"{program}={args.escrow_manifest}", f"{keys['token']}={token}"]

        def plan(request):
            return json.loads(subprocess.check_output(command, input=json.dumps(request), text=True))

        for lane in ("take", "cancel"):
            request, payloads, authority = scenario(program, keys, lane)
            tx = json.loads((ARCHIVE / (lane + ".transaction.json")).read_bytes())
            forecast = plan(request)
            report[lane] = verify(lane, forecast, tx, payloads, authority)
            if lane == "take":
                if args.local_traces:
                    report[lane]["observedLocalTraces"] = compare_local_executions(
                        json.loads(args.local_traces.read_bytes()), tx)
                alternate = copy.deepcopy(request)
                payment = {r["role"]: r for r in alternate["calls"][0]["bindings"]}
                payment["source"]["keys"], payment["destination"]["keys"] = payment["destination"]["keys"], payment["source"]["keys"]
                reversed_payment = plan(alternate)
                require(reversed_payment["accounts"] == forecast["accounts"], "control should preserve the account union")
                try:
                    verify(lane, reversed_payment, tx, payloads, authority)
                except ValueError as error:
                    require(str(error) == "SPL role order differs", str(error))
                else:
                    raise ValueError("reversed payment passed the ordered CPI check")
                report[lane]["reversedPaymentControl"] = "identical message privileges, different CPI role order"
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
