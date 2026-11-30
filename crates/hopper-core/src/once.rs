//! Physical placement for once-only, unordered operations. Page seeds are
//! `[b"once-page-v1", book address, page number as eight little-endian bytes]`.

/// One bit in a 256-bit page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Location {
    pub page: u64,
    pub bit: u8,
}

/// Route a nonce using the book's immutable log2(lane count), from 0 to 8.
/// For four lanes, nonces 0..4 occupy bit zero on four different pages.
pub const fn locate(nonce: u64, lane_bits: u8) -> Option<Location> {
    if lane_bits > 8 {
        return None;
    }
    let mask = (1u64 << lane_bits) - 1;
    Some(Location {
        page: ((nonce >> 8) & !mask) | (nonce & mask),
        bit: (nonce >> lane_bits) as u8,
    })
}

/// Encode a folded book's immutable placement in the existing lane_bits byte.
/// Values 0..=8 remain reserved for original striped books. One folded lane
/// would be identical to one striped lane, so omit that redundant encoding.
pub const fn folded_code(lanes: u16) -> Option<u8> {
    if lanes >= 2 && lanes <= 256 && lanes.is_power_of_two() {
        Some(0x80 | lanes.trailing_zeros() as u8)
    } else {
        None
    }
}

/// Resolve the placement byte stored on a book or page, including folded books.
/// For folded pages the low nonce byte stays intact as the bit index. XOR is
/// its own inverse, so the page and bit recover every bit of the original ID.
#[inline]
pub const fn locate_stored(nonce: u64, placement: u8) -> Option<Location> {
    match placement {
        0..=8 => locate(nonce, placement),
        0x81..=0x88 => {
            let mask = (1u64 << (placement & 0x0f)) - 1;
            Some(Location {
                page: crate::placement::fold_page(nonce >> 8, nonce as u8, mask as u8),
                bit: nonce as u8,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_pages_are_reversible_and_stay_in_the_same_group() {
        for bits in 1..=8 {
            let lanes = 1u64 << bits;
            let code = folded_code(lanes as u16).unwrap();
            for nonce in (0..65536).chain(u64::MAX - 65535..=u64::MAX) {
                let at = locate_stored(nonce, code).unwrap();
                let offset = u64::from(at.bit);
                assert_eq!(((at.page ^ (offset % lanes)) << 8) | offset, nonce);
                assert_eq!(at.page / lanes, (nonce >> 8) / lanes);
            }
        }
        for byte in 0..=u8::MAX {
            assert_eq!(
                locate_stored(0, byte).is_some(),
                byte <= 8 || (129..=136).contains(&byte)
            );
        }
        for lanes in [0, 1, 3, 257, 512] {
            assert!(folded_code(lanes).is_none());
        }
    }

    #[test]
    fn every_supported_mapping_round_trips_both_ends_of_the_id_space() {
        for bits in 0..=8 {
            let lanes = 1u64 << bits;
            for nonce in (0..65536).chain(u64::MAX - 65535..=u64::MAX) {
                let at = locate(nonce, bits).unwrap();
                let original =
                    (at.page / lanes * 256 + u64::from(at.bit)) * lanes + at.page % lanes;
                assert_eq!(original, nonce);
            }
        }
        assert!(locate(0, 9).is_none());
    }
}
