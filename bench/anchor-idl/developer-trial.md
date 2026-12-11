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
