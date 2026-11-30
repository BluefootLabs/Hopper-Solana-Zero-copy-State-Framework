#![cfg_attr(target_os = "solana", no_std)]

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

hopper::once_namespace!(redemption, book = NonceBook(94), page = NoncePage(95));
