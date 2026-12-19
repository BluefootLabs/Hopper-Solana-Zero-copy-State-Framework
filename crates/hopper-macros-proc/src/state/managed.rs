use super::{SeedDecl, StateOptions, SEEDED_DISC};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Expr, ItemStruct, Result};

/// Return whether a stored seed recipe is being bound to its layout.
pub(super) fn select(options: &mut StateOptions, item: &TokenStream) -> Result<bool> {
    if options.tag9
        || options.fixed_header
        || options.epoch8
        || options.epoch16
        || options.compact
        || options.dynamic
        || options.raw_tail
        || options.dynamic_tail.is_some()
        || options.index.is_some()
        || options.schema_epoch != 1
        || options.bind.is_some()
    {
        return Ok(false);
    }
    if let Some(seeds) = &options.seeds {
        if options.disc.is_none()
            && options.version == 1
            && matches!(seeds.first(), Some(SeedDecl::Fixed(_)))
        {
            options.tag9 = true;
            options.tag0 = true;
            return Ok(true);
        }
        return Ok(false);
    }
    let disc = options.disc.unwrap_or(1);
    let small = (1..=7).contains(&disc) && options.version < 8;
    let input: ItemStruct = syn::parse2(item.clone())?;
    if small
        && options.version == 1
        && input
            .fields
            .iter()
            .any(|f| f.attrs.iter().any(|a| a.path().is_ident("bump")))
    {
        options.disc = Some(disc);
        options.tag9 = true;
        options.tag0 = true;
    } else if small
        && options.disc.is_some()
        && (disc | (options.version << 3) | 0x40) != SEEDED_DISC
    {
        options.tag9 = true;
    } else {
        // A number that does not fit beside the version in one byte, or
        // none written: the discriminator and the version keep a byte
        // each and the whole ID follows. Eleven bytes hold everything
        // sixteen did except the two flag bytes, which a fixed layout
        // at the first epoch leaves zero.
        options.epoch8 = true;
    }
    Ok(false)
}

pub(super) fn origin(word: &Expr) -> TokenStream {
    quote! {
        /// The first PDA seed, including this writer's eight-byte identity.
        pub const BOUND_SEED: &'static [u8] =
            &::hopper::__runtime::layout::origin_word::<Self, { (#word).len() + 8 }>(#word);

        /// Verify the full creation recipe using stored seeds and the original
        /// bump. This authenticates the address, not permission to write.
        pub fn verify_origin(
            account: &::hopper::__runtime::AccountView<'_>,
            program_id: &::hopper::__runtime::Address,
            bump: u8,
        ) -> ::hopper::__runtime::ProgramResult {
            ::hopper::__runtime::layout::verify_origin::<Self>(account, program_id, bump)
        }
    }
}
