# Holds at their edges

A signal mast and its logbook, one of each per keeper. Every instruction
holds what it touches as `State` or `StateMut`. The program is small on
purpose: it is here to pin what a hold does when the handler returns,
refuses, drops it or releases it.

A hold the entrypoint of a `profile = "tiny"` program takes for a handler
lasts until the instruction ends.
Nothing reads an account's borrow state after the program returns, so the
program spends nothing giving the account back.

| Instruction | What it shows |
| --- | --- |
| `hoist` | A held account written in place. Each call finds it free again. |
| `hoist_and_note` | Two exclusive holds. A bad second account is refused for its own fault. |
| `look_after_drop` | Dropping a hold does not give the account back. Refused on chain. |
| `look_after_release` | `release()` does. |
| `look_after_handoff` | The same with the hold passed to a function that releases it. |
| `copy` | A shared hold read while another account is written. |
| `strike` | A field declared `close` is given back for the close. Its neighbour stays held. |

On the compiled program, sBPF v3, 11,936 bytes, as the test prints them:
`hoist` 69 CU, `hoist_and_note` 123, `copy` 116, `strike` 212,
`look_after_release` 86 and `look_after_handoff` 87.

```sh
cargo-build-sbf --manifest-path bench/scoped-holds/program/Cargo.toml --arch v3
cargo test -p hopper-scoped-holds-fixture --test holds -- --nocapture
```

The test looks for `target/deploy/hopper_scoped_holds_fixture.so` and skips
without it. Set `HOPPER_SCOPED_HOLDS_ELF` to name another build.

[Why holds work this way and what it saved](../../audit/scoped-holds-2026-12-13/README.md)
