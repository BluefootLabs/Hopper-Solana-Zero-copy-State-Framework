//! # Layout fingerprint verification
//!
//! Before a client decodes an account, it should verify that the account
//! header's `layout_id` matches the fingerprint the client was compiled
//! against. This prevents the classic "program was redeployed with a new
//! layout and my client silently misparsed the bytes" bug class.
//!
//! Headered layouts store all eight bytes at the declared offset. For
//! headerless layouts, check exact length, the final tag if present,
//! and the signing bump when the layout keeps one.
//! The raw reader assumes a 16- or 12-byte header.

use hopper_schema::{LayoutManifest, ProgramIdl};

/// Fingerprint offset for the 16- and 12-byte headers.
pub const LAYOUT_ID_OFFSET: usize = 4;

/// Result of running a fingerprint check against some account bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FingerprintCheck {
    /// Bytes matched the expected layout_id.
    Match,
    /// Bytes decoded but the layout_id differs.
    Mismatch {
        /// Expected fingerprint (from manifest).
        expected: [u8; 8],
        /// Fingerprint actually on-chain.
        actual: [u8; 8],
    },
}

/// Error surface for fingerprint operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FingerprintError {
    /// Account bytes too short to contain the entire layout ID.
    TooShort,
    /// No matching layout manifest for the supplied name.
    UnknownLayout,
}

/// Read a fingerprint at byte 4. For `header11` use [`check_against_layout`].
///
/// Returns `Err(TooShort)` if there aren't at least 12 bytes.
pub fn read_layout_id(bytes: &[u8]) -> Result<[u8; 8], FingerprintError> {
    read_at(bytes, LAYOUT_ID_OFFSET)
}

fn read_at(bytes: &[u8], offset: usize) -> Result<[u8; 8], FingerprintError> {
    bytes
        .get(offset..offset + 8)
        .and_then(|id| id.try_into().ok())
        .ok_or(FingerprintError::TooShort)
}

/// Check a raw account blob against a specific `LayoutManifest`.
///
/// A layout with no header stores no fingerprint. Its account matches
/// when it has the layout's exact length and, if the layout stores its
/// seeds, closes with the layout's final tag. A retained signing bump
/// must be nonzero. On a mismatch `actual`
/// holds the account's last byte followed by zeros.
pub fn check_against_layout(
    bytes: &[u8],
    layout: &LayoutManifest,
) -> Result<FingerprintCheck, FingerprintError> {
    if layout.has_tag0() {
        if bytes.len() < layout.total_size {
            return Err(FingerprintError::TooShort);
        }
        return Ok(if layout.matches_tag0(bytes) {
            FingerprintCheck::Match
        } else {
            let mut actual = [0u8; 8];
            actual[0] = bytes.last().copied().unwrap_or(0);
            FingerprintCheck::Mismatch {
                expected: layout.layout_id,
                actual,
            }
        });
    }
    let actual = read_at(bytes, layout.layout_id_offset())?;
    if actual == layout.layout_id {
        Ok(FingerprintCheck::Match)
    } else {
        Ok(FingerprintCheck::Mismatch {
            expected: layout.layout_id,
            actual,
        })
    }
}

/// Check a raw account blob against the layout with the given name in the
/// supplied `ProgramIdl`.
pub fn check_in_idl(
    bytes: &[u8],
    idl: &ProgramIdl,
    layout_name: &str,
) -> Result<FingerprintCheck, FingerprintError> {
    let layout = idl
        .find_account(layout_name)
        .ok_or(FingerprintError::UnknownLayout)?;
    check_against_layout(bytes, layout)
}

/// Identify which layout in a `ProgramIdl` a blob belongs to by fingerprint.
/// Returns `None` if no layout matches. A layout with no header is
/// named by its length and final tag, and only when one layout fits.
pub fn identify_in_idl<'a>(bytes: &[u8], idl: &'a ProgramIdl) -> Option<&'a LayoutManifest> {
    idl.accounts
        .iter()
        .find(|layout| {
            !layout.has_tag0() && read_at(bytes, layout.layout_id_offset()) == Ok(layout.layout_id)
        })
        .or_else(|| {
            hopper_schema::identify_account(bytes, idl.accounts)
                .map(|(_, layout)| layout)
                .filter(|layout| layout.has_tag0())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hopper_schema::FieldDescriptor;

    const SAMPLE_ID: [u8; 8] = [9, 8, 7, 6, 5, 4, 3, 2];

    fn mk_manifest() -> LayoutManifest {
        LayoutManifest {
            name: "Vault",
            disc: 7,
            version: 1,
            layout_id: SAMPLE_ID,
            total_size: 80,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[] as &[FieldDescriptor],
        }
    }

    fn mk_bytes(id: [u8; 8]) -> [u8; 32] {
        let mut b = [0u8; 32];
        b[0] = 7; // disc
        b[1] = 1; // version
        b[LAYOUT_ID_OFFSET..LAYOUT_ID_OFFSET + 8].copy_from_slice(&id);
        b
    }

    #[test]
    fn short_fingerprint_stops_before_the_first_field() {
        const LAYOUT: LayoutManifest = LayoutManifest {
            name: "Short",
            disc: 7,
            version: 1,
            layout_id: SAMPLE_ID,
            total_size: 12,
            has_dynamic_tail: false,
            field_count: 1,
            fields: &[FieldDescriptor {
                name: "bump",
                canonical_type: "u8",
                size: 1,
                offset: 11,
                intent: hopper_schema::FieldIntent::Bump,
                kind: hopper_schema::ArgKind::Undeclared,
            }],
        };
        let idl = ProgramIdl {
            accounts: &[
                LayoutManifest {
                    name: "Wide",
                    fields: &[],
                    field_count: 0,
                    total_size: 16,
                    ..LAYOUT
                },
                LAYOUT,
            ],
            ..ProgramIdl::empty()
        };
        let mut bytes = LAYOUT.header_prefix();
        bytes[11] = 253;
        assert_eq!(identify_in_idl(&bytes[..11], &idl).unwrap().name, "Short");
        assert_eq!(
            check_in_idl(&bytes, &idl, "Short"),
            Ok(FingerprintCheck::Match)
        );
        assert_eq!(
            check_against_layout(&bytes[..10], &LAYOUT),
            Err(FingerprintError::TooShort)
        );
        let reader = crate::SegmentReader::new(&bytes, &LAYOUT).unwrap();
        assert_eq!(reader.layout_id(), SAMPLE_ID);
        assert_eq!(reader.read_u8("bump").unwrap(), 253);
        for i in 3..11 {
            bytes[i] ^= 1;
            assert!(identify_in_idl(&bytes, &idl).is_none());
            assert!(matches!(
                crate::SegmentReader::new(&bytes, &LAYOUT),
                Err(crate::ReaderError::LayoutMismatch { .. })
            ));
            bytes[i] ^= 1;
        }
    }

    #[test]
    fn matches_when_equal() {
        let bytes = mk_bytes(SAMPLE_ID);
        let layout = mk_manifest();
        assert_eq!(
            check_against_layout(&bytes, &layout).unwrap(),
            FingerprintCheck::Match
        );
    }

    #[test]
    fn reports_mismatch_with_actual() {
        let other = [1, 1, 1, 1, 1, 1, 1, 1];
        let bytes = mk_bytes(other);
        let layout = mk_manifest();
        let check = check_against_layout(&bytes, &layout).unwrap();
        assert_eq!(
            check,
            FingerprintCheck::Mismatch {
                expected: SAMPLE_ID,
                actual: other,
            }
        );
    }

    #[test]
    fn too_short_returns_error() {
        let bytes = [0u8; 6];
        let layout = mk_manifest();
        assert_eq!(
            check_against_layout(&bytes, &layout),
            Err(FingerprintError::TooShort)
        );
    }
}
