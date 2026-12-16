//! A set of permissions with an independent enabled bit.

/// Pack a nonempty set of up to seven permissions and an enabled flag.
///
/// Store the result in a `u8` account field. Bits 0 through 6 carry the
/// permission mask. Bit 7 enables the set. Both empty encodings (`0x00`
/// and `0x80`) deny every request, including an empty request.
///
/// Disabling a set retains its bits. Use [`Self::allows`] to authorize an
/// operation. [`Self::flags`] also returns the bits of disabled sets.
///
/// ```
/// use hopper_core::abi::PermissionByte;
/// let paused = PermissionByte::encode(3, false).unwrap();
/// assert_eq!(PermissionByte::flags(paused), 3);
/// assert!(!PermissionByte::allows(paused, 1));
/// let live = PermissionByte::encode(3, true).unwrap();
/// assert!(PermissionByte::allows(live, 3));
/// assert!(!PermissionByte::allows(live, 4));
/// ```
pub struct PermissionByte;

impl PermissionByte {
    const ENABLED: u8 = 0x80;

    /// Reject a zero mask or any mask that uses the enabled bit.
    #[inline(always)]
    pub const fn encode(flags: u8, enabled: bool) -> Result<u8, hopper_runtime::ProgramError> {
        if flags == 0 || flags >= Self::ENABLED {
            return Err(hopper_runtime::ProgramError::InvalidArgument);
        }
        Ok(if enabled {
            flags | Self::ENABLED
        } else {
            flags
        })
    }

    /// Return the stored flags regardless of whether they are enabled.
    #[inline(always)]
    pub const fn flags(byte: u8) -> u8 {
        byte & !Self::ENABLED
    }

    /// An empty set stays disabled even if bit 7 is set.
    #[inline(always)]
    pub const fn enabled(byte: u8) -> bool {
        byte > Self::ENABLED
    }

    /// Require an enabled set and every requested bit. Reject empty or invalid masks.
    #[inline(always)]
    pub const fn allows(byte: u8, required: u8) -> bool {
        required != 0
            && required < Self::ENABLED
            && Self::enabled(byte)
            && byte & required == required
    }
}

#[cfg(kani)]
#[kani::proof]
fn permissions_match_independent_fields() {
    let flags: u8 = kani::any();
    let active: bool = kani::any();
    let required: u8 = kani::any();
    match PermissionByte::encode(flags, active) {
        Ok(byte) => {
            assert!(flags != 0 && flags <= 127);
            assert_eq!(PermissionByte::flags(byte), flags);
            assert_eq!(PermissionByte::enabled(byte), active);
            assert_eq!(
                PermissionByte::allows(byte, required),
                active && required != 0 && flags & required == required
            );
        }
        Err(error) => {
            assert!(flags == 0 || flags > 127);
            assert_eq!(error, hopper_runtime::ProgramError::InvalidArgument);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PermissionByte;

    #[test]
    fn every_nonempty_set_round_trips_with_both_states() {
        for flags in 0..=u8::MAX {
            for enabled in [false, true] {
                let packed = PermissionByte::encode(flags, enabled);
                if !(1..=127).contains(&flags) {
                    assert_eq!(packed, Err(hopper_runtime::ProgramError::InvalidArgument));
                    continue;
                }
                let byte = packed.unwrap();
                assert_eq!(PermissionByte::flags(byte), flags);
                assert_eq!(PermissionByte::enabled(byte), enabled);
            }
        }
    }

    #[test]
    fn all_bit_patterns_and_masks_match_the_permission_rule() {
        for byte in 0..=u8::MAX {
            for mask in 0..=u8::MAX {
                let expected = byte > 128 && mask != 0 && (byte & 127) & mask == mask;
                assert_eq!(
                    PermissionByte::allows(byte, mask),
                    expected,
                    "{byte} {mask}"
                );
            }
        }
    }
}
