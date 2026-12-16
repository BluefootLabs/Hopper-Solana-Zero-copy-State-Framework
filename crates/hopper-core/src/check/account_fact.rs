use super::{InstructionsSysvar, IntrospectedInstruction};
use crate::account::{pod_from_bytes, FixedLayout, Pod};
use core::marker::PhantomData;
use hopper_runtime::{AccountView, Address, ProgramError};

/// What a particular assertion needs from an issuer account after it returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactRole {
    /// The account's contents must remain valid through the consumer.
    State,
    /// Only the address and execution-time signer/writable flags are evidence.
    Identity,
}

/// A trusted instruction whose successful return establishes its typed argument
/// about the ordinary accounts it received. The issuer defines that postcondition.
/// A consumer borrows the argument from the Instructions sysvar while each
/// account carrying state for the assertion stays protected from writes.
pub struct AccountFact<T, const SOURCES: usize, R = ()> {
    program: Address,
    discriminator: &'static [u8],
    roles: R,
    body: PhantomData<T>,
}

/// A contract that assigns an explicit role to every issuer account.
pub type AccountFactWithRoles<T, const N: usize> = AccountFact<T, N, [FactRole; N]>;

impl<T: Pod + FixedLayout, const SOURCES: usize> AccountFact<T, SOURCES> {
    /// Pin the issuer, its discriminator bytes, exact body and account count.
    pub const fn new(program: Address, discriminator: &'static [u8]) -> Self {
        assert!(!discriminator.is_empty());
        Self {
            program,
            discriminator,
            roles: (),
            body: PhantomData,
        }
    }

    /// Declare which roles the assertion still depends on. The issuer's success
    /// contract must establish the asserted result using the stated dependencies.
    /// An identity role says nothing about the account's current contents.
    pub const fn with_roles(self, roles: [FactRole; SOURCES]) -> AccountFactWithRoles<T, SOURCES> {
        AccountFact {
            program: self.program,
            discriminator: self.discriminator,
            roles,
            body: PhantomData,
        }
    }
}

impl<T: Pod + FixedLayout, const SOURCES: usize, M: contract::Roles<SOURCES>>
    AccountFact<T, SOURCES, M>
{
    /// Bind a child assertion to a prior assertion it consumes through the real
    /// Instructions sysvar. `body_offset` locates the parent's little-endian
    /// u16 index in the child's signed body, excluding its discriminator. Use
    /// `core::mem::offset_of!(Body, field)` for a named wire field.
    /// The parent's dependencies stay protected through the final consumer.
    pub const fn derived_from<'a, P>(
        &'a self,
        history_role: usize,
        parent: &'a P,
        body_offset: usize,
    ) -> DerivedAccountFact<'a, T, SOURCES, P, M> {
        assert!(history_role < SOURCES);
        assert!(T::SIZE >= 2 && body_offset <= T::SIZE - 2);
        DerivedAccountFact {
            child: self,
            history_role,
            parent,
            index_offset: self.discriminator.len() + body_offset,
        }
    }

    /// Bind two distinct earlier instructions to separate u16 fields in this
    /// instruction. Offsets are relative to the typed body. Both inputs stay
    /// protected through the final consumer and may have dependencies of their own.
    pub const fn derived_from_both<'a, L, R>(
        &'a self,
        history_role: usize,
        left: (&'a L, usize),
        right: (&'a R, usize),
    ) -> JoinedAccountFact<'a, T, SOURCES, L, R, M> {
        let first = self.derived_from(history_role, left.0, left.1);
        assert!(right.1 <= T::SIZE - 2 && left.1.abs_diff(right.1) >= 2);
        JoinedAccountFact {
            first,
            second: right.0,
            second_offset: self.discriminator.len() + right.1,
        }
    }

    /// Read a prior top-level assertion. The issuer must validate the entire
    /// statement on success, including any relationships among its inputs.
    /// Inspect subject identities or signer grants in the callback when required.
    /// This can run inside a CPI because the check covers the consumer's entire
    /// outer instruction, including every account it could forward to a callee.
    #[inline(always)]
    pub fn with<R>(
        &self,
        instructions: &AccountView<'_>,
        at: u16,
        consume: impl FnOnce(&T, &IntrospectedInstruction<'_>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        read(self, instructions, at, consume)
    }

    // These contracts are normally constants. Specialize the account loop for
    // their declared roles and history slot at each on-chain use.
    #[inline(always)]
    fn checked<'data, const HAS_PARENT: bool>(
        &self,
        history: &InstructionsSysvar<'data>,
        at: u16,
        before: u16,
        through: u16,
        history_role: usize,
    ) -> Result<(&'data T, IntrospectedInstruction<'data>), ProgramError> {
        if at >= before {
            return Err(ProgramError::InvalidArgument);
        }
        let issuer = history.instruction(at)?;
        if issuer.program_id() != self.program {
            return Err(ProgramError::IncorrectProgramId);
        }
        let body = issuer
            .instruction_data()
            .strip_prefix(self.discriminator)
            .ok_or(ProgramError::InvalidInstructionData)?;
        if body.len() != T::SIZE || issuer.account_count() != SOURCES {
            return Err(ProgramError::InvalidInstructionData);
        }

        // Agave records message-wide privileges on each top-level account meta.
        // Only sources granted a write somewhere in this transaction need scanning.
        let mut watched = [&[][..]; SOURCES];
        let mut count = 0;
        let sysvar = hopper_runtime::__hopper_native::sysvar::INSTRUCTIONS_ID;
        for (index, meta) in metas(&issuer).enumerate() {
            let key = &meta[1..];
            // Most ordinary addresses differ at the first byte. Avoid a
            // 32-byte comparison on each such account in the common leaf path.
            let is_history = key[0] == sysvar.as_array()[0] && key == sysvar.as_array();
            if HAS_PARENT && index == history_role {
                if !is_history {
                    return Err(ProgramError::UnsupportedSysvar);
                }
                continue;
            }
            // The runtime updates this account itself between instructions.
            if is_history {
                return Err(ProgramError::InvalidArgument);
            }
            if self.roles.role(index) == FactRole::State && meta[0] & 2 != 0 {
                watched[count] = key;
                count += 1;
            }
        }
        if count > 0 {
            for index in at + 1..=through {
                let ix = history.instruction(index)?;
                if metas(&ix).any(|meta| {
                    let key = &meta[1..];
                    meta[0] & 2 != 0 && watched[..count].contains(&key)
                }) {
                    return Err(ProgramError::InvalidAccountData);
                }
            }
        }
        let value = pod_from_bytes::<T>(body)?;
        value.validate_value()?;
        Ok((value, issuer))
    }
}

impl<T: Pod + FixedLayout, const N: usize, M: contract::Roles<N>> AccountFact<T, N, M> {
    /// Require two distinct executions of one review contract over exactly the
    /// same earlier instruction. Check the shared origin and its ancestors once.
    pub const fn reviewed_together<'a, U, const K: usize, P, V>(
        &'a self,
        history_role: usize,
        review: &'a DerivedAccountFact<'a, U, K, P, V>,
        offsets: [usize; 2],
    ) -> CommonOriginFact<'a, T, N, U, K, P, V, M> {
        CommonOriginFact(self.derived_from_both(
            history_role,
            (review, offsets[0]),
            (review, offsets[1]),
        ))
    }
}

/// A child instruction and the contract for the parent named in its signed body.
/// A parent may itself be a derived account fact.
pub struct DerivedAccountFact<'a, T, const SOURCES: usize, P, M = ()> {
    child: &'a AccountFact<T, SOURCES, M>,
    history_role: usize,
    parent: &'a P,
    index_offset: usize,
}

/// A decision requiring two earlier verified instructions in declared order.
pub struct JoinedAccountFact<'a, T, const N: usize, L, R, M = ()> {
    first: DerivedAccountFact<'a, T, N, L, M>,
    second: &'a R,
    second_offset: usize,
}

/// A contract for two separate reviews of one signed origin.
pub struct CommonOriginFact<'a, T, const N: usize, U, const K: usize, P, V = (), M = ()>(
    ReviewJoin<'a, T, N, U, K, P, V, M>,
);

/// Both review instructions and the single verified origin they name.
#[non_exhaustive]
pub struct VerifiedReviews<'d, U, O> {
    pub left: VerifiedAccountFact<'d, U>,
    pub right: VerifiedAccountFact<'d, U>,
    pub origin: O,
}

type ReviewJoin<'a, T, const N: usize, U, const K: usize, P, V, M> = JoinedAccountFact<
    'a,
    T,
    N,
    DerivedAccountFact<'a, U, K, P, V>,
    DerivedAccountFact<'a, U, K, P, V>,
    M,
>;

impl<
        T: Pod + FixedLayout + 'static,
        const N: usize,
        U: Pod + FixedLayout + 'static,
        const K: usize,
        P: contract::ReadChain,
        V: contract::Roles<K>,
        M: contract::Roles<N>,
    > CommonOriginFact<'_, T, N, U, K, P, V, M>
{
    /// In a later program, follow the decision back to both reviews and their shared origin.
    #[inline(always)]
    pub fn with_chain<O>(
        &self,
        instructions: &AccountView<'_>,
        at: u16,
        consume: impl for<'d> FnOnce(
            VerifiedAccountFact<'d, T, VerifiedReviews<'d, U, P::Chain<'d>>>,
        ) -> Result<O, ProgramError>,
    ) -> Result<O, ProgramError> {
        let data = borrow_history(instructions)?;
        let history = InstructionsSysvar::new(&data);
        let current = history.current_index()?;
        let checked = contract::ReadChain::chain(self, &history, at, current, current)?;
        consume(checked)
    }
    /// Borrow the reviews and their common origin from the indices in the handler body.
    #[inline(always)]
    pub fn with_inputs<O>(
        &self,
        instructions: &AccountView<'_>,
        body: &T,
        consume: impl for<'d> FnOnce(VerifiedReviews<'d, U, P::Chain<'d>>) -> Result<O, ProgramError>,
    ) -> Result<O, ProgramError> {
        body.validate_value()?;
        let data = borrow_history(instructions)?;
        let history = InstructionsSysvar::new(&data);
        let current = history.current_index()?;
        let [left, right] = self.0.indices(body);
        let reviews = self.reviews(&history, left, right, current, current)?;
        consume(reviews)
    }

    #[inline(always)]
    fn reviews<'d>(
        &self,
        history: &InstructionsSysvar<'d>,
        left: u16,
        right: u16,
        before: u16,
        through: u16,
    ) -> Result<VerifiedReviews<'d, U, P::Chain<'d>>, ProgramError> {
        if left == right {
            return Err(ProgramError::InvalidArgument);
        }
        // reviewed_together takes one review declaration, so both sides have
        // exactly the same origin contract even when their policy accounts differ.
        let review = self.0.first.parent;
        let (a, a_ix, a_origin) = review.child_and_index(history, left, before, through)?;
        let (b, b_ix, b_origin) = review.child_and_index(history, right, before, through)?;
        if a_origin != b_origin {
            return Err(ProgramError::InvalidArgument);
        }
        let origin = review
            .parent
            .chain(history, a_origin, left.min(right), through)?;
        Ok(VerifiedReviews {
            left: VerifiedAccountFact {
                body: a,
                issuer: a_ix,
                parent: (),
            },
            right: VerifiedAccountFact {
                body: b,
                issuer: b_ix,
                parent: (),
            },
            origin,
        })
    }
}

impl<
        T: Pod + FixedLayout + 'static,
        const N: usize,
        U: Pod + FixedLayout + 'static,
        const K: usize,
        P: contract::ReadChain,
        V: contract::Roles<K>,
        M: contract::Roles<N>,
    > contract::ReadChain for CommonOriginFact<'_, T, N, U, K, P, V, M>
{
    type Chain<'d> = VerifiedAccountFact<'d, T, VerifiedReviews<'d, U, P::Chain<'d>>>;
    #[inline(always)]
    fn chain<'d>(
        &self,
        history: &InstructionsSysvar<'d>,
        at: u16,
        before: u16,
        through: u16,
    ) -> Result<Self::Chain<'d>, ProgramError> {
        let (body, issuer, left) = self.0.first.child_and_index(history, at, before, through)?;
        let right = self.0.second_index(&issuer);
        let parent = self.reviews(history, left, right, at, through)?;
        Ok(VerifiedAccountFact {
            body,
            issuer,
            parent,
        })
    }
}

impl<
        T: Pod + FixedLayout + 'static,
        const N: usize,
        U: Pod + FixedLayout + 'static,
        const K: usize,
        P: contract::ReadChain,
        V: contract::Roles<K>,
        M: contract::Roles<N>,
    > contract::ReadFact for CommonOriginFact<'_, T, N, U, K, P, V, M>
{
    type Body = T;
    #[inline(always)]
    fn check<'d>(
        &self,
        history: &InstructionsSysvar<'d>,
        at: u16,
        before: u16,
        through: u16,
    ) -> Result<(&'d T, IntrospectedInstruction<'d>), ProgramError> {
        let checked = contract::ReadChain::chain(self, history, at, before, through)?;
        Ok((checked.body, checked.issuer))
    }
}

impl<
        T: Pod + FixedLayout + 'static,
        const N: usize,
        L: contract::ReadChain,
        R: contract::ReadChain,
        M: contract::Roles<N>,
    > JoinedAccountFact<'_, T, N, L, R, M>
{
    /// In the issuing handler, pass the borrowed instruction body. Read both
    /// signed indices at the same declared offsets a later observer will use.
    /// Applications still bind subjects and enforce the relationship between inputs.
    #[inline(always)]
    pub fn with_inputs<O>(
        &self,
        instructions: &AccountView<'_>,
        body: &T,
        consume: impl for<'d> FnOnce(L::Chain<'d>, R::Chain<'d>) -> Result<O, ProgramError>,
    ) -> Result<O, ProgramError> {
        body.validate_value()?;
        let data = borrow_history(instructions)?;
        let history = InstructionsSysvar::new(&data);
        let current = history.current_index()?;
        let [left, right] = self.indices(body);
        let (a, b) = self.inputs(&history, left, right, current, current)?;
        consume(a, b)
    }

    #[inline(always)]
    fn indices(&self, body: &T) -> [u16; 2] {
        let bytes = crate::account::pod_bytes(body);
        let tag_len = self.first.child.discriminator.len();
        let index = |offset: usize| {
            let start = offset - tag_len;
            u16::from_le_bytes([bytes[start], bytes[start + 1]])
        };
        [index(self.first.index_offset), index(self.second_offset)]
    }

    #[inline(always)]
    fn second_index(&self, issuer: &IntrospectedInstruction<'_>) -> u16 {
        let data = issuer.instruction_data();
        u16::from_le_bytes([data[self.second_offset], data[self.second_offset + 1]])
    }

    /// In a later program, borrow the decision and both original branches.
    #[inline(always)]
    pub fn with_chain<O>(
        &self,
        instructions: &AccountView<'_>,
        at: u16,
        consume: impl for<'d> FnOnce(
            VerifiedAccountFact<'d, T, (L::Chain<'d>, R::Chain<'d>)>,
        ) -> Result<O, ProgramError>,
    ) -> Result<O, ProgramError> {
        let data = borrow_history(instructions)?;
        let history = InstructionsSysvar::new(&data);
        let current = history.current_index()?;
        let step = contract::ReadChain::chain(self, &history, at, current, current)?;
        consume(step)
    }

    #[inline(always)]
    fn inputs<'d>(
        &self,
        history: &InstructionsSysvar<'d>,
        left: u16,
        right: u16,
        before: u16,
        through: u16,
    ) -> Result<(L::Chain<'d>, R::Chain<'d>), ProgramError> {
        if left == right {
            return Err(ProgramError::InvalidArgument);
        }
        Ok((
            self.first.parent.chain(history, left, before, through)?,
            self.second.chain(history, right, before, through)?,
        ))
    }
}

impl<
        T: Pod + FixedLayout + 'static,
        const N: usize,
        L: contract::ReadChain,
        R: contract::ReadChain,
        M: contract::Roles<N>,
    > contract::ReadChain for JoinedAccountFact<'_, T, N, L, R, M>
{
    type Chain<'d> = VerifiedAccountFact<'d, T, (L::Chain<'d>, R::Chain<'d>)>;
    #[inline(always)]
    fn chain<'d>(
        &self,
        history: &InstructionsSysvar<'d>,
        at: u16,
        before: u16,
        through: u16,
    ) -> Result<Self::Chain<'d>, ProgramError> {
        let (body, issuer, left) = self.first.child_and_index(history, at, before, through)?;
        let right = self.second_index(&issuer);
        let parent = self.inputs(history, left, right, at, through)?;
        Ok(VerifiedAccountFact {
            body,
            issuer,
            parent,
        })
    }
}

impl<
        T: Pod + FixedLayout + 'static,
        const N: usize,
        L: contract::ReadChain,
        R: contract::ReadChain,
        M: contract::Roles<N>,
    > contract::ReadFact for JoinedAccountFact<'_, T, N, L, R, M>
{
    type Body = T;
    #[inline(always)]
    fn check<'d>(
        &self,
        history: &InstructionsSysvar<'d>,
        at: u16,
        before: u16,
        through: u16,
    ) -> Result<(&'d T, IntrospectedInstruction<'d>), ProgramError> {
        let result = contract::ReadChain::chain(self, history, at, before, through)?;
        Ok((result.body, result.issuer))
    }
}

/// An instruction and its borrowed, validated body. For a derived contract,
/// `parent` is the verified step selected by this instruction's signed index.
#[non_exhaustive]
pub struct VerifiedAccountFact<'data, T, P = ()> {
    /// Typed arguments borrowed directly from the signed instruction.
    pub body: &'data T,
    /// The issuer instruction, including its account identities and grants.
    pub issuer: IntrospectedInstruction<'data>,
    /// The earlier verified step, or `()` at the origin.
    pub parent: P,
}

impl<T: Pod + FixedLayout, const N: usize, P: contract::ReadFact, M: contract::Roles<N>>
    DerivedAccountFact<'_, T, N, P, M>
{
    /// Borrow the child's result after checking its full chain of dependencies.
    #[inline(always)]
    pub fn with<R>(
        &self,
        instructions: &AccountView<'_>,
        at: u16,
        consume: impl FnOnce(&T, &IntrospectedInstruction<'_>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        read(self, instructions, at, consume)
    }

    #[inline(always)]
    fn child_and_index<'data>(
        &self,
        history: &InstructionsSysvar<'data>,
        at: u16,
        before: u16,
        through: u16,
    ) -> Result<(&'data T, IntrospectedInstruction<'data>, u16), ProgramError> {
        let (body, issuer) =
            self.child
                .checked::<true>(history, at, before, through, self.history_role)?;
        let bytes = issuer.instruction_data();
        let index = u16::from_le_bytes([bytes[self.index_offset], bytes[self.index_offset + 1]]);
        Ok((body, issuer, index))
    }
}

impl<
        T: Pod + FixedLayout + 'static,
        const N: usize,
        P: contract::ReadChain,
        M: contract::Roles<N>,
    > DerivedAccountFact<'_, T, N, P, M>
{
    /// Visit every checked body and its issuer by reference. Each parent comes
    /// from the actual signed index and stays protected through this invocation.
    #[inline(always)]
    pub fn with_chain<R>(
        &self,
        instructions: &AccountView<'_>,
        at: u16,
        consume: impl for<'d> FnOnce(
            VerifiedAccountFact<'d, T, P::Chain<'d>>,
        ) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        let data = borrow_history(instructions)?;
        let history = InstructionsSysvar::new(&data);
        let current = history.current_index()?;
        let chain = contract::ReadChain::chain(self, &history, at, current, current)?;
        consume(chain)
    }
}

// Only the authenticated entry point below constructs a verification interval.
// Each parent must precede its child. All levels share the same final boundary.
mod contract {
    use super::*;
    pub trait Roles<const N: usize> {
        fn role(&self, index: usize) -> FactRole;
    }
    impl<const N: usize> Roles<N> for () {
        #[inline(always)]
        fn role(&self, _: usize) -> FactRole {
            FactRole::State
        }
    }
    impl<const N: usize> Roles<N> for [FactRole; N] {
        #[inline(always)]
        fn role(&self, index: usize) -> FactRole {
            self[index]
        }
    }
    pub trait ReadFact {
        type Body;
        fn check<'data>(
            &self,
            history: &InstructionsSysvar<'data>,
            at: u16,
            before: u16,
            through: u16,
        ) -> Result<(&'data Self::Body, IntrospectedInstruction<'data>), ProgramError>;
    }
    pub trait ReadChain: ReadFact {
        type Chain<'data>;
        fn chain<'data>(
            &self,
            history: &InstructionsSysvar<'data>,
            at: u16,
            before: u16,
            through: u16,
        ) -> Result<Self::Chain<'data>, ProgramError>;
    }
}

impl<T: Pod + FixedLayout, const N: usize, M: contract::Roles<N>> contract::ReadFact
    for AccountFact<T, N, M>
{
    type Body = T;
    #[inline(always)]
    fn check<'data>(
        &self,
        history: &InstructionsSysvar<'data>,
        at: u16,
        before: u16,
        through: u16,
    ) -> Result<(&'data T, IntrospectedInstruction<'data>), ProgramError> {
        self.checked::<false>(history, at, before, through, 0)
    }
}

impl<T: Pod + FixedLayout, const N: usize, P: contract::ReadFact, M: contract::Roles<N>>
    contract::ReadFact for DerivedAccountFact<'_, T, N, P, M>
{
    type Body = T;
    #[inline(always)]
    fn check<'data>(
        &self,
        history: &InstructionsSysvar<'data>,
        at: u16,
        before: u16,
        through: u16,
    ) -> Result<(&'data T, IntrospectedInstruction<'data>), ProgramError> {
        let (value, issuer, index) = self.child_and_index(history, at, before, through)?;
        self.parent.check(history, index, at, through)?;
        Ok((value, issuer))
    }
}

impl<T: Pod + FixedLayout + 'static, const N: usize, M: contract::Roles<N>> contract::ReadChain
    for AccountFact<T, N, M>
{
    type Chain<'d> = VerifiedAccountFact<'d, T>;
    #[inline(always)]
    fn chain<'d>(
        &self,
        history: &InstructionsSysvar<'d>,
        at: u16,
        before: u16,
        through: u16,
    ) -> Result<Self::Chain<'d>, ProgramError> {
        let (body, issuer) = self.checked::<false>(history, at, before, through, 0)?;
        Ok(VerifiedAccountFact {
            body,
            issuer,
            parent: (),
        })
    }
}

impl<
        T: Pod + FixedLayout + 'static,
        const N: usize,
        P: contract::ReadChain,
        M: contract::Roles<N>,
    > contract::ReadChain for DerivedAccountFact<'_, T, N, P, M>
{
    type Chain<'d> = VerifiedAccountFact<'d, T, P::Chain<'d>>;
    #[inline(always)]
    fn chain<'d>(
        &self,
        history: &InstructionsSysvar<'d>,
        at: u16,
        before: u16,
        through: u16,
    ) -> Result<Self::Chain<'d>, ProgramError> {
        let (body, issuer, index) = self.child_and_index(history, at, before, through)?;
        let parent = self.parent.chain(history, index, at, through)?;
        Ok(VerifiedAccountFact {
            body,
            issuer,
            parent,
        })
    }
}

#[inline(always)]
fn read<F: contract::ReadFact, R>(
    fact: &F,
    instructions: &AccountView<'_>,
    at: u16,
    consume: impl FnOnce(&F::Body, &IntrospectedInstruction<'_>) -> Result<R, ProgramError>,
) -> Result<R, ProgramError> {
    let data = borrow_history(instructions)?;
    let history = InstructionsSysvar::new(&data);
    let current = history.current_index()?;
    let (value, issuer) = fact.check(&history, at, current, current)?;
    consume(value, &issuer)
}

#[inline(always)]
pub(super) fn borrow_history<'a>(
    instructions: &'a AccountView<'_>,
) -> Result<hopper_runtime::Ref<'a, [u8]>, ProgramError> {
    if instructions.address().as_array()
        != hopper_runtime::__hopper_native::sysvar::INSTRUCTIONS_ID.as_array()
    {
        return Err(ProgramError::UnsupportedSysvar);
    }
    instructions.try_borrow()
}

// instruction_layout validated the complete sequence of 33-byte account metas.
pub(super) fn metas<'a>(ix: &IntrospectedInstruction<'a>) -> core::slice::Iter<'a, [u8; 33]> {
    ix.data[ix.accounts_offset..ix.program_id_offset]
        .as_chunks::<33>()
        .0
        .iter()
}

/// Host-side export used by `program_manifest!` to give clients the on-chain
/// contract in child-to-parent order.
#[cfg(not(target_os = "solana"))]
pub trait DescribeAccountFact {
    /// Visit the JSON representation of each step without allocating.
    fn visit_steps(&self, visit: &mut dyn FnMut(&dyn core::fmt::Display));
}

#[cfg(not(target_os = "solana"))]
struct WireJson<'a>(&'a hopper_runtime::__hopper_native::pod::WireShape);

#[cfg(not(target_os = "solana"))]
impl core::fmt::Display for WireJson<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        use core::fmt::Write;
        use hopper_runtime::__hopper_native::pod::WireShape;
        fn string(f: &mut core::fmt::Formatter<'_>, name: &str) -> core::fmt::Result {
            f.write_char('"')?;
            for c in name.chars() {
                match c {
                    '"' | '\\' => {
                        f.write_char('\\')?;
                        f.write_char(c)?;
                    }
                    '\0'..='\u{1f}' => write!(f, "\\u{:04x}", c as u32)?,
                    _ => f.write_char(c)?,
                }
            }
            f.write_char('"')
        }
        match self.0 {
            WireShape::Opaque => Err(core::fmt::Error),
            WireShape::Atom(name) => string(f, name),
            WireShape::Array(element, len) => {
                write!(f, "{{\"array\":{},\"len\":{len}}}", WireJson(element))
            }
            WireShape::Fields(fields) => {
                f.write_str("{\"fields\":[")?;
                for (i, (name, ty)) in fields.iter().enumerate() {
                    if i != 0 {
                        f.write_char(',')?;
                    }
                    f.write_str("{\"name\":")?;
                    string(f, name)?;
                    write!(f, ",\"type\":{}}}", WireJson(ty))?;
                }
                f.write_str("]}")
            }
        }
    }
}

#[cfg(not(target_os = "solana"))]
struct Step<'a, T, const N: usize, M>(
    &'a AccountFact<T, N, M>,
    Option<(usize, usize)>,
    Option<usize>,
    bool,
);

#[cfg(not(target_os = "solana"))]
impl<T: Pod + FixedLayout, const N: usize, M: contract::Roles<N>> core::fmt::Display
    for Step<'_, T, N, M>
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Self(fact, parent, second, same_origin) = self;
        write!(
            f,
            "{{\"program\":{:?},\"discriminator\":{:?},\"bodySize\":{},\"roles\":[",
            fact.program.as_array(),
            fact.discriminator,
            T::SIZE
        )?;
        for i in 0..N {
            if i != 0 {
                f.write_str(",")?;
            }
            f.write_str(match fact.roles.role(i) {
                FactRole::State => "\"state\"",
                FactRole::Identity => "\"identity\"",
            })?;
        }
        f.write_str("]")?;
        if T::WIRE_SHAPE.is_portable() {
            write!(f, ",\"bodyLayout\":{}", WireJson(&T::WIRE_SHAPE))?;
        }
        if let Some((role, offset)) = parent {
            write!(
                f,
                ",\"parent\":{{\"historyRole\":{role},\"indexOffset\":{offset}}}"
            )?;
        }
        if let Some(offset) = second {
            write!(f, ",\"secondParentOffset\":{offset}")?;
        }
        if *same_origin {
            f.write_str(",\"sameOrigin\":true")?;
        }
        f.write_str("}")
    }
}

#[cfg(not(target_os = "solana"))]
impl<T: Pod + FixedLayout, const N: usize, M: contract::Roles<N>> DescribeAccountFact
    for AccountFact<T, N, M>
{
    fn visit_steps(&self, visit: &mut dyn FnMut(&dyn core::fmt::Display)) {
        visit(&Step(self, None, None, false));
    }
}

#[cfg(not(target_os = "solana"))]
impl<T: Pod + FixedLayout, const N: usize, P: DescribeAccountFact, M: contract::Roles<N>>
    DescribeAccountFact for DerivedAccountFact<'_, T, N, P, M>
{
    fn visit_steps(&self, visit: &mut dyn FnMut(&dyn core::fmt::Display)) {
        visit(&Step(
            self.child,
            Some((self.history_role, self.index_offset)),
            None,
            false,
        ));
        self.parent.visit_steps(visit);
    }
}

#[cfg(not(target_os = "solana"))]
impl<
        T: Pod + FixedLayout,
        const N: usize,
        L: DescribeAccountFact,
        R: DescribeAccountFact,
        M: contract::Roles<N>,
    > DescribeAccountFact for JoinedAccountFact<'_, T, N, L, R, M>
{
    fn visit_steps(&self, visit: &mut dyn FnMut(&dyn core::fmt::Display)) {
        visit(&Step(
            self.first.child,
            Some((self.first.history_role, self.first.index_offset)),
            Some(self.second_offset),
            false,
        ));
        self.first.parent.visit_steps(visit);
        self.second.visit_steps(visit);
    }
}

#[cfg(not(target_os = "solana"))]
impl<
        T: Pod + FixedLayout,
        const N: usize,
        U: Pod + FixedLayout,
        const K: usize,
        P: DescribeAccountFact,
        V: contract::Roles<K>,
        M: contract::Roles<N>,
    > DescribeAccountFact for CommonOriginFact<'_, T, N, U, K, P, V, M>
{
    fn visit_steps(&self, visit: &mut dyn FnMut(&dyn core::fmt::Display)) {
        let join = &self.0;
        visit(&Step(
            join.first.child,
            Some((join.first.history_role, join.first.index_offset)),
            Some(join.second_offset),
            true,
        ));
        join.first.parent.visit_steps(visit);
        join.second.visit_steps(visit);
    }
}
