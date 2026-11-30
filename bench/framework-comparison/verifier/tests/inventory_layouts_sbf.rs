use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;
use std::collections::BTreeMap;

// The two compiled layouts publish different fingerprints in their PDA seeds.
macro_rules! layout {
    ($module:ident, $lanes:literal) => {
        pub mod $module {
            use hopper::prelude::*;
            #[derive(Clone, Copy)]
            #[repr(C)]
            #[hopper::state(disc = 96, indexed(field = stock, lanes = $lanes))]
            pub struct Inventory {
                pub stock: [WireU64; 16],
            }
        }
    };
}
layout!(linear, 1);
layout!(folded, 4);

type Stock = BTreeMap<u64, u64>;

struct Deployment {
    svm: Mollusk,
    program: Pubkey,
    merchant: Pubkey,
    system: Pubkey,
    bank: BTreeMap<Pubkey, Account>,
    pages: BTreeMap<u64, Pubkey>,
    lanes: u64,
    layout: [u8; 8],
}

impl Deployment {
    fn new(lanes: u64, layout: [u8; 8], program: Pubkey, merchant: Pubkey) -> Self {
        let mut svm = Mollusk::default();
        let path = std::env::var_os(format!("HOPPER_INVENTORY_ELF_{lanes}")).unwrap();
        svm.add_program_with_loader_and_elf(&program, &LOADER_V3, &std::fs::read(path).unwrap());
        let (system, system_account) = mollusk_svm::program::keyed_account_for_system_program();
        let bank = BTreeMap::from([
            (system, system_account),
            (merchant, Account::new(50_000_000, 0, &system)),
        ]);
        Self {
            svm,
            program,
            merchant,
            system,
            bank,
            pages: BTreeMap::new(),
            lanes,
            layout,
        }
    }

    fn route(&self, id: u64) -> (u64, Pubkey) {
        let number = (id / 16) ^ (id % self.lanes);
        let page = Pubkey::find_program_address(
            &[
                b"hopper-index-v1",
                &self.layout,
                self.merchant.as_ref(),
                &number.to_le_bytes(),
            ],
            &self.program,
        )
        .0;
        (number, page)
    }

    fn invoke(&mut self, data: &[u8], metas: Vec<AccountMeta>) -> Result<(), InstructionError> {
        let inputs: Vec<_> = metas
            .iter()
            .map(|m| {
                (
                    m.pubkey,
                    self.bank.get(&m.pubkey).cloned().unwrap_or_default(),
                )
            })
            .collect();
        let instruction = Instruction::new_with_bytes(self.program, data, metas);
        let result = self.svm.process_instruction(&instruction, &inputs);
        if result.raw_result.is_ok() {
            self.bank.extend(result.resulting_accounts);
        } else {
            assert_eq!(
                result.resulting_accounts, inputs,
                "a refused operation changed account state"
            );
        }
        result.raw_result
    }

    fn open(&mut self, id: u64) {
        let (number, page) = self.route(id);
        if self.pages.contains_key(&number) {
            return;
        }
        let data = [&[0u8][..], &id.to_le_bytes()].concat();
        self.invoke(
            &data,
            vec![
                AccountMeta::new(self.merchant, true),
                AccountMeta::new(page, false),
                AccountMeta::new_readonly(self.system, false),
            ],
        )
        .unwrap();
        self.pages.insert(number, page);
    }

    fn restock(
        &mut self,
        signer: Pubkey,
        page: Pubkey,
        id: u64,
        quantity: u64,
    ) -> Result<(), InstructionError> {
        let data = [&[1u8][..], &id.to_le_bytes(), &quantity.to_le_bytes()].concat();
        self.invoke(
            &data,
            vec![
                AccountMeta::new_readonly(signer, true),
                AccountMeta::new(page, false),
            ],
        )
    }

    // Decode *every* cell, including neighbors the handler should never change.
    fn stock(&self) -> Stock {
        let mut stock = Stock::new();
        for (&number, page) in &self.pages {
            let account = &self.bank[page];
            assert_eq!(account.owner, self.program);
            assert_eq!(account.data.len(), 144);
            assert_eq!(&account.data[4..12], &self.layout);
            for (slot, cell) in account.data[16..].chunks_exact(8).enumerate() {
                let quantity = u64::from_le_bytes(cell.try_into().unwrap());
                let slot = slot as u64;
                let id = 16 * (number ^ (slot % self.lanes)) + slot;
                if quantity > 0 {
                    assert!(stock.insert(id, quantity).is_none());
                }
            }
        }
        stock
    }
}

#[test]
#[ignore = "scripts/test-inventory-layouts.py builds both inventory programs"]
fn restock_has_one_logical_contract_across_two_compiled_layouts() {
    let program = Pubkey::new_unique();
    let merchant = Pubkey::new_unique();
    let stranger = Pubkey::new_unique();
    let mut deployments = [
        Deployment::new(1, linear::Inventory::LAYOUT_ID, program, merchant),
        Deployment::new(4, folded::Inventory::LAYOUT_ID, program, merchant),
    ];
    let mut expected = Stock::new();
    for (id, quantity) in [
        (0, 3),
        (1, 7),
        (2, 11),
        (3, 5),
        (17, 3),
        (u64::MAX, 19),
        (0, 2),
        (1, u64::MAX),
        (1, 1),
    ] {
        let next = expected
            .get(&id)
            .copied()
            .unwrap_or(0)
            .checked_add(quantity);
        let verdict = next.map(|_| ()).ok_or(InstructionError::ArithmeticOverflow);
        if let Some(value) = next {
            expected.insert(id, value);
        }
        for deployed in &mut deployments {
            deployed.open(id);
            let (_, page) = deployed.route(id);
            assert_eq!(deployed.restock(merchant, page, id, quantity), verdict);
            assert_eq!(deployed.stock(), expected);
        }
    }
    for deployed in &mut deployments {
        let (_, page) = deployed.route(0);
        let (_, other_page) = deployed.route(u64::MAX);
        assert_eq!(
            deployed.restock(stranger, page, 0, 7),
            Err(InstructionError::InvalidSeeds)
        );
        assert_eq!(
            deployed.restock(merchant, other_page, 0, 7),
            Err(InstructionError::InvalidSeeds)
        );
        assert_eq!(deployed.stock(), expected);
    }
    assert_eq!(deployments[0].pages.len(), 3);
    assert_eq!(deployments[1].pages.len(), 5);
    let extra_deposit =
        deployments[0].bank[&merchant].lamports - deployments[1].bank[&merchant].lamports;
    assert_eq!(
        extra_deposit,
        2 * deployments[1].svm.sysvars.rent.minimum_balance(144)
    );
    println!("same stock and errors across 11 adjustments; two additional pages tied up {extra_deposit} lamports");
}
