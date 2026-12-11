"""Compare two Borsh readers behind the same one-instruction Hopper entrypoint."""

import argparse
import json
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from measure import SOURCE, cases, digest, measure


def vote_cases():
    for path, count, payload in cases():
        if path in ("extent", "last"):
            continue
        # Both adapters take the index and boolean before the variable vector.
        yield path, count, payload[:1] + payload[-3:] + payload[1:-3]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("hopper", "zeropod", "out", "verifier"):
        parser.add_argument("--" + name, required=True, type=Path)
    args = parser.parse_args()
    peer = args.zeropod.resolve()
    revision = subprocess.check_output(["git", "-C", peer, "rev-parse", "HEAD"], text=True).strip()
    adapter = SOURCE / "codecs"
    verifier = args.verifier.resolve()
    extra = "zeropod={path=" + json.dumps((peer / "zeropod").as_posix()) + "}\n"
    idl = adapter / "idl.json"
    report = {"zeroPodRevision": revision, "idlSha256": digest(idl),
              "verifierSha256": digest(verifier)}
    for name, dependency in (("hopper", ""), ("zeropod", extra)):
        source = adapter / (name + ".rs")
        result = measure(args.hopper.resolve(), args.out.resolve() / name, verifier,
                         source=source, idl=idl, dependency=dependency, inputs=vote_cases)
        result["sourceSha256"] = digest(source)
        report[name] = result
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
