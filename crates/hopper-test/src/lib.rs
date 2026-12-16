//! In-process SVM harness for testing Hopper programs.
//!
//! Wraps [`mollusk_svm::Mollusk`] so example and integration tests can
//! load a compiled Hopper `.so`, seed program-owned accounts with a
//! valid Hopper header, fire instructions, and read back lamports,
//! account data, and compute-unit cost without spinning up a
//! validator.
//!
//! The workspace pins Mollusk 0.18.1 and Agave 4.5.0. The harness uses the
//! December 14 network rent rate of 2,575 lamports per byte. Tests covering
//! other schedules can set the Rent sysvar through [`LiteSvmHarness::mollusk_mut`].
//!
//! ```ignore
//! use hopper_test::LiteSvmHarness;
//! use solana_pubkey::Pubkey;
//!
//! let program_id = Pubkey::new_unique();
//! let mut svm = LiteSvmHarness::load(&program_id, "../../target/deploy/hopper_counter")
//!     .expect("build the SBF artifact first");
//!
//! let user = svm.fund(1_000_000_000);
//! let result = svm.process(&ix, &[(user, account)]);
//! assert!(result.raw().program_result.is_ok());
//! println!("cost: {} CU", result.compute_units());
//! ```
//!
//! A program's own builders skip the hand-assembled bytes. `#[program]`
//! writes them into its `ix` module, and [`LiteSvmHarness::process_built`]
//! runs what they return:
//!
//! ```ignore
//! use hopper_test::{address, LiteSvmHarness};
//! use my_program::{ix, DepositKeys};
//!
//! let id = address(&program_id);
//! let (vault, _bump) = DepositKeys::find_vault(&id, &address(&owner));
//! let deposit = ix::deposit(&id, DepositKeys { owner: address(&owner), vault }, 500);
//! let result = svm.process_built(&deposit, &accounts);
//! ```

extern crate std;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use hopper_runtime::ix::Built;
use hopper_runtime::Address;
use mollusk_svm::{result::InstructionResult, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use solana_svm_log_collector::LogCollector;

pub mod budget;
pub mod fixtures;
pub mod frames;
pub mod trace;
pub use frames::{parse_frames, Frame};
pub use trace::{AccountDelta, Trace};

/// A Hopper address as the `Pubkey` the Solana crates take.
pub fn pubkey(address: &Address) -> Pubkey {
    Pubkey::new_from_array(address.to_bytes())
}

/// A `Pubkey` as the address a program's generated keys and builders take.
pub fn address(pubkey: &Pubkey) -> Address {
    Address::new(pubkey.to_bytes())
}

/// An instruction from a program's generated builders, in the form Mollusk
/// and the Solana client crates take.
///
/// The account order, the signer and writable flags and the data are the
/// ones the builder wrote. Nothing is added or reordered.
pub trait ToInstruction {
    fn to_instruction(&self) -> Instruction;
}

impl<const A: usize, const D: usize> ToInstruction for Built<A, D> {
    fn to_instruction(&self) -> Instruction {
        Instruction {
            program_id: pubkey(self.program_id()),
            accounts: self
                .accounts()
                .iter()
                .map(|meta| AccountMeta {
                    pubkey: pubkey(&meta.address),
                    is_signer: meta.is_signer,
                    is_writable: meta.is_writable,
                })
                .collect(),
            data: self.data().to_vec(),
        }
    }
}

/// A lightweight, in-process SVM for exercising a single Hopper program.
pub struct LiteSvmHarness {
    program_id: Pubkey,
    mollusk: Mollusk,
    elf_bytes: u64,
    /// Present after [`Self::capture_logs`]: the collector Mollusk feeds
    /// with the execution's log stream (the same `Program ... invoke` /
    /// `Program log:` / `Program data:` lines an RPC `getTransaction`
    /// would return in `logMessages`).
    logs: Option<Rc<RefCell<LogCollector>>>,
}

impl LiteSvmHarness {
    /// Load a compiled Hopper program by ELF path *stem* (the path
    /// Mollusk expects, e.g. `../../target/deploy/hopper_counter`,
    /// without the `.so` suffix). Returns `None` when the `.so` is
    /// missing so callers can skip the test in environments where the
    /// SBF artifact has not been built yet.
    pub fn load(program_id: &Pubkey, elf_path_stem: &str) -> Option<Self> {
        let so = format!("{elf_path_stem}.so");
        let elf = std::fs::read(&so).ok()?;
        let elf_bytes = u64::try_from(elf.len()).ok()?;
        let mut mollusk = Mollusk::default();
        mollusk.sysvars_mut().rent.lamports_per_byte = 2_575;
        mollusk.add_program_with_loader_and_elf(
            program_id,
            &mollusk_svm::program::loader_keys::LOADER_V3,
            &elf,
        );
        Some(Self {
            program_id: *program_id,
            mollusk,
            elf_bytes,
            logs: None,
        })
    }

    /// Exact length of the ELF bytes supplied to the primary program loader.
    pub fn elf_bytes(&self) -> u64 {
        self.elf_bytes
    }

    /// Execute against the compiled program and evaluate measured budgets.
    /// Stack and loaded-data measurements are not provided by this harness.
    /// Requested limits for either remain missing measurements, not passes.
    pub fn process_with_budget(
        &self,
        instruction: &Instruction,
        accounts: &[(Pubkey, Account)],
        budget: &budget::ExecutionBudget,
    ) -> (HarnessResult, budget::BudgetReport) {
        let result = self.process(instruction, accounts);
        let report = budget.check(
            result.succeeded(),
            budget::Measurements {
                compute_units: Some(result.compute_units()),
                elf_bytes: Some(self.elf_bytes),
                ..budget::Measurements::default()
            },
        );
        (result, report)
    }

    /// The program id this harness was loaded under.
    pub fn program_id(&self) -> Pubkey {
        self.program_id
    }

    /// Mutable access to the underlying Mollusk instance for advanced
    /// setup (sysvars, warping the clock, adding extra programs).
    pub fn mollusk_mut(&mut self) -> &mut Mollusk {
        &mut self.mollusk
    }

    /// Start (or restart) log capture: installs a **fresh** collector, so
    /// the next [`Self::process`] call's log stream is readable via
    /// [`Self::logs`] without lines from earlier executions. Call before
    /// each instruction whose logs the test asserts on.
    pub fn capture_logs(&mut self) {
        let collector = LogCollector::new_ref();
        self.mollusk.logger = Some(Rc::clone(&collector));
        self.logs = Some(collector);
    }

    /// Snapshot of the captured log lines (empty when
    /// [`Self::capture_logs`] was never called). Lines look exactly like
    /// an RPC transaction's `logMessages`: `Program <id> invoke [1]`,
    /// `Program log: ...`, `Program data: <base64>`, `Program <id>
    /// success` / `failed ...`; so log-stream decoders (touch maps,
    /// events) can be exercised against real execution output.
    pub fn logs(&self) -> Vec<String> {
        self.logs
            .as_ref()
            .map(|collector| collector.borrow().get_recorded_content().to_vec())
            .unwrap_or_default()
    }

    /// The CPI frame tree of the last `process`, parsed from the captured
    /// logs: one [`Frame`] per top-level instruction with its callees,
    /// compute units per frame, and each frame's own units. Empty unless
    /// [`capture_logs`](Self::capture_logs) was called before `process`.
    pub fn frames(&self) -> Vec<Frame> {
        parse_frames(&self.logs())
    }

    /// Create a system-owned, lamport-funded account (a fee payer or
    /// signer). Returns a fresh address; the account itself is supplied
    /// to [`Self::process`] in the seed list.
    pub fn funded_account(lamports: u64) -> (Pubkey, Account) {
        let addr = Pubkey::new_unique();
        (addr, Account::empty(lamports, &Pubkey::default()))
    }

    /// Build a zeroed, program-owned account of `space` bytes. The
    /// caller is responsible for writing the Hopper header + fields via
    /// [`hopper`-runtime helpers](crate) before processing, so this
    /// crate stays decoupled from any specific layout type.
    pub fn program_account(&self, space: usize, lamports: u64) -> Account {
        Account::new_with_data(lamports, vec![0; space], &self.program_id)
    }

    /// The System Program's keyed account, as an instruction fixture,
    /// required whenever the tested instruction CPIs into the System
    /// Program (init lifecycles, transfers).
    pub fn system_program_account() -> (Pubkey, Account) {
        mollusk_svm::program::keyed_account_for_system_program()
    }

    /// The loaded program's own account, as an instruction fixture.
    ///
    /// Any instruction that CPIs into the executing program must carry
    /// the program's account in its account list (a self-CPI target has
    /// to be a transaction account), Hopper's `event_cpi` contexts and
    /// Anchor's `#[event_cpi]` both append it for exactly this reason.
    /// The fixture matches [`Self::load`]'s registration (Mollusk's
    /// default upgradeable-loader entry), so the runtime resolves the
    /// inner invoke against the already-loaded ELF.
    pub fn own_program_account(&self) -> (Pubkey, Account) {
        (
            self.program_id,
            mollusk_svm::program::create_program_account_loader_v3(&self.program_id),
        )
    }

    /// Register an additional compiled program for CPI and return the
    /// executable account fixture callers should include in instruction
    /// account seeds. Returns `false` when the ELF is absent.
    pub fn add_program(&mut self, program_id: &Pubkey, elf_path_stem: &str) -> bool {
        let so = format!("{elf_path_stem}.so");
        if !Path::new(&so).exists() {
            return false;
        }
        self.mollusk.add_program(program_id, elf_path_stem);
        true
    }

    /// Upgradeable-loader account for a program registered with Mollusk.
    pub fn executable_program_account(program_id: &Pubkey) -> (Pubkey, Account) {
        (
            *program_id,
            mollusk_svm::program::create_program_account_loader_v3(program_id),
        )
    }

    /// Process a single instruction against the given account seeds.
    pub fn process(
        &self,
        instruction: &Instruction,
        accounts: &[(Pubkey, Account)],
    ) -> HarnessResult {
        HarnessResult(self.mollusk.process_instruction(instruction, accounts))
    }

    /// Process an instruction one of the program's generated builders
    /// returned. The same as [`process`](Self::process) on
    /// [`to_instruction`](ToInstruction::to_instruction).
    pub fn process_built<const A: usize, const D: usize>(
        &self,
        instruction: &Built<A, D>,
        accounts: &[(Pubkey, Account)],
    ) -> HarnessResult {
        self.process(&instruction.to_instruction(), accounts)
    }
}

/// Thin wrapper over Mollusk's [`InstructionResult`] with the accessors
/// Hopper tests reach for most: success/failure, CU cost, and the
/// resulting account set.
pub struct HarnessResult(InstructionResult);

impl HarnessResult {
    /// Whether the program returned `Ok`.
    pub fn succeeded(&self) -> bool {
        self.0.program_result.is_ok()
    }

    /// Compute units consumed by the instruction.
    pub fn compute_units(&self) -> u64 {
        self.0.compute_units_consumed
    }

    /// The post-execution account at seed index `i`.
    pub fn account(&self, i: usize) -> &Account {
        &self.0.resulting_accounts[i].1
    }

    /// Lamport balance of the post-execution account at seed index `i`.
    pub fn lamports(&self, i: usize) -> u64 {
        self.0.resulting_accounts[i].1.lamports
    }

    /// The raw Mollusk result for assertions this wrapper does not cover.
    pub fn raw(&self) -> &InstructionResult {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_returns_none_for_missing_artifact() {
        let program_id = Pubkey::new_unique();
        // A path that cannot exist in the sandbox: load must decline so a
        // caller can skip the test rather than panic on a missing `.so`.
        assert!(LiteSvmHarness::load(&program_id, "/nonexistent/hopper_missing").is_none());
    }

    #[test]
    fn a_built_instruction_converts_without_reordering() {
        use hopper_runtime::ix::Meta;

        let program = Address::new([7u8; 32]);
        let payer = Address::new([1u8; 32]);
        let vault = Address::new([2u8; 32]);
        let mut built = Built::<3, 4>::new(program);
        built.push_account(Meta::new(payer, true, true)).unwrap();
        built.push_account(Meta::writable(vault)).unwrap();
        built.push_account(Meta::readonly(program)).unwrap();
        built
            .set_data_with(|out| {
                out[..3].copy_from_slice(&[9, 0, 1]);
                Ok(3)
            })
            .unwrap();

        let instruction = built.to_instruction();
        assert_eq!(instruction.program_id, pubkey(&program));
        assert_eq!(instruction.data, [9, 0, 1]);
        assert_eq!(
            instruction.accounts,
            [
                AccountMeta::new(pubkey(&payer), true),
                AccountMeta::new(pubkey(&vault), false),
                AccountMeta::new_readonly(pubkey(&program), false),
            ]
        );
        assert_eq!(address(&pubkey(&vault)), vault);
    }

    #[test]
    fn funded_account_is_system_owned_and_carries_lamports() {
        let (addr, account) = LiteSvmHarness::funded_account(1_234_567);
        assert_ne!(addr, Pubkey::default(), "fresh address should be unique");
        assert_eq!(account.lamports, 1_234_567);
        assert_eq!(
            account.owner,
            Pubkey::default(),
            "fee payer is system-owned"
        );
        assert!(account.data.is_empty(), "fee payer carries no data");
    }
}
