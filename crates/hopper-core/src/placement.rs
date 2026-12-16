//! Addressing for a logical u64-indexed array distributed over Solana accounts.

/// Domain separator for page PDAs. Remaining seeds are the eight address ID
/// bytes, the namespace address and the little-endian page number, in order.
pub const INDEX_SEED: &[u8] = b"hopper-index-v1";

/// Encode the page seed as the fingerprint of a ten-byte indexed header.
/// The six bytes that overlap the wide fingerprint at offsets 4..10 each
/// change to their complement. The two displaced bytes move to the front.
/// Even padding the shorter account cannot make both fingerprints match.
pub const fn packed_page_fingerprint(seed: [u8; 8]) -> [u8; 8] {
    let [a, b, c, d, e, f, g, h] = seed;
    [g, h, !a, !b, !c, !d, !e, !f]
}

/// Recover the stable page address seed from a packed indexed fingerprint.
/// Other page formats use their layout ID unchanged.
pub const fn packed_page_seed(fingerprint: [u8; 8]) -> [u8; 8] {
    let [g, h, a, b, c, d, e, f] = fingerprint;
    [!a, !b, !c, !d, !e, !f, g, h]
}

#[cfg(kani)]
#[kani::proof]
fn packed_page_identity_is_reversible_and_disjoint() {
    let seed: [u8; 8] = kani::any();
    let wire = packed_page_fingerprint(seed);
    assert_eq!(packed_page_seed(wire), seed);
    assert_eq!(packed_page_fingerprint(packed_page_seed(seed)), seed);
    assert_ne!(wire, seed);
    let i: usize = kani::any();
    kani::assume(i < 6);
    assert_eq!(wire[i + 2], !seed[i]);
}

/// Sparse slot-bit selections use a distinct manifest scheme. The PDA seed
/// domain stays stable and the typed layout ID commits to the selected mask.
pub const MASK_SCHEME: &str = "hopper-index-mask-v1";
/// One compiled bit per slot selects one of two neighboring physical pages.
pub const BANK_SCHEME: &str = "hopper-index-banks-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BankMap {
    slot_bits: u8,
    words: [u64; 4],
}

impl BankMap {
    /// Bit k within a byte describes slot 8*n+k. The lowest slot anchors
    /// page zero. Linear and alternating tables use the original contracts.
    pub const fn new(slots: u16, bytes: &[u8]) -> Option<Self> {
        if !slots.is_power_of_two()
            || slots > 256
            || bytes.len() != (slots as usize).div_ceil(8)
            || bytes[0] & 1 != 0
        {
            return None;
        }
        let mut words = [0; 4];
        let mut any = false;
        let mut alternating = true;
        let mut i = 0;
        while i < bytes.len() {
            let valid = if slots < 8 {
                ((1u16 << slots) - 1) as u8
            } else {
                255
            };
            if bytes[i] & !valid != 0 {
                return None;
            }
            any |= bytes[i] != 0;
            alternating &= bytes[i] == (0xaa & valid);
            words[i >> 3] |= (bytes[i] as u64) << (8 * (i & 7));
            i += 1;
        }
        if !any || alternating {
            return None;
        }
        Some(Self {
            slot_bits: slots.trailing_zeros() as u8,
            words,
        })
    }

    /// The slot is unchanged, so XORing its routing bit a second time recovers the original page.
    #[inline]
    pub const fn locate(&self, id: u64) -> (u64, u8) {
        let slot = (id & ((1u64 << self.slot_bits) - 1)) as u8;
        // For up to 64 slots the compiled route only needs one constant word.
        let word = if self.slot_bits <= 6 {
            self.words[0]
        } else {
            self.words[(slot >> 6) as usize]
        };
        let bank = (word >> (slot & 63)) & 1;
        ((id >> self.slot_bits) ^ bank, slot)
    }

    /// Recover the logical ID of a slot in a compiled bank placement.
    pub const fn id_at(&self, number: u64, slot: u8) -> Option<u64> {
        unfold_page(number, slot, self.slot_bits, self.locate(slot as u64).0)
    }
}

/// The executable interpretation of an index in a program manifest.
#[derive(Clone, Copy, Debug)]
pub enum IndexGeometry {
    Mask(PageGeometry),
    Banks(BankMap),
}

impl IndexGeometry {
    pub fn from_contract(
        scheme: &str,
        slots: u16,
        lanes: u16,
        mask: Option<u8>,
        banks: Option<&[u8]>,
    ) -> Option<Self> {
        match banks {
            Some(bytes) if scheme == BANK_SCHEME && lanes == 2 && mask.is_none() => {
                BankMap::new(slots, bytes).map(Self::Banks)
            }
            None => PageGeometry::from_contract(scheme, slots, lanes, mask).map(Self::Mask),
            _ => None,
        }
    }

    pub const fn locate(&self, id: u64) -> (u64, u8) {
        match self {
            Self::Mask(mask) => mask.locate(id),
            Self::Banks(banks) => banks.locate(id),
        }
    }

    /// Inverse of `locate` for representable page and slot pairs.
    pub const fn id_at(&self, number: u64, slot: u8) -> Option<u64> {
        match self {
            Self::Mask(mask) => mask.id_at(number, slot),
            Self::Banks(banks) => banks.id_at(number, slot),
        }
    }
}

/// Reversible mapping within aligned groups of pages. All inputs are immutable
/// layout parameters, so two consumers with the same contract agree on location.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageGeometry {
    slot_bits: u8,
    lane_mask: u8,
}

impl PageGeometry {
    /// Decode either published address contract, rejecting contradictory fields.
    pub fn from_contract(scheme: &str, slots: u16, lanes: u16, mask: Option<u8>) -> Option<Self> {
        match (scheme, mask) {
            ("hopper-index-v1", None) => Self::new(slots, lanes),
            (MASK_SCHEME, Some(mask))
                if lanes == 1u16 << mask.count_ones() && u16::from(mask) != lanes - 1 =>
            {
                Self::with_mask(slots, mask)
            }
            _ => None,
        }
    }

    /// Slot bits mixed into the physical page number.
    pub const fn page_mask(self) -> u8 {
        self.lane_mask
    }

    /// The slots and lanes are powers of two. Lanes cannot exceed slots.
    pub const fn new(slots: u16, lanes: u16) -> Option<Self> {
        if slots > 256 || !slots.is_power_of_two() || !lanes.is_power_of_two() || lanes > slots {
            return None;
        }
        Self::with_mask(slots, (lanes - 1) as u8)
    }

    /// Select which slot bits are XORed into the page number. The unchanged
    /// slot makes this reversible for every u64 ID, including sparse masks.
    pub const fn with_mask(slots: u16, page_mask: u8) -> Option<Self> {
        if !slots.is_power_of_two() || slots > 256 || page_mask as u16 >= slots {
            return None;
        }
        Some(Self {
            slot_bits: slots.trailing_zeros() as u8,
            lane_mask: page_mask,
        })
    }

    /// Return (page number, slot within the page).
    #[inline]
    pub const fn locate(self, id: u64) -> (u64, u8) {
        let slot = (id & ((1u64 << self.slot_bits) - 1)) as u8;
        (fold_page(id >> self.slot_bits, slot, self.lane_mask), slot)
    }

    /// Recover a logical ID from a page number and physical slot.
    pub const fn id_at(self, number: u64, slot: u8) -> Option<u64> {
        unfold_page(number, slot, self.slot_bits, (slot & self.lane_mask) as u64)
    }
}

const fn unfold_page(number: u64, slot: u8, slot_bits: u8, mask: u64) -> Option<u64> {
    if (slot as u16) >= (1u16 << slot_bits) || number > (u64::MAX >> slot_bits) {
        return None;
    }
    Some(((number ^ mask) << slot_bits) | slot as u64)
}

#[inline]
pub(crate) const fn fold_page(page: u64, slot: u8, lane_mask: u8) -> u64 {
    page ^ ((slot & lane_mask) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[test]
    fn compiled_bank_tables_round_trip_every_slot_and_the_full_page_range() {
        for bits in 2..=8 {
            let slots = 1u16 << bits;
            let size = usize::from(slots).div_ceil(8);
            let mut table: Vec<u8> = (0..size)
                .map(|i| (i as u8).wrapping_mul(69) ^ 0x96)
                .collect();
            if slots < 8 {
                table[0] &= (1 << slots) - 1;
            }
            let map = BankMap::new(slots, &table).unwrap();
            for slot in 0..u64::from(slots) {
                let bank = u64::from((table[slot as usize / 8] >> (slot % 8)) & 1);
                for base in [0, 1, 13, (u64::MAX >> bits) - 1, u64::MAX >> bits] {
                    let id = (base << bits) | slot;
                    let (page, offset) = map.locate(id);
                    assert_eq!((page, u64::from(offset)), (base ^ bank, slot));
                    assert_eq!(((page ^ bank) << bits) | slot, id);
                    assert_eq!(map.id_at(page, offset), Some(id));
                }
            }
        }
    }

    #[test]
    fn inverse_checks_boundaries_before_shifting() {
        for bits in 0..=8 {
            let slots = 1u16 << bits;
            for mask in 0..slots {
                let geometry = PageGeometry::with_mask(slots, mask as u8).unwrap();
                for id in [0, 1, 47, u64::MAX - 1, u64::MAX] {
                    let (number, slot) = geometry.locate(id);
                    assert_eq!(geometry.id_at(number, slot), Some(id));
                }
                if slots < 256 {
                    assert_eq!(geometry.id_at(0, slots as u8), None);
                }
                if bits > 0 {
                    assert_eq!(geometry.id_at((u64::MAX >> bits) + 1, 0), None);
                }
            }
        }
    }

    #[test]
    fn bank_descriptors_reject_contradictory_and_equivalent_contracts() {
        let valid = &[0x98, 0];
        assert!(IndexGeometry::from_contract(BANK_SCHEME, 16, 2, None, Some(valid)).is_some());
        for (slots, lanes, mask, bytes) in [
            (16, 1, None, &valid[..]),
            (16, 2, Some(1), &valid[..]),
            (16, 2, None, &[0x98][..]),
            (16, 2, None, &[1, 0][..]),
            (16, 2, None, &[0, 0][..]),
            (16, 2, None, &[0xaa, 0xaa][..]),
            (4, 2, None, &[0xf0][..]),
            (0, 2, None, &[][..]),
        ] {
            assert!(
                IndexGeometry::from_contract(BANK_SCHEME, slots, lanes, mask, Some(bytes))
                    .is_none()
            );
        }
        assert!(
            IndexGeometry::from_contract("hopper-index-v1", 16, 2, None, Some(valid)).is_none()
        );
        assert!(IndexGeometry::from_contract(BANK_SCHEME, 16, 2, None, None).is_none());
    }

    #[test]
    fn manifest_contract_has_one_canonical_representation_per_mask() {
        for mask in 0..=u8::MAX {
            let lanes = 1u16 << mask.count_ones();
            let contiguous = u16::from(mask) == lanes - 1;
            let sparse = PageGeometry::from_contract(MASK_SCHEME, 256, lanes, Some(mask));
            assert_eq!(sparse.is_none(), contiguous);
            let legacy = PageGeometry::from_contract("hopper-index-v1", 256, lanes, None).unwrap();
            assert_eq!(legacy.page_mask() == mask, contiguous);
        }
        for (scheme, slots, lanes, mask) in [
            (MASK_SCHEME, 16, 4, Some(4)),
            (MASK_SCHEME, 16, 2, Some(16)),
            (MASK_SCHEME, 16, 2, None),
            ("hopper-index-v1", 16, 2, Some(4)),
            ("unknown", 16, 2, Some(4)),
        ] {
            assert!(PageGeometry::from_contract(scheme, slots, lanes, mask).is_none());
        }
    }

    #[test]
    fn all_slot_masks_are_reversible_at_both_ends_of_the_id_space() {
        for bits in 0..=8 {
            let slots = 1u16 << bits;
            for mask in 0..slots {
                let mapping = PageGeometry::with_mask(slots, mask as u8).unwrap();
                for id in (0..2 * u64::from(slots)).chain(u64::MAX - 511..=u64::MAX) {
                    let (page, slot) = mapping.locate(id);
                    assert_eq!(
                        ((page ^ u64::from(u16::from(slot) & mask)) << bits) | u64::from(slot),
                        id
                    );
                }
            }
        }
        assert!(PageGeometry::with_mask(16, 16).is_none());
    }

    #[test]
    fn every_geometry_recovers_full_width_ids() {
        for bits in 0..=8 {
            for lane_bits in 0..=bits {
                let slots = 1 << bits;
                let lanes = 1 << lane_bits;
                let geometry = PageGeometry::new(slots, lanes).unwrap();
                for id in (0..2048).chain(u64::MAX - 2047..=u64::MAX) {
                    let (page, slot) = geometry.locate(id);
                    let block = page ^ (u64::from(slot) % u64::from(lanes));
                    assert_eq!(block * u64::from(slots) + u64::from(slot), id);
                }
            }
        }
        for (slots, lanes) in [(0, 1), (24, 4), (16, 3), (8, 16), (512, 1)] {
            assert!(PageGeometry::new(slots, lanes).is_none());
        }
    }
}
