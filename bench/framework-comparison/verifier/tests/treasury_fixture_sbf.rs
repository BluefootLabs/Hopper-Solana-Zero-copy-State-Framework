//! The framework-comparison multisig treasury: ten instructions, three
//! account types.
//!
//! The flow, the accounts, their order and writability, and the amounts
//! are the ones pina's verifier runs for its `treasury` case, so the
//! compute printed here reads next to pina's published treasury table.
//! This suite also checks the stored state after every step and what the
//! program refuses.
#[path = "support/layout_bits.rs"]
mod layout_bits;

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

// Field offsets. Every account starts with a checked header and ends with
// the fixed seed block and its bump. Paired words precede that block.
const HEADER: usize = if cfg!(feature = "wide-header") {
    16
} else if cfg!(feature = "header12") {
    12
} else if cfg!(feature = "header11") {
    11
} else if cfg!(feature = "header10") {
    10
} else if cfg!(feature = "header0") {
    0
} else {
    9
};

/// The identity byte closes the account and no bump is stored.
const TAIL: bool = cfg!(feature = "header0");

/// The member's flags share one byte and the proposal's terms are packed:
/// the layouts with a nine-byte header or with none.
const PACKED: bool = !cfg!(any(
    feature = "wide-header",
    feature = "header12",
    feature = "header11",
    feature = "header10"
));

/// Where the fingerprint of a leading header ends.
const FINGERPRINT_END: usize = if cfg!(feature = "wide-header") {
    12
} else {
    HEADER
};

/// The bytes of an account of `len` bytes that say which layout it is.
fn identity(len: usize) -> std::ops::Range<usize> {
    if TAIL {
        len - 1..len
    } else {
        FINGERPRINT_END.saturating_sub(8)..FINGERPRINT_END
    }
}

/// What a zeroed last byte is refused with: a missing bump, or a missing tag.
fn wiped_error() -> InstructionError {
    if TAIL {
        InstructionError::InvalidAccountData
    } else {
        InstructionError::InvalidSeeds
    }
}

/// The last byte is the bump creation was given, or the tag of a layout
/// that stores none.
fn closes_with(data: &[u8], bump: u8) -> bool {
    let last = *data.last().unwrap();
    if TAIL {
        (0x80..0xc0).contains(&last)
    } else {
        last == bump
    }
}
const TREASURY_LEN: usize = HEADER + 3 + 32 + 8 + 8 + 32 + 1;
const MEMBER_FIELDS: usize = if PACKED { 1 } else { 2 };
const SPENT: usize = HEADER + MEMBER_FIELDS;
const MEMBER_TREASURY: usize = SPENT + 16;
const MEMBER_WALLET: usize = MEMBER_TREASURY + 32;
const MEMBER_LEN: usize = MEMBER_WALLET + 32 + 1;
const APPROVER: usize = HEADER + 66 + if PACKED { 0 } else { 8 };
const TERMS: usize = APPROVER + 32;
const PROPOSAL_TREASURY: usize = TERMS + if PACKED { 6 } else { 0 };
const PROPOSAL_BUMP: usize = PROPOSAL_TREASURY + 32 + if PACKED { 0 } else { 8 };
const PROPOSAL_LEN: usize = PROPOSAL_BUMP + 1;

fn proposal_terms(a: &Account) -> (u64, u64) {
    if !PACKED {
        return (word(a, PROPOSAL_TREASURY + 32), word(a, HEADER + 66));
    }
    let start = TERMS;
    match &a.data[start..a.data.len() - 33] {
        &[a, b, c, d, e, f] => (
            u16::from_le_bytes([a, b]) as u64,
            u32::from_le_bytes([c, d, e, f]) as u64,
        ),
        bytes if bytes.len() == 16 => (word(a, start), word(a, start + 8)),
        _ => panic!("unexpected proposal length {}", a.data.len()),
    }
}

fn wallet(lamports: u64) -> Account {
    Account::empty(lamports, &SYSTEM)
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
        treasury.data[HEADER] = paused;
        treasury.data[HEADER + 43..HEADER + 51].copy_from_slice(&previous.to_le_bytes());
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
            assert_eq!(word(&updated, HEADER + 43), u64::MAX);
            assert_eq!(updated.lamports, treasury.lamports + amount);
            assert_eq!(
                account(&result, &ADMIN).lamports,
                flow.admin.lamports - amount
            );
        }
    }
}

fn encoded(role: u8, active: bool) -> u8 {
    role | ((active as u8) << 7)
}

/// Run the published flow through approval, checking each resulting state.
fn run_to_approval(t: &Treasury) -> (Flow, Vec<(&'static str, u64)>) {
    run_with_fields(t, MEMBER_FIELDS)
}

fn run_with_fields(t: &Treasury, fields: usize) -> (Flow, Vec<(&'static str, u64)>) {
    let (mut flow, mut steps) = run_to_creation(t, fields);
    let result = vote(t, &flow, MEMBER_TWO);
    assert_eq!(result.raw_result, Ok(()));
    steps.push(("approve_proposal", result.compute_units_consumed));
    flow.proposal = account(&result, &t.proposal.0);
    assert_eq!(flow.proposal.data[HEADER + 1], 1);
    assert_eq!(&flow.proposal.data[APPROVER..TERMS], MEMBER_TWO.as_ref());
    (flow, steps)
}

fn vote(t: &Treasury, flow: &Flow, voter: Pubkey) -> InstructionResult {
    let (key, member) = if voter == MEMBER_ONE {
        (t.member_one.0, &flow.member_one)
    } else {
        assert_eq!(voter, MEMBER_TWO);
        (t.member_two.0, &flow.member_two)
    };
    t.run(
        &[8],
        &[
            (voter, true, false, wallet(1_000_000)),
            (t.treasury.0, false, false, flow.treasury.clone()),
            (key, false, false, member.clone()),
            (t.proposal.0, false, true, flow.proposal.clone()),
        ],
    )
}

fn run_to_creation(t: &Treasury, fields: usize) -> (Flow, Vec<(&'static str, u64)>) {
    let spent = HEADER + fields;
    let stored = spent + 16;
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
    assert_eq!(&treasury.data[HEADER..HEADER + 3], &[0, 0, 1]);
    assert_eq!(&treasury.data[HEADER + 3..HEADER + 35], GUARDIAN.as_ref());
    assert_eq!(&treasury.data[HEADER + 51..HEADER + 83], ADMIN.as_ref());
    assert!(closes_with(&treasury.data, treasury_bump));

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
    assert_eq!(
        &treasury.data[HEADER + 3..HEADER + 35],
        NEW_GUARDIAN.as_ref()
    );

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
        assert_eq!(treasury.data[HEADER], paused);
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
    assert_eq!(word(&treasury, HEADER + 43), 1_000_000);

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
        assert_eq!(member.data.len(), stored + 65);
        if fields == 1 {
            assert_eq!(member.data[HEADER], encoded(role, true));
        } else {
            assert_eq!(&member.data[HEADER..HEADER + 2], &[role, 1]);
        }
        assert_eq!((word(&member, spent), word(&member, spent + 8)), (0, limit));
        assert_eq!(&member.data[stored..stored + 32], treasury_key.as_ref());
        assert_eq!(&member.data[stored + 32..stored + 64], wallet_key.as_ref());
        assert_eq!(stored + 65, member.data.len());
        assert!(closes_with(&member.data, bump));
        members.push(member);
    }
    assert_eq!(treasury.data[HEADER + 1], 2);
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
    assert_eq!(word(&member_one, spent + 8), 2_000_000);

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
    let proposal = account(&result, &t.proposal.0);
    assert_eq!(word(&treasury, HEADER + 35), 1);
    assert_eq!(proposal.data.len(), PROPOSAL_LEN);
    assert_eq!(&proposal.data[HEADER..HEADER + 2], &[0, 0]);
    assert_eq!(&proposal.data[HEADER + 2..HEADER + 34], MEMBER_ONE.as_ref());
    assert_eq!(&proposal.data[HEADER + 34..HEADER + 66], RECIPIENT.as_ref());
    assert_eq!(proposal_terms(&proposal), (0, 250_000));
    assert_eq!(
        &proposal.data[PROPOSAL_TREASURY..PROPOSAL_TREASURY + 32],
        treasury_key.as_ref()
    );
    assert_eq!(PROPOSAL_BUMP + 1, proposal.data.len());
    assert!(closes_with(&proposal.data, t.proposal.1));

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
    assert_eq!(word(&account(&result, &t.member_one.0), SPENT), 250_000);
    assert_eq!(account(&result, &t.proposal.0).data[HEADER], 1);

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
    assert_eq!(account(&result, &t.treasury.0).data[HEADER + 1], 1);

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
    foreign.data[MEMBER_TREASURY..MEMBER_WALLET].copy_from_slice(stranger.as_ref());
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
    another_wallet.data[MEMBER_WALLET..MEMBER_LEN - 1].copy_from_slice(stranger.as_ref());
    assert_eq!(update(another_wallet).raw_result, Ok(()));

    // A proposal of another treasury is neither approved nor executed
    // through this one. Both contexts declare
    // `seeds = [PROPOSAL, treasury, _]`: the treasury the proposal stores
    // is compared, and its number is taken as it is.
    let stored_treasury = PROPOSAL_TREASURY..PROPOSAL_TREASURY + 32;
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
    if PACKED {
        renumbered.data[TERMS..TERMS + 2].copy_from_slice(&7u16.to_le_bytes());
    } else {
        renumbered.data[PROPOSAL_LEN - 9..PROPOSAL_LEN - 1].copy_from_slice(&7u64.to_le_bytes());
    }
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

    // A change to either stored address would identify another member.
    for offset in MEMBER_TREASURY..MEMBER_LEN - 1 {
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
    refused(wiped, wiped_error(), "zero last byte");

    // The stored seeds prove nothing in an account this program does not
    // own, or one that does not carry the member layout's header.
    let mut foreign = flow.member_one.clone();
    foreign.owner = SYSTEM;
    refused(
        foreign,
        InstructionError::IncorrectProgramId,
        "foreign owner",
    );
}

#[test]
#[ignore = "requires the compiled treasury fixture"]
fn execution_checks_each_layout_before_writing() {
    let t = Treasury::new();
    let (flow, _) = run_to_approval(&t);
    assert_eq!(execute(&t, &flow).raw_result, Ok(()));

    let refused = |bad: Flow, what: &str| {
        let result = execute(&t, &bad);
        assert_eq!(
            result.raw_result,
            Err(InstructionError::InvalidAccountData),
            "{what}"
        );
        assert_eq!(account(&result, &t.treasury.0), bad.treasury, "{what}");
        assert_eq!(account(&result, &t.member_one.0), bad.member_one, "{what}");
        assert_eq!(account(&result, &t.proposal.0), bad.proposal, "{what}");
        for key in [MEMBER_ONE, RECIPIENT] {
            assert_eq!(account(&result, &key), wallet(1_000_000), "{what}");
        }
    };
    let layouts = [&flow.treasury, &flow.member_one, &flow.proposal];
    for (index, name) in ["treasury", "member", "proposal"].iter().enumerate() {
        let spot = identity(layouts[index].data.len());
        let replace = |id: &[u8]| {
            let mut bad = clone(&flow);
            let target = [&mut bad.treasury, &mut bad.member_one, &mut bad.proposal];
            target[index].data[spot.clone()].copy_from_slice(id);
            bad
        };
        for (byte, mask) in layout_bits::mutations(spot.len()) {
            let mut id = layouts[index].data[spot.clone()].to_vec();
            id[byte] ^= mask;
            refused(
                replace(&id),
                &format!("{name} byte {byte}, mask {mask:#04x}"),
            );
        }
        // An intact identity from a second type owned by this same program.
        for (other, source) in layouts.iter().enumerate() {
            if other != index {
                let id = &source.data[identity(source.data.len())];
                refused(replace(id), &format!("{name} with layout {other}"));
            }
        }
    }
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
    assert_eq!(paused_treasury.data[HEADER], 1);
    assert_eq!(
        paused_treasury.data[HEADER + 1..],
        flow.treasury.data[HEADER + 1..]
    );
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
    assert_eq!(admin_paused.data[HEADER], 1);
    assert_eq!(
        admin_paused.data[HEADER + 1..],
        flow.treasury.data[HEADER + 1..]
    );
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
    assert_eq!(bad_bump.raw_result, Err(wiped_error()));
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
    for source in [
        wallet(0),
        Account::new_with_data(2_000_000, vec![0; 1], &SYSTEM),
    ] {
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

fn update_member(t: &Treasury, f: &Flow, role: u8, active: u8) -> InstructionResult {
    let mut data = vec![5, role];
    data.extend_from_slice(&2_000_000u64.to_le_bytes());
    data.push(active);
    t.run(
        &data,
        &[
            (ADMIN, true, false, f.admin.clone()),
            (t.treasury.0, false, false, f.treasury.clone()),
            (t.member_one.0, false, true, f.member_one.clone()),
        ],
    )
}

#[test]
#[ignore = "requires the two-byte and single-byte member fixtures"]
fn compare_member_permissions() {
    let old = Treasury::from_env("HOPPER_MEMBER_CONTROL_SBF");
    let new = Treasury::new();
    let (a, _) = run_with_fields(&old, 2);
    let (b, _) = run_to_approval(&new);
    assert_eq!(a.treasury, b.treasury);
    assert_eq!(a.proposal, b.proposal);
    assert_eq!(a.member_one.data.len(), b.member_one.data.len() + 1);
    // Everything in the header after its first byte.
    let after_first = |data: &[u8]| data[..HEADER].split_first().map(|(_, rest)| rest.to_vec());
    assert_ne!(
        after_first(&a.member_one.data),
        after_first(&b.member_one.data)
    );

    // The two programs share every address. Neither may accept the other's member.
    for (t, original, other) in [(&new, &b, &a), (&old, &a, &b)] {
        let mut wrong = clone(original);
        wrong.member_one = other.member_one.clone();
        let result = execute(t, &wrong);
        assert!(result.raw_result.is_err());
        assert_eq!(account(&result, &t.member_one.0), other.member_one);
        assert_eq!(account(&result, &t.treasury.0), original.treasury);
        assert_eq!(account(&result, &t.proposal.0), original.proposal);
        wrong.member_one = original.member_one.clone();
        wrong.member_one.data[..HEADER].copy_from_slice(&other.member_one.data[..HEADER]);
        let result = execute(t, &wrong);
        assert_eq!(result.raw_result, Err(InstructionError::InvalidAccountData));
        assert_eq!(account(&result, &t.member_one.0), wrong.member_one);
    }

    let check = |kind: &str,
                 role: u8,
                 active: u8,
                 before: &InstructionResult,
                 after: &InstructionResult| {
        assert_eq!(
            before.raw_result, after.raw_result,
            "{kind} role={role} active={active}"
        );
        assert!(
            after.compute_units_consumed <= before.compute_units_consumed,
            "{kind} {role} {active}"
        );
        if matches!(active, 0 | 1 | 255) && matches!(role, 0..=4 | 128 | 255) {
            println!(
                "member-call {}",
                serde_json::json!({
                    "call": kind, "role": role, "active": active, "result": format!("{:?}", after.raw_result),
                    "controlCu": before.compute_units_consumed, "candidateCu": after.compute_units_consumed
                })
            );
        }
    };

    for role in 0..=u8::MAX {
        let (before, after) = (
            update_member(&old, &a, role, 1),
            update_member(&new, &b, role, 1),
        );
        check("role", role, 1, &before, &after);
        if !(1..=3).contains(&role) {
            assert_eq!(after.raw_result, Err(InstructionError::InvalidArgument));
            assert_eq!(account(&after, &new.member_one.0), b.member_one);
            continue;
        }
        for active in 0..=u8::MAX {
            let (before, after) = (
                update_member(&old, &a, role, active),
                update_member(&new, &b, role, active),
            );
            check("update", role, active, &before, &after);
            assert_eq!(after.raw_result, Ok(()));
            let m = account(&before, &old.member_one.0);
            let n = account(&after, &new.member_one.0);
            assert_eq!(&m.data[HEADER..HEADER + 2], &[role, u8::from(active != 0)]);
            assert_eq!(n.data[HEADER], encoded(role, active != 0));
            assert_eq!(&m.data[HEADER + 2..], &n.data[HEADER + 1..]);
            if !matches!(active, 0 | 1 | 255) {
                continue;
            }
            let mut prior = clone(&a);
            prior.member_one = m;
            let mut current = clone(&b);
            current.member_one = n;
            let create = |t: &Treasury, f: &Flow| {
                let mut treasury = f.treasury.clone();
                treasury.data[HEADER + 35..HEADER + 43].copy_from_slice(&0u64.to_le_bytes());
                let mut data = vec![7];
                data.extend_from_slice(&250_000u64.to_le_bytes());
                data.push(t.proposal.1);
                t.run(
                    &data,
                    &[
                        (MEMBER_ONE, true, true, wallet(1_000_000_000)),
                        (t.treasury.0, false, true, treasury),
                        (t.member_one.0, false, false, f.member_one.clone()),
                        (RECIPIENT, false, false, wallet(1_000_000)),
                        (t.proposal.0, false, true, Account::default()),
                        t.system(),
                    ],
                )
            };
            let before = create(&old, &prior);
            let after = create(&new, &current);
            check("create", role, active, &before, &after);
            assert_eq!(
                after.raw_result,
                if active == 0 {
                    Err(InstructionError::IncorrectAuthority)
                } else {
                    Ok(())
                }
            );
            assert_eq!(
                account(&before, &old.proposal.0),
                account(&after, &new.proposal.0)
            );
            assert_eq!(
                account(&before, &old.treasury.0),
                account(&after, &new.treasury.0)
            );
            let approve = |t: &Treasury, f: &Flow| {
                t.run(
                    &[8],
                    &[
                        (MEMBER_ONE, true, false, wallet(1_000_000)),
                        (t.treasury.0, false, false, f.treasury.clone()),
                        (t.member_one.0, false, false, f.member_one.clone()),
                        (t.proposal.0, false, true, f.proposal.clone()),
                    ],
                )
            };
            for (kind, mask, before, after) in [
                ("execute", 2, execute(&old, &prior), execute(&new, &current)),
                ("approve", 1, approve(&old, &prior), approve(&new, &current)),
            ] {
                check(kind, role, active, &before, &after);
                let allowed = active != 0 && role & mask != 0;
                assert_eq!(
                    after.raw_result,
                    if allowed {
                        Ok(())
                    } else {
                        Err(InstructionError::IncorrectAuthority)
                    }
                );
                assert_eq!(
                    account(&before, &old.proposal.0),
                    account(&after, &new.proposal.0)
                );
                assert_eq!(
                    account(&before, &old.treasury.0),
                    account(&after, &new.treasury.0)
                );
                assert_eq!(
                    &account(&before, &old.member_one.0).data[HEADER + 2..],
                    &account(&after, &new.member_one.0).data[HEADER + 1..]
                );
                if !allowed {
                    assert_eq!(account(&after, &new.proposal.0), current.proposal);
                    assert_eq!(account(&after, &new.member_one.0), current.member_one);
                    assert_eq!(account(&after, &new.treasury.0), current.treasury);
                }
            }
        }
    }
}

/// The fixture rejects consecutive votes by the same signer. It stores a
/// count, not a set of voters. Keep the whole count after execution.
#[test]
#[ignore = "requires HOPPER_TREASURY_FIXTURE_SBF"]
fn approval_count_and_execution_need_more_than_one_byte() {
    let t = Treasury::new();
    let (initial, _) = run_to_creation(&t, MEMBER_FIELDS);
    let mut states = Vec::new();
    for first in [MEMBER_ONE, MEMBER_TWO] {
        let mut flow = clone(&initial);
        let mut voter = first;
        for count in 1..=u8::MAX {
            let approval = vote(&t, &flow, voter);
            assert_eq!(approval.raw_result, Ok(()));
            flow.proposal = account(&approval, &t.proposal.0);
            if voter == MEMBER_TWO {
                let paid = execute(&t, &flow);
                assert_eq!(paid.raw_result, Ok(()));
                let executed_proposal = account(&paid, &t.proposal.0);
                for (executed, state) in [(0, &flow.proposal), (1, &executed_proposal)] {
                    let mut expected = initial.proposal.clone();
                    expected.data[HEADER] = executed;
                    expected.data[HEADER + 1] = count;
                    expected.data[APPROVER..TERMS].copy_from_slice(MEMBER_TWO.as_ref());
                    assert_eq!(*state, expected);
                    states.push(state.data.clone());
                }
            }
            voter = if voter == MEMBER_ONE {
                MEMBER_TWO
            } else {
                MEMBER_ONE
            };
        }
        let overflow = vote(&t, &flow, voter);
        assert_eq!(
            overflow.raw_result,
            Err(InstructionError::ArithmeticOverflow)
        );
        assert_eq!(account(&overflow, &t.proposal.0), flow.proposal);
    }
    states.sort_unstable();
    states.dedup();
    assert_eq!(states.len(), 510);
    println!(
        "proposal states with the same last approver: {}",
        states.len()
    );
}

/// The proposal number is an immutable seed. Its range and the overflow
/// behavior at the end of that range must survive changes in storage.
#[test]
#[ignore = "requires the compiled treasury fixture"]
fn proposal_numbers_preserve_the_full_nonce_and_bump() {
    let mut t = Treasury::new();
    t.svm.sysvars_mut().rent.lamports_per_byte = 2_575;
    let (base, _) = run_to_creation(&t, MEMBER_FIELDS);
    let nonce = HEADER + 35;
    for id in [
        0,
        1,
        2,
        255,
        256,
        65535,
        65536,
        u64::from(u32::MAX),
        1 << 32,
        1 << 63,
        u64::MAX - 1,
        u64::MAX,
    ] {
        let bytes = id.to_le_bytes();
        let seeds: &[&[u8]] = &[b"proposal", t.treasury.0.as_ref(), &bytes];
        t.proposal = Pubkey::find_program_address(seeds, &PROGRAM);
        let (key, bump) = t.proposal;
        let mut flow = clone(&base);
        flow.treasury.data[nonce..nonce + 8].copy_from_slice(&bytes);
        let mut data = vec![7];
        data.extend_from_slice(&250_000u64.to_le_bytes());
        data.push(bump);
        let payer = wallet(1_000_000_000);
        let create = t.run(
            &data,
            &[
                (MEMBER_ONE, true, true, payer.clone()),
                (t.treasury.0, false, true, flow.treasury.clone()),
                (t.member_one.0, false, false, flow.member_one.clone()),
                (RECIPIENT, false, false, wallet(1_000_000)),
                (key, false, true, Account::default()),
                t.system(),
            ],
        );
        if id == u64::MAX {
            assert_eq!(create.raw_result, Err(InstructionError::ArithmeticOverflow));
            assert_eq!(account(&create, &t.treasury.0), flow.treasury);
            assert_eq!(account(&create, &MEMBER_ONE), payer);
            assert_eq!(account(&create, &key), Account::default());
            println!(
                "nonce-case {}",
                serde_json::json!({"id":id,"create":create.compute_units_consumed,"error":"ArithmeticOverflow"})
            );
            continue;
        }
        assert_eq!(create.raw_result, Ok(()), "id {id}");
        flow.treasury = account(&create, &t.treasury.0);
        assert_eq!(word(&flow.treasury, nonce), id + 1);
        flow.proposal = account(&create, &key);
        let stored = &flow.proposal;
        assert_eq!(stored.owner, PROGRAM);
        let len = stored.data.len();
        let rent = t.svm.rent().minimum_balance(len);
        assert_eq!(stored.lamports, rent);
        assert_eq!(
            account(&create, &MEMBER_ONE).lamports,
            payer.lamports - rent
        );
        assert_eq!(
            &stored.data[HEADER..TERMS],
            &base.proposal.data[HEADER..TERMS]
        );
        assert_eq!(
            len,
            PROPOSAL_LEN + 10 * usize::from(PACKED && id > u16::MAX as u64)
        );
        assert_eq!(proposal_terms(stored), (id, 250_000));
        assert!(closes_with(&stored.data, bump));
        if PACKED {
            assert_eq!(&stored.data[len - 33..len - 1], t.treasury.0.as_ref());
        }

        let approve = vote(&t, &flow, MEMBER_TWO);
        assert_eq!(approve.raw_result, Ok(()));
        flow.proposal = account(&approve, &key);
        let pay = execute(&t, &flow);
        assert_eq!(pay.raw_result, Ok(()));
        let mut expected = flow.proposal.clone();
        expected.data[HEADER] = 1;
        assert_eq!(account(&pay, &key), expected);
        assert_eq!(account(&pay, &RECIPIENT).lamports, 1_250_000);
        println!(
            "nonce-case {}",
            serde_json::json!({"id":id,"address":key.to_string(),"bump":bump,"bytes":len,"minimumLamports":rent,"create":create.compute_units_consumed,"approve":approve.compute_units_consumed,"execute":pay.compute_units_consumed})
        );
    }
}

/// Exercise both words independently. The account address depends only
/// on the number, even when a different amount changes the allocation.
#[test]
#[ignore = "requires the paired treasury fixture"]
fn proposal_amount_boundaries_and_width_authentication() {
    if !PACKED {
        return;
    }
    let mut t = Treasury::new();
    t.svm.sysvars_mut().rent.lamports_per_byte = 2575;
    let (base, _) = run_to_creation(&t, MEMBER_FIELDS);
    for id in [65535u64, 65536] {
        let bytes = id.to_le_bytes();
        let seeds: &[&[u8]] = &[b"proposal", t.treasury.0.as_ref(), &bytes];
        t.proposal = Pubkey::find_program_address(seeds, &PROGRAM);
        let (key, bump) = t.proposal;
        for amount in [0, 1, u32::MAX as u64, 1 << 32, u64::MAX] {
            let mut f = clone(&base);
            f.treasury.lamports = 10_000_000_000;
            f.treasury.data[HEADER + 35..HEADER + 43].copy_from_slice(&bytes);
            f.member_one.data[SPENT + 8..SPENT + 16].copy_from_slice(&u64::MAX.to_le_bytes());
            let mut data = vec![7];
            data.extend_from_slice(&amount.to_le_bytes());
            data.push(bump);
            let payer = wallet(1_000_000_000);
            let create = |treasury: Account| {
                t.run(
                    &data,
                    &[
                        (MEMBER_ONE, true, true, payer.clone()),
                        (t.treasury.0, false, true, treasury),
                        (t.member_one.0, false, false, f.member_one.clone()),
                        (RECIPIENT, false, false, wallet(1_000_000)),
                        (key, false, true, Account::default()),
                        t.system(),
                    ],
                )
            };
            let mut wrong = f.treasury.clone();
            // An identity byte: the first fingerprint byte, or the tag.
            let at = identity(wrong.data.len()).start;
            wrong.data[at] ^= 1;
            let refused = create(wrong.clone());
            assert_eq!(
                refused.raw_result,
                Err(InstructionError::InvalidAccountData)
            );
            assert_eq!(account(&refused, &key), Account::default());
            assert_eq!(account(&refused, &t.treasury.0), wrong);
            assert_eq!(account(&refused, &MEMBER_ONE), payer);
            let result = create(f.treasury.clone());
            if amount == 0 {
                assert_eq!(result.raw_result, Err(InstructionError::InvalidArgument));
                assert_eq!(account(&result, &key), Account::default());
                assert_eq!(account(&result, &MEMBER_ONE), payer);
                continue;
            }
            assert_eq!(result.raw_result, Ok(()));
            f.treasury = account(&result, &t.treasury.0);
            f.proposal = account(&result, &key);
            let wide = id > 65535 || amount > u32::MAX as u64;
            let size = PROPOSAL_LEN + 10 * usize::from(wide);
            assert_eq!(f.proposal.data.len(), size);
            assert_eq!(proposal_terms(&f.proposal), (id, amount));
            assert!(closes_with(&f.proposal.data, bump));
            assert_eq!(&f.proposal.data[size - 33..size - 1], t.treasury.0.as_ref());
            // A raw truncate followed by a zero-filled regrow preserves the
            // header, but must never turn a missing seed into a zero seed.
            for cut in TERMS..size {
                let mut wrong = clone(&f);
                wrong.proposal.data[cut..].fill(0);
                let refused = vote(&t, &wrong, MEMBER_TWO);
                assert_eq!(refused.raw_result, Err(wiped_error()), "cut {cut}");
                assert_eq!(account(&refused, &key), wrong.proposal);
            }
            let rent = t.svm.rent().minimum_balance(size);
            assert_eq!(f.proposal.lamports, rent);
            assert_eq!(
                account(&result, &MEMBER_ONE).lamports,
                payer.lamports - rent
            );
            for len in [
                PROPOSAL_LEN - 1,
                PROPOSAL_LEN,
                PROPOSAL_LEN + 1,
                PROPOSAL_LEN + 9,
                PROPOSAL_LEN + 10,
                PROPOSAL_LEN + 11,
            ] {
                if len == size {
                    continue;
                }
                let mut wrong = clone(&f);
                wrong.proposal.data.resize(len, 0);
                let refused = vote(&t, &wrong, MEMBER_TWO);
                let expected = if len == PROPOSAL_LEN || len == PROPOSAL_LEN + 10 {
                    InstructionError::InvalidAccountData
                } else {
                    InstructionError::AccountDataTooSmall
                };
                assert_eq!(refused.raw_result, Err(expected), "length {len}");
                assert_eq!(account(&refused, &key), wrong.proposal);
            }
            // Every stored identity bit: the fingerprint, or the final tag.
            let spot = identity(f.proposal.data.len());
            for bit in 0..spot.len() * 8 {
                let mut wrong = clone(&f);
                wrong.proposal.data[spot.start + bit / 8] ^= 1 << (bit % 8);
                let refused = vote(&t, &wrong, MEMBER_TWO);
                assert_eq!(
                    refused.raw_result,
                    Err(InstructionError::InvalidAccountData)
                );
                assert_eq!(account(&refused, &key), wrong.proposal);
            }
            let approval = vote(&t, &f, MEMBER_TWO);
            assert_eq!(approval.raw_result, Ok(()));
            f.proposal = account(&approval, &key);
            if amount == u64::MAX {
                f.member_one.data[SPENT..SPENT + 8].copy_from_slice(&1u64.to_le_bytes());
            }
            let paid = execute(&t, &f);
            if amount == u64::MAX {
                assert_eq!(paid.raw_result, Err(InstructionError::ArithmeticOverflow));
                assert_eq!(account(&paid, &key), f.proposal);
                assert_eq!(account(&paid, &t.treasury.0), f.treasury);
            } else {
                assert_eq!(paid.raw_result, Ok(()));
                assert_eq!(account(&paid, &RECIPIENT).lamports, 1_000_000 + amount);
                assert_eq!(
                    account(&paid, &t.treasury.0).lamports,
                    f.treasury.lamports - amount
                );
                assert_eq!(word(&account(&paid, &t.member_one.0), SPENT), amount);
            }
            println!(
                "pair-case {}",
                serde_json::json!({"id":id,"amount":amount,"bytes":size,
                "minimumLamports":rent,"address":key.to_string(),"bump":bump,
                "create":result.compute_units_consumed,"approve":approval.compute_units_consumed,
                "execute":paid.compute_units_consumed,"result":format!("{:?}",paid.raw_result)})
            );
        }
    }
}
