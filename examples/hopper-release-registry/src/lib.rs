#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;
use hopper::sysvar::AccountFact;
#[cfg(not(any(feature = "registry", feature = "quorum")))]
use hopper::sysvar::{AccountFactWithRoles, FactRole};

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[hopper::pod]
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct Release {
    pub package: [u8; 16],
    pub sequence: [u8; 8],
    pub digest: [u8; 64],
}

#[cfg(not(any(feature = "registry", feature = "quorum")))]
mod signed_statements {
    use super::*;
    const fn signed_statement<const N: usize>() -> AccountFactWithRoles<Release, N> {
        AccountFact::new(
            hopper::address!("Memo4c2pN8afCj432Lb7RMVKi9PbQnnW7ewFFaV3oAH"),
            b"hopper.release/1/",
        )
        .with_roles([FactRole::Identity; N])
    }
    pub(super) const MEMO: AccountFactWithRoles<Release, 2> = signed_statement();
    pub(super) const JOINT_MEMO: AccountFactWithRoles<Release, 3> = signed_statement();
}
#[cfg(not(any(feature = "registry", feature = "quorum")))]
use signed_statements::{JOINT_MEMO, MEMO};

#[cfg(any(feature = "registry", feature = "quorum"))]
hopper::declare_program!(
    reviewer_interface,
    "interfaces/reviewer.json",
    facts {
        MEMO: [Release],
        JOINT_MEMO: [Release]
    }
);
#[cfg(feature = "publication")]
use reviewer_interface::facts::JOINT_MEMO;
#[cfg(any(feature = "registry", feature = "quorum"))]
use reviewer_interface::facts::MEMO;

#[cfg(not(any(feature = "registry", feature = "quorum")))]
mod reviewer_program {
    use super::*;

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(disc = 111)]
    pub struct ReleasePolicy {
        pub package: [u8; 16],
        pub maintainer: Address,
        pub builder: Address,
        pub enabled: u8,
    }

    #[derive(Accounts)]
    pub struct Review<'info> {
        pub instructions: UncheckedAccount<'info>,
        pub policy: Account<'info, ReleasePolicy>,
    }

    #[derive(Accounts)]
    pub struct Configure<'info> {
        pub maintainer: Signer<'info>,
        #[account(mut)]
        pub policy: Account<'info, ReleasePolicy>,
    }

    fn review_statement<const N: usize>(
        ctx: ReviewCtx<'_, '_>,
        statement: &AccountFactWithRoles<Release, N>,
        memo_at: u16,
        builder_role: usize,
        repeated: Option<(&[u8; 8], &[u8; 64])>,
    ) -> ProgramResult {
        let policy = ctx.accounts.policy.get()?;
        statement.with(
            ctx.accounts.instructions.as_account(),
            memo_at,
            |release, ix| {
                if policy.enabled != 1
                    || policy.package != release.package
                    || policy.maintainer == policy.builder
                {
                    return Err(ProgramError::InvalidArgument);
                }
                for (i, key) in [(0, policy.maintainer), (builder_role, policy.builder)] {
                    let meta = ix.account(i)?.ok_or(ProgramError::NotEnoughAccountKeys)?;
                    if !meta.is_signer() || meta.address() != key {
                        return Err(ProgramError::InvalidArgument);
                    }
                }
                if !release
                    .sequence
                    .iter()
                    .chain(&release.digest)
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                {
                    return Err(ProgramError::InvalidInstructionData);
                }
                if let Some((sequence, digest)) = repeated {
                    if sequence != &release.sequence || digest != &release.digest {
                        return Err(ProgramError::InvalidArgument);
                    }
                }
                Ok(())
            },
        )
    }

    #[derive(Accounts)]
    pub struct InitializePolicy<'info> {
        #[account(mut)]
        pub maintainer: Signer<'info>,
        #[account(init, signer, payer = maintainer, space = ReleasePolicy::INIT_SPACE)]
        pub policy: InitAccount<'info, ReleasePolicy>,
        pub system_program: Program<'info, System>,
    }

    #[program(max_accounts = 3, sealed)]
    pub mod reviewer {
        use super::*;

        #[instruction(0)]
        pub fn review(ctx: Ctx<Review>, memo_at: u16) -> ProgramResult {
            review_statement(ctx, &MEMO, memo_at, 1, None)
        }

        #[instruction(1)]
        pub fn review_inline(
            ctx: Ctx<Review>,
            memo_at: u16,
            sequence: [u8; 8],
            digest: [u8; 64],
        ) -> ProgramResult {
            review_statement(ctx, &MEMO, memo_at, 1, Some((&sequence, &digest)))
        }

        #[instruction(2)]
        pub fn configure(ctx: Ctx<Configure>, enabled: bool) -> ProgramResult {
            let mut policy = ctx.accounts.policy.get_mut()?;
            if ctx.accounts.maintainer.key() != &policy.maintainer {
                return Err(ProgramError::InvalidArgument);
            }
            policy.enabled = u8::from(enabled);
            Ok(())
        }
        #[instruction(3)]
        pub fn review_joint(ctx: Ctx<Review>, memo_at: u16, builder_role: u8) -> ProgramResult {
            if !matches!(builder_role, 1 | 2) {
                return Err(ProgramError::InvalidArgument);
            }
            review_statement(ctx, &JOINT_MEMO, memo_at, usize::from(builder_role), None)
        }

        #[instruction(4)]
        pub fn initialize_policy(
            ctx: Ctx<InitializePolicy>,
            package: [u8; 16],
            builder: Address,
        ) -> ProgramResult {
            let maintainer = *ctx.accounts.maintainer.key();
            if builder == maintainer {
                return Err(ProgramError::InvalidArgument);
            }
            ctx.init_policy_with(ReleasePolicyFields {
                package,
                maintainer,
                builder,
                enabled: 1,
            })
        }
    }
    hopper::program_manifest! { program = reviewer, layouts = [ReleasePolicy], facts = [MEMO, JOINT_MEMO] }
}
#[cfg(not(any(feature = "registry", feature = "quorum")))]
pub use reviewer_program::*;

#[cfg(any(feature = "registry", feature = "quorum"))]
type Reviewed<T> =
    hopper::sysvar::DerivedAccountFact<'static, T, 2, reviewer_interface::facts::MEMO::Contract>;
#[cfg(any(feature = "registry", feature = "quorum"))]
const REVIEWER_ID: Address = match option_env!("HOPPER_RELEASE_REVIEWER_ID") {
    Some(id) => hopper::address!(id),
    None => Address::new([82; 32]),
};
#[cfg(any(feature = "registry", feature = "quorum"))]
const REVIEW: Reviewed<WireU16> = AccountFact::new(REVIEWER_ID, &[0]).derived_from(0, &MEMO, 0);

#[cfg(all(feature = "registry", not(feature = "quorum")))]
mod registry_program {
    use super::*;
    use hopper::sysvar::{DerivedAccountFact, IntrospectedInstruction};

    const REGISTRY_ID: Address = Address::new([83; 32]);

    #[hopper::pod]
    #[derive(Clone, Copy)]
    #[repr(C)]
    pub struct InlineReview {
        pub memo_at: WireU16,
        pub sequence: [u8; 8],
        pub digest: [u8; 64],
    }

    const INLINE: Reviewed<InlineReview> = AccountFact::new(REVIEWER_ID, &[1]).derived_from(
        0,
        &MEMO,
        core::mem::offset_of!(InlineReview, memo_at),
    );
    pub const PUBLISH: DerivedAccountFact<'static, WireU16, 2, Reviewed<WireU16>> =
        AccountFact::new(REGISTRY_ID, &[0]).derived_from(0, &REVIEW, 0);
    pub const PUBLISH_INLINE: DerivedAccountFact<'static, WireU16, 2, Reviewed<InlineReview>> =
        AccountFact::new(REGISTRY_ID, &[1]).derived_from(0, &INLINE, 0);
    pub const PUBLISH_REREAD: DerivedAccountFact<'static, WireU16, 2, Reviewed<WireU16>> =
        AccountFact::new(REGISTRY_ID, &[2]).derived_from(0, &REVIEW, 0);

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(disc = 112)]
    pub struct Entry {
        pub policy: Address,
        pub sequence: [u8; 8],
        pub digest: [u8; 64],
    }

    #[derive(Accounts)]
    pub struct Publish<'info> {
        pub instructions: UncheckedAccount<'info>,
        #[account(mut)]
        pub entry: Account<'info, Entry>,
    }

    fn record(
        entry: &mut Entry,
        review: &IntrospectedInstruction<'_>,
        sequence: &[u8; 8],
        digest: &[u8; 64],
    ) -> ProgramResult {
        let policy = review
            .account(1)?
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        // Fixed-width lowercase hexadecimal compares in numeric order.
        if policy.address() != entry.policy || sequence <= &entry.sequence {
            return Err(ProgramError::InvalidArgument);
        }
        entry.sequence = *sequence;
        entry.digest = *digest;
        Ok(())
    }

    #[program(max_accounts = 2, sealed)]
    pub mod registry {
        use super::*;
        #[instruction(0)]
        pub fn publish(ctx: Ctx<Publish>, review_at: u16) -> ProgramResult {
            REVIEW.with_chain(ctx.accounts.instructions.as_account(), review_at, |chain| {
                let release = chain.parent.body;
                let mut entry = ctx.accounts.entry.get_mut()?;
                record(
                    &mut entry,
                    &chain.issuer,
                    &release.sequence,
                    &release.digest,
                )
            })
        }
        #[instruction(1)]
        pub fn publish_inline(ctx: Ctx<Publish>, review_at: u16) -> ProgramResult {
            INLINE.with(
                ctx.accounts.instructions.as_account(),
                review_at,
                |body, ix| {
                    let mut entry = ctx.accounts.entry.get_mut()?;
                    record(&mut entry, ix, &body.sequence, &body.digest)
                },
            )
        }
        #[instruction(2)]
        pub fn publish_reread(ctx: Ctx<Publish>, review_at: u16) -> ProgramResult {
            let instructions = ctx.accounts.instructions.as_account();
            REVIEW.with(instructions, review_at, |memo_at, review| {
                MEMO.with(instructions, memo_at.get(), |release, _| {
                    let mut entry = ctx.accounts.entry.get_mut()?;
                    record(&mut entry, review, &release.sequence, &release.digest)
                })
            })
        }
    }
    hopper::program_manifest! { program = registry, layouts = [Entry], facts = [PUBLISH, PUBLISH_INLINE, PUBLISH_REREAD] }
}
#[cfg(all(feature = "registry", not(feature = "quorum")))]
pub use registry_program::*;

#[cfg(feature = "quorum")]
mod quorum;
#[cfg(feature = "quorum")]
pub use quorum::*;
