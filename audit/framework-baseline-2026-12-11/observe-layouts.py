"""Build Pina's pinned host verifier with post-execution account-size observations."""

import argparse
import shutil
import subprocess
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pina", type=Path)
    parser.add_argument("scratch", type=Path)
    args = parser.parse_args()
    source = args.pina / "benchmarks/framework-comparison/verifier"
    scratch = args.scratch.resolve()
    scratch.mkdir(parents=True, exist_ok=False)
    (scratch / "src").mkdir()
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copyfile(source / name, scratch / name)
    code = (source / "src/main.rs").read_text(encoding="utf8")
    for role, variable, marker in [
        ("counter", "counter_account", 'find_account(&initialize_result, &counter, "initialize");'),
        ("vault", "vault_acc", 'find_account(&init_res, &vault, "vault initialize");'),
        ("treasury", "treasury_acc", 'find_account(&res, &treasury, "init_treasury");'),
        ("member", "member1_pda_acc", 'find_account(&res, &member1_pda, "add_member(1)");'),
        ("proposal", "proposal0_acc", 'find_account(&res, &proposal0_pda, "create_proposal");'),
    ]:
        if code.count(marker) != 1:
            raise ValueError(f"upstream {role} observation point changed")
        observation = (
            f'assert_eq!({variable}.owner, program_id);\n'
            f'let size = {variable}.data.len();\n'
            f'eprintln!("LAYOUT {role} {{size}} {{}}", mollusk.sysvars.rent.minimum_balance(size));'
        )
        code = code.replace(marker, marker + "\n" + observation)
    (scratch / "src/main.rs").write_text(code, encoding="utf8")
    subprocess.run(["cargo", "build", "--release", "--locked", "--manifest-path",
                    str(scratch / "Cargo.toml")], check=True)


if __name__ == "__main__":
    main()
