//! Mollusk 0.18.1 names message v5. Agave 4.5 implements SVMMessage for v6.
//! Keep both ends on the same types until Mollusk depends on v6 directly.

pub use message::{compiled_instruction, LegacyMessage, Message, SanitizedMessage};
