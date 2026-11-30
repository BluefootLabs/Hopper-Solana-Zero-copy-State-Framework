//! A capped serial namespace whose independent issuers never load the root.
#![cfg_attr(target_os = "solana", no_std)]

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

hopper::serial_namespace!(tickets, state = TicketRange, disc = 93);
