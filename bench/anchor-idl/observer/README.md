# Observer packet for the independent faucet trial

The trial is open. This directory contains blank materials and synthetic tests.
[Protocol](../developer-trial.md) · [Participant handout](task.md) · [Private record template](attempt.json)

## Before the session

Recruit Solana developers new to Hopper. Explain that stopping is allowed and
that you need separate permission to publish aggregate results. Record their
decision privately. Keep aliases, commands, timings, consent, signatures and
receipts outside the repository. Never collect keys. Hand out only the task,
the common inputs and the public guides for the assigned framework. Keep
completed ports, reference answers and observer scripts separate.

Use the same [original Drift crate](https://github.com/drift-labs/protocol-v2/tree/13e8e9b8d614f3b62e3a65a8c372c819e6529aeb/programs/token_faucet),
IDL, SDK 2.163.0-beta.0, account snapshot and acceptance tests on all three
attempts. Record the snapshot SHA-256, exact framework revision, machine,
compiler, platform tools, validator version and dependency cache state. Start
each attempt with a disposable payer and a fresh local ledger. Check the
[observer rehearsal](../../../audit/faucet-rehearsal-2026-12-11/README.md#reproduction)
before bringing in participants. Use the same help policy for everyone.

Assign the next row before the participant opens the task. Repeat in blocks
of six, balancing prior Anchor and Pinocchio experience. Keep assigned order
even when someone stops. Only create records for attempts that begin.

| Row | First | Second | Third |
| --- | --- | --- | --- |
| 1 | Hopper | Anchor | Pinocchio |
| 2 | Anchor | Pinocchio | Hopper |
| 3 | Pinocchio | Hopper | Anchor |
| 4 | Pinocchio | Anchor | Hopper |
| 5 | Hopper | Pinocchio | Anchor |
| 6 | Anchor | Hopper | Pinocchio |

## Record each attempt

Read the same introduction before each session.

> We're testing the tools and the guides. You can pause or stop whenever
> you want. I'll record elapsed time, where you asked for help and which
> checks passed. I'll keep individual notes private. May I include your
> results in a group summary, including any attempt you stop early?

Record the answer before starting. Use the same neutral prompt for a
request for help, "What did you expect to happen, and what did you see?"
Offer a public documentation link first. Log any further hints or direct
intervention. Keep the expected error code and the completed port private.

Copy `attempt.json` once per start into a private directory. Use one stable
alias per participant. Keep other files, including receipts, in another
directory. Enter exact framework names from the table. Use `none` for no
prior experience. Set `aggregateConsent` to true only with explicit permission.

Start a continuous clock and an active-work clock when the task opens.
Pause only the active clock during unattended waits and breaks. Enter both
cumulative times in seconds at first build, verified deploy, working mint,
correct diagnosis, successful upgrade and end. Leave unreached milestones
null. Record nonoverlapping build and download waits separately, including
zero. Stop the deployment clock only when the transaction is confirmed at
the intended address and the installed program matches the built ELF.
Record that signature and the verified SHA-256.

For each snag append an object to `friction` with a short, anonymous
`code`, the exact command, error or page in `trigger`, and the assistance
in `help` (or `none`). Redact credentials. Afterward group equivalent
events under consistent lowercase codes using letters, digits and hyphens.
Codes appear in the aggregate. Review them for identifying information.

Use the [paired client and upgrade checks](../../../audit/port-verification-2026-12-11/README.md)
on each submitted program. Score all three SDK operations, repeat initialization
(error 0), transfer by a different admin (2001), complete rollback in both
cases, the participant's explanation, the loader upgrade and continued use of
existing accounts by the unchanged client. Record the paired receipt location.
Leave failed or unobserved checks false and describe the stopping point.

## Report results

From the repository root, run the tests and generate a private summary.

```sh
python -m unittest discover -s bench/anchor-idl/observer
python bench/anchor-idl/observer/report.py /path/to/private/attempts
```

Use the full set of starts. The script refuses an empty set, missing consent,
duplicate attempts or skipped positions. If consent is missing, pause reporting.
Do not drop incomplete attempts. Check the roster, revisions, cache balance and
receipts by hand before releasing aggregates. The script cannot verify those
against a validator. Review small groups for possible identification.

For each framework report deployed / started, median wall and active seconds
among verified deployments, and completed / started. Include the first-position
breakdown and order counts. A null median means no verified deployments.
Rank Hopper friction by distinct participants. Include ties at third place,
then reproduce, fix and retest the leading issues. Keep machine rehearsal
timings and synthetic test data out of the participant results.
