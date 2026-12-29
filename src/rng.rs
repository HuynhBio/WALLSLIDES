//! Lightweight Xorshift64 PRNG and DSID generator (zero external crates).

use std::time::{SystemTime, UNIX_EPOCH};

use crate::buf::StackBuf;

const DEFAULT_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

/// Deterministic 64-bit Xorshift PRNG.
///
/// State is guaranteed never to be zero so the generator cannot stall.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Xorshift64 {
    state: u64,
}

impl Xorshift64 {
    /// Creates a generator from an explicit seed (maps `0` to a non-zero constant).
    #[must_use]
    pub const fn from_seed(seed: u64) -> Self {
        Self {
            state: if seed == 0 { DEFAULT_SEED } else { seed },
        }
    }

    /// Creates a generator seeded from system clock, process ID, and stack address entropy.
    #[must_use]
    pub fn from_entropy() -> Self {
        let nanos = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos(),
            Err(_) => 0,
        };
        let lo = nanos as u64;
        let hi = (nanos >> 64) as u64;
        let pid = u64::from(std::process::id());
        let stack_addr = (&lo as *const u64) as usize as u64;
        let mixed = splitmix64(lo ^ hi.rotate_left(17) ^ pid.rotate_left(33) ^ stack_addr);
        Self::from_seed(mixed)
    }

    /// Advances the PRNG state and returns the next pseudo-random `u64`.
    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x
    }

    /// Returns a uniformly distributed value in `0..bound`, or `0` if `bound <= 1`.
    pub fn next_usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            return 0;
        }
        let bound_u64 = bound as u64;
        // Rejection sampling removes modulo bias.
        let threshold = (u64::MAX - bound_u64 + 1) % bound_u64;
        loop {
            let v = self.next_u64();
            if v >= threshold {
                return (v % bound_u64) as usize;
            }
        }
    }

    /// Generates a 32-character lowercase hexadecimal `DSID` token on the stack.
    #[must_use]
    pub fn gen_dsid(&mut self) -> StackBuf<32> {
        let mut out = StackBuf::<32>::new();
        let hi = self.next_u64();
        let lo = self.next_u64();
        // Capacity is 32 and two `push_hex_u64` calls write exactly 32 bytes.
        let _ = out.push_hex_u64(hi);
        let _ = out.push_hex_u64(lo);
        out
    }
}

/// Validates that `s` is a 32-character ASCII hexadecimal `DSID`.
#[must_use]
pub fn is_valid_dsid(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[inline]
const fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_seed_never_stalls() {
        let mut rng = Xorshift64::from_seed(0);
        let a = rng.next_u64();
        let b = rng.next_u64();
        assert_ne!(a, 0);
        assert_ne!(b, 0);
        assert_ne!(a, b);
    }

    #[test]
    fn deterministic_sequence_for_same_seed() {
        let mut r1 = Xorshift64::from_seed(123_456_789);
        let mut r2 = Xorshift64::from_seed(123_456_789);
        for _ in 0..32 {
            assert_eq!(r1.next_u64(), r2.next_u64());
        }
    }

    #[test]
    fn next_usize_stays_within_bounds() {
        let mut rng = Xorshift64::from_seed(42);
        assert_eq!(rng.next_usize(0), 0);
        assert_eq!(rng.next_usize(1), 0);
        for _ in 0..256 {
            let v = rng.next_usize(27);
            assert!(v < 27);
        }
    }

    #[test]
    fn gen_dsid_produces_valid_32_char_lowercase_hex() {
        let mut rng = Xorshift64::from_seed(0xDEAD_BEEF);
        let dsid1 = rng.gen_dsid();
        let dsid2 = rng.gen_dsid();

        assert_eq!(dsid1.len(), 32);
        assert!(is_valid_dsid(dsid1.as_str()));
        assert!(
            dsid1
                .as_bytes()
                .iter()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        );
        assert_ne!(dsid1, dsid2);
    }

    #[test]
    fn dsid_validation_rejects_bad_inputs() {
        assert!(is_valid_dsid("0123456789abcdef0123456789ABCDEF"));
        assert!(!is_valid_dsid(""));
        assert!(!is_valid_dsid("0123456789abcdef"));
        assert!(!is_valid_dsid("0123456789abcdef0123456789abcdeg"));
    }

    #[test]
    fn entropy_seed_generates_non_zero_values() {
        let mut rng = Xorshift64::from_entropy();
        assert_ne!(rng.next_u64(), 0);
    }
}

