//! Equivalent named and manually indexed plans over one generated context.

use hopper::cpi::CpiPlan;
#[cfg(feature = "context-plan-indices")]
use hopper::cpi::{CpiRole, CpiSlot};
use hopper::prelude::*;

// Both contexts are declarations. The plan reaches their accounts by slot,
// so nothing reads the fields.
#[allow(dead_code)]
#[derive(hopper::Accounts)]
pub struct CoreRoles<'info> {
    #[account(mut)]
    pub tally: UncheckedAccount<'info>,
    pub authority: Signer<'info>,
}

#[allow(dead_code)]
#[derive(hopper::Accounts)]
pub struct Route<'info> {
    #[account(executable)]
    pub called: UncheckedAccount<'info>,
    #[composite]
    pub core: CoreRoles<'info>,
    #[account(mut)]
    pub extra_2: UncheckedAccount<'info>,
    pub extra_3: UncheckedAccount<'info>,
    #[account(mut)]
    pub extra_4: UncheckedAccount<'info>,
    pub extra_5: UncheckedAccount<'info>,
    #[account(mut)]
    pub extra_6: UncheckedAccount<'info>,
    pub extra_7: Option<UncheckedAccount<'info>>,
}

#[cfg(not(feature = "context-plan-indices"))]
const PLAN: CpiPlan<8> = CpiPlan::new([
    Route::CPI_SLOTS.core.tally.writable(),
    Route::CPI_SLOTS.core.authority.signer(),
    Route::CPI_SLOTS.extra_2.writable(),
    Route::CPI_SLOTS.extra_3.readonly(),
    Route::CPI_SLOTS.extra_4.writable(),
    Route::CPI_SLOTS.extra_5.readonly(),
    Route::CPI_SLOTS.extra_6.writable(),
    Route::CPI_SLOTS.extra_7.readonly(),
]);

#[cfg(feature = "context-plan-indices")]
const PLAN: CpiPlan<8> = CpiPlan::new([
    CpiRole::new(1, true, false),
    CpiRole::new(2, false, true),
    CpiRole::new(3, true, false),
    CpiRole::new(4, false, false),
    CpiRole::new(5, true, false),
    CpiRole::new(6, false, false),
    CpiRole::new(7, true, false),
    CpiSlot::new(8, true).readonly(),
]);

pub fn process_instruction<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    let (&count, payloads) = data
        .split_first()
        .ok_or(ProgramError::InvalidInstructionData)?;
    if payloads.len() != count as usize * 8 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let mut context = Context::new(program_id, accounts, data);
    let bound = Route::bind(&mut context)?;
    let called = bound.called_account()?.address();
    bound.with_cpi_plan(called, &PLAN, |call| {
        for payload in payloads.chunks_exact(8) {
            call.invoke(payload)?;
        }
        Ok(())
    })
}
