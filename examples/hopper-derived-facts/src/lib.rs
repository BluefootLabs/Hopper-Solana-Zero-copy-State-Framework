#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;
#[cfg(not(feature = "consumer"))]
use hopper::sysvar::{AccountFact, AccountFactWithRoles, FactRole};

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[cfg(not(feature = "consumer"))]
#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct CheckedAllowance {
    pub amount: WireU64,
    pub decimals: u8,
}

#[cfg(not(feature = "consumer"))]
#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Decision {
    pub approval_at: WireU16,
    pub permitted: WireU64,
}

#[cfg(not(feature = "consumer"))]
const STRICT_APPROVAL: AccountFact<CheckedAllowance, 4> = AccountFact::new(
    hopper::address!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"),
    &[13],
);
// ApproveChecked stores the delegated amount and delegate on the holding.
#[cfg(not(feature = "consumer"))]
const APPROVAL: AccountFactWithRoles<CheckedAllowance, 4> = STRICT_APPROVAL.with_roles([
    FactRole::State,
    FactRole::Identity,
    FactRole::Identity,
    FactRole::Identity,
]);

#[cfg(not(feature = "consumer"))]
mod policy_program {
    use super::*;

    #[cfg(all(test, not(target_os = "solana")))]
    const DECISION: AccountFact<Decision, 2> = AccountFact::new(
        hopper::address!("CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq"),
        &[0],
    );
    #[cfg(all(test, not(target_os = "solana")))]
    const CAPPED_ALLOWANCE: hopper::sysvar::DerivedAccountFact<
        'static,
        Decision,
        2,
        AccountFactWithRoles<CheckedAllowance, 4>,
    > = DECISION.derived_from(0, &APPROVAL, core::mem::offset_of!(Decision, approval_at));

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(disc = 106)]
    pub struct Policy {
        pub holding: Address,
        pub mint: Address,
        pub delegate: Address,
        pub owner: Address,
        pub limit: WireU64,
    }

    #[derive(Accounts)]
    pub struct Certify<'info> {
        pub instructions: UncheckedAccount<'info>,
        pub policy: Account<'info, Policy>,
    }

    #[derive(Accounts)]
    pub struct SetLimit<'info> {
        pub owner: Signer<'info>,
        #[account(mut)]
        pub policy: Account<'info, Policy>,
    }

    fn certify_amount(
        ctx: CertifyCtx<'_, '_>,
        approval_at: u16,
        permitted: u64,
        strict: bool,
    ) -> ProgramResult {
        let policy = ctx.accounts.policy.get()?;
        let validate = |body: &CheckedAllowance,
                        ix: &hopper::sysvar::IntrospectedInstruction<'_>| {
            for (index, key) in [policy.holding, policy.mint, policy.delegate, policy.owner]
                .iter()
                .enumerate()
            {
                let meta = ix
                    .account(index)?
                    .ok_or(ProgramError::NotEnoughAccountKeys)?;
                if meta.address() != *key || (index == 3 && !meta.is_signer()) {
                    return Err(ProgramError::InvalidArgument);
                }
            }
            if permitted != body.amount.get().min(policy.limit.get()) {
                return Err(ProgramError::InvalidArgument);
            }
            Ok(())
        };
        let history = ctx.accounts.instructions.as_account();
        if strict {
            STRICT_APPROVAL.with(history, approval_at, validate)
        } else {
            APPROVAL.with(history, approval_at, validate)
        }
    }

    #[program(max_accounts = 2, sealed)]
    pub mod policy {
        use super::*;

        #[instruction(0)]
        pub fn certify(ctx: Ctx<Certify>, approval_at: u16, permitted: u64) -> ProgramResult {
            certify_amount(ctx, approval_at, permitted, false)
        }

        #[instruction(1)]
        pub fn set_limit(ctx: Ctx<SetLimit>, limit: u64) -> ProgramResult {
            let mut policy = ctx.accounts.policy.get_mut()?;
            if ctx.accounts.owner.key() != &policy.owner {
                return Err(ProgramError::InvalidArgument);
            }
            policy.limit.set(limit);
            Ok(())
        }

        #[instruction(2)]
        pub fn certify_strict(
            ctx: Ctx<Certify>,
            approval_at: u16,
            permitted: u64,
        ) -> ProgramResult {
            certify_amount(ctx, approval_at, permitted, true)
        }
    }
    hopper::program_manifest! { program = policy, layouts = [Policy], events = [], facts = [APPROVAL, CAPPED_ALLOWANCE] }
}
#[cfg(not(feature = "consumer"))]
pub use policy_program::*;

#[cfg(feature = "consumer")]
mod observer_program {
    use super::*;

    hopper::declare_program!(policy, "interfaces/policy.json", facts { CAPPED_ALLOWANCE });
    use policy::facts::CAPPED_ALLOWANCE;
    #[cfg(not(target_os = "solana"))]
    const OBSERVED: hopper::sysvar::DerivedAccountFact<
        'static,
        WireU16,
        2,
        CAPPED_ALLOWANCE::Contract,
    > = hopper::sysvar::AccountFact::new(
        hopper::address!("DhKTZQaJpJxPpeHH28o2E9bV48eL5ssMazB1y1FUgf61"),
        &[0],
    )
    .derived_from(0, &CAPPED_ALLOWANCE, 0);

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(disc = 107)]
    pub struct Receipt {
        pub policy: Address,
        pub amount: WireU64,
    }

    #[derive(Accounts)]
    pub struct Observe<'info> {
        pub instructions: UncheckedAccount<'info>,
        #[account(mut)]
        pub receipt: Account<'info, Receipt>,
    }

    #[program(max_accounts = 2, sealed)]
    pub mod observer {
        use super::*;

        #[instruction(0)]
        pub fn observe(ctx: Ctx<Observe>, decision_at: u16) -> ProgramResult {
            CAPPED_ALLOWANCE.with(
                ctx.accounts.instructions.as_account(),
                decision_at,
                |decision, ix| {
                    let mut receipt = ctx.accounts.receipt.get_mut()?;
                    let policy = ix
                        .account(policy::role::certify::policy)?
                        .ok_or(ProgramError::NotEnoughAccountKeys)?;
                    if policy.address() != receipt.policy {
                        return Err(ProgramError::InvalidArgument);
                    }
                    receipt.amount.set(decision.permitted.get());
                    Ok(())
                },
            )
        }
    }
    hopper::program_manifest! { program = observer, layouts = [Receipt], events = [], facts = [CAPPED_ALLOWANCE, OBSERVED] }
}
#[cfg(feature = "consumer")]
pub use observer_program::*;
