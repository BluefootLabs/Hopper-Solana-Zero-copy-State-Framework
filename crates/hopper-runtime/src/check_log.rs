//! The name of the account check that refused an instruction, in the
//! program's log.
//!
//! A context's checks are generated, so a refusal reaches the caller as a
//! bare error: `InvalidAccountData` does not say which of six accounts it
//! was or which rule. With the `check-logs` feature every generated check
//! runs under a name the derive writes down from the context itself, and a
//! refusal logs it before the error is returned:
//!
//! ```text
//! Program log: Tune.beacon failed: seeds
//! Program log: Take.escrow failed: has_one = maker
//! ```
//!
//! A handler's own refusals are named the same way. `require!` and its
//! siblings log where the test stands and what it tested, the dispatcher
//! names the argument it could not decode, and an account the context
//! could not create is named like a check:
//!
//! ```text
//! Program log: src/lib.rs:68 failed: text.len() <= NAME_MAX
//! Program log: interval failed: argument every
//! Program log: Raise.beacon failed: init
//! ```
//!
//! The name is a constant, and it is only looked at on the path that
//! refuses. Without the feature none of this is compiled and a context
//! expands to the same code as before, so a program turns it on for the
//! builds it debugs with and off for the one it ships, or leaves it on and
//! pays the bytes.

use crate::ProgramError;

/// Log the name of the check that refused and hand its error back.
#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn failed(check: &'static str, error: ProgramError) -> ProgramError {
    // A field without a named check has nothing to add to the error.
    if !check.is_empty() {
        crate::log::log(check);
    }
    #[cfg(not(target_os = "solana"))]
    host::record(check);
    error
}

/// Log the name of a refusal whose error the caller returns itself.
/// `require!` and its siblings call this on the branch that refuses.
#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn refused(check: &'static str) {
    crate::log::log(check);
    #[cfg(not(target_os = "solana"))]
    host::record(check);
}

/// The count-exact entrypoint's return for data no instruction takes,
/// after its line. One call with no arguments, so the entry's passing path
/// is laid out as it is without the names.
#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn entry_unknown() -> u64 {
    refused("dispatch failed: unknown instruction");
    ProgramError::InvalidInstructionData.into()
}

/// What [`failed`] and [`refused`] logged, for tests that run a program on
/// the host.
#[cfg(not(target_os = "solana"))]
pub mod host {
    extern crate std;

    use std::{cell::RefCell, vec::Vec};

    std::thread_local! {
        static LINES: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn record(check: &'static str) {
        if !check.is_empty() {
            LINES.with(|lines| lines.borrow_mut().push(check));
        }
    }

    /// Take every line logged on this thread since the last call.
    pub fn take() -> Vec<&'static str> {
        LINES.with(|lines| ::core::mem::take(&mut *lines.borrow_mut()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_keeps_its_error_and_leaves_its_name() {
        let _ = host::take();
        let error = failed("Tune.beacon failed: seeds", ProgramError::InvalidSeeds);
        assert_eq!(error, ProgramError::InvalidSeeds);
        assert_eq!(host::take(), ["Tune.beacon failed: seeds"]);
        assert!(host::take().is_empty());
    }

    #[test]
    fn a_refusal_without_an_error_leaves_its_name() {
        let _ = host::take();
        refused("src/lib.rs:68 failed: amount > 0");
        assert_eq!(host::take(), ["src/lib.rs:68 failed: amount > 0"]);
    }

    /// The `require!` family and `err!` say where they stand and what they
    /// tested, and return the error they were given.
    #[cfg(feature = "check-logs")]
    #[test]
    fn a_handler_refusal_names_its_line_and_its_test() {
        extern crate std;
        fn deposit(amount: u64, cap: u64) -> Result<(), ProgramError> {
            crate::require!(amount > 0, ProgramError::InvalidArgument);
            crate::require_lte!(amount, cap, ProgramError::Custom(7));
            if amount == 13 {
                crate::err!(ProgramError::Custom(13));
            }
            Ok(())
        }
        let line = |text: &str| -> std::string::String {
            let (place, test) = text.split_once(" failed: ").unwrap();
            let (file, number) = place.rsplit_once(':').unwrap();
            assert!(
                file.replace('\\', "/").ends_with("src/check_log.rs"),
                "{file}"
            );
            assert!(number.parse::<u32>().is_ok(), "{number}");
            test.into()
        };

        let _ = host::take();
        assert_eq!(deposit(5, 9), Ok(()));
        assert!(host::take().is_empty());

        assert_eq!(deposit(0, 9), Err(ProgramError::InvalidArgument));
        let lines = host::take();
        assert_eq!(lines.len(), 1);
        assert_eq!(line(lines[0]), "amount > 0");

        assert_eq!(deposit(10, 9), Err(ProgramError::Custom(7)));
        let lines = host::take();
        assert_eq!(lines.len(), 1);
        assert_eq!(line(lines[0]), "amount <= cap");

        assert_eq!(deposit(13, 20), Err(ProgramError::Custom(13)));
        let lines = host::take();
        assert_eq!(lines.len(), 1);
        assert_eq!(line(lines[0]), "ProgramError::Custom(13)");
    }

    /// A named step keeps its value when it passes and its error when it
    /// does not, and a named refusal is the error after its line.
    #[cfg(feature = "check-logs")]
    #[test]
    fn a_named_step_keeps_its_value_and_its_error() {
        fn step(value: Result<u8, ProgramError>) -> Result<u8, ProgramError> {
            let read = crate::__hopper_named_try!("tune failed: argument every", value);
            Ok(read + 1)
        }
        fn unknown() -> Result<(), ProgramError> {
            crate::__hopper_named_refusal!(
                "beacon failed: unknown instruction",
                ProgramError::InvalidInstructionData,
                Err(ProgramError::InvalidInstructionData)
            )
        }
        let _ = host::take();
        assert_eq!(step(Ok(4)), Ok(5));
        assert!(host::take().is_empty());
        assert_eq!(
            step(Err(ProgramError::InvalidInstructionData)),
            Err(ProgramError::InvalidInstructionData)
        );
        assert_eq!(host::take(), ["tune failed: argument every"]);
        assert_eq!(unknown(), Err(ProgramError::InvalidInstructionData));
        assert_eq!(host::take(), ["beacon failed: unknown instruction"]);
        crate::__hopper_note!("settle failed: invariant #0");
        assert_eq!(host::take(), ["settle failed: invariant #0"]);
    }

    #[test]
    fn a_field_without_a_named_check_logs_nothing() {
        let _ = host::take();
        let error = failed("", ProgramError::InvalidAccountData);
        assert_eq!(error, ProgramError::InvalidAccountData);
        assert!(host::take().is_empty());
    }
}
