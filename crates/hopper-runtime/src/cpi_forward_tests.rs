//! A forwarded call carries the transaction's own accounts and privileges.
use crate::{
    cpi::{forward, forward_with_flags, FORWARD_SIGNER, FORWARD_WRITABLE},
    instruction::InstructionAccount,
    AccountView, Address, ProgramError,
};
use core::mem::MaybeUninit;
use hopper_native::{RuntimeAccount, NOT_BORROWED};
use std::vec::Vec;

/// Backing storage for a run of accounts laid out as a slice of views.
struct Accounts {
    _backing: Vec<Vec<u64>>,
    views: Vec<AccountView<'static>>,
}

fn accounts(spec: &[(u8, u64, bool, bool)]) -> Accounts {
    accounts_with_len(spec, 8)
}

fn accounts_with_len(spec: &[(u8, u64, bool, bool)], data_len: usize) -> Accounts {
    let mut backing = Vec::new();
    let mut views = Vec::new();
    // In these calls the first writable signer funds the System transfer.
    // Recipients and authority records keep their data.
    let payer = spec
        .iter()
        .position(|&(_, _, signer, writable)| signer && writable);
    for (i, &(key, lamports, signer, writable)) in spec.iter().enumerate() {
        let data_len = if Some(i) == payer { 0 } else { data_len };
        let mut words = std::vec![0u64; (RuntimeAccount::SIZE + data_len).div_ceil(8)];
        let raw = words.as_mut_ptr().cast::<RuntimeAccount>();
        // SAFETY: the word allocation fits the header and stays alive in
        // `backing` for as long as the views do.
        unsafe {
            raw.write(RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_signer: signer as u8,
                is_writable: writable as u8,
                executable: 0,
                resize_delta: 0,
                address: Address::new_from_array([key; 32]).into(),
                owner: Address::new_from_array([0; 32]).into(),
                lamports,
                data_len: data_len as u64,
            });
        }
        // SAFETY: an initialized, aligned header followed by its data bytes.
        let native = unsafe { hopper_native::AccountView::new_unchecked(raw) };
        views.push(AccountView::from_backend(native));
        backing.push(words);
    }
    Accounts {
        _backing: backing,
        views,
    }
}

fn transfer(lamports: u64) -> [u8; 12] {
    let mut data = [0; 12];
    data[0] = 2;
    data[4..].copy_from_slice(&lamports.to_le_bytes());
    data
}

/// The metas a forwarded call would carry, or the error it would stop on.
fn metas_of(
    views: &[AccountView<'static>],
    flags: Option<&[u8]>,
    pda_signs: bool,
) -> Result<Vec<(u8, bool, bool)>, ProgramError> {
    let mut out = Vec::new();
    for (index, view) in views.iter().enumerate() {
        let mut slot = MaybeUninit::<InstructionAccount<'_>>::uninit();
        super::forward_meta(view, flags.map(|flags| flags[index]), pda_signs, &mut slot)?;
        // SAFETY: `forward_meta` returned `Ok`, so it wrote the slot.
        let meta = unsafe { slot.assume_init() };
        out.push((meta.address.as_array()[0], meta.is_signer, meta.is_writable));
    }
    Ok(out)
}

const SYSTEM: Address = Address::new_from_array([0; 32]);

#[test]
fn a_forwarded_transfer_moves_lamports_between_the_listed_accounts() {
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    forward::<2>(&SYSTEM, &set.views, &transfer(10)).unwrap();
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), (90, 30));
}

#[test]
fn metas_mirror_the_privileges_each_account_holds() {
    let set = accounts(&[
        (1, 0, true, true),
        (2, 0, false, true),
        (3, 0, true, false),
        (4, 0, false, false),
    ]);
    let seen = metas_of(&set.views, None, false).unwrap();
    assert_eq!(
        seen,
        [
            (1, true, true),
            (2, false, true),
            (3, true, false),
            (4, false, false)
        ]
    );
}

#[test]
fn more_accounts_than_the_bound_are_refused() {
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    assert_eq!(
        forward::<1>(&SYSTEM, &set.views, &transfer(10)),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        forward_with_flags::<1>(&SYSTEM, &set.views, &[3, 1], &transfer(10), &[]),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        (set.views[0].lamports(), set.views[1].lamports()),
        (100, 20)
    );
}

#[test]
fn a_borrowed_account_is_not_handed_to_the_called_program() {
    let set = accounts(&[
        (1, 100, true, true),
        (2, 20, false, true),
        (3, 0, false, false),
    ]);
    {
        // A shared borrow blocks a writable hand-off.
        let _held = set.views[1].try_borrow().unwrap();
        assert_eq!(
            forward::<3>(&SYSTEM, &set.views, &transfer(10)),
            Err(ProgramError::AccountBorrowFailed)
        );
    }
    {
        // A shared borrow of a read-only account does not.
        let _held = set.views[2].try_borrow().unwrap();
        forward::<3>(&SYSTEM, &set.views, &transfer(10)).unwrap();
    }
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), (90, 30));
    {
        // A writable account passed read-only needs only to be free of an
        // exclusive borrow.
        let _held = set.views[1].try_borrow().unwrap();
        assert!(metas_of(&set.views, Some(&[3, 0, 0]), false).is_ok());
        assert_eq!(
            metas_of(&set.views, Some(&[3, 1, 0]), false).err(),
            Some(ProgramError::AccountBorrowFailed)
        );
    }
}

#[test]
fn chosen_flags_cannot_exceed_what_the_account_holds() {
    let set = accounts(&[(1, 100, true, true), (2, 20, false, false)]);
    let data = transfer(10);
    assert_eq!(
        forward_with_flags::<2>(&SYSTEM, &set.views, &[3, FORWARD_WRITABLE], &data, &[]),
        Err(ProgramError::Immutable)
    );
    assert_eq!(
        forward_with_flags::<2>(&SYSTEM, &set.views, &[3, FORWARD_SIGNER], &data, &[]),
        Err(ProgramError::MissingRequiredSignature)
    );
    assert_eq!(
        forward_with_flags::<2>(&SYSTEM, &set.views, &[3, 4], &data, &[]),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        forward_with_flags::<2>(&SYSTEM, &set.views, &[3], &data, &[]),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        (set.views[0].lamports(), set.views[1].lamports()),
        (100, 20)
    );
}

#[test]
fn chosen_flags_reach_the_metas_as_given() {
    let set = accounts(&[(1, 0, true, true), (2, 0, true, true), (3, 0, false, false)]);
    let flags = [FORWARD_WRITABLE | FORWARD_SIGNER, FORWARD_WRITABLE, 0];
    let seen = metas_of(&set.views, Some(&flags), false).unwrap();
    assert_eq!(seen, [(1, true, true), (2, false, true), (3, false, false)]);

    // With seeds supplied the runtime decides who signs.
    let seen = metas_of(&set.views, Some(&[0, 0, FORWARD_SIGNER]), true).unwrap();
    assert_eq!(seen[2], (3, true, false));
}

#[test]
fn a_call_wider_than_one_frame_takes_the_two_frame_path() {
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    forward::<64>(&SYSTEM, &set.views, &transfer(10)).unwrap();
    forward_with_flags::<64>(&SYSTEM, &set.views, &[3, 1], &transfer(5), &[]).unwrap();
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), (85, 35));
}

#[test]
fn constant_cpi_roles_reuse_topology_with_different_payloads() {
    use crate::dyn_cpi::{CpiPlan, CpiRole};

    // The source account is at slot 1, the destination at slot 0.
    // A repeated read-only role shares the source's account info.
    const PLAN: CpiPlan<3> = CpiPlan::new([
        CpiRole::new(1, true, true),
        CpiRole::new(0, true, false),
        CpiRole::new(1, false, false),
    ]);
    let set = accounts(&[(2, 20, false, true), (1, 100, true, true)]);
    PLAN.with_bound(&SYSTEM, &set.views, |call| {
        assert_eq!(call.account_count(), 3);
        assert_eq!(call.info_count(), 2);
        call.invoke(&transfer(10))?;
        assert_eq!((set.views[1].lamports(), set.views[0].lamports()), (90, 30));

        let held = set.views[0].try_borrow()?;
        assert_eq!(
            call.invoke(&transfer(5)),
            Err(ProgramError::AccountBorrowFailed)
        );
        assert_eq!((set.views[1].lamports(), set.views[0].lamports()), (90, 30));
        drop(held);
        call.invoke(&transfer(5))?;
        Ok(())
    })
    .unwrap();
    assert_eq!((set.views[1].lamports(), set.views[0].lamports()), (85, 35));
}

#[test]
fn constant_plan_does_not_confuse_distinct_slots_with_distinct_keys() {
    use crate::dyn_cpi::{CpiPlan, CpiRole};

    const PLAN: CpiPlan<2> =
        CpiPlan::new([CpiRole::new(0, true, true), CpiRole::new(1, true, false)]);
    let set = accounts(&[(1, 100, true, true), (1, 100, true, true)]);
    assert_eq!(
        PLAN.with_bound(&SYSTEM, &set.views, |_| panic!(
            "aliased plan reached closure"
        )),
        Err::<(), _>(ProgramError::AccountBorrowFailed)
    );
    assert_eq!(
        PLAN.with_bound(&SYSTEM, &set.views[..1], |_| panic!(
            "missing slot reached closure"
        )),
        Err::<(), _>(ProgramError::NotEnoughAccountKeys)
    );
}

#[test]
fn borrowed_payload_does_not_replace_the_builder_buffer() {
    use crate::dyn_cpi::DynCpi;

    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    let mut call = DynCpi::<2, 12>::new(&SYSTEM);
    call.push_account(&set.views[0], true, true).unwrap();
    call.push_account(&set.views[1], true, false).unwrap();
    call.push_data(&transfer(2)).unwrap();

    call.invoke_with_data(&transfer(10)).unwrap();
    call.with_prepared(|prepared| prepared.invoke(&transfer(5)))
        .unwrap();
    assert_eq!(call.data(), &transfer(2));
    call.invoke().unwrap();
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), (83, 37));
}

#[test]
fn prepared_plan_rechecks_a_gate_installed_after_binding() {
    use crate::dyn_cpi::{CpiPlan, CpiRole};
    use crate::write_policy::{try_install_ambient_gate_with_args, WritePolicy, WriteRange};

    const DATA: &[WriteRange] = &[WriteRange::whole_account(0)];
    static POLICY: WritePolicy = WritePolicy::with_lamports(
        if crate::write_policy::RAW_SURFACES_GUARDED {
            DATA
        } else {
            &[]
        },
        &[0],
    );
    const PLAN: CpiPlan<2> =
        CpiPlan::new([CpiRole::new(0, true, true), CpiRole::new(1, true, false)]);
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    PLAN.with_bound(&SYSTEM, &set.views, |call| {
        {
            let _gate = try_install_ambient_gate_with_args(&set.views, &POLICY, &[])?;
            assert!(call.invoke(&transfer(10)).is_err());
            assert_eq!(
                (set.views[0].lamports(), set.views[1].lamports()),
                (100, 20)
            );
        }
        call.invoke(&transfer(10))
    })
    .unwrap();
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), (90, 30));
}

#[test]
#[cfg(not(feature = "unguarded-raw-surfaces"))]
fn reusable_and_forwarded_calls_keep_full_delegation_under_transfer_effect_policy() {
    use crate::dyn_cpi::{CpiPlan, CpiRole, DynCpi};
    use crate::write_policy::{
        try_install_ambient_gate_with_args, write_policy_violation, WritePolicy, WriteRange,
    };

    static FULL: WritePolicy = WritePolicy::with_lamports(
        &[WriteRange::whole_account(0), WriteRange::whole_account(1)],
        &[0, 1],
    );
    static LAMPORTS: WritePolicy = WritePolicy::with_lamports(&[], &[0, 1]);
    const PLAN: CpiPlan<2> =
        CpiPlan::new([CpiRole::new(0, true, true), CpiRole::new(1, true, false)]);
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    let from = &set.views[0];
    let to = &set.views[1];
    let data = transfer(7);
    let mut dynamic = DynCpi::<2, 0>::new(&SYSTEM);
    dynamic.push_account(from, true, true).unwrap();
    dynamic.push_account(to, true, false).unwrap();

    PLAN.with_bound(&SYSTEM, &set.views, |call| {
        let _outer = try_install_ambient_gate_with_args(&set.views, &FULL, &[])?;
        call.invoke(&data)?;
        assert_eq!((from.lamports(), to.lamports()), (93, 27));

        {
            let _inner = try_install_ambient_gate_with_args(&set.views, &LAMPORTS, &[])?;
            let denied = Err(write_policy_violation(0));
            assert_eq!(call.invoke(&data), denied);
            assert_eq!(dynamic.invoke_with_data(&data), denied);
            assert_eq!(dynamic.with_prepared(|call| call.invoke(&data)), denied);
            assert_eq!(forward::<2>(&SYSTEM, &set.views, &data), denied);
            assert_eq!(
                forward_with_flags::<2>(&SYSTEM, &set.views, &[3, 1], &data, &[]),
                denied
            );
            assert_eq!((from.lamports(), to.lamports()), (93, 27));
            crate::system::Transfer {
                from,
                to,
                lamports: 7,
            }
            .invoke()?;
            assert_eq!((from.lamports(), to.lamports()), (86, 34));
        }

        call.invoke(&data)?;
        dynamic.invoke_with_data(&data)?;
        Ok(())
    })
    .unwrap();
    assert_eq!((from.lamports(), to.lamports()), (72, 48));
    assert!(from.try_borrow().unwrap().is_empty());
    assert_eq!(&*to.try_borrow().unwrap(), &[0; 8]);
}

#[test]
fn explicit_writable_aliases_preserve_order_and_live_checks() {
    use crate::dyn_cpi::{CpiPlan, CpiRole, DynCpi};
    const PLAN: CpiPlan<3> = CpiPlan::new([
        CpiRole::new(0, true, true),
        CpiRole::new(1, true, false),
        CpiRole::new(0, true, false),
    ]);
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    let from = &set.views[0];
    let to = &set.views[1];
    let data = transfer(7);
    let mut dynamic = DynCpi::<3, 0>::new(&SYSTEM);
    dynamic.push_account(from, true, true).unwrap();
    dynamic.push_account(to, true, false).unwrap();
    dynamic.push_account(from, true, false).unwrap();

    assert_eq!(
        dynamic.invoke_with_data(&data),
        Err(ProgramError::AccountBorrowFailed)
    );
    assert_eq!(
        dynamic.with_prepared(|_| Ok(())),
        Err(ProgramError::AccountBorrowFailed)
    );
    assert_eq!(
        PLAN.with_bound(&SYSTEM, &set.views, |_| Ok(())),
        Err(ProgramError::AccountBorrowFailed)
    );

    dynamic
        .invoke_signed_with_data_allow_aliases(&data, &[])
        .unwrap();
    PLAN.with_bound_allow_aliases(&SYSTEM, &set.views, |call| {
        assert_eq!(call.account_count(), 3);
        assert_eq!(call.info_count(), 2);
        {
            let _held = from.try_borrow()?;
            assert_eq!(call.invoke(&data), Err(ProgramError::AccountBorrowFailed));
            assert_eq!(
                dynamic.invoke_signed_with_data_allow_aliases(&data, &[]),
                Err(ProgramError::AccountBorrowFailed)
            );
        }
        call.invoke(&data)
    })
    .unwrap();
    assert_eq!((from.lamports(), to.lamports()), (86, 34));
}

#[test]
#[cfg(not(feature = "unguarded-raw-surfaces"))]
fn explicit_aliases_do_not_grant_delegation() {
    use crate::dyn_cpi::DynCpi;
    use crate::write_policy::{
        try_install_ambient_gate_with_args, write_policy_violation, WritePolicy,
    };
    static LAMPORTS: WritePolicy = WritePolicy::with_lamports(&[], &[0, 1]);
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    let mut dynamic = DynCpi::<3, 0>::new(&SYSTEM);
    dynamic.push_account(&set.views[0], true, true).unwrap();
    dynamic.push_account(&set.views[1], true, false).unwrap();
    dynamic.push_account(&set.views[0], true, false).unwrap();
    let data = transfer(7);
    let _gate = try_install_ambient_gate_with_args(&set.views, &LAMPORTS, &[]).unwrap();
    assert_eq!(
        dynamic.invoke_signed_with_data_allow_aliases(&data, &[]),
        Err(write_policy_violation(0))
    );
    assert_eq!(
        dynamic.with_prepared_allow_aliases(|call| call.invoke(&data)),
        Err(write_policy_violation(0))
    );
    assert_eq!(
        (set.views[0].lamports(), set.views[1].lamports()),
        (100, 20)
    );
}

/// What a lamport policy promises is that no balance outside `lamports(..)`
/// changes and no byte outside a declared range changes. The fixed System
/// transfer can only change two balances, so it is tested against the
/// lamport list alone. Every other System instruction can do more to the
/// account it is handed, so it is still a hand-off and still needs the
/// whole-account grant. This pins that boundary to the one instruction.
#[test]
#[cfg(not(feature = "unguarded-raw-surfaces"))]
fn only_the_fixed_system_transfer_is_tested_against_the_lamport_list_alone() {
    use crate::system::{
        Allocate, Assign, CreateAccount, CreateAccountAllowPrefund, Transfer, TransferWithSeed,
    };
    use crate::write_policy::{
        try_install_ambient_gate_with_args, write_policy_violation, WritePolicy, WriteRange,
    };

    // Three balances may change. No byte of any account may.
    static LAMPORTS: WritePolicy = WritePolicy::with_lamports(&[], &[0, 1, 2]);
    // The first balance may not change at all.
    static NOT_THE_SOURCE: WritePolicy = WritePolicy::with_lamports(&[], &[1, 2]);
    // The same balances, and every byte of the first two accounts.
    static HANDED_OFF: WritePolicy = WritePolicy::with_lamports(
        &[WriteRange::whole_account(0), WriteRange::whole_account(1)],
        &[0, 1, 2],
    );

    let set = accounts(&[
        (1, 100, true, true),
        (2, 20, true, true),
        (3, 0, true, false),
    ]);
    let (from, to, base) = (&set.views[0], &set.views[1], &set.views[2]);
    let owner = Address::new_from_array([7; 32]);
    let source = Err(write_policy_violation(0));
    let target = Err(write_policy_violation(1));

    {
        let _gate = try_install_ambient_gate_with_args(&set.views, &LAMPORTS, &[]).unwrap();

        // Two balances change, and both are on the list.
        Transfer {
            from,
            to,
            lamports: 7,
        }
        .invoke()
        .unwrap();
        assert_eq!((from.lamports(), to.lamports()), (93, 27));

        // Each of these can allocate, assign or create the account it is
        // handed, which is more than the list grants.
        assert_eq!(
            CreateAccount {
                from,
                to,
                lamports: 1,
                space: 8,
                owner: &owner,
            }
            .invoke(),
            source
        );
        assert_eq!(
            CreateAccountAllowPrefund {
                to,
                funding: Some((from, 1)),
                space: 8,
                owner: &owner,
            }
            .invoke(),
            target
        );
        assert_eq!(
            CreateAccountAllowPrefund {
                to,
                funding: None,
                space: 8,
                owner: &owner,
            }
            .invoke(),
            target
        );
        assert_eq!(
            Allocate {
                account: to,
                space: 16
            }
            .invoke(),
            target
        );
        assert_eq!(
            Assign {
                account: to,
                owner: &owner
            }
            .invoke(),
            target
        );
        // This one only moves lamports too, but it is built like every
        // other instruction and keeps the hand-off rule.
        assert_eq!(
            TransferWithSeed {
                from,
                base,
                to,
                lamports: 1,
                from_seed: b"seed",
                from_owner: &owner,
            }
            .invoke(),
            source
        );

        // Nothing but the one transfer happened.
        assert_eq!((from.lamports(), to.lamports()), (93, 27));
        assert_eq!((from.data_len(), to.data_len()), (0, 8));
        assert!(from.try_borrow().unwrap().is_empty());
        assert_eq!(&*to.try_borrow().unwrap(), &[0; 8]);
    }

    // A balance that is not on the list does not move, by the fixed
    // transfer or by anything else.
    {
        let _gate = try_install_ambient_gate_with_args(&set.views, &NOT_THE_SOURCE, &[]).unwrap();
        assert_eq!(
            Transfer {
                from,
                to,
                lamports: 7,
            }
            .invoke(),
            source
        );
        assert_eq!((from.lamports(), to.lamports()), (93, 27));
    }

    // With the whole-account grant the hand-offs are no longer a policy
    // matter. Whatever the System program then makes of them is its own.
    let _gate = try_install_ambient_gate_with_args(&set.views, &HANDED_OFF, &[]).unwrap();
    let allocated = Allocate {
        account: to,
        space: 16,
    }
    .invoke();
    assert_ne!(allocated, target);
    assert_ne!(allocated, source);
    Transfer {
        from,
        to,
        lamports: 3,
    }
    .invoke()
    .unwrap();
    assert_eq!((from.lamports(), to.lamports()), (90, 30));
}

#[test]
fn caller_scratch_supports_wide_calls_and_checks_capacity() {
    use crate::cpi::{invoke_signed_deduped_in, MAX_CPI_ACCOUNTS};
    use crate::instruction::{CpiAccount, InstructionView};

    let spec: Vec<_> = (1..=255u8).map(|key| (key, 0, false, false)).collect();
    let set = accounts(&spec);
    let infos: Vec<_> = set.views.iter().collect();
    let mut metas: Vec<_> = infos
        .iter()
        .map(|view| InstructionAccount::readonly(view.address()))
        .collect();
    let program = Address::new_from_array([9; 32]);
    let mut scratch = std::vec![MaybeUninit::<CpiAccount<'_>>::uninit(); MAX_CPI_ACCOUNTS];
    let instruction = InstructionView {
        program_id: &program,
        accounts: &metas,
        data: &[],
    };
    assert_eq!(
        invoke_signed_deduped_in(&instruction, &infos, &[], &mut scratch[..254]),
        Err(ProgramError::InvalidArgument)
    );
    invoke_signed_deduped_in(&instruction, &infos, &[], &mut scratch).unwrap();

    metas[254] = InstructionAccount::writable(infos[254].address());
    let instruction = InstructionView {
        program_id: &program,
        accounts: &metas,
        data: &[],
    };
    assert_eq!(
        invoke_signed_deduped_in(&instruction, &infos, &[], &mut scratch),
        Err(ProgramError::Immutable)
    );
}

#[test]
fn prepared_caller_scratch_rechecks_live_borrows_and_reuses_storage() {
    use crate::dyn_cpi::{CpiPlan, CpiRole};
    use crate::instruction::CpiAccount;

    const PLAN: CpiPlan<2> =
        CpiPlan::new([CpiRole::new(0, true, true), CpiRole::new(1, true, false)]);
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    let mut scratch = [MaybeUninit::<CpiAccount<'_>>::uninit(); 2];
    PLAN.with_bound(&SYSTEM, &set.views, |call| {
        assert_eq!(
            call.invoke_signed_in(&transfer(7), &[], &mut scratch[..1]),
            Err(ProgramError::InvalidArgument)
        );
        call.invoke_signed_in(&transfer(7), &[], &mut scratch)?;
        {
            let _held = set.views[1].try_borrow()?;
            assert_eq!(
                call.invoke_signed_in(&transfer(7), &[], &mut scratch),
                Err(ProgramError::AccountBorrowFailed)
            );
        }
        call.invoke_signed_in(&transfer(7), &[], &mut scratch)
    })
    .unwrap();
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), (86, 34));
}

#[test]
fn forwarded_caller_storage_matches_stack_path_and_retains_only_live_prefix() {
    use crate::cpi::{forward_in, forward_with_flags_in, MAX_CPI_ACCOUNTS};
    use crate::instruction::CpiAccount;

    let set = accounts(&[
        (1, 100, true, true),
        (2, 20, false, true),
        (3, 0, false, false),
    ]);
    let stack = accounts(&[
        (1, 100, true, true),
        (2, 20, false, true),
        (3, 0, false, false),
    ]);
    let sentinel = Address::new_from_array([42; 32]);
    let mut metas = [MaybeUninit::new(InstructionAccount::readonly(&sentinel)); 4];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 4];
    for (count, amount) in [(3, 7), (2, 3), (3, 1)] {
        let bytes = transfer(amount);
        forward::<3>(&SYSTEM, &stack.views[..count], &bytes).unwrap();
        forward_in(
            &SYSTEM,
            &set.views[..count],
            &bytes,
            &mut metas,
            &mut records,
        )
        .unwrap();
        assert_eq!(
            (set.views[0].lamports(), set.views[1].lamports()),
            (stack.views[0].lamports(), stack.views[1].lamports())
        );
        // SAFETY: this sentinel slot was initialized before the call and
        // is outside the active prefix of every call.
        assert_eq!(unsafe { metas[3].assume_init_ref() }.address, &sentinel);
    }
    let before = (set.views[0].lamports(), set.views[1].lamports());
    for (meta_len, record_len) in [(1, 3), (3, 1), (0, 0)] {
        assert_eq!(
            forward_in(
                &SYSTEM,
                &set.views[..2],
                &transfer(1),
                &mut metas[..meta_len],
                &mut records[..record_len]
            ),
            Err(ProgramError::InvalidArgument)
        );
    }
    for (flags, error) in [
        (&[3, 1, 1][..], ProgramError::Immutable),
        (&[3, 1, 2][..], ProgramError::MissingRequiredSignature),
        (&[3, 1, 4][..], ProgramError::InvalidArgument),
        (&[3, 1][..], ProgramError::InvalidArgument),
    ] {
        assert_eq!(
            forward_with_flags_in(
                &SYSTEM,
                &set.views,
                flags,
                &transfer(1),
                &[],
                &mut metas,
                &mut records
            ),
            Err(error)
        );
    }
    {
        let _held = set.views[1].try_borrow().unwrap();
        assert_eq!(
            forward_in(
                &SYSTEM,
                &set.views[..2],
                &transfer(1),
                &mut metas,
                &mut records
            ),
            Err(ProgramError::AccountBorrowFailed)
        );
    }
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), before);

    // Host syscall emulation for an arbitrary program is a no-op. This
    // checks the record-building and capacity path, not SVM execution.
    let spec: Vec<_> = (1..=255u8)
        .map(|key| (key, 0, false, key % 2 == 0))
        .collect();
    let wide = accounts(&spec);
    let mut metas = std::vec![MaybeUninit::<InstructionAccount<'_>>::uninit(); MAX_CPI_ACCOUNTS];
    let mut records = std::vec![MaybeUninit::<CpiAccount<'_>>::uninit(); MAX_CPI_ACCOUNTS];
    forward_in(&sentinel, &wide.views, b"", &mut metas, &mut records).unwrap();
    for (slot, account) in metas.iter().zip(&wide.views) {
        // SAFETY: successful forwarding initialized the full active prefix.
        let meta = unsafe { slot.assume_init_ref() };
        assert_eq!(meta.address, account.address());
        assert_eq!(meta.is_writable, account.is_writable());
        assert_eq!(meta.is_signer, account.is_signer());
    }
    forward_in(
        &sentinel,
        &wide.views[..0],
        b"",
        &mut metas[..0],
        &mut records[..0],
    )
    .unwrap();
}

#[test]
#[cfg(not(feature = "unguarded-raw-surfaces"))]
fn forwarded_caller_storage_retains_live_delegation_gate() {
    use crate::cpi::forward_in;
    use crate::instruction::CpiAccount;
    use crate::write_policy::{
        try_install_ambient_gate_with_args, write_policy_violation, WritePolicy,
    };

    static POLICY: WritePolicy = WritePolicy::with_lamports(&[], &[0, 1]);
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    let mut metas = [MaybeUninit::<InstructionAccount<'_>>::uninit(); 2];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 2];
    let _gate = try_install_ambient_gate_with_args(&set.views, &POLICY, &[]).unwrap();
    assert_eq!(
        forward_in(&SYSTEM, &set.views, &transfer(7), &mut metas, &mut records),
        Err(write_policy_violation(0))
    );
    assert_eq!(
        (set.views[0].lamports(), set.views[1].lamports()),
        (100, 20)
    );
}

#[test]
fn indexed_forwarding_preserves_order_privilege_downgrades_and_aliases() {
    use crate::cpi::forward_indexed_in;
    use crate::instruction::CpiAccount;

    let set = accounts(&[
        (1, 20, false, true),
        (2, 0, false, false),
        (3, 100, true, true),
    ]);
    let target = Address::new_from_array([42; 32]);
    let mut metas = [MaybeUninit::new(InstructionAccount::readonly(&target)); 5];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 5];
    let roles = [2, 3, 0, 1, 2, 0, 1, 0];
    forward_indexed_in(
        &target,
        &set.views,
        &roles,
        b"",
        &[],
        &mut metas,
        &mut records,
    )
    .unwrap();
    let expected = [
        (3, true, true),
        (1, false, true),
        (3, false, false),
        (2, false, false),
    ];
    for (slot, (key, signer, writable)) in metas.iter().zip(expected) {
        // SAFETY: the successful invocation initialized the four role slots.
        let meta = unsafe { slot.assume_init_ref() };
        assert_eq!(meta.address.as_array()[0], key);
        assert_eq!(meta.is_signer, signer);
        assert_eq!(meta.is_writable, writable);
    }
    // SAFETY: the final slot was initialized before the call, outside its prefix.
    assert_eq!(unsafe { metas[4].assume_init_ref() }.address, &target);

    // The System emulator must debit the indexed source, not table slot zero.
    let transfer_roles = [2, FORWARD_SIGNER | FORWARD_WRITABLE, 0, FORWARD_WRITABLE];
    forward_indexed_in(
        &SYSTEM,
        &set.views,
        &transfer_roles,
        &transfer(7),
        &[],
        &mut metas,
        &mut records,
    )
    .unwrap();
    assert_eq!(
        (
            set.views[0].lamports(),
            set.views[1].lamports(),
            set.views[2].lamports()
        ),
        (27, 0, 93)
    );
}

#[test]
fn indexed_forwarding_refuses_bad_roles_and_rechecks_live_borrows() {
    use crate::cpi::forward_indexed_in;
    use crate::instruction::CpiAccount;

    let set = accounts(&[
        (1, 20, false, true),
        (2, 0, false, false),
        (3, 100, true, true),
    ]);
    let mut metas = [MaybeUninit::<InstructionAccount<'_>>::uninit(); 3];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 3];
    let good = [2, 3, 0, 1];
    for (roles, error) in [
        (&[2, 3, 0][..], ProgramError::InvalidArgument),
        (&[2, 3, 3, 1][..], ProgramError::NotEnoughAccountKeys),
        (&[2, 3, 1, 1][..], ProgramError::Immutable),
        (&[2, 3, 0, 3][..], ProgramError::MissingRequiredSignature),
        (&[2, 3, 0, 4][..], ProgramError::InvalidArgument),
    ] {
        assert_eq!(
            forward_indexed_in(
                &SYSTEM,
                &set.views,
                roles,
                &transfer(1),
                &[],
                &mut metas,
                &mut records
            ),
            Err(error)
        );
    }
    for (meta_len, record_len) in [(0, 3), (1, 3), (3, 1)] {
        assert_eq!(
            forward_indexed_in(
                &SYSTEM,
                &set.views,
                &good,
                &transfer(1),
                &[],
                &mut metas[..meta_len],
                &mut records[..record_len]
            ),
            Err(ProgramError::InvalidArgument)
        );
    }
    {
        let _held = set.views[0].try_borrow().unwrap();
        assert_eq!(
            forward_indexed_in(
                &SYSTEM,
                &set.views,
                &good,
                &transfer(1),
                &[],
                &mut metas,
                &mut records
            ),
            Err(ProgramError::AccountBorrowFailed)
        );
    }
    assert_eq!(
        (set.views[0].lamports(), set.views[2].lamports()),
        (20, 100)
    );
    // A failed call may have written scratch, but a valid retry must rebuild it.
    forward_indexed_in(
        &SYSTEM,
        &set.views,
        &good,
        &transfer(3),
        &[],
        &mut metas,
        &mut records,
    )
    .unwrap();
    assert_eq!((set.views[0].lamports(), set.views[2].lamports()), (23, 97));
}

#[test]
fn indexed_forwarding_checks_role_ceiling_independent_of_table_size() {
    use crate::cpi::{forward_indexed_in, MAX_CPI_ACCOUNTS};
    use crate::instruction::CpiAccount;

    let set = accounts(&[(1, 0, false, false)]);
    let target = Address::new_from_array([42; 32]);
    let roles = std::vec![0u8; (MAX_CPI_ACCOUNTS + 1) * 2];
    let mut metas =
        std::vec![MaybeUninit::<InstructionAccount<'_>>::uninit(); MAX_CPI_ACCOUNTS + 1];
    let mut records = std::vec![MaybeUninit::<CpiAccount<'_>>::uninit(); MAX_CPI_ACCOUNTS + 1];
    assert_eq!(
        forward_indexed_in(
            &target,
            &set.views,
            &roles,
            b"",
            &[],
            &mut metas,
            &mut records
        ),
        Err(ProgramError::InvalidArgument)
    );
    // This host case checks role construction, not execution of 255 roles
    // on a cluster. The repeated index is intentional.
    forward_indexed_in(
        &target,
        &set.views,
        &roles[..MAX_CPI_ACCOUNTS * 2],
        b"",
        &[],
        &mut metas,
        &mut records,
    )
    .unwrap();
    forward_indexed_in(
        &target,
        &set.views,
        &[],
        b"",
        &[],
        &mut metas[..0],
        &mut records[..0],
    )
    .unwrap();
}

#[test]
#[cfg(not(feature = "unguarded-raw-surfaces"))]
fn indexed_forwarding_enforces_delegation_for_the_selected_roles() {
    use crate::cpi::forward_indexed_in;
    use crate::instruction::CpiAccount;
    use crate::write_policy::{
        try_install_ambient_gate_with_args, write_policy_violation, WritePolicy,
    };

    static POLICY: WritePolicy = WritePolicy::with_lamports(&[], &[0, 1]);
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    let mut metas = [MaybeUninit::<InstructionAccount<'_>>::uninit(); 2];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 2];
    let _gate = try_install_ambient_gate_with_args(&set.views, &POLICY, &[]).unwrap();
    assert_eq!(
        forward_indexed_in(
            &SYSTEM,
            &set.views,
            &[0, 3, 1, 1],
            &transfer(7),
            &[],
            &mut metas,
            &mut records
        ),
        Err(write_policy_violation(0))
    );
    assert_eq!(
        (set.views[0].lamports(), set.views[1].lamports()),
        (100, 20)
    );
}

#[test]
fn compact_indexed_forwarding_keeps_roles_with_less_record_storage() {
    use crate::cpi::{forward_indexed_compact_in, forward_indexed_in};
    use crate::instruction::CpiAccount;

    let set = accounts(&[
        (1, 20, false, true),
        (2, 0, false, false),
        (3, 100, true, true),
    ]);
    let target = Address::new_from_array([42; 32]);
    let roles = [2, 3, 0, 1, 2, 1, 1, 0, 0, 0];
    let mut metas = [MaybeUninit::<InstructionAccount<'_>>::uninit(); 5];
    let mut full = [MaybeUninit::<InstructionAccount<'_>>::uninit(); 5];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 3];
    let mut full_records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 5];
    forward_indexed_in(
        &target,
        &set.views,
        &roles,
        b"",
        &[],
        &mut full,
        &mut full_records,
    )
    .unwrap();
    assert_eq!(
        forward_indexed_in(
            &target,
            &set.views,
            &roles,
            b"",
            &[],
            &mut metas,
            &mut records
        ),
        Err(ProgramError::InvalidArgument)
    );
    forward_indexed_compact_in(
        &target,
        &set.views,
        &roles,
        b"",
        &[],
        &mut metas,
        &mut records,
    )
    .unwrap();
    for (compact, original) in metas.iter().zip(&full) {
        // SAFETY: both successful calls initialized every role slot.
        let (compact, original) =
            unsafe { (compact.assume_init_ref(), original.assume_init_ref()) };
        assert_eq!(compact.address, original.address);
        assert_eq!(compact.is_writable, original.is_writable);
        assert_eq!(compact.is_signer, original.is_signer);
    }
    assert_eq!(
        forward_indexed_compact_in(
            &target,
            &set.views,
            &roles,
            b"",
            &[],
            &mut metas,
            &mut records[..2]
        ),
        Err(ProgramError::InvalidArgument)
    );

    // A repeated role must still be checked. The readonly occurrence
    // does not establish permission for a later writable occurrence.
    let held = set.views[0].try_borrow().unwrap();
    assert_eq!(
        forward_indexed_compact_in(
            &target,
            &set.views,
            &[0, 0, 0, 1],
            b"",
            &[],
            &mut metas,
            &mut records[..1]
        ),
        Err(ProgramError::AccountBorrowFailed)
    );
    drop(held);
    assert_eq!(
        forward_indexed_compact_in(
            &target,
            &set.views,
            &[1, 0, 1, 1],
            b"",
            &[],
            &mut metas,
            &mut records[..1]
        ),
        Err(ProgramError::Immutable)
    );
    assert_eq!(
        forward_indexed_compact_in(
            &target,
            &set.views,
            &[0, 0, 0, 2],
            b"",
            &[],
            &mut metas,
            &mut records[..1]
        ),
        Err(ProgramError::MissingRequiredSignature)
    );

    // The first two roles, not the first two table slots, drive the
    // host System emulator. A shorter subsequent call rebuilds scratch.
    forward_indexed_compact_in(
        &SYSTEM,
        &set.views,
        &[2, 3, 0, 1],
        &transfer(7),
        &[],
        &mut metas,
        &mut records[..2],
    )
    .unwrap();
    assert_eq!((set.views[2].lamports(), set.views[0].lamports()), (93, 27));
    forward_indexed_compact_in(
        &target,
        &set.views,
        &[],
        b"",
        &[],
        &mut metas[..0],
        &mut records[..0],
    )
    .unwrap();
}

#[test]
fn compact_indexed_forwarding_covers_all_bitmap_words_and_role_ceiling() {
    use crate::cpi::{forward_indexed_compact_in, MAX_CPI_ACCOUNTS};
    use crate::instruction::CpiAccount;
    let spec: Vec<_> = (0..=255u8).map(|key| (key, 0, false, false)).collect();
    let set = accounts(&spec);
    let target = Address::new_from_array([42; 32]);
    let boundaries = [0, 63, 64, 127, 128, 191, 192, 255];
    let roles: Vec<_> = (0..MAX_CPI_ACCOUNTS)
        .flat_map(|i| [boundaries[i % boundaries.len()], 0])
        .collect();
    let mut metas = std::vec![MaybeUninit::<InstructionAccount<'_>>::uninit(); MAX_CPI_ACCOUNTS];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 8];
    forward_indexed_compact_in(
        &target,
        &set.views,
        &roles,
        b"",
        &[],
        &mut metas,
        &mut records,
    )
    .unwrap();
    assert_eq!(
        forward_indexed_compact_in(
            &target,
            &set.views,
            &roles,
            b"",
            &[],
            &mut metas,
            &mut records[..7]
        ),
        Err(ProgramError::InvalidArgument)
    );
    for (slot, role) in metas.iter().zip(roles.as_chunks::<2>().0) {
        // SAFETY: the successful call initialized the complete meta prefix;
        // the failed retry only overwrote initialized slots.
        assert_eq!(
            unsafe { slot.assume_init_ref() }.address,
            set.views[usize::from(role[0])].address()
        );
    }
}

#[test]
#[cfg(not(feature = "unguarded-raw-surfaces"))]
fn compact_indexed_forwarding_rechecks_delegation_on_repeated_roles() {
    use crate::cpi::forward_indexed_compact_in;
    use crate::instruction::CpiAccount;
    use crate::write_policy::{
        try_install_ambient_gate_with_args, write_policy_violation, WritePolicy,
    };
    static POLICY: WritePolicy = WritePolicy::with_lamports(&[], &[0, 1]);
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    let target = Address::new_from_array([42; 32]);
    let mut metas = [MaybeUninit::<InstructionAccount<'_>>::uninit(); 3];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 1];
    let _gate = try_install_ambient_gate_with_args(&set.views, &POLICY, &[]).unwrap();
    assert_eq!(
        forward_indexed_compact_in(
            &target,
            &set.views,
            &[0, 0, 0, 1, 0, 0],
            b"",
            &[],
            &mut metas,
            &mut records
        ),
        Err(write_policy_violation(0))
    );
    assert_eq!(
        (set.views[0].lamports(), set.views[1].lamports()),
        (100, 20)
    );
}

#[test]
fn prepared_indexed_topology_keeps_roles_and_rechecks_union_privileges() {
    use crate::cpi::PreparedIndexedCpi;
    use crate::instruction::CpiAccount;
    let set = accounts(&[
        (1, 20, false, true),
        (2, 0, false, false),
        (3, 100, true, true),
    ]);
    let target = Address::new_from_array([42; 32]);
    let roles = [2, 3, 0, 1, 2, 1, 1, 0, 0, 0];
    let mut metas = [MaybeUninit::<InstructionAccount<'_>>::uninit(); 5];
    let mut unique = [[0u8; 2]; 3];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 3];
    let plan =
        PreparedIndexedCpi::new(&target, &set.views, &roles, &mut metas, &mut unique).unwrap();
    assert_eq!(plan.account_count(), 5);
    assert_eq!(plan.info_count(), 3);
    let ix = plan.instruction(b"payload");
    assert_eq!(ix.program_id, &target);
    assert_eq!(ix.data, b"payload");
    for (meta, role) in ix.accounts.iter().zip(roles.as_chunks::<2>().0) {
        assert_eq!(meta.address, set.views[usize::from(role[0])].address());
        assert_eq!(meta.is_writable, role[1] & 1 != 0);
        assert_eq!(meta.is_signer, role[1] & 2 != 0);
    }
    plan.invoke_signed_in(b"first", &[], &mut records).unwrap();
    {
        let _held = set.views[0].try_borrow().unwrap();
        assert_eq!(
            plan.invoke_signed_in(b"second", &[], &mut records),
            Err(ProgramError::AccountBorrowFailed)
        );
    }
    assert_eq!(
        plan.invoke_signed_in(b"second", &[], &mut records[..2]),
        Err(ProgramError::InvalidArgument)
    );
    plan.invoke_signed_in(b"third", &[], &mut records).unwrap();
    assert_eq!(unique, [[2, 3], [0, 1], [1, 0]]);

    // A valid topology can still ask for a signer or writable role the
    // current account does not possess. Binding never authorizes it.
    for (roles, error) in [
        (&[0, 0, 0, 2][..], ProgramError::MissingRequiredSignature),
        (&[1, 0, 1, 1][..], ProgramError::Immutable),
    ] {
        let plan =
            PreparedIndexedCpi::new(&target, &set.views, roles, &mut metas, &mut unique).unwrap();
        assert_eq!(plan.invoke_signed_in(b"", &[], &mut records), Err(error));
    }
    for roles in [&[0][..], &[0, 4][..], &[3, 0][..]] {
        assert!(
            PreparedIndexedCpi::new(&target, &set.views, roles, &mut metas, &mut unique).is_err()
        );
    }
}

#[test]
fn signed_intent_executes_only_the_prepared_action() {
    use crate::crypto::intent::{
        encode_intent, IntentAuthorization, IntentDomain, IntentWindow, RequiredSignature,
    };
    use crate::dyn_cpi::{CpiPlan, CpiRole};
    use crate::instruction::InstructionView;

    const PLAN: CpiPlan<2> =
        CpiPlan::new([CpiRole::new(0, true, true), CpiRole::new(1, true, false)]);
    const SWAPPED: CpiPlan<2> =
        CpiPlan::new([CpiRole::new(1, true, true), CpiRole::new(0, true, false)]);
    let set = accounts(&[
        (71, 100, true, true),
        (72, 20, true, true),
        (73, 0, false, true),
    ]);
    let (from, to, authority) = (&set.views[0], &set.views[1], &set.views[2]);
    let authorizing_program = Address::new_from_array([74; 32]);
    let domain = IntentDomain {
        deployment: &[75; 32],
        authorizing_program: &authorizing_program,
        authority_account: authority.address(),
        suite: 7,
        key_epoch: 1,
    };
    let window = IntentWindow {
        nonce: 0,
        valid_from_slot: 1,
        valid_until_slot: 3,
    };
    let data = transfer(7);
    let metas = [
        InstructionAccount::writable_signer(from.address()),
        InstructionAccount::writable(to.address()),
    ];
    let mut scratch = [0u8; 262];
    let message = encode_intent(
        &domain,
        window,
        &InstructionView {
            program_id: &SYSTEM,
            data: &data,
            accounts: &metas,
        },
        &mut scratch,
    )
    .unwrap();
    let requirements = [RequiredSignature {
        scheme: 1,
        public_key: &[76; 32],
        min_signature_len: 64,
        max_signature_len: 64,
    }];
    let signature = [77; 64];
    let signatures = [&signature[..]];
    let mut guard = authority.try_borrow_mut().unwrap();
    let nonce: &mut [u8; 8] = (&mut guard[..]).try_into().unwrap();

    // Even a backend that would accept these test signatures must not
    // be called for a different target, privilege set, order or payload.
    let changed_program = Address::new_from_array([78; 32]);
    const DEMOTED: CpiPlan<2> =
        CpiPlan::new([CpiRole::new(0, true, false), CpiRole::new(1, true, false)]);
    for (plan, target, payload) in [
        (&PLAN, &changed_program, data),
        (&SWAPPED, &SYSTEM, data),
        (&DEMOTED, &SYSTEM, data),
        (&PLAN, &SYSTEM, transfer(8)),
    ] {
        assert_eq!(
            plan.with_bound(target, &set.views, |call| {
                call.invoke_authorized(
                    &payload,
                    &[],
                    IntentAuthorization {
                        domain: &domain,
                        window,
                        current_slot: 2,
                        next_nonce: nonce,
                        message,
                        requirements: &requirements,
                        signatures: &signatures,
                    },
                    |_, _, _, _| panic!("different action reached verifier"),
                )
            }),
            Err(ProgramError::InvalidInstructionData)
        );
        assert_eq!(*nonce, [0; 8]);
        assert_eq!((from.lamports(), to.lamports()), (100, 20));
    }

    PLAN.with_bound(&SYSTEM, &set.views, |call| {
        for refusal in [true, false] {
            let result = call.invoke_authorized(
                &data,
                &[],
                IntentAuthorization {
                    domain: &domain,
                    window,
                    current_slot: 2,
                    next_nonce: nonce,
                    message,
                    requirements: &requirements,
                    signatures: &signatures,
                },
                |scheme, key, bytes, sig| {
                    assert_eq!(scheme, 1);
                    assert_eq!(key, requirements[0].public_key);
                    assert_eq!(bytes.as_ptr(), message.as_ptr());
                    assert_eq!(sig.as_ptr(), signature.as_ptr());
                    // Exercise dispatch binding, not signature cryptography.
                    if refusal {
                        Err(ProgramError::MissingRequiredSignature)
                    } else {
                        Ok(())
                    }
                },
            );
            if refusal {
                assert_eq!(result, Err(ProgramError::MissingRequiredSignature));
                assert_eq!(*nonce, [0; 8]);
                assert_eq!((from.lamports(), to.lamports()), (100, 20));
            } else {
                result?;
            }
        }
        assert_eq!(*nonce, 1u64.to_le_bytes());
        assert_eq!((from.lamports(), to.lamports()), (93, 27));
        assert_eq!(
            call.invoke_authorized(
                &data,
                &[],
                IntentAuthorization {
                    domain: &domain,
                    window,
                    current_slot: 2,
                    next_nonce: nonce,
                    message,
                    requirements: &requirements,
                    signatures: &signatures,
                },
                |_, _, _, _| panic!("replay reached verifier"),
            ),
            Err(ProgramError::InvalidInstructionData)
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(*nonce, 1u64.to_le_bytes());
    assert_eq!((from.lamports(), to.lamports()), (93, 27));
}

#[test]
fn signed_intent_dispatch_refusal_restores_nonce() {
    use crate::crypto::intent::{
        encode_intent, IntentAuthorization, IntentDomain, IntentWindow, RequiredSignature,
    };
    use crate::dyn_cpi::{CpiPlan, CpiRole};
    use crate::instruction::InstructionView;
    const PLAN: CpiPlan<2> =
        CpiPlan::new([CpiRole::new(0, true, true), CpiRole::new(1, true, false)]);
    let set = accounts(&[
        (81, 100, true, true),
        (82, 20, false, true),
        (83, 0, false, true),
    ]);
    let (from, to, authority) = (&set.views[0], &set.views[1], &set.views[2]);
    let domain = IntentDomain {
        deployment: &[84; 32],
        authorizing_program: &SYSTEM,
        authority_account: authority.address(),
        suite: 7,
        key_epoch: 1,
    };
    let window = IntentWindow {
        nonce: 0,
        valid_from_slot: 1,
        valid_until_slot: 3,
    };
    let data = transfer(7);
    let metas = [
        InstructionAccount::writable_signer(from.address()),
        InstructionAccount::writable(to.address()),
    ];
    let requirements = [RequiredSignature {
        scheme: 1,
        public_key: &[85; 32],
        min_signature_len: 64,
        max_signature_len: 64,
    }];
    let signature = [86; 64];
    let signatures = [&signature[..]];
    let mut scratch = [0u8; 262];
    let message = encode_intent(
        &domain,
        window,
        &InstructionView {
            program_id: &SYSTEM,
            data: &data,
            accounts: &metas,
        },
        &mut scratch,
    )
    .unwrap();
    let mut guard = authority.try_borrow_mut().unwrap();
    let nonce: &mut [u8; 8] = (&mut guard[..]).try_into().unwrap();

    PLAN.with_bound(&SYSTEM, &set.views, |call| {
        // The verifier may run while a live borrow exists, but successful
        // verification does not entitle a CPI to bypass that borrow.
        let mut held = None;
        assert_eq!(
            call.invoke_authorized(
                &data,
                &[],
                IntentAuthorization {
                    domain: &domain,
                    window,
                    current_slot: 2,
                    next_nonce: nonce,
                    message,
                    requirements: &requirements,
                    signatures: &signatures,
                },
                |_, _, _, _| {
                    held = Some(to.try_borrow()?);
                    Ok(())
                },
            ),
            Err(ProgramError::AccountBorrowFailed)
        );
        assert_eq!(*nonce, [0; 8]);
        assert_eq!((from.lamports(), to.lamports()), (100, 20));
        drop(held);
        call.invoke_authorized(
            &data,
            &[],
            IntentAuthorization {
                domain: &domain,
                window,
                current_slot: 2,
                next_nonce: nonce,
                message,
                requirements: &requirements,
                signatures: &signatures,
            },
            |_, _, _, _| Ok(()),
        )
    })
    .unwrap();
    assert_eq!(*nonce, 1u64.to_le_bytes());
    assert_eq!((from.lamports(), to.lamports()), (93, 27));
}

fn authority_policy_bytes(suite: u16, keys: &[(u16, u32, &[u8])]) -> Vec<u8> {
    let mut bytes = b"HOPPOL01".to_vec();
    bytes.extend_from_slice(&suite.to_le_bytes());
    bytes.extend_from_slice(&(keys.len() as u16).to_le_bytes());
    for &(scheme, signature_len, key) in keys {
        bytes.extend_from_slice(&scheme.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&signature_len.to_le_bytes());
        bytes.extend_from_slice(&signature_len.to_le_bytes());
        bytes.extend_from_slice(&(key.len() as u32).to_le_bytes());
        bytes.extend_from_slice(key);
    }
    bytes
}

#[test]
fn authority_account_persists_policy_and_rotates_only_under_the_old_keys() {
    use crate::crypto::intent::{
        authority::{AuthorityAccount, AuthorityPolicy},
        encode_intent, IntentDomain, IntentProof, IntentWindow,
    };
    use crate::instruction::InstructionView;

    let set = accounts_with_len(&[(91, 100, false, true), (92, 100, false, true)], 256);
    let account = &set.views[0];
    let other = &set.views[1];
    let expected = account.address();
    let old = authority_policy_bytes(7, &[(1, 64, &[1; 32]), (2, 128, &[2; 32])]);
    let new = authority_policy_bytes(8, &[(3, 64, &[3; 32])]);
    let old_policy = AuthorityPolicy::parse(&old).unwrap();
    assert_eq!(old_policy.signature_count(), 2);

    assert_eq!(
        AuthorityAccount::initialize(other, expected, &SYSTEM, 1, old_policy),
        Err(ProgramError::IncorrectAuthority)
    );
    let foreign = Address::new_from_array([99; 32]);
    assert!(AuthorityAccount::initialize(account, expected, &foreign, 1, old_policy).is_err());
    assert_eq!(
        AuthorityAccount::initialize(account, expected, &SYSTEM, 0, old_policy),
        Err(ProgramError::InvalidArgument)
    );
    AuthorityAccount::initialize(account, expected, &SYSTEM, 1, old_policy).unwrap();
    assert_eq!(
        AuthorityAccount::initialize(account, expected, &SYSTEM, 1, old_policy),
        Err(ProgramError::AccountAlreadyInitialized)
    );

    let deployment = [9; 32];
    let window = IntentWindow {
        nonce: 0,
        valid_from_slot: 0,
        valid_until_slot: 0,
    };
    let domain = IntentDomain {
        deployment: &deployment,
        authorizing_program: &SYSTEM,
        authority_account: expected,
        suite: 7,
        key_epoch: 1,
    };
    let mut rotation = b"HOPROT01".to_vec();
    rotation.extend_from_slice(&new);
    let metas = [InstructionAccount::writable(expected)];
    let action = InstructionView {
        program_id: &SYSTEM,
        accounts: &metas,
        data: &rotation,
    };
    let mut message_scratch = [0u8; 512];
    let message = encode_intent(&domain, window, &action, &mut message_scratch).unwrap();
    let a = [4; 64];
    let b = [5; 128];
    let signatures = [&a[..], &b[..]];
    let proof = IntentProof {
        message,
        signatures: &signatures,
    };
    let mut authority = AuthorityAccount::load(account, expected, &SYSTEM).unwrap();
    assert_eq!(authority.epoch_and_nonce().unwrap(), (1, 0));
    assert!(AuthorityAccount::load(account, expected, &SYSTEM).is_err());

    // The second required signature fails. Neither nonce nor keys change.
    assert_eq!(
        authority.rotate(
            &deployment,
            window,
            &rotation,
            &proof,
            |scheme, _, _, _| {
                if scheme == 2 {
                    Err(ProgramError::MissingRequiredSignature)
                } else {
                    Ok(())
                }
            },
            |_| panic!("failed old policy reached replacement validation"),
        ),
        Err(ProgramError::MissingRequiredSignature)
    );
    assert_eq!(authority.epoch_and_nonce().unwrap(), (1, 0));
    assert_eq!(authority.policy().unwrap().encoded(), old);

    // A signed rotation can still be disallowed by the application's policy.
    assert_eq!(
        authority.rotate(
            &deployment,
            window,
            &rotation,
            &proof,
            |_, _, _, _| Ok(()),
            |_| Err(ProgramError::InvalidArgument),
        ),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(authority.epoch_and_nonce().unwrap(), (1, 0));

    let mut changed = rotation.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert_eq!(
        authority.rotate(
            &deployment,
            window,
            &changed,
            &proof,
            |_, _, _, _| panic!("changed policy reached verifier"),
            |_| panic!("changed policy reached replacement validation"),
        ),
        Err(ProgramError::InvalidInstructionData)
    );

    let mut seen = 0;
    authority
        .rotate(
            &deployment,
            window,
            &rotation,
            &proof,
            |scheme, key, bytes, signature| {
                seen += 1;
                assert_eq!(scheme, seen);
                assert_eq!(key, &[scheme as u8; 32]);
                assert_eq!(bytes.as_ptr(), message.as_ptr());
                assert_eq!(
                    signature.as_ptr(),
                    signatures[usize::from(scheme - 1)].as_ptr()
                );
                Ok(())
            },
            |policy| {
                assert_eq!(policy.suite(), 8);
                assert_eq!(policy.signature_count(), 1);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(seen, 2);
    assert_eq!(authority.epoch_and_nonce().unwrap(), (2, 1));
    assert_eq!(authority.policy().unwrap().encoded(), new);

    // The old proof no longer reaches the backend.
    assert_eq!(
        authority.rotate(
            &deployment,
            window,
            &rotation,
            &proof,
            |_, _, _, _| panic!("old proof reached verifier"),
            |_| panic!("old proof reached replacement validation"),
        ),
        Err(ProgramError::InvalidInstructionData)
    );
    let new_window = IntentWindow { nonce: 1, ..window };
    let new_domain = IntentDomain {
        suite: 8,
        key_epoch: 2,
        ..domain
    };
    let mut new_scratch = [0u8; 512];
    let new_message = encode_intent(&new_domain, new_window, &action, &mut new_scratch).unwrap();
    let new_signatures = [&a[..]];
    let new_proof = IntentProof {
        message: new_message,
        signatures: &new_signatures,
    };
    authority
        .consume(
            &deployment,
            new_window,
            &action,
            &new_proof,
            |scheme, key, _, _| {
                assert_eq!(scheme, 3);
                assert_eq!(key, &[3; 32]);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(authority.epoch_and_nonce().unwrap(), (2, 2));
    drop(authority);
    let bytes = account.try_borrow().unwrap();
    assert!(bytes[32 + new.len()..32 + old.len()]
        .iter()
        .all(|&byte| byte == 0));
}

#[test]
fn authority_policy_rejects_malformed_key_records_without_backend_work() {
    use crate::crypto::intent::authority::AuthorityPolicy;
    let policy = authority_policy_bytes(7, &[(1, 64, &[1; 32]), (2, 128, &[2; 32])]);
    for end in 0..policy.len() {
        assert!(AuthorityPolicy::parse(&policy[..end]).is_err());
    }
    let mut extended = policy.clone();
    extended.push(0);
    assert!(AuthorityPolicy::parse(&extended).is_err());
    for (offset, value) in [
        (0, 0),
        (8, 0),
        (10, 0),
        (12, 0),
        (14, 1),
        (16, 0),
        (20, 0),
        (24, 0),
    ] {
        let mut changed = policy.clone();
        changed[offset] = value;
        assert!(AuthorityPolicy::parse(&changed).is_err(), "offset {offset}");
    }
}

#[test]
fn prepared_indexed_topology_reuses_memory_and_refreshes_each_transfer() {
    use crate::cpi::PreparedIndexedCpi;
    use crate::instruction::CpiAccount;
    let set = accounts(&[(1, 20, false, true), (2, 100, true, true)]);
    let roles = [1, 3, 0, 1];
    let mut metas = [MaybeUninit::<InstructionAccount<'_>>::uninit(); 2];
    let mut unique = [[0u8; 2]; 2];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 2];
    let plan =
        PreparedIndexedCpi::new(&SYSTEM, &set.views, &roles, &mut metas, &mut unique).unwrap();
    for amount in [7, 11, 3] {
        plan.invoke_signed_in(&transfer(amount), &[], &mut records)
            .unwrap();
    }
    assert_eq!((set.views[1].lamports(), set.views[0].lamports()), (79, 41));
}

#[test]
#[cfg(not(feature = "unguarded-raw-surfaces"))]
fn prepared_indexed_topology_does_not_retain_delegation_between_calls() {
    use crate::cpi::PreparedIndexedCpi;
    use crate::instruction::CpiAccount;
    use crate::write_policy::{
        try_install_ambient_gate_with_args, write_policy_violation, WritePolicy,
    };
    static POLICY: WritePolicy = WritePolicy::with_lamports(&[], &[0, 1]);
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    let roles = [0, 3, 1, 1];
    let mut metas = [MaybeUninit::<InstructionAccount<'_>>::uninit(); 2];
    let mut unique = [[0u8; 2]; 2];
    let mut records = [MaybeUninit::<CpiAccount<'_>>::uninit(); 2];
    let plan =
        PreparedIndexedCpi::new(&SYSTEM, &set.views, &roles, &mut metas, &mut unique).unwrap();
    plan.invoke_signed_in(&transfer(7), &[], &mut records)
        .unwrap();
    {
        let _gate = try_install_ambient_gate_with_args(&set.views, &POLICY, &[]).unwrap();
        assert_eq!(
            plan.invoke_signed_in(&transfer(7), &[], &mut records),
            Err(write_policy_violation(0))
        );
    }
    plan.invoke_signed_in(&transfer(7), &[], &mut records)
        .unwrap();
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), (86, 34));
}

#[test]
fn persistent_authority_dispatch_binds_exact_plan_and_restores_failed_nonce() {
    use crate::crypto::intent::{
        authority::{AuthorityAccount, AuthorityPolicy},
        encode_intent, IntentDomain, IntentProof, IntentWindow,
    };
    use crate::dyn_cpi::{CpiPlan, CpiRole};
    use crate::instruction::InstructionView;

    const PLAN: CpiPlan<2> =
        CpiPlan::new([CpiRole::new(0, true, true), CpiRole::new(1, true, false)]);
    let set = accounts_with_len(
        &[
            (101, 100, true, true),
            (102, 20, false, true),
            (103, 0, false, true),
        ],
        256,
    );
    let (from, to, account) = (&set.views[0], &set.views[1], &set.views[2]);
    let policy = authority_policy_bytes(7, &[(1, 64, &[4; 32]), (2, 128, &[5; 32])]);
    AuthorityAccount::initialize(
        account,
        account.address(),
        &SYSTEM,
        1,
        AuthorityPolicy::parse(&policy).unwrap(),
    )
    .unwrap();
    let mut authority = AuthorityAccount::load(account, account.address(), &SYSTEM).unwrap();
    let deployment = [6; 32];
    let window = IntentWindow {
        nonce: 0,
        valid_from_slot: 0,
        valid_until_slot: 0,
    };
    let domain = IntentDomain {
        deployment: &deployment,
        authorizing_program: &SYSTEM,
        authority_account: account.address(),
        suite: 7,
        key_epoch: 1,
    };
    let metas = [
        InstructionAccount::writable_signer(from.address()),
        InstructionAccount::writable(to.address()),
    ];
    let data = transfer(7);
    let action = InstructionView {
        program_id: &SYSTEM,
        accounts: &metas,
        data: &data,
    };
    let mut message_scratch = [0; 262];
    let message = encode_intent(&domain, window, &action, &mut message_scratch).unwrap();
    let a = [7; 64];
    let b = [8; 128];
    let signatures = [&a[..], &b[..]];
    let proof = IntentProof {
        message,
        signatures: &signatures,
    };

    PLAN.with_bound(&SYSTEM, &set.views, |call| {
        assert_eq!(
            call.invoke_authorized_account(
                &transfer(8),
                &[],
                &mut authority,
                &deployment,
                window,
                &proof,
                |_, _, _, _| panic!("substituted action")
            ),
            Err(ProgramError::InvalidInstructionData)
        );
        assert_eq!(authority.epoch_and_nonce().unwrap(), (1, 0));
        {
            let _held = to.try_borrow()?;
            assert_eq!(
                call.invoke_authorized_account(
                    &data,
                    &[],
                    &mut authority,
                    &deployment,
                    window,
                    &proof,
                    |_, _, _, _| Ok(())
                ),
                Err(ProgramError::AccountBorrowFailed)
            );
            assert_eq!(authority.epoch_and_nonce().unwrap(), (1, 0));
            assert_eq!((from.lamports(), to.lamports()), (100, 20));
        }
        let mut seen = 0;
        call.invoke_authorized_account(
            &data,
            &[],
            &mut authority,
            &deployment,
            window,
            &proof,
            |scheme, key, bytes, signature| {
                seen += 1;
                assert_eq!(scheme, seen);
                assert_eq!(key, &[scheme as u8 + 3; 32]);
                assert_eq!(bytes.as_ptr(), message.as_ptr());
                assert_eq!(
                    signature.as_ptr(),
                    signatures[usize::from(scheme - 1)].as_ptr()
                );
                Ok(())
            },
        )?;
        assert_eq!(seen, 2);
        assert_eq!(authority.epoch_and_nonce().unwrap(), (1, 1));
        assert_eq!((from.lamports(), to.lamports()), (93, 27));
        assert_eq!(
            call.invoke_authorized_account(
                &data,
                &[],
                &mut authority,
                &deployment,
                window,
                &proof,
                |_, _, _, _| panic!("replayed action")
            ),
            Err(ProgramError::InvalidInstructionData)
        );
        Ok(())
    })
    .unwrap();
    drop(authority);
    let reloaded = AuthorityAccount::load(account, account.address(), &SYSTEM).unwrap();
    assert_eq!(reloaded.epoch_and_nonce().unwrap(), (1, 1));
}
