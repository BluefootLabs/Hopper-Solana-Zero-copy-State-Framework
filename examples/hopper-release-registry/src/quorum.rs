use super::*;
use hopper::sysvar::{IntrospectedInstruction, JoinedAccountFact, VerifiedAccountFact};

const CERTIFIER: Address = Address::new([84; 32]);

#[hopper::args]
#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct ReviewPair {
    pub first: WireU16,
    pub second: WireU16,
}

type Agreement<const N: usize> =
    JoinedAccountFact<'static, ReviewPair, N, Reviewed<WireU16>, Reviewed<WireU16>>;
type ReviewEvidence<'a> = VerifiedAccountFact<'a, WireU16, VerifiedAccountFact<'a, Release>>;

const fn agreement<const N: usize>(
    instruction: &'static AccountFact<ReviewPair, N>,
) -> Agreement<N> {
    instruction.derived_from_both(
        0,
        (&REVIEW, core::mem::offset_of!(ReviewPair, first)),
        (&REVIEW, core::mem::offset_of!(ReviewPair, second)),
    )
}
pub const AGREEMENT: Agreement<1> = agreement(&AccountFact::new(CERTIFIER, &[0]));

fn key(ix: &IntrospectedInstruction<'_>, role: usize) -> Result<Address, ProgramError> {
    Ok(ix
        .account(role)?
        .ok_or(ProgramError::NotEnoughAccountKeys)?
        .address())
}

fn check_agreement(a: &ReviewEvidence<'_>, b: &ReviewEvidence<'_>) -> ProgramResult {
    if key(&a.issuer, 1)? == key(&b.issuer, 1)?
        || key(&a.parent.issuer, 1)? == key(&b.parent.issuer, 1)?
        || a.parent.body != b.parent.body
    {
        return Err(ProgramError::InvalidArgument);
    }
    Ok(())
}

#[cfg(not(feature = "publication"))]
mod certifier {
    use super::*;
    #[derive(Accounts)]
    pub struct Certify<'info> {
        pub instructions: UncheckedAccount<'info>,
    }
    #[program(max_accounts = 1, sealed)]
    pub mod agreement_program {
        use super::*;
        #[instruction(0)]
        pub fn certify(ctx: Ctx<Certify>, reviews: &ReviewPair) -> ProgramResult {
            AGREEMENT.with_inputs(ctx.accounts.instructions.as_account(), reviews, |a, b| {
                check_agreement(&a, &b)
            })
        }
    }
    hopper::program_manifest! { program = agreement_program, layouts = [], facts = [AGREEMENT] }
}
#[cfg(not(feature = "publication"))]
pub use certifier::*;

#[cfg(feature = "publication")]
mod publication {
    use super::*;
    const PUBLISHER: Address = match option_env!("HOPPER_RELEASE_PUBLISHER_ID") {
        Some(id) => hopper::address!(id),
        None => Address::new([85; 32]),
    };
    pub const PUBLISH: hopper::sysvar::DerivedAccountFact<'static, WireU16, 2, Agreement<1>> =
        AccountFact::new(PUBLISHER, &[0]).derived_from(0, &AGREEMENT, 0);
    pub const DIRECT: Agreement<2> = agreement(&AccountFact::new(PUBLISHER, &[1]));
    #[hopper::pod]
    #[derive(Clone, Copy)]
    #[repr(C)]
    pub struct JointReview {
        pub memo_at: WireU16,
        pub builder_role: u8,
    }
    type Joint = hopper::sysvar::DerivedAccountFact<
        'static,
        JointReview,
        2,
        reviewer_interface::facts::JOINT_MEMO::Contract,
    >;
    const JOINT_REVIEW: Joint = AccountFact::new(REVIEWER_ID, &[3]).derived_from(
        0,
        &JOINT_MEMO,
        core::mem::offset_of!(JointReview, memo_at),
    );
    pub const JOINT: hopper::sysvar::CommonOriginFact<
        'static,
        ReviewPair,
        2,
        JointReview,
        2,
        reviewer_interface::facts::JOINT_MEMO::Contract,
    > = AccountFact::new(PUBLISHER, &[2]).reviewed_together(
        0,
        &JOINT_REVIEW,
        [
            core::mem::offset_of!(ReviewPair, first),
            core::mem::offset_of!(ReviewPair, second),
        ],
    );
    pub const JOINT_MANUAL: JoinedAccountFact<'static, ReviewPair, 2, Joint, Joint> =
        AccountFact::new(PUBLISHER, &[3]).derived_from_both(
            0,
            (&JOINT_REVIEW, core::mem::offset_of!(ReviewPair, first)),
            (&JOINT_REVIEW, core::mem::offset_of!(ReviewPair, second)),
        );

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(disc = 113)]
    pub struct QuorumEntry {
        pub first_policy: Address,
        pub second_policy: Address,
        pub sequence: [u8; 8],
        pub digest: [u8; 64],
    }
    #[derive(Accounts)]
    pub struct Publish<'info> {
        pub instructions: UncheckedAccount<'info>,
        #[account(mut)]
        pub entry: Account<'info, QuorumEntry>,
    }
    fn record(
        entry: &mut QuorumEntry,
        a: &IntrospectedInstruction<'_>,
        b: &IntrospectedInstruction<'_>,
        release: &Release,
    ) -> ProgramResult {
        if key(a, 1)? != entry.first_policy
            || key(b, 1)? != entry.second_policy
            || release.sequence <= entry.sequence
        {
            return Err(ProgramError::InvalidArgument);
        }
        entry.sequence = release.sequence;
        entry.digest = release.digest;
        Ok(())
    }

    #[derive(Accounts)]
    pub struct InitializeEntry<'info> {
        #[account(mut)]
        pub payer: Signer<'info>,
        #[account(init, signer, payer = payer, space = QuorumEntry::INIT_SPACE)]
        pub entry: InitAccount<'info, QuorumEntry>,
        pub system_program: Program<'info, System>,
    }

    #[program(max_accounts = 3, sealed)]
    pub mod publications {
        use super::*;
        #[instruction(0)]
        pub fn publish(ctx: Ctx<Publish>, decision_at: u16) -> ProgramResult {
            AGREEMENT.with_chain(
                ctx.accounts.instructions.as_account(),
                decision_at,
                |decision| {
                    let (a, b) = decision.parent;
                    let mut entry = ctx.accounts.entry.get_mut()?;
                    record(&mut entry, &a.issuer, &b.issuer, a.parent.body)
                },
            )
        }
        #[instruction(1)]
        pub fn publish_direct(ctx: Ctx<Publish>, reviews: &ReviewPair) -> ProgramResult {
            DIRECT.with_inputs(ctx.accounts.instructions.as_account(), reviews, |a, b| {
                check_agreement(&a, &b)?;
                let mut entry = ctx.accounts.entry.get_mut()?;
                record(&mut entry, &a.issuer, &b.issuer, a.parent.body)
            })
        }
        #[instruction(2)]
        pub fn publish_joint(ctx: Ctx<Publish>, reviews: &ReviewPair) -> ProgramResult {
            JOINT.with_inputs(
                ctx.accounts.instructions.as_account(),
                reviews,
                |verified| {
                    let (a, b, origin) = (verified.left, verified.right, verified.origin);
                    if key(&a.issuer, 1)? == key(&b.issuer, 1)?
                        || key(&origin.issuer, usize::from(a.body.builder_role))?
                            == key(&origin.issuer, usize::from(b.body.builder_role))?
                    {
                        return Err(ProgramError::InvalidArgument);
                    }
                    let mut entry = ctx.accounts.entry.get_mut()?;
                    record(&mut entry, &a.issuer, &b.issuer, origin.body)
                },
            )
        }
        #[instruction(3)]
        pub fn publish_joint_manual(ctx: Ctx<Publish>, reviews: &ReviewPair) -> ProgramResult {
            JOINT_MANUAL.with_inputs(ctx.accounts.instructions.as_account(), reviews, |a, b| {
                // The signed index identifies the exact same statement. The two
                // reviews must still come from separate policies and builders.
                if a.body.memo_at != b.body.memo_at
                    || key(&a.issuer, 1)? == key(&b.issuer, 1)?
                    || key(&a.parent.issuer, usize::from(a.body.builder_role))?
                        == key(&b.parent.issuer, usize::from(b.body.builder_role))?
                {
                    return Err(ProgramError::InvalidArgument);
                }
                let mut entry = ctx.accounts.entry.get_mut()?;
                record(&mut entry, &a.issuer, &b.issuer, a.parent.body)
            })
        }

        #[instruction(4)]
        pub fn initialize_entry(
            ctx: Ctx<InitializeEntry>,
            first_policy: Address,
            second_policy: Address,
        ) -> ProgramResult {
            if first_policy == second_policy {
                return Err(ProgramError::InvalidArgument);
            }
            ctx.init_entry_with(QuorumEntryFields {
                first_policy,
                second_policy,
                sequence: *b"00000000",
                digest: [0; 64],
            })
        }
    }
    hopper::program_manifest! { program = publications, layouts = [QuorumEntry], facts = [PUBLISH, DIRECT, JOINT, JOINT_MANUAL] }
}
#[cfg(feature = "publication")]
pub use publication::*;
