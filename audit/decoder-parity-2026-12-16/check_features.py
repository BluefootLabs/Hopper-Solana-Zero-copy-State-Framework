"""Check the public feature list and build the recorded configurations."""
import json
from pathlib import Path
import subprocess
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def main():
    record = json.loads((HERE / "features.json").read_text(encoding="utf-8"))
    old = subprocess.check_output(
        ["git", "show", record["priorCommit"] + ":Cargo.toml"], cwd=ROOT
    )
    previous = tomllib.loads(old.decode())["features"]
    with (ROOT / "Cargo.toml").open("rb") as source:
        current = tomllib.load(source)["features"]
    if previous != current:
        for key in sorted(previous.keys() | current.keys()):
            if previous.get(key) != current.get(key):
                print(f"{key}: {previous.get(key)} -> {current.get(key)}")
        raise SystemExit("Root feature definitions changed")

    modes = {"minimal": ["--no-default-features"], "all": ["--all-features"]}
    for feature in previous:
        modes[feature] = ["--no-default-features", "--features", feature]
    if modes.keys() != record["libraryCheckExitCodes"].keys():
        raise SystemExit("The configurations differ from the recorded run")

    command = ["cargo", "check", "-p", "hopper-lang", "--lib", "--locked", "--offline"]
    for name, options in modes.items():
        print(name, flush=True)
        subprocess.run([*command, *options], cwd=ROOT, check=True)
    print(f"{len(previous)} features unchanged, {len(modes)} configurations passed")


if __name__ == "__main__":
    main()
