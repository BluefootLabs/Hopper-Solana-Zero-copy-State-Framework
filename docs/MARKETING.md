# Hopper product language

Lead with a program the reader can build. Show the scaffold command, the handler they will edit, and how to run the tests. Explain how a typed borrow reads account bytes in place. Give CU and executable size for a named workload and toolchain. Link dated devnet results separately from local VM measurements.

Keep the language plain. Say what a program does and what it costs. Name a
mechanism only when it explains the benefit ("accounts are read in place",
"the PDA is checked with one hash from the stored bump"). A reader who has
never written a Solana program should follow the first screen of any page.

Rules that do not change:

- Every capability statement points to shipped code, and an unreleased API
  says which release carries it.
- Every performance statement names the workload, the date, the commit, and
  the toolchain, and links the script that reproduces it. Numbers are written
  from `bench/framework-comparison/results/results.json`, never by hand; the
  site keeps its figures in one file (`lib/measurements.ts`).
- Compare against the frameworks readers are choosing between: hand-written
  Pinocchio, Pina, Quasar and Anchor. Hopper rows are measured here; every
  other row is pina's published measurement at the versions it names, and
  says so. Show every row of a table, including the ones where Hopper is
  behind, and say why it is behind. Generate the table from `results.json`
  (`scripts/bench-framework-comparison.py` for the guides,
  `scripts/sync-measurements.mjs` for the site), never by hand.
- The program shown first is the program measured. A sample written for the
  page and a fixture tuned for the benchmark are two programs, and a reader
  who builds the first should get the second's numbers.
- Safety statements explain their boundary: what is checked, where, and what
  the unchecked path is. The self-audit covers Hopper's own code; it is not
  an external audit, and the readiness page says what is still open.
- Distinguish working examples from building blocks and planned work. An
  order store is not a settlement engine; token helpers are not an airdrop
  product; cNFT support needs a Bubblegum integration.

Public guides explain Hopper's APIs and application behavior. Keep research
notes and engineering analysis out of product READMEs, guides, and marketing
pages.

Run `python scripts/check-doc-links.py --website ../Hopper-Website` from the framework checkout to check local guide destinations, crate README links, and indexed website guides against their framework source paths.
