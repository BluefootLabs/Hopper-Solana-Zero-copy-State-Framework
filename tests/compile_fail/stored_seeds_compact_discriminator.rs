//! A compact layout cannot take the discriminator of the layouts that
//! declare seeds: a compact account is its discriminator and then whatever a
//! handler writes, so with that byte it could spell out the header of an
//! account created at seeds it never had. The refusal is a constant of the
//! build, which the `legacy-disc-5d` feature turns off for a program whose
//! accounts already carry the byte.

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(compact, disc = 0x5D)]
pub struct Blob {
    pub bytes: [u8; 64],
}

fn main() {}
