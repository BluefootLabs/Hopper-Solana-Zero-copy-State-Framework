#!/usr/bin/env python3
"""Check published Hopper archives against a release record.

    python scripts/check-published-archives.py audit/registry-publication-0.6.0-2026-12-14/registry.json

For every package in the record this downloads the archive from crates.io
and checks three things: its SHA-256 is the one in the record, the
crates.io index lists the same checksum for that version, and the commit
the archive names in `.cargo_vcs_info.json` is the record's release commit.
It reads the network and writes nothing.
"""
from __future__ import annotations

import hashlib
import io
import json
import sys
import tarfile
import urllib.request
from pathlib import Path


def fetch(url: str) -> bytes:
    request = urllib.request.Request(url, headers={"User-Agent": "hopper-release-check"})
    with urllib.request.urlopen(request, timeout=120) as response:
        return response.read()


def index_path(name: str) -> str:
    if len(name) <= 2:
        return f"{len(name)}/{name}"
    if len(name) == 3:
        return f"3/{name[0]}/{name}"
    return f"{name[:2]}/{name[2:4]}/{name}"


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    record = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    problems = 0
    for package in record["packages"]:
        name, version = package["name"], package["version"]
        lines = fetch("https://index.crates.io/" + index_path(name)).decode("utf-8").splitlines()
        entries = [json.loads(line) for line in lines if line.strip()]
        entry = next((item for item in entries if item["vers"] == version), None)
        archive = fetch(f"https://static.crates.io/crates/{name}/{name}-{version}.crate")
        digest = hashlib.sha256(archive).hexdigest()
        with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as tar:
            member = tar.extractfile(f"{name}-{version}/.cargo_vcs_info.json")
            commit = json.loads(member.read())["git"]["sha1"] if member else None
        found = []
        if digest != package["sha256"]:
            found.append("archive differs from the record")
        if entry is None:
            found.append("version is not in the index")
        elif entry["cksum"] != digest:
            found.append("index checksum differs from the archive")
        elif entry["yanked"]:
            found.append("version is yanked")
        if commit != record["commit"]:
            found.append(f"archive names commit {commit}")
        problems += bool(found)
        print(f"{name} {version}: {'; '.join(found) if found else 'ok'}")
    print(f"{len(record['packages'])} packages, {problems} with problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
