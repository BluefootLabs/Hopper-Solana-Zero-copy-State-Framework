//! Bind an instruction's named logical records to disjoint mutable references.
use hopper_runtime::{remaining::RemainingAccounts, AccountView, Address, ProgramError, RefMut};

#[doc(hidden)]
pub fn with_records_mut<'a, S: 'a, T, R, const N: usize>(
    pages: &RemainingAccounts<'a>,
    records: [(&Address, u64); N],
    locate: impl Fn(u64) -> (u64, u8),
    address: impl Fn(&Address, u64) -> Result<Address, ProgramError>,
    load: impl Fn(&'a AccountView<'a>) -> Result<RefMut<'a, S>, ProgramError>,
    cells: impl Fn(&mut S) -> &mut [T],
    edit: impl FnOnce([&mut T; N]) -> Result<R, ProgramError>,
) -> Result<R, ProgramError> {
    if N == 0 || N > hopper_runtime::remaining::MAX_REMAINING_ACCOUNTS {
        return Err(ProgramError::InvalidArgument);
    }
    // First use determines the order of pages in the instruction. A second
    // record from that page shares its checked borrow and PDA derivation.
    let mut guards: [Option<RefMut<'a, S>>; N] = core::array::from_fn(|_| None);
    let mut locations = [(0u8, 0u8); N];
    let mut count = 0;
    for (i, &(namespace, id)) in records.iter().enumerate() {
        let (number, slot) = locate(id);
        let previous = records[..i]
            .iter()
            .position(|&(ns, prior)| ns == namespace && locate(prior).0 == number);
        let page_index = if let Some(j) = previous {
            locations[j].0
        } else {
            let page = pages
                .get(count)?
                .ok_or(ProgramError::NotEnoughAccountKeys)?;
            if *page.address() != address(namespace, id)? {
                return Err(ProgramError::InvalidSeeds);
            }
            guards[count] = Some(load(page)?);
            count += 1;
            (count - 1) as u8
        };
        locations[i] = (page_index, slot);
    }
    if count != pages.len() {
        return Err(ProgramError::InvalidArgument);
    }

    // Inline the common case. Large groups need the sorting and lending arrays
    // in a separate sBPF stack frame from the page guards.
    macro_rules! lend_cells {
        () => {{
            // Visit slots in physical order so safe slice splitting can lend every
            // cell exactly once. Return the references in the handler's source order.
            let mut order: [u8; N] = core::array::from_fn(|i| i as u8);
            for i in 1..N {
                let mut j = i;
                while j > 0
                    && locations[usize::from(order[j])] < locations[usize::from(order[j - 1])]
                {
                    order.swap(j, j - 1);
                    j -= 1;
                }
            }
            let mut refs: [Option<&mut T>; N] = core::array::from_fn(|_| None);
            let mut pending = &order[..];
            for (page, guard) in guards[..count].iter_mut().enumerate() {
                let mut rest = cells(
                    guard
                        .as_deref_mut()
                        .ok_or(ProgramError::InvalidAccountData)?,
                );
                let mut base = 0;
                while let Some((&i, tail)) = pending.split_first() {
                    let i = usize::from(i);
                    let (index, slot) = locations[i];
                    if usize::from(index) != page {
                        break;
                    }
                    let slot = usize::from(slot);
                    let offset = slot
                        .checked_sub(base)
                        .ok_or(ProgramError::InvalidArgument)?;
                    let (value, suffix) = rest
                        .get_mut(offset..)
                        .and_then(|s| s.split_first_mut())
                        .ok_or(ProgramError::InvalidAccountData)?;
                    refs[i] = Some(value);
                    rest = suffix;
                    base = slot + 1;
                    pending = tail;
                }
            }
            // order is a permutation of 0..N. Every corresponding cell was set above.
            edit(refs.map(|r| r.expect("validated record slot")))
        }};
    }
    if N > 32 {
        wide_record_frame(|| lend_cells!())
    } else {
        lend_cells!()
    }
}

// Keep the page guards and the wide arrays of sorted references in separate sBPF frames.
#[inline(never)]
fn wide_record_frame<R>(lend: impl FnOnce() -> R) -> R {
    lend()
}
