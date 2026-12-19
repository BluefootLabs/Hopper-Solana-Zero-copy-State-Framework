//! Check an account's creation address without asking for its seed accounts.
use super::{decode_seed_pair, kept_bump_at, seed_shift, LayoutContract, SeedPart};
use crate::{pda, AccountView, Address, ProgramError, ProgramResult};

pub const fn managed_first<T: LayoutContract>() -> bool {
    T::BOUND_ORIGIN || (T::HEADER_IDENTITY && T::TAG0 && T::SEED_PARTS.is_empty())
}

pub const fn origin_word<T: LayoutContract, const N: usize>(word: &[u8]) -> [u8; N] {
    append_id(word, T::LAYOUT_ID)
}

const fn append_id<const N: usize>(word: &[u8], id: [u8; 8]) -> [u8; N] {
    let mut bytes = [0; N];
    assert!(
        N == word.len() + 8 && (N > 8 && N <= 32),
        "a managed first seed needs 1 to 24 bytes before the layout ID"
    );
    let mut i = 0;
    while i < N {
        bytes[i] = if i < word.len() {
            word[i]
        } else {
            id[i - word.len()]
        };
        i += 1;
    }
    bytes
}

pub fn verify_origin<T: LayoutContract>(
    account: &AccountView<'_>,
    program_id: &Address,
    bump: u8,
) -> ProgramResult {
    account.require_owned_by(program_id)?;
    let data = account.try_borrow()?;
    T::validate_header(&data)?;
    verify_origin_seeds::<T>(&data, account.address(), program_id, bump)
}

// SHA-256 consumes the concatenation of its inputs. Only join fields
// whose individual seed lengths and exact adjacency are known.
const fn stored_range(parts: &[SeedPart]) -> Option<(&'static [u8], usize, usize)> {
    let [SeedPart::Fixed(prefix), SeedPart::Stored { offset, .. }, ..] = parts else {
        return None;
    };
    if parts.len() < 3 || parts.len() > 15 || prefix.len() > pda::MAX_SEED_LEN {
        return None;
    }
    let mut end = *offset;
    let mut i = 1;
    while i < parts.len() {
        let SeedPart::Stored { offset, len } = parts[i] else {
            return None;
        };
        if offset != end || len > pda::MAX_SEED_LEN {
            return None;
        }
        let Some(next) = end.checked_add(len) else {
            return None;
        };
        end = next;
        i += 1;
    }
    Some((prefix, *offset, end))
}

// Both formats keep the seed block at the same offsets. Only their
// callers know which layout marker must have been validated first.
#[inline(always)]
pub(crate) fn verify_origin_seeds<T: LayoutContract>(
    data: &[u8],
    address: &Address,
    program_id: &Address,
    bump: u8,
) -> ProgramResult {
    let parts = T::SEED_PARTS;
    if !T::BOUND_ORIGIN
        || parts.len() > 15
        || bump == 0
        || (T::KEEPS_BUMP && data.get(kept_bump_at::<T>(data.len())) != Some(&bump))
    {
        return Err(ProgramError::InvalidSeeds);
    }
    let shift = seed_shift::<T>(data.len());
    let paired = if T::PAIRED {
        decode_seed_pair::<T>(data)?.seed.to_le_bytes()
    } else {
        [0; 8]
    };
    let nonce = [bump];
    let mut recipe: [&[u8]; 16] = [&nonce; 16];
    for (slot, part) in recipe.iter_mut().zip(parts) {
        *slot = match *part {
            SeedPart::Fixed(bytes) => bytes,
            SeedPart::Stored { offset, len } => {
                let start = offset.saturating_add(shift);
                data.get(start..start.saturating_add(len))
                    .ok_or(ProgramError::InvalidSeeds)?
            }
            SeedPart::Paired => &paired,
        };
    }
    if let Some((prefix, start, end)) = const {
        if T::PAIRED {
            None
        } else {
            stored_range(T::SEED_PARTS)
        }
    } {
        let block = data.get(start..end).ok_or(ProgramError::InvalidSeeds)?;
        let digest = crate::crypto::sha256(&[
            prefix,
            block,
            &nonce,
            program_id.as_array(),
            crate::address::PDA_MARKER,
        ])?;
        if digest != *address.as_array() {
            return Err(ProgramError::InvalidSeeds);
        }
        pda::require_off_curve(address)?;
    } else {
        pda::verify_origin_address(&recipe[..=parts.len()], program_id, address)?;
    }
    if !T::SEEDS_ANY_BUMP {
        pda::require_canonical_bump(&recipe[..parts.len()], bump, program_id)?;
    }
    Ok(())
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(34)]
fn longest_word_preserves_every_byte_of_both_inputs() {
    let word: [u8; 24] = kani::any();
    let id: [u8; 8] = kani::any();
    let joined = append_id::<32>(&word, id);
    assert_eq!(joined[..24], word);
    assert_eq!(joined[24..], id);
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(4)]
fn joined_keys_cover_exactly_the_valid_seed_bytes() {
    let start: usize = kani::any();
    let second: usize = kani::any();
    let a: usize = kani::any();
    let b: usize = kani::any();
    let parts = [
        SeedPart::Fixed(b"grant"),
        SeedPart::Stored {
            offset: start,
            len: a,
        },
        SeedPart::Stored {
            offset: second,
            len: b,
        },
    ];
    let range = stored_range(&parts);
    let valid = a <= 32
        && b <= 32
        && start.checked_add(a) == Some(second)
        && second.checked_add(b).is_some();
    assert_eq!(range.is_some(), valid);
    if let Some((_, lo, hi)) = range {
        assert_eq!(lo, start);
        assert_eq!(hi - lo, a + b);
    }
}
