"""Port a token reader, run its generated entry point and check an unsupported constraint."""
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SOURCE = """use anchor_lang::prelude::*;
use anchor_spl::token_interface::{Mint, TokenAccount};
declare_id!("Fg6PaFpoGXkYsidMpWTK6W2BeZ7FEfcYkg476zPFsLnS");
#[program]
pub mod inspect {
    use super::*;
    pub fn read(_ctx: Context<Read>) -> Result<()> { Ok(()) }
}
#[derive(Accounts)]
pub struct Read<'info> {
    pub vault: InterfaceAccount<'info, TokenAccount>,
    pub mint: InterfaceAccount<'info, Mint>,
    pub authority: Signer<'info>,
}
"""


def generate(cli, folder, source):
    program = folder / "input"
    out = folder / "output"
    (program / "src").mkdir(parents=True)
    (program / "Cargo.toml").write_text(
        '[package]\nname = "inspect"\nversion = "0.1.0"\nedition = "2021"\n'
        '[dependencies]\nanchor-lang = "1"\nanchor-spl = "1"\n', encoding="utf-8"
    )
    (program / "src/lib.rs").write_text(source, encoding="utf-8")
    subprocess.run([cli, "port", "--source", program, "--local-hopper", ROOT,
                    "--out", out], check=True)
    return out


def main(cli, folder):
    accepted = generate(cli, folder / "token", SOURCE)
    with (accepted / "Cargo.toml").open("a", encoding="utf-8") as dest:
        dest.write(f'\n[dev-dependencies]\nhopper-svm = {{ path = "{ROOT.as_posix()}/crates/hopper-svm" }}\n')
    with (accepted / "src/lib.rs").open("a", encoding="utf-8") as dest:
        dest.write("\n" + (HERE / "guards.rs").read_text(encoding="utf-8"))
    subprocess.run(["cargo", "test", "--offline", "--lib", "token_accounts_are_checked"],
                   cwd=accepted, check=True)
    rejected = generate(cli, folder / "blocked", SOURCE.replace(
        "pub mint:", "#[account(extensions::group_pointer::authority = authority)]\n    pub mint:"
    ))
    result = subprocess.run(["cargo", "check", "--offline", "--lib"], cwd=rejected,
                            text=True, capture_output=True)
    notes = (rejected / "PORTING.md").read_text(encoding="utf-8")
    for message in ["Read.mint", "extensions::group_pointer::authority"]:
        if not result.returncode or message not in result.stderr or message not in notes:
            raise RuntimeError(result.stderr + "\n" + notes)
    print("Unsupported extension policy blocked at Read.mint")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
