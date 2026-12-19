# Moving a program to Hopper

An Anchor program keeps its shape in Hopper. Accounts structs, constraints
and handlers read the same. What changes is underneath: state is read where
it sits in the account instead of being deserialized and written back, and
the checks run before your handler for a fraction of the compute units.

To start from the program you have, `hopper port --source <program-crate> --out <new-directory>`
rewrites an Anchor, Quasar or Pinocchio crate as a Hopper one and lists
what it left for you in `PORTING.md`.
[CLI usage](../tools/hopper-cli/README.md#port-a-program-from-its-source)

Start with **Build blocked** in `PORTING.md`. The generated code stops at
a `compile_error!` when the translator cannot preserve an account check.
For example, an unknown extension policy on `Read.mint` names the field
and the missing constraint. Restore the check and its error, test a bad
account and remove the diagnostic. Review ownership changes before using
`assign`. The translator cannot prove the program may give an account away.

A translated `Mint` or `TokenAccount` may appear as `UncheckedAccount`.
For existing accounts the generated context checks the program owner,
the token base layout and initialization. Frozen accounts are initialized.
A transfer can still require additional checks on the mint, authority,
frozen state or extensions. See the [executable example](../audit/upgrade-review-2026-12-18/guard_check.py).

Replay accepted and refused instructions with the original clients before
deploying. Compiling the generated crate alone cannot establish wire
compatibility or matching error codes.

For an existing Hopper PDA with a fixed seed and a signing authority,
[upgrading a headerless account](WRITING_HOPPER_PROGRAMS.md#upgrading-a-headerless-account)
explains how to keep its address, allocation and rent while adding a full
layout ID. This changes the account decoder and requires a signer on access.
If every stored key must remain readable, a managed PDA can also
[keep its keys](WRITING_HOPPER_PROGRAMS.md#keeping-every-stored-key)
when the new body frees eight bytes. That path preserves signer-free
reads and checks the creation address on every access.

For a counter that needs every value bit, [share the revision ID](WRITING_HOPPER_PROGRAMS.md#when-every-value-bit-is-in-use)
across accounts. Keep the original program ID, seed word and signer.
Register the new ID once, include its read-only account in the new
instructions and deploy a reader for each live version. After the
conversion the old program cannot interpret the new bytes. Reinstalling
the old executable alone will not roll back the migrated accounts.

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

In 0.6, put the existing client's Anchor IDL beside the program and use
`#[program(discriminators = "idl/original.json")]`. Mark each ported handler
with `#[instruction]`. Hopper looks up the handler by name at compile time.
It supports one to eight discriminator bytes and reserves the selectors of
unported instructions. An explicit tag on a ported handler must match the IDL.
The path is relative to the crate's Cargo.toml. Add `require_all_instructions`
to the program attribute when every instruction must be present. Compilation then
lists any IDL instructions missing a handler.

The program still supplies the original account order and privileges, argument
encoding, persisted layout, results and errors its clients depend on. A final
`&[u8]` handler argument can read Borsh bytes directly. To read an existing
account, generate its adapter with `declare_program!` and bind an
`ExternalAccount`. Hopper's native headered layouts use a 16-byte header.
Replay the original client against both programs at the same program ID before
upgrading. The weighbridge fixture exercises that process for its scale.

Clients can branch on a transaction's numeric error. Port that part of the
interface with `#[instruction(decode_error = wire_error, bind_error = account_error)]`.
`wire_error(ProgramError) -> ProgramError` handles argument decoding.
`account_error` handles a failure while constructing the typed context. It takes
the error, a slice of the accounts visible to the binder and the instruction
bytes after the selector, and returns a `ProgramError`. A port can use them to reproduce
the original precedence when several constraints fail. Both hooks
return an error. Handler, CPI and entrypoint errors retain their own paths.
For example, the weighbridge returns custom error 102 for a truncated argument
even when the account is also read-only. If a client uses Anchor's structured
errors, it also reads the program logs. The weighbridge emits the original
`ConstraintZero` message when it rejects repeated initialization, and the
original TypeScript SDK checks the parsed code, account name and message.

For an Anchor port, select incoming instructions from the original IDL.
If you also have the original crate, pass it to `hopper port --crate`.
The generated fields can show the original account types, PDA seeds and
relationships from crate-root context declarations. Follow the source context
when it lives elsewhere. These comments are a checklist for implementing
the handler's constraints. A malformed fixed address in the IDL stops the
port before it writes the output directory. [CLI usage](../tools/hopper-cli/README.md#start-an-anchor-port)

The generated type reads arguments in declaration order. This example counts
the intact seals in a borrowed vector. A vector of fixed-size
structs borrows the instruction bytes, including at unaligned offsets.

```rust,ignore
hopper::declare_program!(bridge, "idl/weighbridge.json", decode { inspect });

#[instruction(parse_tail = bridge::inputs::Inspect::parse, decode_error = invalid_arguments)]
pub fn inspect(_ctx: Ctx<Read>, args: bridge::inputs::Inspect<'_>) -> Result<u64, ProgramError> {
    Ok(args.seals.iter().filter(|seal| seal.intact.get()).count() as u64)
}
```

Here `invalid_arguments` maps a parsing failure to the original program's
error. The generated parser checks lengths, UTF-8, option tags, booleans and
enum tags, including inside borrowed structs and vectors. It accepts trailing
instruction bytes as Anchor does.

No argument needs a parser written by hand. A fixed-size struct is read in
place. A type of varying length becomes a borrowed view in `bridge::views`.
A struct that holds a string is a struct of `&str` and integers. An enum
whose variants carry values is a Rust enum. A vector of either is a
`BorshSeq`: checked once when the arguments are read, then walked with no
copy and no allocation. `decode { * }` selects every instruction in the IDL.

```rust,ignore
hopper::declare_program!(bridge, "idl/weighbridge.json", decode { * });

#[instruction(parse_tail = bridge::inputs::Admit::parse, decode_error = invalid_arguments)]
pub fn admit(_ctx: Ctx<Read>, args: bridge::inputs::Admit<'_>) -> Result<u64, ProgramError> {
    let toll = args.stop.toll.unwrap_or(args.fee);
    Ok(match args.class {
        bridge::views::Class::Car => toll,
        bridge::views::Class::Truck { axles } => toll + u64::from(axles),
        bridge::views::Class::Convoy(count, lead) => toll * u64::from(count) + lead.len() as u64,
    })
}
```

The same views read stored Borsh. `BorshReader::new(bytes).view::<bridge::views::Ledger>()`
checks a whole ledger and borrows its strings and vectors from the account.
Lend a large view to a closure and keep it off the return path: returning
the weighbridge's ledger view copied thirty words and cost `peek` 119 CU.

A float is an `f32` or an `f64`, and a NaN is refused as Borsh refuses it.
A `u256` is its 32 little-endian bytes.

Three shapes are refused by name at compile time: a generic type, a type
that holds itself with no vector between, and a vector of values that take
no bytes. Under `decode { * }` an instruction with such an argument keeps
its bytes as `undecoded: &[u8]`, so the rest of the program still builds.

New ports with instruction arguments use `decode_checked { * }`. If the generator cannot represent
an argument, compilation identifies the instruction, argument and type.
This also catches an incompatible IDL change when you rebuild a port.

Use `values.iter().nth(index)` to read one element of a borrowed sequence.
The reader checks enum tags and payloads when it constructs the view.
If the remaining bytes fit exactly one minimum-width value per element,
the iterator can jump to the index. A sequence containing longer values
can also qualify after you consume its longer prefix. This works for
instruction data and stored Borsh accounts with their existing layouts.

When replacing an Anchor account decoder with a fixed-prefix view, preserve
the original decoder's validation before writing. For example, Marinade's
pause instruction reads one boolean, but its original decoder requires both
stored boolean bytes to be 0 or 1. The port checks both, then checks the
trailing enum tag and its payload length. Extra account allocation after the
serialized value stays valid. [Marinade port and replay](../audit/framework-cycle-2026-12-12/marinade/README.md)

The decoders are held to the Borsh crate. A test encodes three calls with
Borsh's own derive, cuts each at every length and sets every byte to every
value. Of 107,776 inputs, Borsh and the generated decoder accept 70,305 to
the same bytes and refuse the other 37,471.
[Test](../tests/declare_program_views.rs)
[Complete example](../bench/anchor-idl/replacement/src/lib.rs)

The weighbridge also uses `#[program(split_account_scan = true, ...)]`.
On loaders with the account pointer table, the generated entrypoint passes the
table directly to the program. A separate function holds the scratch space for
older loaders that need to walk the accounts. This lets the compiler inline the
program bridge on the table path. Compare the deployed size and CU for your own
instructions before choosing this option. It applies to the full-account
entrypoint. The tiny profile already has a count-exact entrypoint.

An original client may also inspect the error for an unrecognized selector.
On a full-account program, set `unknown_discriminator_error = 101` in
`#[program(...)]` to return that custom code for unmatched instructions. The
weighbridge uses 101 because its original Anchor dispatcher returns that code
for a truncated selector and for an unregistered one. This setting applies
before any handler runs. Once a selector matches, its handler's `decode_error`
and `bind_error` mappings apply.

Use `parse_tail` when the original program has its own argument format. Hopper
decodes the ordinary leading arguments, gives the remaining bytes to your
parser once, then binds the accounts. The parser can return references into
the input. The handler takes that value by its Rust type. For example, this
port reads a length-prefixed Borsh string following a native one-byte mode:

```rust,ignore
fn read_label(bytes: &[u8]) -> Result<&str, ProgramError> {
    hopper::hopper_runtime::BorshReader::new(bytes).str()
}

#[instruction(3, parse_tail = read_label)]
pub fn label(_ctx: Ctx<Read>, mode: u8, name: &str) -> ProgramResult {
    require!(mode == 0, ProgramError::InvalidArgument);
    hopper::hopper_runtime::log::log(name);
    Ok(())
}
```

A context constraint can use the encoded tail. Declare the context argument as
`&[u8]` and set `ctx_args` on the handler to the number of context arguments.
The generated instruction builder also takes the already-encoded tail as `&[u8]`.
The manifest advertises it as `Rest`. The parser owns trailing-byte policy
and can use `decode_error` to report the original program's numeric error.
The weighbridge uses this path for structs, enum variants, optional values
and vectors whose elements it reads in place.

## Account and asset contract

- Declare signer, writable, owner, seed, and relationship constraints.
- Distinguish supplied bumps from canonical derivation and persist the validated
  value when an application uses stored bumps.
- Transfer wallet SOL through the System Program. Transfer tokens through the
  correct token program, with explicit mint, authority, and extension policy.
- Preserve live rent when debiting a program-owned data account.
- Release state borrows before CPI and test failure after earlier CPIs succeed.

## State and clients

Keep the deployed wire format when porting existing state. The default
header carries identity and version in 16 bytes. Use external account
adapters when a foreign wire format must remain unchanged.

For new PDAs, [managed layouts](WRITING_HOPPER_PROGRAMS.md#managed-layouts-for-new-pdas)
can bind the layout ID to the first seed. This changes the address. Keep
existing declarations pinned when porting a live program. A newly created
headerless account carries no independent version, so ordinary header migrations
cannot identify its source.

A managed PDA with one fixed seed and one signing key can
[upgrade in place](WRITING_HOPPER_PROGRAMS.md#upgrading-a-headerless-account)
when the signer will be available for every subsequent access. Hopper
checks the full source address, then reuses the stored key space for
the new layout ID, bump, revision and any added fields. The client must
switch decoders. A legacy short tag alone cannot prove which writer
created an account.

Use bounded strings/vectors for capped variable fields, and explicit final tails
for deliberate remaining-byte formats. Export the manifest and generate clients
for a new ABI. For an existing ABI, replay the original clients and check the
instruction payloads, account flags, results and state bytes.

Run compiled success, refusal, and rollback fixtures. Deploy the tested artifact
on devnet and verify real balances and account closures. See
[funded escrow](../examples/hopper-escrow) and
[bounded multisig](../examples/hopper-bounded-multisig) for complete lifecycles.
