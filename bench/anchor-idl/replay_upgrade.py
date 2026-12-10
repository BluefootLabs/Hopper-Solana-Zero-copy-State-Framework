"""Replay the Anchor scale client across an actual upgrade on a fresh local validator."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


def decode58(value):
    digits = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
    number = 0
    for char in value:
        number = number * 58 + digits.index(char)
    return number.to_bytes(32, "big")

def short_u16(value):
    """Solana compact length for a legacy instruction's data vector."""
    if not 0 <= value <= 65535:
        raise ValueError("instruction data exceeds compact-u16")
    encoded = bytearray()
    while value >= 128:
        encoded.append((value & 127) | 128)
        value >>= 7
    encoded.append(value)
    return bytes(encoded)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("reference", "replacement", "client"):
        parser.add_argument(arg, type=Path)
    parser.add_argument("--rpc-port", type=int, default=19899)
    parser.add_argument("--check-unknown-discriminator", action="store_true",
                        help="check the original client's numeric refusal for an unregistered selector")
    args = parser.parse_args()
    port = args.rpc_port
    rpc_url = f"http://127.0.0.1:{port}"
    tare, tally, *reads = [line.split() for line in args.client.read_text().splitlines()]
    name, program, scale, signer, writable, body = tare
    assert (name, signer, writable) == ("tare", "false", "true")
    assert tally[:5] == ["tally", program, scale, "false", "false"]
    assert all(row[0] in ("adjust", "admit", "inspect", "weigh", "declare") and row[1:5] == [program, scale, "false", "false"] for row in reads)
    options = [row for row in reads if row[0] == "adjust"]
    calls = [row for row in reads if row[0] != "adjust"]

    def rpc(method, params):
        payload = json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)).encode()
        request = urllib.request.Request(rpc_url, payload, {"Content-Type": "application/json"})
        with urllib.request.urlopen(request, timeout=5) as response:
            result = json.load(response)
        if "error" in result:
            raise RuntimeError(f"{method}: {result['error']}")
        return result["result"]

    def account():
        return rpc("getAccountInfo", [scale, dict(encoding="base64", commitment="confirmed")])["value"]

    def cli(*argv):
        return subprocess.check_output(argv, text=True, timeout=120).strip()

    with tempfile.TemporaryDirectory(prefix="hopper-upgrade-") as directory:
        work = Path(directory)
        payer = work / "payer.json"
        cli("solana-keygen", "new", "--silent", "--no-bip39-passphrase", "--outfile", payer)
        buffer = work / "buffer.json"
        cli("solana-keygen", "new", "--silent", "--no-bip39-passphrase", "--outfile", buffer)
        public = cli("solana-keygen", "pubkey", payer)
        signing_key = Ed25519PrivateKey.from_private_bytes(bytes(json.loads(payer.read_text())[:32]))
        empty = bytes(88) + bytes([0xab]) * 8
        seed = work / "scale.json"
        seed.write_text(json.dumps(dict(pubkey=scale, account=dict(lamports=1_000_000_000,
            data=[base64.b64encode(empty).decode(), "base64"], owner=program, executable=False,
            rentEpoch=0, space=len(empty)))))

        def send(row, expected_error=None):
            data = bytes.fromhex(row[5])
            blockhash = rpc("getLatestBlockhash", [dict(commitment="confirmed")])["value"]["blockhash"]
            # Legacy message with one fee payer, the client's one meta and one program.
            message = (bytes([1, 0, 1 + (row[4] == "false"), 3]) + decode58(public)
                       + decode58(row[2]) + decode58(row[1]) + decode58(blockhash)
                       + bytes([1, 2, 1, 1]) + short_u16(len(data)) + data)
            wire = b"\x01" + signing_key.sign(message) + message
            sig = rpc("sendTransaction", [base64.b64encode(wire).decode(),
                                           dict(encoding="base64", preflightCommitment="confirmed",
                                                skipPreflight=expected_error is not None)])
            for _ in range(120):
                tx = rpc("getTransaction", [sig, dict(encoding="json", commitment="confirmed")])
                if tx:
                    meta = tx["meta"]
                    assert meta["err"] == expected_error, meta["err"]
                    receipt = dict(signature=sig, slot=tx["slot"], cu=meta["computeUnitsConsumed"],
                                   returned=meta.get("returnData"))
                    if expected_error is not None:
                        receipt["error"] = meta["err"]
                        receipt["logs"] = meta["logMessages"]
                    return receipt
                time.sleep(0.25)
            raise TimeoutError(sig)

        log = work / "validator.log"
        with log.open("w") as output:
            validator = subprocess.Popen(["solana-test-validator", "--quiet", "--ledger", work/"ledger",
                "--bind-address", "127.0.0.1", "--rpc-port", str(port), "--faucet-port", str(port+2),
                "--dynamic-port-range", f"{port+10}-{port+50}", "--mint", public, "--account", scale, seed,
                "--upgradeable-program", program, args.reference.resolve(), public], stdout=output, stderr=output)
            try:
                for _ in range(120):
                    if validator.poll() is not None:
                        raise RuntimeError(log.read_text()[-3000:])
                    try:
                        if (rpc("getHealth", []) == "ok"
                                and rpc("getSlot", [dict(commitment="confirmed")]) >= 3):
                            break
                    except (urllib.error.URLError, RuntimeError):
                        pass
                    time.sleep(0.5)
                else:
                    raise TimeoutError("validator startup")
                # The unique genesis payer binds this run to its own ledger.
                assert rpc("getBalance", [public])["value"] > 0
                assert base64.b64decode(account()["data"][0]) == empty
                write = send(tare)
                stored = account()
                data = base64.b64decode(stored["data"][0])
                assert stored["owner"] == program and data[8:88] == bytes.fromhex(body)[8:]
                assert data[:8] != bytes(8) and data[88:] == empty[88:]
                before = send(tally)
                adjustment_before = send(options[-1]) if options else None
                reads_before = [send(row) for row in calls]
                # Anchor accepts trailing bytes. Distinguish this attempted
                # repeat from the initialization even in the same block.
                repeat = [*tare[:5], body + "00"]
                already_initialized = {"InstructionError": [0, {"Custom": 2013}]}
                repeat_before = send(repeat, already_initialized)
                selector_proof = {}
                if args.check_unknown_discriminator:
                    unknown = [*tally[:5], "ffffffffffffffff"]
                    unregistered = {"InstructionError": [0, {"Custom": 101}]}
                    selector_proof["unknownBefore"] = send(unknown, unregistered)
                assert account() == stored
                deployed = json.loads(cli("solana", "--url", rpc_url, "--keypair", payer, "--output", "json",
                    "program", "deploy", args.replacement.resolve(), "--program-id", program,
                    "--buffer", buffer, "--use-rpc"))
                assert deployed["programId"] == program
                upgrade_tx = rpc("getTransaction", [deployed["signature"], dict(encoding="json",
                                 commitment="confirmed", maxSupportedTransactionVersion=0)])
                assert upgrade_tx and upgrade_tx["meta"]["err"] is None
                deployed["slot"] = upgrade_tx["slot"]
                for _ in range(40):
                    if rpc("getSlot", [dict(commitment="confirmed")]) > deployed["slot"]:
                        break
                    time.sleep(0.25)
                binary = work / "deployed.so"
                cli("solana", "--url", rpc_url, "--keypair", payer, "program", "dump", program, binary)
                code = args.replacement.read_bytes()
                on_chain = binary.read_bytes()
                assert on_chain.startswith(code) and not any(on_chain[len(code):])
                after = send(tally)
                adjustment_after = send(options[-1]) if options else None
                comparisons = []
                for row, original in zip(calls, reads_before):
                    upgraded = send(row)
                    assert original["slot"] < deployed["slot"] < upgraded["slot"]
                    assert original["returned"] == upgraded["returned"]
                    assert upgraded["returned"]["programId"] == program
                    assert len(base64.b64decode(upgraded["returned"]["data"][0])) == 8
                    comparisons.append(dict(instruction=row[0], data=row[5], before=original, after=upgraded))
                if options:
                    assert adjustment_before["returned"] == adjustment_after["returned"]
                    assert len(base64.b64decode(adjustment_after["returned"]["data"][0])) == 8
                repeat_after = send(repeat, already_initialized)
                if args.check_unknown_discriminator:
                    selector_proof["unknownAfter"] = send(unknown, unregistered)
                    assert selector_proof["unknownBefore"]["slot"] < deployed["slot"] < selector_proof["unknownAfter"]["slot"]
                assert repeat_before["slot"] < deployed["slot"] < repeat_after["slot"]
                assert before["slot"] < deployed["slot"] < after["slot"]
                assert before["returned"] == after["returned"] and before["returned"]["programId"] == program
                assert len(base64.b64decode(before["returned"]["data"][0])) == 8
                assert account() == stored
                print(json.dumps(dict(validator=cli("solana-test-validator", "--version"), program=program,
                    upgrade=deployed, referenceSha256=hashlib.sha256(args.reference.read_bytes()).hexdigest(),
                    replacementSha256=hashlib.sha256(code).hexdigest(), stateSha256=hashlib.sha256(data).hexdigest(),
                    tare=write, before=before, after=after,
                    repeatBefore=repeat_before, repeatAfter=repeat_after,
                    adjustBefore=adjustment_before, adjustAfter=adjustment_after, reads=comparisons,
                    **selector_proof), indent=2))
            finally:
                if validator.poll() is None:
                    validator.terminate()
                    try:
                        validator.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        validator.kill()
                        validator.wait()


if __name__ == "__main__":
    main()
