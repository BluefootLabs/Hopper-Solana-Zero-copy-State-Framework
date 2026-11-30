//! # Hopper Smoke Test
//!
//! A single macro-first program that exercises a broad slice of the
//! framework end-to-end, intended to be built to SBF and run on devnet:
//!
//! - `#[account]` versioned zero-copy layout with a self-describing header
//! - `#[derive(Accounts)]` constraints: `init`, `payer`, `space`, `mut`,
//!   `signer`, `has_one`, `close`
//! - `#[program]` dispatch with typed handler args
//! - System-program CPI (`Transfer`) for deposits
//! - Direct lamport debit for program-owned withdrawals
//! - Clock sysvar read via the native syscall path
//! - A typed, zero-alloc event emitted through `sol_log_data`
//! - Checked arithmetic everywhere (no silent overflow)
//! - `safe_close` semantics via the `close` constraint
//! - Self-describing transactions (touch-map support): the `Withdraw`
//!   context opts in via `emit_touch_map`, so every successful
//!   withdraw emits its touch map as one `sol_log_data` record that
//!   `hopper tx explain` decodes into field-level state effects
//!
//! Instructions:
//! - `0` = Initialize (creates the vault account, stamps the clock)
//! - `1` = Deposit     (signer transfers SOL in, count++)
//! - `2` = Withdraw    (authority pulls SOL out, checked, self-describing)
//! - `3` = Close       (authority closes the vault, lamports refunded)
//! - `4` = EmitReceipt (authority bumps the touch counter and emits a
//!   state receipt as an authenticated self-CPI, the `event_cpi`
//!   demo: indexers read it from inner-instruction metadata, which RPC
//!   nodes never truncate, unlike the log-based event on Deposit)
//! - `5` = BumpWholeVault (authority bumps the counter through the
//!   WRAPPER accessor `vault.get_mut()`, the whole-account borrow the
//!   touch map used to be blind to; its emitted map carries one
//!   full-account write record from the instruction-ambient touch log)
//! - `6` = InitNote (creates a `NoteV1`, the OLD layout version, with
//!   forward-compat reserved padding sized so V2 fits without realloc)
//! - `7` = TouchNote (the lazy-migration demo: the context declares
//!   `migrate(from = NoteV1, ...)`, so binding against a V1 note
//!   upgrades it in place, typed transform, header re-stamped v1→v2,
//!   before the handler runs; an already-V2 note binds untouched, so
//!   repeat touches just increment the counter)
//! - `8` = BumpChecked (increments the counter by the caller's expected delta)
//! - `9` = DepositChecked (checks the vault balance delta after the System CPI)

#![cfg_attr(target_os = "solana", no_std)]
#![allow(dead_code, unused_variables)]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod __hopper_sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

// --- State ----------------------------------------------------------

/// The vault account. Versioned so a future layout change is a typed,
/// fingerprinted migration rather than a silent reinterpretation.
#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 7, version = 1)]
pub struct Vault {
    /// Owner allowed to withdraw and close.
    pub authority: Address,
    /// Running lamport balance tracked in state (mirrors the account's
    /// own lamports; kept in state to exercise checked arithmetic).
    pub balance: WireU64,
    /// Number of deposits seen, ever.
    pub deposit_count: WireU32,
    /// Unix timestamp the vault was created (from the Clock sysvar).
    pub created_at: WireI64,
    /// Last slot a deposit landed.
    pub last_deposit_slot: WireU64,
}

/// The OLD note layout (version 1): a narrow tag plus RESERVED
/// forward-compat padding, the pattern that makes in-place layout
/// upgrades possible: V2 (below) claims the reserved bytes, so the
/// same allocation fits both versions and no realloc is ever needed.
#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 8, version = 1)]
pub struct NoteV1 {
    /// Narrow V1 tag (widens to u64 in V2).
    pub tag: WireU32,
    /// Forward-compat reserve V2 claims.
    pub reserved: [u8; 12],
}

/// The NEW note layout (version 2, same discriminator): the tag widened
/// to u64 and a touch counter carved from V1's reserve. Body size is
/// identical to V1 by construction (16 bytes), so `migrate_layout`'s
/// in-place contract always holds.
#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 8, version = 2)]
pub struct NoteV2 {
    /// The V1 tag, widened.
    pub tag: WireU64,
    /// Touches since migration (V2-only field; zeroed by default).
    pub touches: WireU32,
    /// Still-unclaimed reserve.
    pub reserved: [u8; 4],
}

/// The typed upgrade `migrate(from = NoteV1, ...)` runs at bind: widen
/// the tag, let every other V2 field keep its zeroed default.
fn note_v1_to_v2(old: &NoteV1, new: &mut NoteV2) -> core::result::Result<(), ProgramError> {
    new.tag = WireU64::new(old.tag.get() as u64);
    Ok(())
}

// --- Event ----------------------------------------------------------

/// Emitted on every deposit. Align-1 wire types only, so it is a valid
/// zero-copy `Pod` payload for `emit_event`. The two attributes stack:
/// `#[hopper::pod]` supplies the `Pod + FixedLayout` contract
/// `emit_event_tagged` needs, and `#[hopper::event(tag = 1)]` publishes
/// the schema row (`EVENT_DESCRIPTOR`, tag 1, the same tag the
/// `emit_event_tagged(1, ...)` call below writes on the wire).
#[hopper::pod]
#[hopper::event(tag = 1)]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct DepositEvent {
    pub amount: WireU64,
    pub new_balance: WireU64,
    pub deposit_count: WireU32,
    pub slot: WireU64,
}

/// Emitted by `EmitReceipt` as an authenticated self-CPI
/// (`#[accounts(event_cpi)]` + `ctx.emit_event_cpi`). Unlike
/// [`DepositEvent`] above; which rides `sol_log_data` and can be
/// truncated out of RPC logs; this lands in the transaction's
/// inner-instruction metadata. Wire: `[0xE0, 0x1E, 0x02, payload]`,
/// 3 bytes of overhead vs Anchor `emit_cpi!`'s 16.
#[hopper::event(tag = 2)]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct DepositReceipt {
    /// Vault state balance at emission time.
    pub balance: WireU64,
    /// Deposit/touch counter after the bump.
    pub deposit_count: WireU32,
}

// --- Errors ---------------------------------------------------------

hopper::hopper_error! {
    base = 6000;
    Unauthorized,
    InsufficientBalance,
    ZeroAmount,
}

// --- Contexts -------------------------------------------------------

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(init, signer, payer = payer, space = Vault::INIT_SPACE)]
    pub vault: InitAccount<'info, Vault>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(mut, has_one = authority)]
    pub vault: Account<'info, Vault>,

    /// Required because `deposit` CPIs into the System program.
    pub system_program: Program<'info, System>,
}

/// The self-describing context (touch-map support). Two opt-ins compose:
///
/// - `strict_writes`: the `mut(balance)` declaration below is compiled
///   into a static write policy, so any Context-mediated write outside
///   `vault.balance` fails at acquisition time.
/// - `emit_touch_map`: on the handler's **Ok** path (and only then) the
///   generated dispatcher emits the instruction's cumulative touch map
///   as a single `sol_log_data` record, magic `0x7A`, version `0x01`,
///   then `(slot, offset, size, R/W)` entries. `hopper tx explain`
///   decodes it from the transaction's log stream, so a successful
///   withdraw advertises exactly which bytes of which account it wrote.
///   A failed withdraw emits nothing: the dispatcher short-circuits on
///   `Err` before the emit, so a rolled-back instruction never
///   advertises effects it did not keep.
///
/// The emission only compiles in because this crate enables the
/// `touch-map` feature; without it the opt-in is a no-op.
#[derive(Accounts)]
#[accounts(strict_writes, emit_touch_map)]
pub struct Withdraw<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(mut(balance), has_one = authority)]
    pub vault: Account<'info, Vault>,
}

#[derive(Accounts)]
pub struct CloseVault<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(mut, has_one = authority, close = authority)]
    pub vault: Account<'info, Vault>,
}

/// Self-describing through the WRAPPER path: this context opts into
/// `emit_touch_map` but its handler writes via `vault.get_mut()`, a
/// whole-account borrow with no segment lease and no `Context` at the
/// borrow site. The instruction-AMBIENT touch log (same reserved-heap
/// scheme as the lamport gate store) is what makes that borrow visible:
/// the emitted map carries one full-account `W` record. Contrast with
/// `Withdraw` above, whose `mut(balance)` segment lease produces a
/// field-precise 8-byte record.
#[derive(Accounts)]
#[accounts(emit_touch_map)]
pub struct BumpWholeVault<'info> {
    pub authority: Signer<'info>,

    #[account(mut, has_one = authority)]
    pub vault: Account<'info, Vault>,
}

/// Creates a NoteV1, deliberately the OLD version, so a later
/// `TouchNote` demonstrates the lazy migration live.
#[derive(Accounts)]
pub struct InitNote<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(init, signer, payer = payer, space = NoteV1::INIT_SPACE)]
    pub note: InitAccount<'info, NoteV1>,

    pub system_program: Program<'info, System>,
}

/// The lazy-migration demo context: binding against a NoteV1 upgrades
/// it in place (typed transform, header re-stamped v1→v2, account
/// flags preserved) BEFORE the handler runs; a NoteV2 binds untouched.
/// Every instruction using this context is therefore a migration crank.
#[derive(Accounts)]
pub struct TouchNote<'info> {
    pub authority: Signer<'info>,

    #[account(mut, migrate(from = NoteV1, with = note_v1_to_v2))]
    pub note: Account<'info, NoteV2>,
}

/// The `event_cpi` context: the option auto-appends two TRAILING
/// account slots the struct does not declare, the event-authority PDA
/// (seeds `[b"__hopper_event_authority"]`, verified at bind on-chain
/// via the sha256 compare loop) and this program's own account (pinned
/// to `ctx.program_id()`; a self-CPI target must be a transaction
/// account); so the instruction's account shape is
/// `[authority, vault, event_authority, program]`, exactly the two
/// extras Anchor's `#[event_cpi]` appends. The bound context gains
/// `emit_event_cpi(&event)`.
#[derive(Accounts)]
#[accounts(event_cpi)]
pub struct EmitReceipt<'info> {
    pub authority: Signer<'info>,

    #[account(mut, has_one = authority)]
    pub vault: Account<'info, Vault>,
}

// --- Program --------------------------------------------------------

#[program]
mod smoke_program {
    use super::*;

    #[instruction(0)]
    pub fn initialize(ctx: Ctx<Initialize>) -> ProgramResult {
        ctx.init_vault()?;
        ctx.accounts.initialize()
    }

    #[instruction(1)]
    pub fn deposit(ctx: Ctx<Deposit>, amount: u64) -> ProgramResult {
        ctx.accounts.deposit(amount)
    }

    #[instruction(2)]
    pub fn withdraw(ctx: Ctx<Withdraw>, amount: u64) -> ProgramResult {
        hopper::hopper_require!(amount > 0, ZeroAmount);

        // Balance update through the segment lease declared by
        // `mut(balance)`: the write registers in the instruction's
        // segment registry, which is exactly what the Ok-path touch-map
        // emission snapshots, the on-chain record will carry one
        // `W vault [balance..balance+8)` entry for this write.
        {
            let mut balance = ctx.vault_balance_mut()?;
            if balance.get() < amount {
                return Err(InsufficientBalance.into());
            }
            balance.checked_sub_assign(amount)?;
        }

        ctx.accounts.settle_withdraw_lamports(amount)
    }

    #[instruction(3)]
    pub fn close(ctx: Ctx<CloseVault>) -> ProgramResult {
        ctx.close_vault()
    }

    /// The `event_cpi` one-liner demo: bump the vault's touch counter,
    /// then emit the post-state as an authenticated self-CPI receipt.
    /// The dispatcher's generated `[0xE0, 0x1E]` sink (armed because
    /// `EmitReceipt` opted in) authenticates the inner instruction:
    /// event-authority signer + on-chain PDA address pin, so a foreign
    /// program cannot plant forged receipts in this program's
    /// inner-instruction list.
    #[instruction(4)]
    pub fn emit_receipt(ctx: Ctx<EmitReceipt>) -> ProgramResult {
        let (balance, count) = {
            let mut vault = ctx.accounts.vault.get_mut()?;
            vault.deposit_count.checked_add_assign(1)?;
            (vault.balance.get(), vault.deposit_count.get())
        };
        ctx.emit_event_cpi(&DepositReceipt {
            balance: WireU64::new(balance),
            deposit_count: WireU32::new(count),
        })
    }

    /// The wrapper-borrow demo: the SAME state change as a segment
    /// path would make, but through `get_mut()`, and the Ok-path
    /// touch map still describes it (one whole-account write record).
    #[instruction(5)]
    pub fn bump_whole_vault(ctx: Ctx<BumpWholeVault>) -> ProgramResult {
        ctx.accounts
            .vault
            .with_mut(|vault| vault.deposit_count.checked_add_assign(1))
    }

    /// Create a NoteV1 with the given tag, the old shape, on purpose.
    #[instruction(6)]
    pub fn init_note(ctx: Ctx<InitNote>, tag: u32) -> ProgramResult {
        ctx.init_note()?;
        let mut note = ctx.accounts.note.get_mut_after_init()?;
        note.tag = WireU32::new(tag);
        Ok(())
    }

    /// The migration crank: a V1 note is upgraded at bind (before this
    /// body runs), so the handler only ever sees V2; it just counts
    /// the touch.
    #[instruction(7)]
    pub fn touch_note(ctx: Ctx<TouchNote>) -> ProgramResult {
        let mut note = ctx.accounts.note.get_mut()?;
        note.touches.checked_add_assign(1)?;
        Ok(())
    }

    /// Compare the ordinary whole-vault bump with a caller-specified count delta.
    #[instruction(8)]
    #[outcome(credit(vault.deposit_count) = expected_count)]
    pub fn bump_checked(ctx: Ctx<BumpWholeVault>, expected_count: u32) -> ProgramResult {
        ctx.accounts
            .vault
            .with_mut(|vault| vault.deposit_count.checked_add_assign(1))
    }

    /// The System transfer occurs inside the original deposit implementation.
    #[instruction(9)]
    #[outcome(credit(vault.balance) = expected_credit)]
    pub fn deposit_checked(ctx: Ctx<Deposit>, amount: u64, expected_credit: u64) -> ProgramResult {
        ctx.accounts.deposit(amount)
    }
}

impl<'info> Initialize<'info> {
    pub fn initialize(&self) -> ProgramResult {
        // Read the on-chain clock so the vault records its birth time.
        // NOTE: this sample uses the low-level `substrate` layer on purpose to
        // demonstrate it; application code should prefer the ergonomic
        // `hopper::sysvar::Clock::get()` (or `hopper::sysvar::get_clock()`).
        let now = hopper::substrate::sysvar::get_clock()?;

        let mut vault = self.vault.get_mut_after_init()?;
        vault.authority = *self.payer.key();
        vault.balance = WireU64::new(0);
        vault.deposit_count = WireU32::new(0);
        vault.created_at = WireI64::new(now.unix_timestamp);
        vault.last_deposit_slot = WireU64::new(now.slot);
        Ok(())
    }
}

impl<'info> Deposit<'info> {
    pub fn deposit(&self, amount: u64) -> ProgramResult {
        hopper::hopper_require!(amount > 0, ZeroAmount);

        // Move the SOL in via the System program.
        let authority = self.authority.as_account();
        let vault_account = self.vault.as_account();
        hopper::system::Transfer {
            from: authority,
            to: vault_account,
            lamports: amount,
        }
        .invoke()?;

        let now = hopper::substrate::sysvar::get_clock()?;

        let (new_balance, count, slot) = {
            let mut vault = self.vault.get_mut()?;
            vault.balance.checked_add_assign(amount)?;
            vault.deposit_count.checked_add_assign(1)?;
            vault.last_deposit_slot = WireU64::new(now.slot);
            (vault.balance.get(), vault.deposit_count.get(), now.slot)
        };

        // Emit a typed, zero-alloc event for off-chain indexers.
        let event = DepositEvent {
            amount: WireU64::new(amount),
            new_balance: WireU64::new(new_balance),
            deposit_count: WireU32::new(count),
            slot: WireU64::new(slot),
        };
        hopper::systems::emit_event_tagged(1, &event)?;
        Ok(())
    }
}

// --- Program manifest (exported schema) ------------------------------
//
// `hopper compile --emit manifest --package hopper-smoke` renders this
// export to `hopper.manifest.json` from the SAME macro-generated consts
// the runtime enforces. `hopper tx explain` joins decoded self-CPI
// events and touch maps against the published `events` / `layouts`
// tables (tags, field names, offsets, sizes).

hopper::program_manifest! {
    program = smoke_program,
    layouts = [Vault, NoteV1, NoteV2],
    events = [DepositEvent, DepositReceipt],
}

impl<'info> Withdraw<'info> {
    /// Move the withdrawn lamports out. The balance-field update happens
    /// in the handler through the `mut(balance)` segment lease (so it is
    /// captured by the touch map); this settles the actual funds.
    pub fn settle_withdraw_lamports(&self, amount: u64) -> ProgramResult {
        // The vault is program-owned, so debit lamports directly after
        // Hopper has validated authority (`has_one`) and layout.
        let authority = self.authority.as_account();
        let vault_account = self.vault.as_account();
        vault_account.set_lamports(
            vault_account
                .lamports()
                .checked_sub(amount)
                .ok_or(ProgramError::InsufficientFunds)?,
        )?;
        authority.set_lamports(
            authority
                .lamports()
                .checked_add(amount)
                .ok_or(ProgramError::ArithmeticOverflow)?,
        )?;
        Ok(())
    }
}
