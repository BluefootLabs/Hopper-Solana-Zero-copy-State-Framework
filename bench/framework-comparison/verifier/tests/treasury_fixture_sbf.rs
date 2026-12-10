//! The framework-comparison multisig treasury: ten instructions, three
//! account types.
//!
//! The flow, the accounts, their order and writability, and the amounts
//! are the ones pina's verifier runs for its `treasury` case, so the
//! compute printed here reads next to pina's published treasury table.
//! This suite also checks the stored state after every step and what the
//! program refuses.
use mollusk_svm::{
    program::{keyed_account_for_system_program, loader_keys::LOADER_V3},
    result::InstructionResult,
    Mollusk,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

/// The program id pina's treasury fixtures declare.
const PROGRAM: Pubkey = Pubkey::from_str_const("8VWGXJZJJy9gRVtkNc8AfbwHwXkoAUbuaGeohRZC9SjC");
const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);
const ADMIN: Pubkey = Pubkey::new_from_array([1; 32]);
const GUARDIAN: Pubkey = Pubkey::new_from_array([2; 32]);
const NEW_GUARDIAN: Pubkey = Pubkey::new_from_array([3; 32]);
const MEMBER_ONE: Pubkey = Pubkey::new_from_array([4; 32]);
const MEMBER_TWO: Pubkey = Pubkey::new_from_array([5; 32]);
const RECIPIENT: Pubkey = Pubkey::new_from_array([6; 32]);

// Field offsets. Every account starts with a 16-byte header and ends with
// its stored seeds and bump.
const TREASURY_LEN: usize = 16 + 3 + 32 + 8 + 8 + 32 + 1;
const MEMBER_LEN: usize = 16 + 2 + 8 + 8 + 64 + 1;
const PROPOSAL_LEN: usize = 16 + 2 + 32 + 32 + 8 + 32 + 32 + 8 + 1;

fn wallet(lamports: u64) -> Account {
    Account::new(lamports, 0, &SYSTEM)
}

fn word(account: &Account, at: usize) -> u64 {
    u64::from_le_bytes(account.data[at..at + 8].try_into().unwrap())
}

fn account(result: &InstructionResult, key: &Pubkey) -> Account {
    result
        .resulting_accounts
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, account)| account.clone())
        .unwrap()
}

/// A signer or a plain account, writable or not.
fn meta(key: Pubkey, signer: bool, writable: bool) -> AccountMeta {
    if writable {
        AccountMeta::new(key, signer)
    } else {
        AccountMeta::new_readonly(key, signer)
    }
}

struct Treasury {
    svm: Mollusk,
    elf_len: usize,
    treasury: (Pubkey, u8),
    member_one: (Pubkey, u8),
    member_two: (Pubkey, u8),
    proposal: (Pubkey, u8),
}

impl Treasury {
    fn new() -> Self {
        Self::from_env("HOPPER_TREASURY_FIXTURE_SBF")
    }

    fn from_env(var: &str) -> Self {
        let elf =
            std::fs::read(std::env::var(var).unwrap_or_else(|_| panic!("set {var}"))).unwrap();
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &elf);
        let treasury = Pubkey::find_program_address(&[b"treasury", ADMIN.as_ref()], &PROGRAM);
        let member = |wallet: &Pubkey| {
            Pubkey::find_program_address(
                &[b"member", treasury.0.as_ref(), wallet.as_ref()],
                &PROGRAM,
            )
        };
        let proposal = Pubkey::find_program_address(
            &[b"proposal", treasury.0.as_ref(), &0u64.to_le_bytes()],
            &PROGRAM,
        );
        Self {
            svm,
            elf_len: elf.len(),
            treasury,
            member_one: member(&MEMBER_ONE),
            member_two: member(&MEMBER_TWO),
            proposal,
        }
    }

    /// Run one instruction. Each account is `(key, signer, writable, state)`.
    fn run(&self, data: &[u8], accounts: &[(Pubkey, bool, bool, Account)]) -> InstructionResult {
        let metas = accounts
            .iter()
            .map(|(key, signer, writable, _)| meta(*key, *signer, *writable))
            .collect();
        let states: Vec<(Pubkey, Account)> = accounts
            .iter()
            .map(|(key, _, _, state)| (*key, state.clone()))
            .collect();
        self.svm
            .process_instruction(&Instruction::new_with_bytes(PROGRAM, data, metas), &states)
    }

    fn system(&self) -> (Pubkey, bool, bool, Account) {
        let (key, account) = keyed_account_for_system_program();
        (key, false, false, account)
    }
}

#[test]
#[ignore = "requires HOPPER_TREASURY_FIXTURE_SBF"]
fn empty_data_is_refused_even_when_the_program_id_starts_with_a_live_tag() {
    let elf = std::fs::read(std::env::var("HOPPER_TREASURY_FIXTURE_SBF").unwrap()).unwrap();
    // Pause has a fixed-size argument. Execute takes no arguments. An empty
    // instruction sits immediately before this program ID in the loader frame.
    for (tag, expected_accounts) in [(2, 2), (9, 5)] {
        let mut id = [0x91; 32];
        id[0] = tag;
        let program = Pubkey::new_from_array(id);
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&program, &LOADER_V3, &elf);
        for count in [0, expected_accounts, expected_accounts + 1] {
            let states: Vec<_> = (0..count)
                .map(|i| (Pubkey::new_from_array([0x20 + i; 32]), wallet(1_000_000)))
                .collect();
            let metas = states
                .iter()
                .map(|(key, _)| AccountMeta::new(*key, false))
                .collect();
            let result =
                svm.process_instruction(&Instruction::new_with_bytes(program, &[], metas), &states);
            assert_eq!(
                result.raw_result,
                Err(InstructionError::InvalidInstructionData)
            );
        }
    }
}

/// Everything the flow leaves behind, for the refusal tests to start from.
struct Flow {
    admin: Account,
    treasury: Account,
    member_one: Account,
    member_two: Account,
    proposal: Account,
}

#[test]
#[ignore = "requires the compiled treasury fixture"]
fn deposit_accepts_the_maximum_total_and_preserves_error_order_and_balances() {
    let t = Treasury::new();
    let (flow, _) = run_to_approval(&t);
    let key = t.treasury.0;
    for (previous, amount, paused, error) in [
        (u64::MAX - 1, 1u64, 0, None),
        (u64::MAX, 1, 0, Some(InstructionError::ArithmeticOverflow)),
        (1, u64::MAX, 0, Some(InstructionError::ArithmeticOverflow)),
        (u64::MAX, 1, 1, Some(InstructionError::InvalidAccountData)),
        (u64::MAX, 0, 1, Some(InstructionError::InvalidArgument)),
        (0, 0, 0, Some(InstructionError::InvalidArgument)),
    ] {
        let mut treasury = flow.treasury.clone();
        treasury.data[16] = paused;
        treasury.data[59..67].copy_from_slice(&previous.to_le_bytes());
        let mut ix = vec![3];
        ix.extend_from_slice(&amount.to_le_bytes());
        let result = t.run(
            &ix,
            &[
                (ADMIN, true, true, flow.admin.clone()),
                (key, false, true, treasury.clone()),
                t.system(),
            ],
        );
        if let Some(error) = error {
            assert_eq!(result.raw_result, Err(error));
            assert_eq!(account(&result, &key), treasury);
            assert_eq!(account(&result, &ADMIN), flow.admin);
        } else {
            assert_eq!(result.raw_result, Ok(()));
            let updated = account(&result, &key);
            assert_eq!(word(&updated, 59), u64::MAX);
            assert_eq!(updated.lamports, treasury.lamports + amount);
            assert_eq!(
                account(&result, &ADMIN).lamports,
                flow.admin.lamports - amount
            );
        }
    }
}

/// Run the published flow through `approve_proposal`, checking state as it
/// goes, and return the compute of each measured step.
fn run_to_approval(t: &Treasury) -> (Flow, Vec<(&'static str, u64)>) {
    let mut steps = Vec::new();
    let (treasury_key, treasury_bump) = t.treasury;

    // init_treasury(threshold = 1, guardian, bump)
    let mut data = vec![0, 1];
    data.extend_from_slice(GUARDIAN.as_ref());
    data.push(treasury_bump);
    let result = t.run(
        &data,
        &[
            (ADMIN, true, true, wallet(5_000_000_000)),
            (treasury_key, false, true, Account::default()),
            t.system(),
        ],
    );
    assert_eq!(result.raw_result, Ok(()));
    steps.push(("init_treasury", result.compute_units_consumed));
    let mut admin = account(&result, &ADMIN);
    let mut treasury = account(&result, &treasury_key);
    assert_eq!(treasury.owner, PROGRAM);
    assert_eq!(treasury.data.len(), TREASURY_LEN);
    assert_eq!(&treasury.data[16..19], &[0, 0, 1]);
    assert_eq!(&treasury.data[19..51], GUARDIAN.as_ref());
    assert_eq!(&treasury.data[67..99], ADMIN.as_ref());
    assert_eq!(treasury.data[99], treasury_bump);

    // set_guardian(new_guardian)
    let mut data = vec![1];
    data.extend_from_slice(NEW_GUARDIAN.as_ref());
    let result = t.run(
        &data,
        &[
            (ADMIN, true, false, admin.clone()),
            (treasury_key, false, true, treasury),
        ],
    );
    assert_eq!(result.raw_result, Ok(()));
    steps.push(("set_guardian", result.compute_units_consumed));
    treasury = account(&result, &treasury_key);
    assert_eq!(&treasury.data[19..51], NEW_GUARDIAN.as_ref());

    // set_paused(1) by the new guardian, measured, then set_paused(0).
    for (paused, measured) in [(1, true), (0, false)] {
        let result = t.run(
            &[2, paused],
            &[
                (NEW_GUARDIAN, true, false, wallet(1_000_000)),
                (treasury_key, false, true, treasury),
            ],
        );
        assert_eq!(result.raw_result, Ok(()));
        if measured {
            steps.push(("set_paused", result.compute_units_consumed));
        }
        treasury = account(&result, &treasury_key);
        assert_eq!(treasury.data[16], paused);
    }

    // deposit(1_000_000)
    let mut data = vec![3];
    data.extend_from_slice(&1_000_000u64.to_le_bytes());
    let before = treasury.lamports;
    let result = t.run(
        &data,
        &[
            (ADMIN, true, true, admin),
            (treasury_key, false, true, treasury),
            t.system(),
        ],
    );
    assert_eq!(result.raw_result, Ok(()));
    steps.push(("deposit", result.compute_units_consumed));
    admin = account(&result, &ADMIN);
    treasury = account(&result, &treasury_key);
    assert_eq!(treasury.lamports, before + 1_000_000);
    assert_eq!(word(&treasury, 59), 1_000_000);

    // add_member(member one: role 3, limit 1_000_000), measured, then
    // add_member(member two: role 1, limit 500_000).
    let mut members = Vec::new();
    for (wallet_key, funds, (member_key, bump), role, limit, measured) in [
        (
            MEMBER_ONE,
            1_000_000_000,
            t.member_one,
            3u8,
            1_000_000u64,
            true,
        ),
        (MEMBER_TWO, 1_000_000, t.member_two, 1, 500_000, false),
    ] {
        let mut data = vec![4, role];
        data.extend_from_slice(&limit.to_le_bytes());
        data.push(bump);
        let result = t.run(
            &data,
            &[
                (ADMIN, true, true, admin),
                (treasury_key, false, true, treasury),
                (wallet_key, false, false, wallet(funds)),
                (member_key, false, true, Account::default()),
                t.system(),
            ],
        );
        assert_eq!(result.raw_result, Ok(()));
        if measured {
            steps.push(("add_member", result.compute_units_consumed));
        }
        admin = account(&result, &ADMIN);
        treasury = account(&result, &treasury_key);
        let member = account(&result, &member_key);
        assert_eq!(member.data.len(), MEMBER_LEN);
        assert_eq!(&member.data[16..18], &[role, 1]);
        assert_eq!((word(&member, 18), word(&member, 26)), (0, limit));
        assert_eq!(&member.data[34..66], treasury_key.as_ref());
        assert_eq!(&member.data[66..98], wallet_key.as_ref());
        assert_eq!(member.data[98], bump);
        members.push(member);
    }
    assert_eq!(treasury.data[17], 2);
    let member_two = members.pop().unwrap();
    let mut member_one = members.pop().unwrap();

    // update_member(member one: role 3, limit 2_000_000, active)
    let mut data = vec![5, 3];
    data.extend_from_slice(&2_000_000u64.to_le_bytes());
    data.push(1);
    let result = t.run(
        &data,
        &[
            (ADMIN, true, false, admin.clone()),
            (treasury_key, false, false, treasury.clone()),
            (t.member_one.0, false, true, member_one),
        ],
    );
    assert_eq!(result.raw_result, Ok(()));
    steps.push(("update_member", result.compute_units_consumed));
    member_one = account(&result, &t.member_one.0);
    assert_eq!(word(&member_one, 26), 2_000_000);

    // create_proposal(250_000, bump) by member one
    let mut data = vec![7];
    data.extend_from_slice(&250_000u64.to_le_bytes());
    data.push(t.proposal.1);
    let result = t.run(
        &data,
        &[
            (MEMBER_ONE, true, true, wallet(1_000_000_000)),
            (treasury_key, false, true, treasury),
            (t.member_one.0, false, false, member_one.clone()),
            (RECIPIENT, false, false, wallet(1_000_000)),
            (t.proposal.0, false, true, Account::default()),
            t.system(),
        ],
    );
    assert_eq!(result.raw_result, Ok(()));
    steps.push(("create_proposal", result.compute_units_consumed));
    treasury = account(&result, &treasury_key);
    let mut proposal = account(&result, &t.proposal.0);
    assert_eq!(word(&treasury, 51), 1);
    assert_eq!(proposal.data.len(), PROPOSAL_LEN);
    assert_eq!(&proposal.data[16..18], &[0, 0]);
    assert_eq!(&proposal.data[18..50], MEMBER_ONE.as_ref());
    assert_eq!(&proposal.data[50..82], RECIPIENT.as_ref());
    assert_eq!(word(&proposal, 82), 250_000);
    assert_eq!(&proposal.data[122..154], treasury_key.as_ref());
    assert_eq!(word(&proposal, 154), 0);
    assert_eq!(proposal.data[162], t.proposal.1);

    // approve_proposal by member two
    let result = t.run(
        &[8],
        &[
            (MEMBER_TWO, true, false, wallet(1_000_000)),
            (treasury_key, false, false, treasury.clone()),
            (t.member_two.0, false, false, member_two.clone()),
            (t.proposal.0, false, true, proposal),
        ],
    );
    assert_eq!(result.raw_result, Ok(()));
    steps.push(("approve_proposal", result.compute_units_consumed));
    proposal = account(&result, &t.proposal.0);
    assert_eq!(proposal.data[17], 1);
    assert_eq!(&proposal.data[90..122], MEMBER_TWO.as_ref());

    (
        Flow {
            admin,
            treasury,
            member_one,
            member_two,
            proposal,
        },
        steps,
    )
}

fn execute(t: &Treasury, flow: &Flow) -> InstructionResult {
    t.run(
        &[9],
        &[
            (MEMBER_ONE, true, false, wallet(1_000_000)),
            (t.treasury.0, false, true, flow.treasury.clone()),
            (t.member_one.0, false, true, flow.member_one.clone()),
            (t.proposal.0, false, true, flow.proposal.clone()),
            (RECIPIENT, false, true, wallet(1_000_000)),
        ],
    )
}

#[test]
#[ignore = "requires the compiled treasury fixture"]
fn the_treasury_runs_the_published_flow() {
    let t = Treasury::new();
    let (flow, mut steps) = run_to_approval(&t);

    // execute_proposal by member one
    let result = execute(&t, &flow);
    assert_eq!(result.raw_result, Ok(()));
    steps.push(("execute_proposal", result.compute_units_consumed));
    let treasury = account(&result, &t.treasury.0);
    assert_eq!(treasury.lamports, flow.treasury.lamports - 250_000);
    assert_eq!(account(&result, &RECIPIENT).lamports, 1_250_000);
    assert_eq!(word(&account(&result, &t.member_one.0), 18), 250_000);
    assert_eq!(account(&result, &t.proposal.0).data[16], 1);

    // remove_member(member two)
    let result = t.run(
        &[6],
        &[
            (ADMIN, true, true, flow.admin.clone()),
            (t.treasury.0, false, true, treasury),
            (MEMBER_TWO, false, false, wallet(1_000_000)),
            (t.member_two.0, false, true, flow.member_two.clone()),
        ],
    );
    assert_eq!(result.raw_result, Ok(()));
    steps.push(("remove_member", result.compute_units_consumed));
    assert_eq!(account(&result, &t.member_two.0).lamports, 0);
    assert_eq!(
        account(&result, &ADMIN).lamports,
        flow.admin.lamports + flow.member_two.lamports
    );
    assert_eq!(account(&result, &t.treasury.0).data[17], 1);

    let line: Vec<String> = steps
        .iter()
        .map(|(name, units)| format!("{name} {units}"))
        .collect();
    println!(
        "hopper treasury: {} bytes, {} CU",
        t.elf_len,
        line.join(", ")
    );
}

#[test]
#[ignore = "requires the compiled treasury fixture"]
fn the_treasury_refuses_what_it_should() {
    let t = Treasury::new();
    let (flow, _) = run_to_approval(&t);
    let stranger = Pubkey::new_from_array([9; 32]);

    // Only the admin sets the guardian.
    let mut data = vec![1];
    data.extend_from_slice(stranger.as_ref());
    let refused = t.run(
        &data,
        &[
            (stranger, true, false, wallet(1_000_000)),
            (t.treasury.0, false, true, flow.treasury.clone()),
        ],
    );
    assert!(refused.raw_result.is_err());

    // Only the admin or the guardian pauses.
    let refused = t.run(
        &[2, 1],
        &[
            (stranger, true, false, wallet(1_000_000)),
            (t.treasury.0, false, true, flow.treasury.clone()),
        ],
    );
    assert_eq!(
        refused.raw_result,
        Err(InstructionError::IncorrectAuthority)
    );
    let paused = t.run(
        &[2, 1],
        &[
            (ADMIN, true, false, flow.admin.clone()),
            (t.treasury.0, false, true, flow.treasury.clone()),
        ],
    );
    assert_eq!(paused.raw_result, Ok(()));
    let paused_treasury = account(&paused, &t.treasury.0);

    // A paused treasury takes no deposit and executes nothing.
    let mut data = vec![3];
    data.extend_from_slice(&1u64.to_le_bytes());
    let refused = t.run(
        &data,
        &[
            (ADMIN, true, true, flow.admin.clone()),
            (t.treasury.0, false, true, paused_treasury.clone()),
            t.system(),
        ],
    );
    assert_eq!(
        refused.raw_result,
        Err(InstructionError::InvalidAccountData)
    );
    let mut halted = Flow {
        treasury: paused_treasury,
        ..clone(&flow)
    };
    assert_eq!(
        execute(&t, &halted).raw_result,
        Err(InstructionError::InvalidAccountData)
    );
    halted.treasury = flow.treasury.clone();

    // The same voter cannot approve twice in a row.
    let again = t.run(
        &[8],
        &[
            (MEMBER_TWO, true, false, wallet(1_000_000)),
            (t.treasury.0, false, false, flow.treasury.clone()),
            (t.member_two.0, false, false, flow.member_two.clone()),
            (t.proposal.0, false, true, flow.proposal.clone()),
        ],
    );
    assert_eq!(again.raw_result, Err(InstructionError::InvalidArgument));

    // Member two approves but does not execute.
    let refused = t.run(
        &[9],
        &[
            (MEMBER_TWO, true, false, wallet(1_000_000)),
            (t.treasury.0, false, true, flow.treasury.clone()),
            (t.member_two.0, false, true, flow.member_two.clone()),
            (t.proposal.0, false, true, flow.proposal.clone()),
            (RECIPIENT, false, true, wallet(1_000_000)),
        ],
    );
    assert_eq!(
        refused.raw_result,
        Err(InstructionError::IncorrectAuthority)
    );

    // A member account presented by a wallet it was not created for.
    let refused = t.run(
        &[9],
        &[
            (stranger, true, false, wallet(1_000_000)),
            (t.treasury.0, false, true, flow.treasury.clone()),
            (t.member_one.0, false, true, flow.member_one.clone()),
            (t.proposal.0, false, true, flow.proposal.clone()),
            (RECIPIENT, false, true, wallet(1_000_000)),
        ],
    );
    assert!(refused.raw_result.is_err());

    // The proposal pays the recipient it names and nobody else.
    let refused = t.run(
        &[9],
        &[
            (MEMBER_ONE, true, false, wallet(1_000_000)),
            (t.treasury.0, false, true, flow.treasury.clone()),
            (t.member_one.0, false, true, flow.member_one.clone()),
            (t.proposal.0, false, true, flow.proposal.clone()),
            (stranger, false, true, wallet(1_000_000)),
        ],
    );
    assert_eq!(
        refused.raw_result,
        Err(InstructionError::InvalidAccountData)
    );

    // An executed proposal does not execute again.
    let done = execute(&t, &flow);
    assert_eq!(done.raw_result, Ok(()));
    let spent = Flow {
        treasury: account(&done, &t.treasury.0),
        member_one: account(&done, &t.member_one.0),
        proposal: account(&done, &t.proposal.0),
        ..clone(&flow)
    };
    assert_eq!(
        execute(&t, &spent).raw_result,
        Err(InstructionError::InvalidAccountData)
    );

    // A proposal over the proposer's limit is not created.
    let mut data = vec![7];
    data.extend_from_slice(&2_000_001u64.to_le_bytes());
    let next = Pubkey::find_program_address(
        &[b"proposal", t.treasury.0.as_ref(), &1u64.to_le_bytes()],
        &PROGRAM,
    );
    data.push(next.1);
    let refused = t.run(
        &data,
        &[
            (MEMBER_ONE, true, true, wallet(1_000_000_000)),
            (t.treasury.0, false, true, flow.treasury.clone()),
            (t.member_one.0, false, false, flow.member_one.clone()),
            (RECIPIENT, false, false, wallet(1_000_000)),
            (next.0, false, true, Account::default()),
            t.system(),
        ],
    );
    assert_eq!(refused.raw_result, Err(InstructionError::InvalidArgument));

    // A member of another treasury is not updated through this one. The
    // context declares `seeds = [MEMBER, treasury, _]`, so the treasury
    // the member stores is compared and the wallet it stores is not.
    let mut foreign = flow.member_one.clone();
    foreign.data[34..66].copy_from_slice(stranger.as_ref());
    let mut data = vec![5, 3];
    data.extend_from_slice(&1u64.to_le_bytes());
    data.push(1);
    let update = |member: Account| {
        t.run(
            &data,
            &[
                (ADMIN, true, false, flow.admin.clone()),
                (t.treasury.0, false, false, flow.treasury.clone()),
                (t.member_one.0, false, true, member),
            ],
        )
    };
    assert_eq!(
        update(foreign).raw_result,
        Err(InstructionError::InvalidSeeds)
    );
    // Any wallet's member of this treasury is updated: the `_` seed.
    let mut another_wallet = flow.member_one.clone();
    another_wallet.data[66..98].copy_from_slice(stranger.as_ref());
    assert_eq!(update(another_wallet).raw_result, Ok(()));

    // A proposal of another treasury is neither approved nor executed
    // through this one. Both contexts declare
    // `seeds = [PROPOSAL, treasury, _]`: the treasury the proposal stores
    // is compared, and its number is taken as it is.
    let stored_treasury = PROPOSAL_LEN - 41..PROPOSAL_LEN - 9;
    let mut foreign = flow.proposal.clone();
    foreign.data[stored_treasury.clone()].copy_from_slice(stranger.as_ref());
    let approve = |proposal: Account| {
        t.run(
            &[8],
            &[
                (MEMBER_ONE, true, false, wallet(1_000_000)),
                (t.treasury.0, false, false, flow.treasury.clone()),
                (t.member_one.0, false, false, flow.member_one.clone()),
                (t.proposal.0, false, true, proposal),
            ],
        )
    };
    assert_eq!(
        approve(foreign.clone()).raw_result,
        Err(InstructionError::InvalidSeeds)
    );
    let unapproved = Flow {
        proposal: foreign,
        ..clone(&flow)
    };
    let refused = execute(&t, &unapproved);
    assert_eq!(refused.raw_result, Err(InstructionError::InvalidSeeds));
    assert_eq!(account(&refused, &RECIPIENT).lamports, 1_000_000);
    // The number is the `_` seed: a proposal of this treasury with any
    // number stored is approved.
    let mut renumbered = flow.proposal.clone();
    renumbered.data[PROPOSAL_LEN - 9..PROPOSAL_LEN - 1].copy_from_slice(&7u64.to_le_bytes());
    assert_eq!(approve(renumbered).raw_result, Ok(()));
}

fn clone(flow: &Flow) -> Flow {
    Flow {
        admin: flow.admin.clone(),
        treasury: flow.treasury.clone(),
        member_one: flow.member_one.clone(),
        member_two: flow.member_two.clone(),
        proposal: flow.proposal.clone(),
    }
}

/// A member is trusted for the treasury and the wallet it stores, which
/// is why no instruction hashes for its address. So a member account whose
/// stored seeds, bump, header or owner is not what creation left must not
/// execute a proposal.
#[test]
#[ignore = "requires the compiled treasury fixture"]
fn a_member_with_changed_seeds_header_or_owner_cannot_execute() {
    let t = Treasury::new();
    let (flow, _) = run_to_approval(&t);
    assert_eq!(execute(&t, &flow).raw_result, Ok(()));

    let refused = |member: Account, expected: InstructionError, what: &str| {
        let bad = Flow {
            member_one: member.clone(),
            ..clone(&flow)
        };
        let result = execute(&t, &bad);
        assert_eq!(result.raw_result, Err(expected), "{what}");
        assert_eq!(account(&result, &t.treasury.0), flow.treasury, "{what}");
        assert_eq!(account(&result, &t.member_one.0), member, "{what}");
        assert_eq!(account(&result, &t.proposal.0), flow.proposal, "{what}");
        assert_eq!(account(&result, &RECIPIENT).lamports, 1_000_000, "{what}");
    };

    // The stored treasury and wallet follow the 16-byte header and the
    // 18 bytes of fields. One flipped bit in either is another member.
    for offset in 34..MEMBER_LEN - 1 {
        let mut changed = flow.member_one.clone();
        changed.data[offset] ^= 1;
        refused(
            changed,
            InstructionError::InvalidSeeds,
            &format!("stored seed byte {offset}"),
        );
    }

    // The bump is the last byte and is never zero in an account this
    // program created.
    let mut wiped = flow.member_one.clone();
    wiped.data[MEMBER_LEN - 1] = 0;
    refused(wiped, InstructionError::InvalidSeeds, "zero bump");

    // The stored seeds prove nothing in an account this program does not
    // own, or one that does not carry the member layout's header.
    let mut foreign = flow.member_one.clone();
    foreign.owner = SYSTEM;
    refused(
        foreign,
        InstructionError::IncorrectProgramId,
        "foreign owner",
    );
    let mut other_layout = flow.member_one.clone();
    other_layout.data[4] ^= 1;
    refused(
        other_layout,
        InstructionError::InvalidAccountData,
        "another layout id",
    );
}

#[test]
#[ignore = "requires the compiled treasury fixture"]
fn set_paused_covers_admin_guardian_and_refusal_paths() {
    let t = Treasury::new();
    let (flow, _) = run_to_approval(&t);
    let treasury_key = t.treasury.0;

    let guardian_pause = t.run(
        &[2, 1],
        &[
            (NEW_GUARDIAN, true, false, wallet(1_000_000)),
            (treasury_key, false, true, flow.treasury.clone()),
        ],
    );
    assert_eq!(guardian_pause.raw_result, Ok(()));
    let paused_treasury = account(&guardian_pause, &treasury_key);
    assert_eq!(paused_treasury.data[16], 1);
    assert_eq!(paused_treasury.data[17..], flow.treasury.data[17..]);
    for wire_value in 2..=u8::MAX {
        let result = t.run(
            &[2, wire_value],
            &[
                (NEW_GUARDIAN, true, false, wallet(1_000_000)),
                (treasury_key, false, true, flow.treasury.clone()),
            ],
        );
        assert_eq!(result.raw_result, Ok(()), "wire value {wire_value}");
        assert_eq!(account(&result, &treasury_key), paused_treasury);
    }

    let guardian_unpause = t.run(
        &[2, 0],
        &[
            (NEW_GUARDIAN, true, false, wallet(1_000_000)),
            (treasury_key, false, true, paused_treasury),
        ],
    );
    assert_eq!(guardian_unpause.raw_result, Ok(()));
    assert_eq!(account(&guardian_unpause, &treasury_key), flow.treasury);

    let admin_pause = t.run(
        &[2, 1],
        &[
            (ADMIN, true, false, flow.admin.clone()),
            (treasury_key, false, true, flow.treasury.clone()),
        ],
    );
    assert_eq!(admin_pause.raw_result, Ok(()));
    let admin_paused = account(&admin_pause, &treasury_key);
    assert_eq!(admin_paused.data[16], 1);
    assert_eq!(admin_paused.data[17..], flow.treasury.data[17..]);
    assert!(admin_pause.compute_units_consumed < guardian_pause.compute_units_consumed);

    let admin_unpause = t.run(
        &[2, 0],
        &[
            (ADMIN, true, false, flow.admin.clone()),
            (treasury_key, false, true, admin_paused),
        ],
    );
    assert_eq!(admin_unpause.raw_result, Ok(()));
    assert_eq!(account(&admin_unpause, &treasury_key), flow.treasury);

    let stranger = t.run(
        &[2, 1],
        &[
            (MEMBER_ONE, true, false, wallet(1_000_000)),
            (treasury_key, false, true, flow.treasury.clone()),
        ],
    );
    assert_eq!(
        stranger.raw_result,
        Err(InstructionError::IncorrectAuthority)
    );
    assert_eq!(account(&stranger, &treasury_key), flow.treasury);

    for caller in [NEW_GUARDIAN, ADMIN] {
        let unsigned = t.run(
            &[2, 1],
            &[
                (caller, false, false, wallet(1_000_000)),
                (treasury_key, false, true, flow.treasury.clone()),
            ],
        );
        assert_eq!(
            unsigned.raw_result,
            Err(InstructionError::MissingRequiredSignature)
        );
        assert_eq!(account(&unsigned, &treasury_key), flow.treasury);
    }

    let readonly = t.run(
        &[2, 1],
        &[
            (NEW_GUARDIAN, true, false, wallet(1_000_000)),
            (treasury_key, false, false, flow.treasury.clone()),
        ],
    );
    assert_eq!(readonly.raw_result, Err(InstructionError::Immutable));
    assert_eq!(account(&readonly, &treasury_key), flow.treasury);

    let mut zero_bump = flow.treasury.clone();
    zero_bump.data[TREASURY_LEN - 1] = 0;
    let bad_bump = t.run(
        &[2, 1],
        &[
            (ADMIN, true, false, flow.admin.clone()),
            (treasury_key, false, true, zero_bump.clone()),
        ],
    );
    assert_eq!(bad_bump.raw_result, Err(InstructionError::InvalidSeeds));
    assert_eq!(account(&bad_bump, &treasury_key), zero_bump);
}

#[test]
#[ignore = "requires HOPPER_TREASURY_BASELINE_SBF and HOPPER_TREASURY_FIXTURE_SBF"]
fn held_transfer_reduces_treasury_deposit_cost_with_flow_parity() {
    let old = Treasury::from_env("HOPPER_TREASURY_BASELINE_SBF");
    let new = Treasury::new();
    let (before, old_steps) = run_to_approval(&old);
    let (after, new_steps) = run_to_approval(&new);

    assert_eq!(after.admin, before.admin);
    assert_eq!(after.treasury, before.treasury);
    assert_eq!(after.member_one, before.member_one);
    assert_eq!(after.member_two, before.member_two);
    assert_eq!(after.proposal, before.proposal);

    let old_execute = execute(&old, &before);
    let new_execute = execute(&new, &after);
    assert_eq!(old_execute.raw_result, Ok(()));
    assert_eq!(new_execute.raw_result, old_execute.raw_result);
    assert_eq!(
        new_execute.resulting_accounts,
        old_execute.resulting_accounts
    );

    assert_eq!(old_steps.len(), new_steps.len());
    for ((old_name, old_cu), (new_name, new_cu)) in old_steps.iter().zip(&new_steps) {
        assert_eq!(old_name, new_name);
        println!("treasury {old_name}: {old_cu} -> {new_cu} CU");
        if *old_name == "deposit" {
            assert!(new_cu < old_cu, "held transfer must reduce deposit compute");
        }
        if *old_name == "set_paused" {
            assert!(new_cu < old_cu, "leaf bind must reduce set_paused compute");
        }
    }
    println!("treasury ELF: {} -> {} B", old.elf_len, new.elf_len);
    assert!(new.elf_len <= old.elf_len);

    // A refused deposit may not leave the recorded deposit counter
    // incremented, even though the handler updates it before the CPI.
    let mut deposit = vec![3];
    deposit.extend_from_slice(&1_000_000u64.to_le_bytes());
    for source in [wallet(0), Account::new(2_000_000, 1, &SYSTEM)] {
        let call = |t: &Treasury| {
            t.run(
                &deposit,
                &[
                    (ADMIN, true, true, source.clone()),
                    (t.treasury.0, false, true, before.treasury.clone()),
                    t.system(),
                ],
            )
        };
        let a = call(&old);
        let b = call(&new);
        assert!(a.raw_result.is_err());
        assert_eq!(b.raw_result, a.raw_result);
        assert_eq!(b.resulting_accounts, a.resulting_accounts);
        assert_eq!(account(&b, &new.treasury.0), before.treasury);
    }
}
