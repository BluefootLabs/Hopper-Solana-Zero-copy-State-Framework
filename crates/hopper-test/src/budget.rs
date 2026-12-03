//! CI limits evaluated against explicit measurements. An unavailable
//! measurement cannot satisfy a requested limit.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExecutionBudget {
    pub max_compute_units: Option<u64>,
    pub max_elf_bytes: Option<u64>,
    /// Maximum observed/static-reported SBF frame size, not total stack use.
    pub max_stack_frame_bytes: Option<u64>,
    /// Runtime-reported loaded account bytes, not the sum of fixture sizes.
    pub max_loaded_account_data_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measurements {
    pub compute_units: Option<u64>,
    pub elf_bytes: Option<u64>,
    pub stack_frame_bytes: Option<u64>,
    pub loaded_account_data_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    ComputeUnits,
    ElfBytes,
    StackFrameBytes,
    LoadedAccountDataBytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetFailure {
    ExecutionRejected,
    Missing {
        metric: Metric,
        limit: u64,
    },
    Exceeded {
        metric: Metric,
        measured: u64,
        limit: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BudgetReport {
    pub measurements: Measurements,
    pub failures: Vec<BudgetFailure>,
}

impl BudgetReport {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}

impl ExecutionBudget {
    /// Compare actual observations from the caller's selected execution
    /// tier. A static instruction estimate is not a CU measurement.
    pub fn check(&self, succeeded: bool, measurements: Measurements) -> BudgetReport {
        let mut failures = Vec::new();
        if !succeeded {
            failures.push(BudgetFailure::ExecutionRejected);
        }
        for (metric, limit, measured) in [
            (
                Metric::ComputeUnits,
                self.max_compute_units,
                measurements.compute_units,
            ),
            (Metric::ElfBytes, self.max_elf_bytes, measurements.elf_bytes),
            (
                Metric::StackFrameBytes,
                self.max_stack_frame_bytes,
                measurements.stack_frame_bytes,
            ),
            (
                Metric::LoadedAccountDataBytes,
                self.max_loaded_account_data_bytes,
                measurements.loaded_account_data_bytes,
            ),
        ] {
            if let Some(limit) = limit {
                match measured {
                    None => failures.push(BudgetFailure::Missing { metric, limit }),
                    Some(measured) if measured > limit => {
                        failures.push(BudgetFailure::Exceeded {
                            metric,
                            measured,
                            limit,
                        });
                    }
                    Some(_) => {}
                }
            }
        }
        BudgetReport {
            measurements,
            failures,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_inclusive_and_missing_measurements_fail_closed() {
        let budget = ExecutionBudget {
            max_compute_units: Some(850),
            max_elf_bytes: Some(4096),
            max_stack_frame_bytes: Some(2048),
            max_loaded_account_data_bytes: None,
        };
        let result = budget.check(
            true,
            Measurements {
                compute_units: Some(850),
                elf_bytes: Some(4097),
                ..Measurements::default()
            },
        );
        assert_eq!(
            result.failures,
            [
                BudgetFailure::Exceeded {
                    metric: Metric::ElfBytes,
                    measured: 4097,
                    limit: 4096
                },
                BudgetFailure::Missing {
                    metric: Metric::StackFrameBytes,
                    limit: 2048
                },
            ]
        );
        assert!(!result.passed());
        assert!(budget
            .check(
                true,
                Measurements {
                    compute_units: Some(850),
                    elf_bytes: Some(4096),
                    stack_frame_bytes: Some(2048),
                    loaded_account_data_bytes: None,
                }
            )
            .passed());
    }

    #[test]
    fn an_unsuccessful_execution_cannot_pass_a_budget() {
        assert_eq!(
            ExecutionBudget::default()
                .check(false, Measurements::default())
                .failures,
            [BudgetFailure::ExecutionRejected],
        );
    }
}
