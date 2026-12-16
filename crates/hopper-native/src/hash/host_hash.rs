//! Host-only streaming reference implementations of Keccak-256 and SHA-512.
//! No heap, FFI or external dependencies. On-chain builds use the syscalls.
//! Keccak-f[1600]: https://keccak.team/keccak_specs_summary.html
//! SHA-512: FIPS 180-4, sections 5.1.2, 5.3.5, 6.4.

const KECCAK_RATE: usize = 136;
const ROTATIONS: [u32; 25] = [
    0, 1, 62, 28, 27, 36, 44, 6, 55, 20, 3, 10, 43, 25, 39, 41, 45, 15, 21, 8, 18, 2, 61, 56, 14,
];
const ROUND_CONSTANTS: [u64; 24] = [
    0x0000_0000_0000_0001,
    0x0000_0000_0000_8082,
    0x8000_0000_0000_808a,
    0x8000_0000_8000_8000,
    0x0000_0000_0000_808b,
    0x0000_0000_8000_0001,
    0x8000_0000_8000_8081,
    0x8000_0000_0000_8009,
    0x0000_0000_0000_008a,
    0x0000_0000_0000_0088,
    0x0000_0000_8000_8009,
    0x0000_0000_8000_000a,
    0x0000_0000_8000_808b,
    0x8000_0000_0000_008b,
    0x8000_0000_0000_8089,
    0x8000_0000_0000_8003,
    0x8000_0000_0000_8002,
    0x8000_0000_0000_0080,
    0x0000_0000_0000_800a,
    0x8000_0000_8000_000a,
    0x8000_0000_8000_8081,
    0x8000_0000_0000_8080,
    0x0000_0000_8000_0001,
    0x8000_0000_8000_8008,
];

fn keccak_f(state: &mut [u64; 25]) {
    for rc in ROUND_CONSTANTS {
        let mut columns = [0u64; 5];
        for (x, column) in columns.iter_mut().enumerate() {
            *column = state[x] ^ state[x + 5] ^ state[x + 10] ^ state[x + 15] ^ state[x + 20];
        }
        let mut permuted = [0u64; 25];
        for (i, lane) in state.iter().enumerate() {
            let x = i % 5;
            let y = i / 5;
            let delta = columns[(x + 4) % 5] ^ columns[(x + 1) % 5].rotate_left(1);
            permuted[y + 5 * ((2 * x + 3 * y) % 5)] = (lane ^ delta).rotate_left(ROTATIONS[i]);
        }
        for (i, lane) in state.iter_mut().enumerate() {
            let x = i % 5;
            let row = i - x;
            *lane = permuted[i] ^ ((!permuted[row + (x + 1) % 5]) & permuted[row + (x + 2) % 5]);
        }
        state[0] ^= rc;
    }
}

pub(super) fn keccak256(parts: &[&[u8]]) -> [u8; 32] {
    let mut state = [0u64; 25];
    let mut offset = 0;
    for part in parts {
        for &byte in *part {
            state[offset / 8] ^= u64::from(byte) << (8 * (offset % 8));
            offset += 1;
            if offset == KECCAK_RATE {
                keccak_f(&mut state);
                offset = 0;
            }
        }
    }
    // Keccak uses the original 0x01 domain suffix, not SHA3's 0x06.
    state[offset / 8] ^= 1u64 << (8 * (offset % 8));
    state[(KECCAK_RATE - 1) / 8] ^= 0x80u64 << (8 * ((KECCAK_RATE - 1) % 8));
    keccak_f(&mut state);
    let mut digest = [0u8; 32];
    for (chunk, lane) in digest.as_chunks_mut::<8>().0.iter_mut().zip(state) {
        chunk.copy_from_slice(&lane.to_le_bytes());
    }
    digest
}

#[cfg(feature = "sha512-syscall")]
const SHA512_INITIAL: [u64; 8] = [
    0x6a09_e667_f3bc_c908,
    0xbb67_ae85_84ca_a73b,
    0x3c6e_f372_fe94_f82b,
    0xa54f_f53a_5f1d_36f1,
    0x510e_527f_ade6_82d1,
    0x9b05_688c_2b3e_6c1f,
    0x1f83_d9ab_fb41_bd6b,
    0x5be0_cd19_137e_2179,
];

#[cfg(feature = "sha512-syscall")]
const SHA512_CONSTANTS: [u64; 80] = [
    0x428a_2f98_d728_ae22,
    0x7137_4491_23ef_65cd,
    0xb5c0_fbcf_ec4d_3b2f,
    0xe9b5_dba5_8189_dbbc,
    0x3956_c25b_f348_b538,
    0x59f1_11f1_b605_d019,
    0x923f_82a4_af19_4f9b,
    0xab1c_5ed5_da6d_8118,
    0xd807_aa98_a303_0242,
    0x1283_5b01_4570_6fbe,
    0x2431_85be_4ee4_b28c,
    0x550c_7dc3_d5ff_b4e2,
    0x72be_5d74_f27b_896f,
    0x80de_b1fe_3b16_96b1,
    0x9bdc_06a7_25c7_1235,
    0xc19b_f174_cf69_2694,
    0xe49b_69c1_9ef1_4ad2,
    0xefbe_4786_384f_25e3,
    0x0fc1_9dc6_8b8c_d5b5,
    0x240c_a1cc_77ac_9c65,
    0x2de9_2c6f_592b_0275,
    0x4a74_84aa_6ea6_e483,
    0x5cb0_a9dc_bd41_fbd4,
    0x76f9_88da_8311_53b5,
    0x983e_5152_ee66_dfab,
    0xa831_c66d_2db4_3210,
    0xb003_27c8_98fb_213f,
    0xbf59_7fc7_beef_0ee4,
    0xc6e0_0bf3_3da8_8fc2,
    0xd5a7_9147_930a_a725,
    0x06ca_6351_e003_826f,
    0x1429_2967_0a0e_6e70,
    0x27b7_0a85_46d2_2ffc,
    0x2e1b_2138_5c26_c926,
    0x4d2c_6dfc_5ac4_2aed,
    0x5338_0d13_9d95_b3df,
    0x650a_7354_8baf_63de,
    0x766a_0abb_3c77_b2a8,
    0x81c2_c92e_47ed_aee6,
    0x9272_2c85_1482_353b,
    0xa2bf_e8a1_4cf1_0364,
    0xa81a_664b_bc42_3001,
    0xc24b_8b70_d0f8_9791,
    0xc76c_51a3_0654_be30,
    0xd192_e819_d6ef_5218,
    0xd699_0624_5565_a910,
    0xf40e_3585_5771_202a,
    0x106a_a070_32bb_d1b8,
    0x19a4_c116_b8d2_d0c8,
    0x1e37_6c08_5141_ab53,
    0x2748_774c_df8e_eb99,
    0x34b0_bcb5_e19b_48a8,
    0x391c_0cb3_c5c9_5a63,
    0x4ed8_aa4a_e341_8acb,
    0x5b9c_ca4f_7763_e373,
    0x682e_6ff3_d6b2_b8a3,
    0x748f_82ee_5def_b2fc,
    0x78a5_636f_4317_2f60,
    0x84c8_7814_a1f0_ab72,
    0x8cc7_0208_1a64_39ec,
    0x90be_fffa_2363_1e28,
    0xa450_6ceb_de82_bde9,
    0xbef9_a3f7_b2c6_7915,
    0xc671_78f2_e372_532b,
    0xca27_3ece_ea26_619c,
    0xd186_b8c7_21c0_c207,
    0xeada_7dd6_cde0_eb1e,
    0xf57d_4f7f_ee6e_d178,
    0x06f0_67aa_7217_6fba,
    0x0a63_7dc5_a2c8_98a6,
    0x113f_9804_bef9_0dae,
    0x1b71_0b35_131c_471b,
    0x28db_77f5_2304_7d84,
    0x32ca_ab7b_40c7_2493,
    0x3c9e_be0a_15c9_bebc,
    0x431d_67c4_9c10_0d4c,
    0x4cc5_d4be_cb3e_42b6,
    0x597f_299c_fc65_7e2a,
    0x5fcb_6fab_3ad6_faec,
    0x6c44_198c_4a47_5817,
];

#[cfg(feature = "sha512-syscall")]
fn sha512_compress(state: &mut [u64; 8], block: &[u8; 128]) {
    let mut schedule = [0u64; 80];
    for (word, bytes) in schedule.iter_mut().zip(block.chunks_exact(8)) {
        *word = u64::from_be_bytes(bytes.try_into().expect("eight-byte word"));
    }
    for i in 16..80 {
        let x = schedule[i - 15];
        let y = schedule[i - 2];
        let s0 = x.rotate_right(1) ^ x.rotate_right(8) ^ (x >> 7);
        let s1 = y.rotate_right(19) ^ y.rotate_right(61) ^ (y >> 6);
        schedule[i] = schedule[i - 16]
            .wrapping_add(s0)
            .wrapping_add(schedule[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (word, constant) in schedule.into_iter().zip(SHA512_CONSTANTS) {
        let big1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
        let choose = (e & f) ^ (!e & g);
        let t1 = h
            .wrapping_add(big1)
            .wrapping_add(choose)
            .wrapping_add(constant)
            .wrapping_add(word);
        let big0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
        let majority = (a & b) ^ (a & c) ^ (b & c);
        let t2 = big0.wrapping_add(majority);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (word, next) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *word = word.wrapping_add(next);
    }
}

#[cfg(feature = "sha512-syscall")]
pub(super) fn sha512(parts: &[&[u8]]) -> [u8; 64] {
    let mut state = SHA512_INITIAL;
    let mut block = [0u8; 128];
    let mut used = 0;
    let mut length = 0u128;
    for &part in parts {
        length = length.wrapping_add(part.len() as u128);
        let mut remaining = part;
        while !remaining.is_empty() {
            let take = (128 - used).min(remaining.len());
            block[used..used + take].copy_from_slice(&remaining[..take]);
            used += take;
            remaining = &remaining[take..];
            if used == 128 {
                sha512_compress(&mut state, &block);
                used = 0;
            }
        }
    }
    block[used..].fill(0);
    block[used] = 0x80;
    if used >= 112 {
        sha512_compress(&mut state, &block);
        block.fill(0);
    }
    block[112..].copy_from_slice(&length.wrapping_mul(8).to_be_bytes());
    sha512_compress(&mut state, &block);
    let mut digest = [0u8; 64];
    for (chunk, word) in digest.as_chunks_mut::<8>().0.iter_mut().zip(state) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    digest
}
