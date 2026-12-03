//! Host-only validation provenance. Captures are thread-local and nested
//! captures have independent lifetimes. No logs or metadata enter SBF.

use crate::{Address, ProgramError};
use std::{cell::RefCell, vec::Vec};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationFailure {
    pub program_id: Address,
    pub context: &'static str,
    pub role: &'static str,
    pub slot: usize,
    pub error: ProgramError,
}

std::thread_local! {
    static CAPTURES: RefCell<Vec<Vec<ValidationFailure>>> = const { RefCell::new(Vec::new()) };
}

struct CaptureGuard {
    active: bool,
}

impl CaptureGuard {
    fn finish(mut self) -> Vec<ValidationFailure> {
        let failures = CAPTURES.with(|stack| stack.borrow_mut().pop().unwrap_or_default());
        self.active = false;
        failures
    }
}

impl Drop for CaptureGuard {
    fn drop(&mut self) {
        if self.active {
            CAPTURES.with(|stack| {
                stack.borrow_mut().pop();
            });
        }
    }
}

/// Collect generated field failures during a host operation. Nested captures
/// are independent. A panic discards the unfinished capture.
pub fn capture<T>(f: impl FnOnce() -> T) -> (T, Vec<ValidationFailure>) {
    CAPTURES.with(|stack| stack.borrow_mut().push(Vec::new()));
    let guard = CaptureGuard { active: true };
    let value = f();
    (value, guard.finish())
}

#[doc(hidden)]
pub fn field_result<T>(
    program_id: &Address,
    context: &'static str,
    role: &'static str,
    slot: usize,
    result: Result<T, ProgramError>,
) -> Result<T, ProgramError> {
    if let Err(error) = &result {
        CAPTURES.with(|stack| {
            if let Some(failures) = stack.borrow_mut().last_mut() {
                failures.push(ValidationFailure {
                    program_id: *program_id,
                    context,
                    role,
                    slot,
                    error: error.clone(),
                });
            }
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_are_nested_and_do_not_change_the_error() {
        let id = Address::new_from_array([3; 32]);
        let (result, outer) = capture(|| {
            let (_, inner) = capture(|| {
                field_result::<()>(
                    &id,
                    "Update",
                    "authority",
                    0,
                    Err(ProgramError::MissingRequiredSignature),
                )
            });
            assert_eq!(inner.len(), 1);
            assert_eq!(inner[0].role, "authority");
            field_result::<()>(
                &id,
                "Update",
                "vault",
                1,
                Err(ProgramError::InvalidAccountData),
            )
        });
        assert_eq!(result, Err(ProgramError::InvalidAccountData));
        assert_eq!(outer.len(), 1);
        assert_eq!(outer[0].slot, 1);
        assert_eq!(outer[0].program_id, id);
    }

    #[test]
    fn a_panicking_capture_does_not_leak_into_the_next_capture() {
        let result = std::panic::catch_unwind(|| capture(|| panic!("test")));
        assert!(result.is_err());
        let (_, failures) = capture(|| ());
        assert!(failures.is_empty());
    }
}
