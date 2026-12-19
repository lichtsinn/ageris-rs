// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The murmur3 hash, x86 32-bit variant, over the UTF-8 bytes of a text, as Ageris for Java computes it.
//!
//! A percentage in a rule puts a caller's value into one of [`BUCKETS`] buckets with it. The algorithm and the number of
//! buckets must never change: a change would move callers between buckets, and away from the buckets Java gives them.

/// Number of buckets a hash is reduced to. A percentage with two decimals is a whole number of buckets.
pub(crate) const BUCKETS: u32 = 10_000;

/// The 32-bit murmur3 hash of `bytes` with `seed`.
pub(crate) fn hash(bytes: &[u8], seed: u32) -> u32 {
    let mut hash = seed;
    let mut blocks = bytes.chunks_exact(4);
    for block in &mut blocks {
        let block = u32::from_le_bytes([block[0], block[1], block[2], block[3]]);
        hash = (hash ^ scramble(block))
            .rotate_left(13)
            .wrapping_mul(5)
            .wrapping_add(0xe654_6b64);
    }
    let mut tail = 0u32;
    for (index, byte) in blocks.remainder().iter().enumerate() {
        tail |= u32::from(*byte) << (8 * index);
    }
    // With no bytes left this changes nothing, since zero scrambles to zero. The length is taken modulo 2^32, as in Java.
    finish(hash ^ scramble(tail) ^ bytes.len() as u32)
}

fn scramble(block: u32) -> u32 {
    block
        .wrapping_mul(0xcc9e_2d51)
        .rotate_left(15)
        .wrapping_mul(0x1b87_3593)
}

fn finish(mixed: u32) -> u32 {
    let mut hash = mixed;
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x85eb_ca6b);
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(0xc2b2_ae35);
    hash ^ (hash >> 16)
}

/// The seed for the percentages in the rules of the entry called `name`, which gives every entry its own callers.
pub(crate) fn seed(name: &str) -> u32 {
    hash(name.as_bytes(), 0)
}

/// The bucket of a caller's `value`, from 0 to [`BUCKETS`] - 1.
pub(crate) fn bucket(value: &str, seed: u32) -> u32 {
    hash(value.as_bytes(), seed) % BUCKETS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        assert_eq!(hash(b"", 0), 0x0000_0000);
        assert_eq!(hash(b"", 1), 0x514e_28b7);
        assert_eq!(hash(b"test", 0), 0xba6b_d213);
        assert_eq!(hash(b"test", 0x9747_b28c), 0x704b_81dc);
        assert_eq!(hash(b"Hello, world!", 0), 0xc036_3e43);
        assert_eq!(
            hash(b"The quick brown fox jumps over the lazy dog", 0),
            0x2e4f_f723
        );
    }

    /// Where the number of UTF-8 bytes of a character changes. Java's values for unpaired surrogates have no Rust text.
    #[test]
    fn utf8_boundaries_are_pinned() {
        let seed = seed("enable-checkout");
        let pinned: [(&str, u32); 13] = [
            ("\u{7F}", 0x42f9_8464),
            ("\u{80}", 0xd054_8d97),
            ("\u{7FF}", 0x44ed_cf70),
            ("\u{800}", 0xff50_d636),
            ("\u{D7FF}", 0x01e3_759e),
            ("\u{E000}", 0x5542_e990),
            ("\u{FFFF}", 0xeb5b_2721),
            ("\u{10000}", 0x4d33_c3ae),
            ("\u{10FFFF}", 0xb959_7b4a),
            ("ab\u{E9}", 0xce1a_d73c),
            ("abc\u{E9}", 0xbf7e_21f4),
            ("abcd\u{E9}", 0x4c14_4a19),
            ("a\u{20AC}b\u{1F600}c", 0x36a0_58a4),
        ];
        for (text, expected) in pinned {
            assert_eq!(hash(text.as_bytes(), seed), expected, "{text:?}");
        }
    }

    #[test]
    fn buckets_are_pinned() {
        let seed = seed("enable-checkout");
        assert_eq!(seed, 1_303_119_314);
        assert_eq!(bucket("joe", seed), 5344);
        assert_eq!(bucket("user-9", seed), 293);
        assert_eq!(bucket("user-15", seed), 1505);
        assert_eq!(bucket("user-0", seed), 7962);
        assert_eq!(bucket("carla", seed), 4414);
        assert_eq!(bucket("Zoë", seed), 6525);
        assert_eq!(bucket("山田", seed), 8975);
        assert_eq!(bucket("carla", super::seed("spring-rollout")), 3411);
    }

    #[test]
    fn buckets_are_spread_evenly() {
        let seed = seed("enable-checkout");
        let mut first_ten_percent = 0;
        for user in 0..100_000 {
            let bucket = bucket(&format!("user-{user}"), seed);
            assert!(bucket < BUCKETS);
            if bucket < 1000 {
                first_ten_percent += 1;
            }
        }
        assert_eq!(first_ten_percent, 9907);
    }

    #[test]
    fn empty_name_and_empty_value() {
        assert_eq!(seed(""), 0);
        let seed = seed("enable-checkout");
        assert_eq!(bucket("", seed), hash(b"", seed) % BUCKETS);
        assert_ne!(hash(b"", seed), 0);
    }
}
