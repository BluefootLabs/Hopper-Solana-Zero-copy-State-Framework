#[cfg(test)]
mod checks {
    use super::*;
    use hopper::token::{TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID};
    use hopper_svm::{AccountFixture, HopperSvm};

    fn drive<'info>(
        id: &'info Address,
        accounts: &'info [AccountView<'info>],
        data: &'info [u8],
    ) -> ProgramResult {
        inspect::process_instruction(&mut Context::new(id, accounts, data))
    }

    fn run(owner: Address, vault: &[u8], mint: &[u8], signer: bool) -> ProgramResult {
        let account = |n, data: &[u8]| {
            AccountFixture::with_data(
                Address::new_from_array([n; 32]),
                owner,
                1_000_000,
                data.to_vec(),
            )
        };
        let actor = account(3, &[]);
        let accounts = [
            account(1, vault),
            account(2, mint),
            if signer { actor.signer() } else { actor },
        ];
        HopperSvm::new()
            .process_instruction(Address::new_from_array([9; 32]), &[0], &accounts, drive)
            .program_result
    }

    #[test]
    fn token_accounts_are_checked_before_the_empty_handler() {
        let mut vault = [0u8; 165];
        vault[108] = 1;
        let mut mint = [0u8; 82];
        mint[45] = 1;
        assert_eq!(run(TOKEN_PROGRAM_ID, &vault, &mint, true), Ok(()));
        assert!(run(TOKEN_PROGRAM_ID, &vault, &mint, false).is_err());
        assert!(run(Address::new_from_array([4; 32]), &vault, &mint, true).is_err());
        assert!(run(TOKEN_PROGRAM_ID, &vault[..164], &mint, true).is_err());
        assert!(run(TOKEN_PROGRAM_ID, &vault, &mint[..81], true).is_err());
        for (offset, value) in [(108, 0), (108, 3), (72, 2), (109, 7), (129, 2)] {
            let mut broken = vault;
            broken[offset] = value;
            assert!(
                run(TOKEN_PROGRAM_ID, &broken, &mint, true).is_err(),
                "vault {offset}"
            );
        }
        for (offset, value) in [(45, 0), (45, 2), (0, 2), (46, 9)] {
            let mut broken = mint;
            broken[offset] = value;
            assert!(
                run(TOKEN_PROGRAM_ID, &vault, &broken, true).is_err(),
                "mint {offset}"
            );
        }
        vault[108] = 2;
        let mut account = vault.to_vec();
        account.push(2);
        let mut padded = mint.to_vec();
        padded.resize(165, 0);
        padded.push(1);
        assert_eq!(run(TOKEN_2022_PROGRAM_ID, &account, &padded, true), Ok(()));
        assert!(run(TOKEN_PROGRAM_ID, &account, &padded, true).is_err());
        padded[82] = 1;
        assert!(run(TOKEN_2022_PROGRAM_ID, &account, &padded, true).is_err());
        padded[82] = 0;
        account[165] = 1;
        assert!(run(TOKEN_2022_PROGRAM_ID, &account, &padded, true).is_err());
    }
}
