#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Balance {
    pub wallet: Address,
    pub mint: Address,
    pub amount: WireU64,
}

fn observed(
    accounts: [&AccountView; 4],
    wallet: &Address,
    mint: &Address,
) -> Result<u64, ProgramError> {
    let mut total = 0u64;
    for (index, account) in accounts.iter().enumerate() {
        if accounts[..index]
            .iter()
            .any(|prior| prior.address() == account.address())
        {
            return Err(ProgramError::InvalidArgument);
        }
        let token = ExternalAccount::<hopper::token::SplTokenAccount>::try_new(account)?;
        let holding = token.view()?;
        if !holding.is_initialized() || holding.mint() != *mint || holding.authority() != *wallet {
            return Err(ProgramError::InvalidAccountData);
        }
        total = total
            .checked_add(holding.amount())
            .ok_or(ProgramError::ArithmeticOverflow)?;
    }
    Ok(total)
}

#[cfg(not(feature = "consumer"))]
#[derive(Accounts)]
pub struct Holdings<'info> {
    pub a: UncheckedAccount<'info>,
    pub b: UncheckedAccount<'info>,
    pub c: UncheckedAccount<'info>,
    pub d: UncheckedAccount<'info>,
}

#[cfg(not(feature = "consumer"))]
#[program(max_accounts = 4, sealed)]
pub mod issuer {
    use super::*;

    #[instruction(0)]
    pub fn verify(
        ctx: Ctx<Holdings>,
        wallet: Address,
        mint: Address,
        amount: u64,
    ) -> ProgramResult {
        let h = &ctx.accounts;
        let actual = observed(
            [
                h.a.as_account(),
                h.b.as_account(),
                h.c.as_account(),
                h.d.as_account(),
            ],
            &wallet,
            &mint,
        )?;
        if actual != amount {
            return Err(ProgramError::InvalidArgument);
        }
        Ok(())
    }
}
#[cfg(not(feature = "consumer"))]
hopper::program_manifest! { program = issuer, layouts = [], events = [] }

#[cfg(feature = "consumer")]
mod app {
    use super::*;
    use hopper::sysvar::AccountFact;

    const BALANCE: AccountFact<Balance, 4> = AccountFact::new(
        hopper::address!("CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq"),
        &[0],
    );

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(disc = 104)]
    pub struct Snapshot {
        pub wallet: Address,
        pub mint: Address,
        pub amount: WireU64,
    }

    #[hopper::pod]
    #[derive(Clone, Copy)]
    #[repr(C)]
    pub struct CheckedAllowance {
        pub amount: WireU64,
        pub decimals: u8,
    }

    // SPL Token's published ApproveChecked instruction accepts four accounts
    // for the single-signer form, checks the mint precision, then sets the allowance.
    const APPROVAL: AccountFact<CheckedAllowance, 4> = AccountFact::new(
        hopper::address!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"),
        &[13],
    );

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(disc = 105)]
    pub struct ApprovalRecord {
        pub holding: Address,
        pub mint: Address,
        pub delegate: Address,
        pub owner: Address,
        pub amount: WireU64,
    }

    #[derive(Accounts)]
    pub struct ObserveApproval<'info> {
        pub instructions: UncheckedAccount<'info>,
        #[account(mut)]
        pub record: Account<'info, ApprovalRecord>,
    }

    #[derive(Accounts)]
    pub struct Apply<'info> {
        pub instructions: UncheckedAccount<'info>,
        #[account(mut)]
        pub snapshot: Account<'info, Snapshot>,
    }

    #[derive(Accounts)]
    pub struct Direct<'info> {
        #[account(mut)]
        pub snapshot: Account<'info, Snapshot>,
        pub a: UncheckedAccount<'info>,
        pub b: UncheckedAccount<'info>,
        pub c: UncheckedAccount<'info>,
        pub d: UncheckedAccount<'info>,
    }

    #[derive(Accounts)]
    pub struct Forward<'info> {
        pub consumer: UncheckedAccount<'info>,
        pub instructions: UncheckedAccount<'info>,
        #[account(mut)]
        pub snapshot: UncheckedAccount<'info>,
    }

    #[program(max_accounts = 5, sealed)]
    pub mod consumer {
        use super::*;

        #[instruction(0)]
        pub fn apply(ctx: Ctx<Apply>, at: u16) -> ProgramResult {
            BALANCE.with(
                ctx.accounts.instructions.as_account(),
                at,
                |balance, _issuer| {
                    let mut record = ctx.accounts.snapshot.get_mut()?;
                    if balance.wallet != record.wallet || balance.mint != record.mint {
                        return Err(ProgramError::InvalidArgument);
                    }
                    record.amount.set(balance.amount.get());
                    Ok(())
                },
            )
        }

        #[instruction(1)]
        pub fn direct(ctx: Ctx<Direct>) -> ProgramResult {
            let h = &ctx.accounts;
            let mut record = h.snapshot.get_mut()?;
            let sum = observed(
                [
                    h.a.as_account(),
                    h.b.as_account(),
                    h.c.as_account(),
                    h.d.as_account(),
                ],
                &record.wallet,
                &record.mint,
            )?;
            record.amount.set(sum);
            Ok(())
        }

        #[instruction(2)]
        #[remaining_accounts(max = 1)]
        pub fn forward(ctx: Ctx<Forward>, at: u16) -> ProgramResult {
            let a = &ctx.accounts;
            let mut call = hopper::cpi::DynCpi::<2, 3>::new(a.consumer.key());
            a.consumer.as_account().check_executable()?;
            call.push_account(a.instructions.as_account(), false, false)?;
            call.push_account(a.snapshot.as_account(), true, false)?;
            call.push_byte(0)?;
            call.push_data(&at.to_le_bytes())?;
            call.invoke()
        }

        #[instruction(3)]
        pub fn record_approval(ctx: Ctx<ObserveApproval>, at: u16) -> ProgramResult {
            APPROVAL.with(
                ctx.accounts.instructions.as_account(),
                at,
                |approval, issuer| {
                    let mut record = ctx.accounts.record.get_mut()?;
                    for (i, expected) in
                        [record.holding, record.mint, record.delegate, record.owner]
                            .iter()
                            .enumerate()
                    {
                        let meta = issuer
                            .account(i)?
                            .ok_or(ProgramError::NotEnoughAccountKeys)?;
                        if meta.address() != *expected || (i == 3 && !meta.is_signer()) {
                            return Err(ProgramError::InvalidArgument);
                        }
                    }
                    record.amount.set(approval.amount.get());
                    Ok(())
                },
            )
        }
    }
    hopper::program_manifest! { program = consumer, layouts = [Snapshot, ApprovalRecord], events = [] }
}

#[cfg(feature = "consumer")]
pub use app::*;
