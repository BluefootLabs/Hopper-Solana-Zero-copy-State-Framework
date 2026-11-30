#![cfg(feature = "proc-macros")]

use hopper::prelude::*;

mod bookkeeping {
    use super::*;

    #[allow(dead_code)]
    pub struct TransferChecked<'a> {
        pub from: &'a AccountView<'a>,
        pub mint: &'a AccountView<'a>,
        pub to: &'a AccountView<'a>,
        pub authority: &'a AccountView<'a>,
        pub amount: u64,
        pub decimals: u8,
    }

    impl TransferChecked<'_> {
        pub fn invoke_strict(&self) -> ProgramResult {
            Ok(())
        }
    }
}

#[hopper::program(entrypoint = false)]
mod payments {
    use super::bookkeeping::TransferChecked;
    use super::*;
    use hopper::token::TransferChecked as Payment;

    #[instruction(0)]
    pub fn record(ctx: &mut Context<'_>) -> ProgramResult {
        TransferChecked {
            from: ctx.account(0)?,
            mint: ctx.account(1)?,
            to: ctx.account(2)?,
            authority: ctx.account(3)?,
            amount: 3,
            decimals: 0,
        }
        .invoke_strict()
    }

    #[instruction(1)]
    pub fn settle(ctx: &mut Context<'_>) -> ProgramResult {
        Payment {
            from: ctx.account(0)?,
            mint: ctx.account(1)?,
            to: ctx.account(2)?,
            authority: ctx.account(3)?,
            amount: 3,
            decimals: 0,
        }
        .invoke_strict()
    }
}

#[test]
fn the_compiled_program_preserves_the_distinction_between_local_and_imported_calls() {
    use hopper_svm::{AccountFixture, HopperSvm};
    fn dispatch<'a>(
        program: &'a Address,
        accounts: &'a [AccountView<'a>],
        data: &'a [u8],
    ) -> ProgramResult {
        payments::process_instruction(&mut Context::new(program, accounts, data))
    }
    let program = Address::new([9; 32]);
    let accounts =
        [1, 2, 3, 4].map(|n| AccountFixture::new(Address::new([n; 32]), program, 1_000_000, 0));
    let execute = |tag| {
        HopperSvm::new()
            .process_instruction(program, &[tag], &accounts, dispatch)
            .program_result
    };
    assert_eq!(execute(0), Ok(()));
    assert_eq!(execute(1), Err(ProgramError::MissingRequiredSignature));

    let report: serde_json::Value =
        serde_json::from_str(payments::__HOPPER_SOURCE_CALLS_JSON).unwrap();
    let record = &report["handlers"][0];
    let settle = &report["handlers"][1];
    assert_eq!(record["name"], "record");
    assert!(record["sites"].as_array().unwrap().is_empty());
    assert!(record["unknowns"]
        .as_array()
        .unwrap()
        .iter()
        .any(|u| u["expression"] == "TransferChecked"));
    assert_eq!(settle["name"], "settle");
    assert_eq!(settle["sites"].as_array().unwrap().len(), 1);
    let site = &settle["sites"][0];
    assert_eq!(site["builder"], "TransferChecked");
    assert_eq!(site["builderPath"], "Payment");
    assert_eq!(site["method"], "invoke_strict");
}
