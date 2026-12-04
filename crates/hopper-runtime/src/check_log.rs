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

/// What [`failed`] logged, for tests that run a program on the host.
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
    fn a_field_without_a_named_check_logs_nothing() {
        let _ = host::take();
        let error = failed("", ProgramError::InvalidAccountData);
        assert_eq!(error, ProgramError::InvalidAccountData);
        assert!(host::take().is_empty());
    }
}
