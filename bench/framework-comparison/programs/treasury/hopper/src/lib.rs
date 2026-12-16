//! A multisig treasury: ten instructions over three account types.
//!
//! - A `Treasury` per admin holds the lamports, a guardian who can pause
//!   it, a member count and the approval threshold.
//! - A `Member` per treasury and wallet holds a role, a spending limit and
//!   what the member has spent. Role bit 1 approves, role bit 2 executes.
//! - A `Proposal` per treasury and number names a recipient and an amount
//!   and collects approvals.
//!
//! Every layout declares its seeds, so each account stores what its
//! address was derived from: a treasury its admin, a member its treasury
//! and wallet, a proposal its treasury and number. `init` signs the
//! creation with those seeds, which is the proof the address matches them.
//! After that a context that lists the seeds compares them with what the
//! account stores and hashes nothing. A `_` in the list is a stored seed
//! the context takes as it is: `seeds = [MEMBER, treasury, _]` is a member
//! of this treasury, whoever it belongs to. A handler reads the stored
//! seeds through `seeds()`. The final proposal seed and amount are immutable.
//! Read them with `seed_pair()`. Both are u64 values regardless of storage
//! width. The signer always uses the full little-endian proposal number.
//!
//! Instruction data is one tag byte, then the arguments in order. The three
//! creating instructions end with the bump of the account they create.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();

pub const TREASURY: &[u8] = b"treasury";
pub const MEMBER: &[u8] = b"member";
pub const PROPOSAL: &[u8] = b"proposal";

/// Role bit: the member may approve a proposal.
pub const APPROVES: u8 = 1;
/// Role bit: the member may execute a proposal.
pub const EXECUTES: u8 = 2;

#[account(tag0, seeds = [TREASURY, admin: Address], any_bump)]
pub struct Treasury {
    pub paused: u8,
    pub member_count: u8,
    pub threshold: u8,
    pub guardian: Address,
    pub proposal_nonce: u64,
    pub total_deposited: u64,
}

#[account(tag0, seeds = [MEMBER, treasury: Address, authority: Address], any_bump)]
pub struct Member {
    /// Role bits 0 and 1 survive suspension. Bit 7 enables the role.
    pub permissions: u8,
    pub spent: u64,
    pub limit: u64,
}

#[account(tag0, seeds = [PROPOSAL, treasury: Address, id: u64], seed_pair = amount, any_bump)]
pub struct Proposal {
    pub executed: u8,
    pub approvals: u8,
    pub proposer: Address,
    pub recipient: Address,
    pub last_approver: Address,
}

#[derive(Accounts)]
#[instruction(threshold: u8, guardian: Address, bump: u8)]
pub struct InitTreasury<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(init, payer = admin, seeds = [TREASURY, admin], bump = bump)]
    pub treasury: StateMut<'info, Treasury>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct SetGuardian<'info> {
    pub admin: Signer<'info>,

    #[account(seeds = [TREASURY, admin])]
    pub treasury: StateMut<'info, Treasury>,
}

#[derive(Accounts)]
pub struct SetPaused<'info> {
    pub authority: Signer<'info>,

    pub treasury: StateMut<'info, Treasury>,
}

#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut)]
    pub depositor: Signer<'info>,

    pub treasury: StateMut<'info, Treasury>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(role: u8, limit: u64, bump: u8)]
pub struct AddMember<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(seeds = [TREASURY, admin])]
    pub treasury: StateMut<'info, Treasury>,

    pub member_wallet: UncheckedAccount<'info>,

    #[account(init, payer = admin, seeds = [MEMBER, treasury, member_wallet], bump = bump)]
    pub member: StateMut<'info, Member>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct UpdateMember<'info> {
    pub admin: Signer<'info>,

    #[account(seeds = [TREASURY, admin])]
    pub treasury: State<'info, Treasury>,

    #[account(seeds = [MEMBER, treasury, _])]
    pub member: StateMut<'info, Member>,
}

#[derive(Accounts)]
pub struct RemoveMember<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(seeds = [TREASURY, admin])]
    pub treasury: StateMut<'info, Treasury>,

    pub member_wallet: UncheckedAccount<'info>,

    #[account(seeds = [MEMBER, treasury, member_wallet], close = admin)]
    pub member: StateMut<'info, Member>,
}

#[derive(Accounts)]
#[instruction(amount: u64, bump: u8)]
pub struct CreateProposal<'info> {
    #[account(mut)]
    pub proposer: Signer<'info>,

    pub treasury: StateMut<'info, Treasury>,

    #[account(seeds = [MEMBER, treasury, proposer])]
    pub member: State<'info, Member>,

    pub recipient: UncheckedAccount<'info>,

    #[account(
        init,
        payer = proposer,
        seeds = [PROPOSAL, treasury, treasury.proposal_nonce],
        seed_pair = amount,
        bump = bump
    )]
    pub proposal: StateMut<'info, Proposal>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct ApproveProposal<'info> {
    pub voter: Signer<'info>,

    pub treasury: State<'info, Treasury>,

    #[account(seeds = [MEMBER, treasury, voter])]
    pub voter_member: State<'info, Member>,

    #[account(seeds = [PROPOSAL, treasury, _])]
    pub proposal: StateMut<'info, Proposal>,
}

#[derive(Accounts)]
pub struct ExecuteProposal<'info> {
    pub executor: Signer<'info>,

    pub treasury: StateMut<'info, Treasury>,

    #[account(seeds = [MEMBER, treasury, executor])]
    pub executor_member: StateMut<'info, Member>,

    #[account(seeds = [PROPOSAL, treasury, _])]
    pub proposal: StateMut<'info, Proposal>,

    #[account(mut)]
    pub recipient: UncheckedAccount<'info>,
}

#[program(profile = "tiny")]
mod treasury_program {
    use super::*;

    #[instruction(0)]
    pub fn init_treasury(
        ctx: Ctx<InitTreasury>,
        threshold: u8,
        guardian: Address,
        _bump: u8,
    ) -> ProgramResult {
        require!(threshold > 0, ProgramError::InvalidArgument);
        let treasury = &mut ctx.accounts.treasury;
        treasury.threshold = threshold;
        treasury.guardian = guardian;
        Ok(())
    }

    #[instruction(1)]
    pub fn set_guardian(ctx: Ctx<SetGuardian>, guardian: Address) -> ProgramResult {
        ctx.accounts.treasury.guardian = guardian;
        Ok(())
    }

    #[instruction(2)]
    pub fn set_paused(ctx: Ctx<SetPaused>, paused: u8) -> ProgramResult {
        let authority = ctx.accounts.authority.key();
        let treasury = &mut ctx.accounts.treasury;
        require!(
            treasury.seeds()?.admin == *authority || treasury.guardian == *authority,
            ProgramError::IncorrectAuthority
        );
        // Adding 255 carries into bit eight for every nonzero wire byte.
        treasury.paused = ((u16::from(paused) + 255) >> 8) as u8;
        Ok(())
    }

    #[instruction(3)]
    pub fn deposit(ctx: Ctx<Deposit>, amount: u64) -> ProgramResult {
        let treasury = &mut ctx.accounts.treasury;
        let previous = treasury.total_deposited.get();
        let next = previous.wrapping_add(amount);
        // A strict increase proves the amount was positive and the sum fit.
        if (next <= previous) | (treasury.paused != 0) {
            return Err(if amount == 0 {
                ProgramError::InvalidArgument
            } else if treasury.paused != 0 {
                ProgramError::InvalidAccountData
            } else {
                ProgramError::ArithmeticOverflow
            });
        }
        treasury.total_deposited.set(next);

        let depositor = ctx.accounts.depositor.as_account();
        hopper::system::Transfer {
            from: depositor,
            to: ctx.accounts.treasury.release(),
            lamports: amount,
        }
        .invoke()
    }

    #[instruction(4)]
    pub fn add_member(ctx: Ctx<AddMember>, role: u8, limit: u64, _bump: u8) -> ProgramResult {
        require!((1..=3).contains(&role), ProgramError::InvalidArgument);
        let treasury = &mut ctx.accounts.treasury;
        treasury.member_count = treasury
            .member_count
            .checked_add(1)
            .ok_or(ProgramError::ArithmeticOverflow)?;

        let member = &mut ctx.accounts.member;
        member.permissions = PermissionByte::encode(role, true)?;
        member.limit.set(limit);
        Ok(())
    }

    #[instruction(5)]
    pub fn update_member(
        ctx: Ctx<UpdateMember>,
        role: u8,
        limit: u64,
        active: u8,
    ) -> ProgramResult {
        require!((1..=3).contains(&role), ProgramError::InvalidArgument);
        let member = &mut ctx.accounts.member;
        member.permissions = PermissionByte::encode(role, active != 0)?;
        member.limit.set(limit);
        Ok(())
    }

    /// `close = admin` pays the member account's lamports to the admin
    /// after this returns.
    #[instruction(6)]
    pub fn remove_member(ctx: Ctx<RemoveMember>) -> ProgramResult {
        let treasury = &mut ctx.accounts.treasury;
        treasury.member_count = treasury
            .member_count
            .checked_sub(1)
            .ok_or(ProgramError::InvalidAccountData)?;
        Ok(())
    }

    #[instruction(7)]
    pub fn create_proposal(ctx: Ctx<CreateProposal>, amount: u64, _bump: u8) -> ProgramResult {
        require!(amount > 0, ProgramError::InvalidArgument);
        let treasury = &mut ctx.accounts.treasury;
        require!(treasury.paused == 0, ProgramError::InvalidAccountData);
        let member = &ctx.accounts.member;
        require!(
            PermissionByte::enabled(member.permissions),
            ProgramError::IncorrectAuthority
        );
        require!(amount <= member.limit.get(), ProgramError::InvalidArgument);
        treasury.proposal_nonce.checked_add_assign(1)?;

        let proposal = &mut ctx.accounts.proposal;
        proposal.proposer = *ctx.accounts.proposer.key();
        proposal.recipient = *ctx.accounts.recipient.key();
        Ok(())
    }

    #[instruction(8)]
    pub fn approve_proposal(ctx: Ctx<ApproveProposal>) -> ProgramResult {
        let treasury = &ctx.accounts.treasury;
        require!(treasury.paused == 0, ProgramError::InvalidAccountData);
        let voter = &ctx.accounts.voter_member;
        require!(
            PermissionByte::allows(voter.permissions, APPROVES),
            ProgramError::IncorrectAuthority
        );
        let voter = ctx.accounts.voter.key();
        let proposal = &mut ctx.accounts.proposal;
        require!(proposal.executed == 0, ProgramError::InvalidAccountData);
        require!(
            proposal.last_approver != *voter,
            ProgramError::InvalidArgument
        );
        proposal.approvals = proposal
            .approvals
            .checked_add(1)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        proposal.last_approver = *voter;
        Ok(())
    }

    #[instruction(9)]
    pub fn execute_proposal(ctx: Ctx<ExecuteProposal>) -> ProgramResult {
        let treasury = &ctx.accounts.treasury;
        require!(treasury.paused == 0, ProgramError::InvalidAccountData);
        let member = &mut ctx.accounts.executor_member;
        require!(
            PermissionByte::allows(member.permissions, EXECUTES),
            ProgramError::IncorrectAuthority
        );
        let proposal = &mut ctx.accounts.proposal;
        require!(
            proposal.recipient == *ctx.accounts.recipient.key() && proposal.executed == 0,
            ProgramError::InvalidAccountData
        );
        require!(
            proposal.approvals >= treasury.threshold,
            ProgramError::MissingRequiredSignature
        );
        let amount = proposal.seed_pair()?.value;
        member.spent.checked_add_assign(amount)?;
        require!(
            member.spent.get() <= member.limit.get(),
            ProgramError::InvalidArgument
        );
        proposal.executed = 1;
        transfer_lamports(
            treasury.as_account(),
            ctx.accounts.recipient.as_account(),
            amount,
        )
    }
}
