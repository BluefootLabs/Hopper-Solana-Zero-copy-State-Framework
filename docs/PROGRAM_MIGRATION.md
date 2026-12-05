# Moving a program to Hopper

An Anchor program keeps its shape in Hopper. Accounts structs, constraints
and handlers read the same. What changes is underneath: state is read where
it sits in the account instead of being deserialized and written back, and
the checks run before your handler for a fraction of the compute units.

## The same counter, both ways

One counter per authority, at `["counter", authority]`. In Anchor:

```rust anchor
#[program]
pub mod counter {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>) -> Result<()> {
        ctx.accounts.counter.authority = ctx.accounts.authority.key();
        ctx.accounts.counter.bump = ctx.bumps.counter;
        Ok(())
    }

    pub fn increment(ctx: Context<Increment>) -> Result<()> {
        ctx.accounts.counter.count = ctx.accounts.counter.count.checked_add(1).unwrap();
        Ok(())
    }
}

#[account]
#[derive(InitSpace)]
pub struct Counter {
    pub authority: Pubkey,
    pub count: u64,
    pub bump: u8,
}

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(
        init,
        payer = authority,
        space = 8 + Counter::INIT_SPACE,
        seeds = [b"counter", authority.key().as_ref()],
        bump,
    )]
    pub counter: Account<'info, Counter>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    pub authority: Signer<'info>,
    #[account(
        mut,
        seeds = [b"counter", authority.key().as_ref()],
        bump = counter.bump,
        has_one = authority,
    )]
    pub counter: Account<'info, Counter>,
}
```

In Hopper, from
[the seeded counter](../bench/framework-comparison/programs/counter/hopper-seeded/src/lib.rs):

```rust
pub const SEED: &[u8] = b"counter";

#[account(seeds = [SEED, authority: Address])]
pub struct Counter {
    pub count: u64,
}

#[derive(Accounts)]
#[instruction(bump: u8)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, seeds = [SEED, authority], bump = bump)]
    pub counter: InitAccount<'info, Counter>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    pub authority: Signer<'info>,

    #[account(seeds = [SEED, authority])]
    pub counter: StateMut<'info, Counter>,
}
```

```rust
#[program(profile = "tiny")]
mod counter_program {
    use super::*;

    #[instruction(0)]
    pub fn initialize(_ctx: Ctx<Initialize>, _bump: u8) -> ProgramResult {
        log("Counter initialized");
        Ok(())
    }

    #[instruction(1)]
    pub fn increment(ctx: Ctx<Increment>) -> ProgramResult {
        ctx.accounts.counter.count.checked_add_assign(1)?;
        log("Counter incremented");
        Ok(())
    }
}
```

What moved:

- The layout declares its seeds. Creation stores the authority and the bump
  after the count, and nothing your handler does with `&mut Counter` can
  reach them. `count: u64` is kept as an alignment-1 integer, changed in
  place.
- There is no `space`. The layout has one size.
- `init` takes the bump from the instruction and checks that it is the
  canonical one, where Anchor's bare `bump` searches for it on chain. A bare
  `bump` works in Hopper too, and searches.
- The account is created when the context binds, so `initialize` has
  nothing left to do. The underscore on `_bump` only says the handler does
  not read it; the argument is `bump` in the manifest and the clients.
- `increment` names the seeds and nothing else. The account stores them, so
  the context compares the signer with the stored authority instead of
  deriving the address again.
- `StateMut` holds the counter for the whole handler. The add is checked for
  overflow, and a second borrow, a close or a resize of the counter is
  refused until the handler returns.

The two programs are measured side by side in
[the benchmarks](../BENCHMARKS.md), with pina's numbers for Anchor.

## Mapping

| Anchor | Hopper |
|---|---|
| `declare_id!("..")` | `hopper::declare_id!("..")` |
| `#[program] pub mod name` | `#[program] mod name`, each handler numbered with `#[instruction(N)]` |
| `Context<T>`, `Result<()>` | `Ctx<T>`, `ProgramResult`. `Result<T, ProgramError>` publishes `T` as return data |
| `#[account]` with `#[derive(InitSpace)]` | `#[account]` on a plain struct, read in place |
| `Account<'info, T>` | `StateMut<'info, T>` held for the handler, `State<'info, T>` read only, or `Account<'info, T>` borrowed per use with `get()` and `get_mut()` |
| `#[account(init, payer, space, seeds, bump)]` | `#[account(init, payer, seeds, bump)]`, created when the context binds |
| `ctx.bumps.counter` | `ctx.bumps.counter` |
| `has_one`, `constraint = expr @ Err` | the same. A field name in a constraint is the account: `vault.lamports()`, and `vault.load::<Vault>()?.cap` for a field of its layout |
| `require!`, `#[error_code]` with `#[msg("..")]` | `require!`, `#[hopper::error_code]` with `#[msg("..")]` |
| `#[event]` | `#[hopper::event]` |
| The IDL | The manifest, with an Anchor IDL projection and generated clients |

Instruction discriminators are one byte where Anchor's are eight, and the
account header is 16 bytes where Anchor's discriminator is eight. Clients
are regenerated from the manifest, and accounts that already exist need a
migration or an external adapter, below.

## Account and asset contract

- Declare signer, writable, owner, seed, and relationship constraints.
- Distinguish supplied bumps from canonical derivation and persist the validated
  value when an application uses stored bumps.
- Transfer wallet SOL through the System Program. Transfer tokens through the
  correct token program, with explicit mint, authority, and extension policy.
- Preserve live rent when debiting a program-owned data account.
- Release state borrows before CPI and test failure after earlier CPIs succeed.

## State and clients

Choose a headered or compact layout consciously. Headered layouts carry a
16-byte identity/version contract. Use external account adapters when a foreign
wire format must remain unchanged. A framework change does not make old account
bytes compatible automatically.

Use bounded strings/vectors for capped variable fields, and explicit final tails
for deliberate remaining-byte formats. Export the manifest, regenerate clients,
and compare instruction payloads and account flags with the intended ABI.

Run compiled success, refusal, and rollback fixtures. Deploy the tested artifact
on devnet and verify real balances and account closures. See
[funded escrow](../examples/hopper-escrow) and
[bounded multisig](../examples/hopper-bounded-multisig) for complete lifecycles.
