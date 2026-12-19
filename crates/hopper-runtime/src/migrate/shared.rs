//! In-place revisions for an address-bound account with a leading bump.
//! The bump selects the revision relative to the creation address. The
//! complete layout ID lives in one shared PDA per origin and revision.
use super::{check_migratable, revision::checked_body, signer_tail::reserved_zero, RevisionBody};
use crate::{
    layout::StoredBump, pda, rent, system::CreateAccountAllowPrefund, AccountView, Address,
    ProgramError, ProgramResult, Ref, Seed, Signer,
};
use core::{marker::PhantomData, mem::size_of};

const DOMAIN: &[u8] = b"hopper:revision:1";
const SUFFIX_LEN: usize = 32 + crate::address::PDA_MARKER.len();

// The unmodified creation byte selects version one. Even parity prevents
// a single flipped bit from selecting any other supported version.
const fn mask(version: u8) -> u8 {
    let index = version - 1;
    index | (((index.count_ones() & 1) as u8) << 7)
}

/// A revision of a PDA created from a layout-bound word and a signer.
///
/// Declare a constant with the original program ID and seed word. Register
/// its full layout ID once, then pass the shared record read-only to
/// [`open`](Self::open). Never expose a way to rewrite or close that record.
/// Every instance keeps its original address, allocation and nonce domain.
/// The leading byte changes meaning, so clients must switch decoders.
#[repr(C)]
pub struct SharedRevision<O, T> {
    // Keep the hash suffix first so sBPF can pass the descriptor's
    // address directly to SHA-256. This struct is never serialized.
    suffix: [u8; SUFFIX_LEN],
    seed: [u8; 32],
    len: u8,
    record: Address,
    tail: [u8; 2],
    bodies: PhantomData<(O, T)>,
}

/// One account from a client snapshot. Fetch the instance and record
/// together to avoid mixing states from different slots.
#[cfg(not(target_os = "solana"))]
#[derive(Clone, Copy)]
pub struct RevisionSnapshot<'a> {
    /// Public key of the account.
    pub address: &'a Address,
    /// Program that owns the bytes.
    pub owner: &'a Address,
    /// Complete account data, including the encoded bump or record ID.
    pub data: &'a [u8],
}

/// A shared revision whose on-chain fingerprint is held under a read
/// borrow. Instance access also proves the original signer and PDA.
pub struct OpenRevision<'a, O, T> {
    spec: &'a SharedRevision<O, T>,
    _record: Ref<'a, [u8]>,
}

impl<O: RevisionBody + StoredBump, T: RevisionBody> SharedRevision<O, T> {
    /// Use in a constant. Supply the original word without its appended ID.
    pub const fn new(program: Address, word: &[u8]) -> Self {
        assert!(
            !word.is_empty() && word.len() <= 24,
            "expected a 1 to 24 byte seed word"
        );
        assert!(
            O::TAG0
                && O::HEADER_IDENTITY
                && O::SEED_PARTS.is_empty()
                && O::TYPE_OFFSET == 0
                && O::SIZE == size_of::<O>()
                && O::BUMP_ABS_OFFSET == 0
                && O::VERSION == 1
                && O::SCHEMA_EPOCH == 1,
            "the origin must be a version-one address-bound account with a leading bump"
        );
        assert!(
            T::VERSION >= 2
                && T::VERSION <= 63
                && T::SCHEMA_EPOCH == 1
                && T::SEED_PARTS.is_empty()
                && size_of::<T>() < O::SIZE,
            "expected a fixed body at version 2 through 63 fitting after the original bump"
        );
        let mut seed = [0; 32];
        let mut i = 0;
        while i < word.len() {
            seed[i] = word[i];
            i += 1;
        }
        let len = i + 8;
        let mut different = false;
        while i < len {
            seed[i] = O::LAYOUT_ID[i - word.len()];
            different |= seed[i] != T::REVISION_ID[i - word.len()];
            i += 1;
        }
        assert!(different, "the new body must have a distinct layout ID");
        // The key excludes T's ID. A conflicting writer at the same
        // version must encounter the existing record, even across builds.
        let (record, bump) = pda::find_program_address_const(
            &[DOMAIN, word, &O::LAYOUT_ID, &[T::VERSION]],
            &program,
        );
        let mut suffix = [0; SUFFIX_LEN];
        let mut j = 0;
        while j < 32 {
            suffix[j] = program.as_array()[j];
            j += 1;
        }
        while j < suffix.len() {
            suffix[j] = crate::address::PDA_MARKER[j - 32];
            j += 1;
        }
        Self {
            suffix,
            seed,
            len: len as u8,
            record,
            tail: [T::VERSION, bump],
            bodies: PhantomData,
        }
    }

    #[cfg(not(target_os = "solana"))]
    #[inline(always)]
    fn program_id(&self) -> Address {
        let mut bytes = [0; 32];
        bytes.copy_from_slice(&self.suffix[..32]);
        Address::new_from_array(bytes)
    }

    #[inline(always)]
    fn program_ref(&self) -> &Address {
        // SAFETY: `suffix` holds the 32-byte program ID at offset 0, and
        // `Address` is `#[repr(transparent)]` over `[u8; 32]` with align 1.
        unsafe { &*(self.suffix.as_ptr().cast::<Address>()) }
    }

    /// Program and the exact layout-bound seed used at creation.
    /// The authority and recovered bump complete the instance PDA seeds.
    #[cfg(not(target_os = "solana"))]
    pub fn origin(&self) -> (Address, &[u8]) {
        (self.program_id(), &self.seed[..self.len as usize])
    }

    /// The only account that can hold this revision's ID.
    pub const fn address(&self) -> Address {
        self.record
    }

    /// Expected contents of the shared record, independent of the
    /// standalone header selected for the new body.
    pub const fn layout_id(&self) -> [u8; 8] {
        T::REVISION_ID
    }

    /// Recover the creation bump for this revision. This alone proves
    /// neither the version nor the address.
    pub const fn creation_bump(&self, stored: u8) -> u8 {
        stored ^ mask(T::VERSION)
    }

    #[inline(always)]
    fn check_key(&self, program: &Address, record: &AccountView<'_>) -> ProgramResult {
        if self.program_ref() != program {
            return Err(ProgramError::IncorrectProgramId);
        }
        if self.record != *record.address() {
            return Err(ProgramError::InvalidSeeds);
        }
        Ok(())
    }

    /// Create the shared eight-byte record with one System Program CPI.
    /// The program chooses which layout may be registered. Authorize the
    /// instruction and include the System Program in its accounts.
    pub fn register(
        &self,
        program: &Address,
        record: &AccountView<'_>,
        payer: &AccountView<'_>,
    ) -> ProgramResult {
        self.check_key(program, record)?;
        payer.require_payer()?;
        record.require_writable()?;
        if record.data_len() != 0 {
            return Err(ProgramError::AccountAlreadyInitialized);
        }
        // Adjacent seeds have no delimiter in the PDA hash. The word
        // and ID fit one seed, and the version and bump fit another.
        let seeds = [
            Seed::from(DOMAIN),
            Seed::from(&self.seed[..self.len as usize]),
            Seed::from(&self.tail),
        ];
        let shortfall =
            rent::pda_funding_shortfall(rent::minimum_balance_once_signed(8)?, record.lamports());
        CreateAccountAllowPrefund {
            to: record,
            funding: Some((payer, shortfall)),
            space: 8,
            owner: program,
        }
        .invoke_signed(&[Signer::from(&seeds)])?;
        record.require_owned_by(program)?;
        let mut data = record.try_borrow_mut()?;
        let slot: &mut [u8; 8] = (&mut *data)
            .try_into()
            .map_err(|_| ProgramError::InvalidAccountData)?;
        *slot = T::REVISION_ID;
        Ok(())
    }

    /// Authenticate the record once for all accounts used by this instruction.
    pub fn open<'a>(
        &'a self,
        program: &Address,
        record: &'a AccountView<'_>,
    ) -> Result<OpenRevision<'a, O, T>, ProgramError> {
        self.check_key(program, record)?;
        record.require_owned_by(program)?;
        let data = record.try_borrow()?;
        if *data != T::REVISION_ID {
            return Err(ProgramError::InvalidAccountData);
        }
        Ok(OpenRevision {
            spec: self,
            _record: data,
        })
    }

    /// Read the current body for one call without mutating the record's
    /// borrow byte. Rejects an exclusively borrowed record and verifies the
    /// same keys, ownership, layout ID, signer and PDA (including off-curve)
    /// as [`open`](Self::open) followed by [`OpenRevision::read`].
    #[inline(always)]
    pub fn read<R>(
        &self,
        program: &Address,
        record: &AccountView<'_>,
        account: &AccountView<'_>,
        signer: &AccountView<'_>,
        f: impl FnOnce(&T) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        self.check_key(program, record)?;
        record.require_owned_by(program)?;
        account.require_owned_by(program)?;
        signer.require_signer()?;
        record.check_borrow()?;
        // SAFETY: `record` is not exclusively borrowed, `account` is only
        // read below, and `f` receives only `&T` with no `AccountView` access.
        let rec_data = unsafe { record.borrow_unchecked() };
        if rec_data != T::REVISION_ID {
            return Err(ProgramError::InvalidAccountData);
        }
        let data = account.try_borrow()?;
        f(self.verified(&data, account.address(), signer.address())?)
    }

    /// Stage and validate a body change in one call without mutating the
    /// record's borrow byte. Rejects an exclusively borrowed record, checks
    /// non-aliasing with `account`, and runs the same write-policy, key,
    /// owner, layout ID, signer and PDA (including off-curve) checks as
    /// [`open`](Self::open) followed by [`OpenRevision::update`].
    #[inline(always)]
    pub fn update(
        &self,
        program: &Address,
        record: &AccountView<'_>,
        account: &AccountView<'_>,
        signer: &AccountView<'_>,
        f: impl FnOnce(&mut T) -> ProgramResult,
    ) -> ProgramResult {
        self.check_key(program, record)?;
        record.require_owned_by(program)?;
        check_migratable(account, program)?;
        signer.require_signer()?;
        record.check_borrow()?;
        if O::SIZE == 8 && account.address() == record.address() {
            return Err(ProgramError::AccountBorrowFailed);
        }
        // SAFETY: `record` is not exclusively borrowed, `account` cannot alias
        // `record` (distinct lengths or checked addresses above), and `f`
        // receives only `&mut T` with no `AccountView` or CPI access.
        let rec_data = unsafe { record.borrow_unchecked() };
        if rec_data != T::REVISION_ID {
            return Err(ProgramError::InvalidAccountData);
        }
        if account.data_len() != O::SIZE {
            return Err(ProgramError::InvalidAccountData);
        }
        crate::write_policy::check_data_mutation(account.address(), 0, O::SIZE as u32)?;
        let mut data = account.try_borrow_mut_ungated()?;
        let mut next = *self.verified(&data, account.address(), signer.address())?;
        f(&mut next)?;
        next.validate_value()?;
        next.check_revision_rules()?;
        data[1..1 + size_of::<T>()].copy_from_slice(crate::bytes_of(&next));
        Ok(())
    }

    /// Convert the original account to revision two in one call without
    /// mutating the record's borrow byte.
    #[inline(always)]
    pub fn migrate_from_origin(
        &self,
        program: &Address,
        record: &AccountView<'_>,
        account: &AccountView<'_>,
        signer: &AccountView<'_>,
        f: impl FnOnce(&O) -> Result<T, ProgramError>,
    ) -> ProgramResult {
        self.check_key(program, record)?;
        record.require_owned_by(program)?;
        check_migratable(account, program)?;
        signer.require_signer()?;
        if T::VERSION != 2 {
            return Err(ProgramError::InvalidAccountData);
        }
        record.check_borrow()?;
        if O::SIZE == 8 && account.address() == record.address() {
            return Err(ProgramError::AccountBorrowFailed);
        }
        // SAFETY: `record` is not exclusively borrowed, `account` cannot alias
        // `record`, and `f` receives only `&O` with no `AccountView` access.
        let rec_data = unsafe { record.borrow_unchecked() };
        if rec_data != T::REVISION_ID {
            return Err(ProgramError::InvalidAccountData);
        }
        if account.data_len() != O::SIZE {
            return Err(ProgramError::InvalidAccountData);
        }
        crate::write_policy::check_data_mutation(account.address(), 0, O::SIZE as u32)?;
        let mut data = account.try_borrow_mut_ungated()?;
        O::validate_header(&data)?;
        self.authenticate(&data, account.address(), signer.address(), 1)?;
        let next = f(checked_body(&data)?)?;
        OpenRevision::<O, T>::commit(&mut data, 1, next)
    }

    #[inline(always)]
    fn authenticate(
        &self,
        data: &[u8],
        account: &Address,
        signer: &Address,
        version: u8,
    ) -> ProgramResult {
        if data.len() != O::SIZE {
            return Err(ProgramError::InvalidAccountData);
        }
        let bump = data[0] ^ mask(version);
        // SHA-256 charges per slice. The signer and bump always occupy
        // 33 adjacent bytes in the creation transcript, even for bump zero.
        let mut authority = [0; 33];
        authority[..32].copy_from_slice(signer.as_array());
        authority[32] = bump;
        let digest =
            crate::crypto::sha256(&[&self.seed[..self.len as usize], &authority, &self.suffix])?;
        #[cold]
        #[inline(never)]
        fn invalid_seeds() -> ProgramResult {
            Err(ProgramError::InvalidSeeds)
        }
        if digest != *account.as_array() {
            return invalid_seeds();
        }
        pda::require_off_curve(account)
    }

    #[inline(always)]
    fn verified<'a>(
        &self,
        data: &'a [u8],
        account: &Address,
        signer: &Address,
    ) -> Result<&'a T, ProgramError> {
        self.authenticate(data, account, signer, T::VERSION)?;
        if !reserved_zero(&data[1 + size_of::<T>()..]) {
            return Err(ProgramError::InvalidAccountData);
        }
        checked_body(&data[1..])
    }

    /// Authenticate a client snapshot using the original authority key.
    /// This proves the address and layout, not a signature.
    #[cfg(not(target_os = "solana"))]
    pub fn decode<'a>(
        &self,
        instance: RevisionSnapshot<'a>,
        authority: &Address,
        record: RevisionSnapshot<'_>,
    ) -> Result<&'a T, ProgramError> {
        if instance.owner != &self.program_id() || record.owner != &self.program_id() {
            return Err(ProgramError::IncorrectProgramId);
        }
        if record.address != &self.record {
            return Err(ProgramError::InvalidSeeds);
        }
        if record.data != T::REVISION_ID {
            return Err(ProgramError::InvalidAccountData);
        }
        self.verified(instance.data, instance.address, authority)
    }
}

impl<O: RevisionBody + StoredBump, T: RevisionBody> OpenRevision<'_, O, T> {
    /// Read the current body while holding both accounts.
    pub fn read<R>(
        &self,
        account: &AccountView<'_>,
        signer: &AccountView<'_>,
        f: impl FnOnce(&T) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        account.require_owned_by(self.spec.program_ref())?;
        signer.require_signer()?;
        let data = account.try_borrow()?;
        f(self
            .spec
            .verified(&data, account.address(), signer.address())?)
    }

    /// Stage a body change and validate it before writing any bytes.
    pub fn update(
        &self,
        account: &AccountView<'_>,
        signer: &AccountView<'_>,
        f: impl FnOnce(&mut T) -> ProgramResult,
    ) -> ProgramResult {
        check_migratable(account, self.spec.program_ref())?;
        signer.require_signer()?;
        let mut data = account.try_borrow_mut()?;
        let mut next = *self
            .spec
            .verified(&data, account.address(), signer.address())?;
        f(&mut next)?;
        next.validate_value()?;
        next.check_revision_rules()?;
        data[1..1 + size_of::<T>()].copy_from_slice(crate::bytes_of(&next));
        Ok(())
    }

    fn commit(data: &mut [u8], previous: u8, next: T) -> ProgramResult {
        next.validate_value()?;
        next.check_revision_rules()?;
        data[1..1 + size_of::<T>()].copy_from_slice(crate::bytes_of(&next));
        data[1 + size_of::<T>()..].fill(0);
        data[0] ^= mask(previous) ^ mask(T::VERSION);
        Ok(())
    }

    /// Convert the original account to revision two. All 256 caller-supplied
    /// bump values use the same derivation as at creation.
    pub fn migrate_from_origin(
        &self,
        account: &AccountView<'_>,
        signer: &AccountView<'_>,
        f: impl FnOnce(&O) -> Result<T, ProgramError>,
    ) -> ProgramResult {
        check_migratable(account, self.spec.program_ref())?;
        signer.require_signer()?;
        if T::VERSION != 2 {
            return Err(ProgramError::InvalidAccountData);
        }
        let mut data = account.try_borrow_mut()?;
        O::validate_header(&data)?;
        self.spec
            .authenticate(&data, account.address(), signer.address(), 1)?;
        let next = f(checked_body(&data)?)?;
        Self::commit(&mut data, 1, next)
    }

    /// Advance one revision. Both records must refer to the same origin.
    pub fn migrate_from<Previous: RevisionBody>(
        &self,
        previous: &OpenRevision<'_, O, Previous>,
        account: &AccountView<'_>,
        signer: &AccountView<'_>,
        f: impl FnOnce(&Previous) -> Result<T, ProgramError>,
    ) -> ProgramResult {
        check_migratable(account, self.spec.program_ref())?;
        signer.require_signer()?;
        if Previous::VERSION.checked_add(1) != Some(T::VERSION)
            || previous.spec.program_ref() != self.spec.program_ref()
            || previous.spec.len != self.spec.len
            || previous.spec.seed != self.spec.seed
            || Previous::REVISION_ID == T::REVISION_ID
        {
            return Err(ProgramError::InvalidAccountData);
        }
        let mut data = account.try_borrow_mut()?;
        let next = f(previous
            .spec
            .verified(&data, account.address(), signer.address())?)?;
        Self::commit(&mut data, Previous::VERSION, next)
    }
}

#[cfg(kani)]
#[kani::proof]
fn every_revision_recovers_one_distinct_nonce() {
    let a: u8 = kani::any();
    let b: u8 = kani::any();
    let bump: u8 = kani::any();
    kani::assume((1..=63).contains(&a) && (1..=63).contains(&b));
    let encoded = bump ^ mask(a);
    assert_eq!(encoded ^ mask(a), bump);
    if a != b {
        assert!((encoded ^ (bump ^ mask(b))).count_ones() >= 2);
    }
}
