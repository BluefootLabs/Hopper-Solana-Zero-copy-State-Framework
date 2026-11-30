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
- Compare against hand-written Pinocchio, the floor every Solana framework is
  measured against, and say that the column is pina's own fixture rebuilt by
  the same script. The full table, with pina's published Pina, Quasar, and
  Anchor v2 rows, lives in the repository and is linked, not retyped.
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
