"""Time a program rebuild, optionally through a confirmed fresh deployment."""

import argparse
import json
from pathlib import Path
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("framework", choices=["anchor", "hopper", "pinocchio"])
    parser.add_argument("manifest", type=Path)
    parser.add_argument("bin_dir", type=Path)
    parser.add_argument("timing", type=Path)
    parser.add_argument("driver", nargs=argparse.REMAINDER, help="local validator driver command")
    args = parser.parse_args()
    driver = args.driver[1:] if args.driver[:1] == ["--"] else args.driver
    if args.timing.exists():
        parser.error("supply a fresh timing output")
    source = args.manifest.parent / "src/lib.rs"
    if not source.is_file():
        parser.error("use a disposable working copy containing src/lib.rs")
    # Cargo will recompile this program while reusing its warmed dependencies.
    source.touch()
    build = ["cargo-build-sbf", "--tools-version", "v1.57", "--arch", "v3"]
    if args.framework != "anchor":
        build.append("--lto")
    build.extend(["--manifest-path", str(args.manifest), "--sbf-out-dir", str(args.bin_dir), "--", "--locked"])
    started = time.perf_counter_ns()
    subprocess.run(build, check=True)
    built = time.perf_counter_ns()
    result = {"framework": args.framework, "programBuildMs": round((built - started) / 1e6)}
    if driver:
        result.update(measure_deploy(driver, started))
    with args.timing.open("x", encoding="utf8") as output:
        json.dump(result, output, indent=2)
        output.write("\n")


def measure_deploy(driver, started):
    verified = None
    event = None
    with subprocess.Popen(driver, stdout=subprocess.PIPE, text=True) as child:
        for line in child.stdout:
            if not line.startswith("{"):
                continue
            message = json.loads(line)
            if message.get("milestone") == "firstDeploy":
                if verified is not None:
                    raise ValueError("duplicate deployment milestone")
                verified = time.perf_counter_ns()
                event = message
        if child.wait():
            raise RuntimeError("the faucet SDK scenario failed")
    if verified is None:
        raise RuntimeError("enable HOPPER_TRIAL_REPORT_FIRST_DEPLOY=1 in the driver environment")
    return {
        "buildThroughVerifiedFirstDeployMs": round((verified - started) / 1e6),
        "firstDeploy": event,
    }


if __name__ == "__main__":
    main()
