# Drift faucet deployment rehearsal

From **prepared source through the first confirmed and byte-verified deployment**, median elapsed time was **23.381 seconds for Hopper, 20.573 for Anchor and 19.315 for Pinocchio**. All nine runs completed the subsequent Drift SDK scenario. The program crate rebuilt on every attempt. Each framework had a warm dependency cache and ran once in each order position. [Per-run measurements](source-timings.json) · [Matching SDK and deployment receipts](source-deploy-receipts.json)

| Framework | Successful scripts | Median program rebuild | Median source to verified deploy | Source-to-deploy range |
| --- | ---: | ---: | ---: | ---: |
| Hopper | 3 / 3 | 1.644 s | 23.381 s | 19.954 to 28.144 s |
| Anchor | 3 / 3 | 2.309 s | 20.573 s | 20.424 to 25.843 s |
| Pinocchio | 3 / 3 | 1.186 s | 19.315 s | 18.781 to 20.786 s |

One Windows monotonic clock measured the interval from just before invoking cargo-build-sbf to receipt of the validator driver's confirmation message. The interval includes WSL process startup, SDK loading, fresh validator startup, deployment, confirmation and checking the installed bytes. The program starts from working source with dependencies already installed. The Windows host was also running benchmark builds, and the ranges overlap. These samples measure this host and workflow. [Timing driver](time-source-deploy.py)

## Prebuilt deployment

All nine scripted runs deployed a prebuilt program on a fresh local ledger and completed initialize, mint, upgrade, mint again and transfer mint authority. Each framework ran once in each order position. The timer starts immediately before the deployment CLI call and stops after the executable bytes and confirmed transaction are verified. It excludes implementation, builds, dependency downloads and validator startup. These timings cover the machine portion of the independent developer trial. [Run receipts](first-deploys) · [Observer protocol](../../bench/anchor-idl/developer-trial.md)

| Framework | Successful scripts | First verified deploy, median | Observed range | ELF bytes |
| --- | ---: | ---: | ---: | ---: |
| Hopper 0.6.0 development | 3 / 3 | 2.606 s | 2.413 to 3.228 s | 15,408 |
| Anchor 0.29.0, original Drift source | 3 / 3 | 3.065 s | 3.056 to 3.739 s | 207,504 |
| Pinocchio 0.12.0, observer implementation | 3 / 3 | 2.866 s | 2.051 to 3.838 s | 12,656 |

The timing ranges overlap on this host. One script is one completed attempt. No independent participants took part. Developer time to first deploy, human completion rates, requested help and the three most common friction points still require the consented trial. [Developer experience source survey](../framework-baseline-2026-12-11/developer-experience.md)

## Historical upgrades

Three additional runs began with Drift's historical devnet executable at its declared address on a local Agave 4.4.2 ledger. The real SDK initialized the faucet. An independently built, immutable caller minted 513 tokens before the upgrade and 513 afterward. The existing account and log subscriptions observed both transactions, and the driver checked unchanged account bytes, lamports and owners across the upgrade. The second mint used the original instruction bytes. Compute includes the external caller and token CPI. [Driver](../port-verification-2026-12-11/upgrade-drift.cjs) · [Caller source](../drift-cpi-upgrade-2026-12-11/README.md)

| Replacement | CU per original nested mint | CU per replacement nested mint | Verified upgrade, one observation | Receipt |
| --- | ---: | ---: | ---: | --- |
| Hopper | 7,710 | 3,083 | 2.520 s | [Hopper](upgrades/hopper.json) |
| Anchor | 7,710 | 5,662 | 3.267 s | [Anchor](upgrades/anchor.json) |
| Pinocchio | 7,710 | 2,735 | 3.014 s | [Pinocchio](upgrades/pinocchio.json) |

Separate paired Mollusk runs compared every resulting account to the original after initialize, mint and transfer. Reinitialization returned custom error 0 and transferring with a different admin returned 2001. Both refusals preserved every supplied account. Each pair uses the same SDK input, program address, keys and rent in the same VM. [Per-operation CU, test source hash and all three outcomes](vm-comparison.json)

## Reproduction

Use Agave CLI and test validator 4.4.2 with cargo-build-sbf 4.4.0 and platform-tools v1.57. The older local Agave 2.3.13 cannot run these v3 images. The historical Anchor image can start from genesis. Agave 4.4.2 requires a rebuilt image for a new deployment of that source. Use Drift SDK **2.163.0-beta.0** for the recorded client and ABI. All validator runs use loopback RPC and disposable test authorities. [Reference input and Hopper build](../port-verification-2026-12-11/README.md)

Build the observer's Pinocchio crate with its checked-in lockfile. To build the Anchor comparison, copy the pinned Drift source at commit `13e8e9b8d614f3b62e3a65a8c372c819e6529aeb` into `src/lib.rs` beside a working copy of the Anchor manifest and lockfile. The manifest activates the legacy Token feature that this faucet uses. It specifies fat LTO and one codegen unit. The original source builds with the manifest profile and without the build tool's separate `--lto` flag. [Pinocchio implementation](pinocchio/src/lib.rs) · [Anchor manifest](anchor/Cargo.toml) · [Drift source](https://github.com/drift-labs/protocol-v2/blob/13e8e9b8d614f3b62e3a65a8c372c819e6529aeb/programs/token_faucet/src/lib.rs)

```sh
study=audit/faucet-rehearsal-2026-12-11
out=target/faucet-rehearsal
mkdir -p "$out/bin" "$out/anchor/src"
cp "$study/anchor/Cargo.toml" "$study/anchor/Cargo.lock" "$out/anchor/"
git -C "$DRIFT_CHECKOUT" show 13e8e9b8d614f3b62e3a65a8c372c819e6529aeb:programs/token_faucet/src/lib.rs > "$out/anchor/src/lib.rs"
cargo build-sbf --tools-version v1.57 --arch v3 --lto --manifest-path "$study/pinocchio/Cargo.toml" --sbf-out-dir "$out/bin" -- --locked
cargo build-sbf --tools-version v1.57 --arch v3 --manifest-path "$out/anchor/Cargo.toml" --sbf-out-dir "$out/bin" -- --locked
```

For the first-deployment benchmark, create one disposable program keypair. Replace the devnet `declare_id!` in the working copy of the Anchor source with that public key and rebuild to another output directory. Hopper and Pinocchio take the deployed ID at runtime. Set `NODE_PATH` to the pinned Drift SDK dependencies and run the rotation below. The nine ledgers use fresh payer and mint keys. The original-address upgrade mode takes an additional path to the immutable caller. [Run rotation](run-first-deploys.sh) · [SDK and caller setup](../drift-cpi-upgrade-2026-12-11/README.md)

```sh
sh "$study/run-first-deploys.sh" "$PROGRAM_KEYPAIR" "$HOPPER_ELF" "$FRESH_ANCHOR_ELF" "$PINOCCHIO_ELF" "$out/first-deploys"
HOPPER_TRIAL_FRAMEWORK=pinocchio node audit/port-verification-2026-12-11/upgrade-drift.cjs \
  "$HISTORICAL_ELF" "$PINOCCHIO_ELF" "$out/pinocchio-upgrade.json" "$IMMUTABLE_CALLER_ELF"
```

For the combined measurement, warm the dependencies of each disposable source copy first. Use one Cargo build job with offline, locked dependency resolution. The timer touches that copy's `src/lib.rs` to force a rebuild. Each timed run needs fresh paths for both output files. The example below runs the builder and local validator on the same OS. For the recorded Windows runs the driver command used `wsl -d Ubuntu --cd <repository> --exec env ... node`, with Linux paths supplied to Node and the same monotonic clock in the parent. [Recorded build settings, per-run values and executable hashes](source-timings.json)

```sh
export CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true
export HOPPER_TRIAL_REPORT_FIRST_DEPLOY=1 HOPPER_TRIAL_FRAMEWORK=pinocchio
export HOPPER_TRIAL_FRESH_PROGRAM="$PROGRAM_KEYPAIR"
python "$study/time-source-deploy.py" pinocchio "$WORKING_MANIFEST" "$out/bin" "$out/timing.json" -- \
  node audit/port-verification-2026-12-11/upgrade-drift.cjs \
  "$out/bin/pinocchio_faucet_rehearsal.so" "$out/bin/pinocchio_faucet_rehearsal.so" "$out/sdk.json"
```
