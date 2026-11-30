use hopper_runtime::{
    remaining::RemainingAccounts, AccountView, Address, ProgramError, Ref, RefMut,
};

/// Borrow mode is fixed by the program declaration, independently of the
/// privileges granted to the entire transaction.
pub enum RecordCell<'a, T> {
    Read(&'a T),
    Write(&'a mut T),
}

// Place the output references of large groups in a separate sBPF stack frame.
#[inline(never)]
pub fn lend_in_frame<R>(lend: impl FnOnce() -> R) -> R {
    lend()
}

enum PageGuard<'a, S> {
    Read(Ref<'a, S>),
    Write(RefMut<'a, S>),
}

pub struct RecordPages<'a, S, const N: usize> {
    guards: [Option<PageGuard<'a, S>>; N],
    locations: [(u8, u8); N],
    exclusive: &'static [bool; N],
    count: usize,
}

/// Borrow one layout's pages in first-use order. The next group advances by
/// the page count. Strict account checks still cover all earlier groups.
#[inline(never)]
#[allow(
    clippy::too_many_arguments,
    reason = "layout-specific operations are passed by generated record binders"
)]
pub fn prepare_records<'a, S: 'a, const N: usize>(
    pages: &RemainingAccounts<'a>,
    start: usize,
    records: &[(&Address, u64); N],
    exclusive: &'static [bool; N],
    locate: impl Fn(u64) -> (u64, u8),
    address: impl Fn(&Address, u64) -> Result<Address, ProgramError>,
    read: impl Fn(&'a AccountView<'a>) -> Result<Ref<'a, S>, ProgramError>,
    write: impl Fn(&'a AccountView<'a>) -> Result<RefMut<'a, S>, ProgramError>,
) -> Result<RecordPages<'a, S, N>, ProgramError> {
    if N == 0 || N > hopper_runtime::remaining::MAX_REMAINING_ACCOUNTS || start > pages.len() {
        return Err(ProgramError::InvalidArgument);
    }
    let mut locations = [(0u8, 0u8); N];
    let mut first = [0u8; N];
    let mut writable = [false; N];
    let mut count = 0;
    for (i, &(ns, id)) in records.iter().enumerate() {
        let (number, slot) = locate(id);
        let page = (0..count)
            .find(|&p| {
                let (prior_ns, prior_id) = records[usize::from(first[p])];
                prior_ns == ns && locate(prior_id).0 == number
            })
            .unwrap_or_else(|| {
                first[count] = i as u8;
                count += 1;
                count - 1
            });
        locations[i] = (page as u8, slot);
        writable[page] |= exclusive[i];
    }
    let mut guards = core::array::from_fn::<_, N, _>(|_| None);
    for page in 0..count {
        let view = pages
            .get(start + page)?
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        let (ns, id) = records[usize::from(first[page])];
        if *view.address() != address(ns, id)? {
            return Err(ProgramError::InvalidSeeds);
        }
        guards[page] = Some(if writable[page] {
            PageGuard::Write(write(view)?)
        } else {
            PageGuard::Read(read(view)?)
        });
    }
    Ok(RecordPages {
        guards,
        locations,
        exclusive,
        count,
    })
}

impl<S, const N: usize> RecordPages<'_, S, N> {
    pub fn page_count(&self) -> usize {
        self.count
    }

    // The references borrow the guards in the handler's frame. This makes the
    // number of different layouts independent of the program's sBPF call depth.
    #[inline(never)]
    pub fn lend<'b, T>(
        &'b mut self,
        cells: impl Fn(&S) -> &[T],
        cells_mut: impl Fn(&mut S) -> &mut [T],
    ) -> Result<[RecordCell<'b, T>; N], ProgramError> {
        let locations = &self.locations;
        let mut order: [u8; N] = core::array::from_fn(|i| i as u8);
        // Sort the permutation in place. The core slice sorter pulls an abort
        // symbol into the sBPF ELF. These bounded shifts use only integer ops.
        let mut gap = N / 2;
        while gap != 0 {
            for i in gap..N {
                let current = order[i];
                let mut j = i;
                while j >= gap
                    && locations[usize::from(order[j - gap])] > locations[usize::from(current)]
                {
                    order[j] = order[j - gap];
                    j -= gap;
                }
                order[j] = current;
            }
            gap /= 2;
        }
        let mut refs = core::array::from_fn::<_, N, _>(|_| None);
        let mut pending = &order[..];
        for (page, guard) in self.guards[..self.count].iter_mut().enumerate() {
            let end =
                pending.partition_point(|&i| usize::from(locations[usize::from(i)].0) == page);
            let (mut group, next) = pending.split_at(end);
            pending = next;
            match guard.as_mut().ok_or(ProgramError::InvalidAccountData)? {
                PageGuard::Read(state) => {
                    let data = cells(state);
                    for &i in group {
                        let i = usize::from(i);
                        let slot = usize::from(locations[i].1);
                        refs[i] = Some(RecordCell::Read(
                            data.get(slot).ok_or(ProgramError::InvalidAccountData)?,
                        ));
                    }
                }
                PageGuard::Write(state) => {
                    let mut rest = cells_mut(state);
                    let mut base = 0;
                    while let Some(&first) = group.first() {
                        let i = usize::from(first);
                        let slot = usize::from(locations[i].1);
                        let n = group
                            .partition_point(|&j| locations[usize::from(j)].1 == locations[i].1);
                        let (same, later) = group.split_at(n);
                        group = later;
                        let (value, suffix) = rest
                            .get_mut(slot - base..)
                            .and_then(|s| s.split_first_mut())
                            .ok_or(ProgramError::InvalidAccountData)?;
                        if same.len() == 1 && self.exclusive[i] {
                            refs[i] = Some(RecordCell::Write(value));
                        } else {
                            for &j in same {
                                let j = usize::from(j);
                                if self.exclusive[j] {
                                    return Err(ProgramError::InvalidArgument);
                                }
                                refs[j] = Some(RecordCell::Read(&*value));
                            }
                        }
                        rest = suffix;
                        base = slot + 1;
                    }
                }
            }
        }
        Ok(refs.map(|cell| cell.expect("each sorted position visited once")))
    }
}
