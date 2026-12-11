# Independent porting trial

Start with a developer who knows Solana and has never used Hopper. Give them
the original Drift faucet crate, its IDL, its SDK version, a local validator,
the Hopper checkout and the public migration guide. Record the exact commits,
toolchain and machine. Keep the completed port and its test answers with the
observer until the exercise ends.

Ask the participant to port the faucet, run the original client, diagnose
a failed transfer and demonstrate that previously created accounts still
work. Let them choose how to implement it. The observer records active
minutes to first successful build, first working mint, diagnosed refusal
and successful upgrade. Record build and download waits separately. Record
the actual error, page or command at every point where the participant
requests help. A participant who stops is part of the result.

Afterward the observer runs the [paired executable and client checks](../../audit/port-verification-2026-12-11/README.md).
Score each of the three operations, both refusal codes and rollback, and the
unchanged accounts across the loader upgrade. Record how much help the
participant needed alongside the passing checks.

For a comparison, use developers with similar Solana experience and a
second task of comparable size. Counterbalance framework and task order
so the second attempt does not always benefit the same framework. Publish
the observations with participant consent, including incomplete attempts.
This protocol has no participant results yet.

## Comparing Hopper, Anchor and Pinocchio

Give each participant the same source, IDL, SDK, starting account snapshot
and acceptance tests. Use a fresh validator and payer for each attempt.
Rotate all three frameworks through the first, second and third positions.
Report first attempts separately so that remembering the faucet does not
count as an advantage for a framework. Record prior Anchor and Pinocchio
experience and whether dependencies were cached.

Start the clock when the participant opens the task. First deploy ends
when the validator confirms the program at the intended address and the
observer verifies its executable. Record the deployment signature. Track
wall time and active time separately, including build and download waits
in wall time. Completion requires the original client checks, the diagnosed
refusal and the upgrade checks described above.

For each attempt, record a participant alias, framework and revision,
order, build time, deploy time, completion or stopping point, help requested
and the exact command or diagnostic that prompted it. Report deploy times
with the number who deployed and completion as a fraction of everyone who
started. Rank friction points by the number of participants who encountered
each one. Keep raw observations private unless the participant consents to
publication.
