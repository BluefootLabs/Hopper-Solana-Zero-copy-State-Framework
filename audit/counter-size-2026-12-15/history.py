"""Track the same two v3 counter variants through each measured layout."""
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
LABELS = [
    ("Address hashed", "Hopper (macro, sBPFv3)"),
    ("Authority stored, any bump", "Hopper (macro, stored seeds, any bump, sBPFv3)"),
]
RUNS = [
    ("0.6.0 on Agave 4.5", "agave-4.5-2026-12-14"),
    ("12-byte header", "header12-2026-12-14"),
    ("11-byte header", "header11-2026-12-14/dispatch"),
    ("Fixed header", "fixed-header-2026-12-15"),
    ("Binary reductions", "binary-size-2026-12-15"),
    ("Current", HERE.name),
]
FIELDS = ("bytes", "initialize", "increment", "account_size", "minimum_lamports")


def load(folder, label):
    path = HERE.parent / folder / "results.json"
    capture = json.loads(path.read_bytes())
    assert (capture["agave"], capture["mollusk"]) == ("4.5.0", "0.18.1")
    assert capture["toolchain"]["platform-tools"] == "v1.57"
    [row] = [r for r in capture["counter"] if r["arch"] == "v3" and r["label"] == label]
    assert row["source"] == "measured here"
    assert row["minimum_lamports"] == (128 + row["account_size"]) * capture["lamports_per_byte"]
    return row


def render():
    lines = [
        "# PDA counter history", "",
        "The [0.6.0 receipt](release.json) is from the release tag. The first "
        "row repeats it under the same toolchain as the other rows, including "
        "the Agave 4.5 rent schedule. Each link includes the ELF hash and build settings.",
    ]
    release = json.loads((HERE / "release.json").read_bytes())
    for title, label in LABELS:
        lines += ["", "## " + title, "",
                  "| Measurement | ELF bytes | Create CU | Update CU | Account bytes | Minimum lamports |",
                  "|---|---:|---:|---:|---:|---:|"]
        previous = None
        for name, folder in RUNS:
            row = load(folder, label)
            if not previous:
                [tag] = [r for r in release["counter"] if r["label"] == label]
                for field in (*FIELDS[:4], "elf_sha256"):
                    assert row[field] == tag[field], (field, label)
            else:
                for field in FIELDS:
                    assert row[field] <= previous[field], (name, label, field)
            previous = row
            relative = "results.json" if folder == HERE.name else f"../{folder}/results.json"
            lines.append(f"| [{name}]({relative}) | " +
                         " | ".join(f"{row[k]:,}" for k in FIELDS) + " |")
    lines += ["", "The stored version records a 32-byte authority at creation and compares "
              "the signer with it on updates. Its shorter header saves one byte. "
              "Both variants verify the PDA at creation. The quoted-rent and canonical-bump "
              "variants have separate creation rules and separate rows in [the results](results.json)."]
    (HERE / "history.md").write_text("\n".join(lines) + "\n", encoding="utf8", newline="\n")


if __name__ == "__main__":
    render()
