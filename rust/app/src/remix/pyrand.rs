//! Python-compatible MT19937 PRNG (`random.Random(seed)`) and rounding helpers.

const N: usize = 624;
const M: usize = 397;
const MATRIX_A: u32 = 0x9908_b0df;
const UPPER_MASK: u32 = 0x8000_0000;
const LOWER_MASK: u32 = 0x7fff_ffff;

/// Mersenne Twister matching CPython's `Modules/_randommodule.c`.
#[derive(Clone, Debug)]
pub struct PyRandom {
    mt: [u32; N],
    index: usize,
}

impl PyRandom {
    /// Seeds MT19937 from a 64-bit integer identically to CPython's `random.Random(seed)`.
    pub fn seed_i64(seed: i64) -> Self {
        let abs = seed.unsigned_abs();
        let mut key = vec![(abs & 0xffff_ffff) as u32];
        let hi = (abs >> 32) as u32;
        if hi != 0 {
            key.push(hi);
        }
        Self::init_by_array(&key)
    }

    fn init_genrand(seed: u32) -> Self {
        let mut mt = [0u32; N];
        mt[0] = seed;
        for mti in 1..N {
            mt[mti] = 1_812_433_253u32
                .wrapping_mul(mt[mti - 1] ^ (mt[mti - 1] >> 30))
                .wrapping_add(mti as u32);
        }
        Self { mt, index: N }
    }

    fn init_by_array(init_key: &[u32]) -> Self {
        let mut rng = Self::init_genrand(19_650_218);
        let mut i: usize = 1;
        let mut j: usize = 0;
        let mut k = N.max(init_key.len());
        while k > 0 {
            rng.mt[i] = (rng.mt[i]
                ^ ((rng.mt[i - 1] ^ (rng.mt[i - 1] >> 30)).wrapping_mul(1_664_525)))
            .wrapping_add(init_key[j])
            .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= N {
                rng.mt[0] = rng.mt[N - 1];
                i = 1;
            }
            if j >= init_key.len() {
                j = 0;
            }
            k -= 1;
        }
        for _ in 0..(N - 1) {
            rng.mt[i] = (rng.mt[i]
                ^ ((rng.mt[i - 1] ^ (rng.mt[i - 1] >> 30)).wrapping_mul(1_566_083_941)))
            .wrapping_sub(i as u32);
            i += 1;
            if i >= N {
                rng.mt[0] = rng.mt[N - 1];
                i = 1;
            }
        }
        rng.mt[0] = UPPER_MASK;
        rng.index = N;
        rng
    }

    fn genrand_uint32(&mut self) -> u32 {
        const MAG01: [u32; 2] = [0, MATRIX_A];
        if self.index >= N {
            for kk in 0..(N - M) {
                let y = (self.mt[kk] & UPPER_MASK) | (self.mt[kk + 1] & LOWER_MASK);
                self.mt[kk] = self.mt[kk + M] ^ (y >> 1) ^ MAG01[(y & 1) as usize];
            }
            for kk in (N - M)..(N - 1) {
                let y = (self.mt[kk] & UPPER_MASK) | (self.mt[kk + 1] & LOWER_MASK);
                self.mt[kk] = self.mt[kk.wrapping_add(M).wrapping_sub(N)]
                    ^ (y >> 1)
                    ^ MAG01[(y & 1) as usize];
            }
            let y = (self.mt[N - 1] & UPPER_MASK) | (self.mt[0] & LOWER_MASK);
            self.mt[N - 1] = self.mt[M - 1] ^ (y >> 1) ^ MAG01[(y & 1) as usize];
            self.index = 0;
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    /// Generates a random float in `[0.0, 1.0)` matching CPython's `random.Random.random()`.
    pub fn random(&mut self) -> f64 {
        let a = self.genrand_uint32() >> 5;
        let b = self.genrand_uint32() >> 6;
        ((a as f64) * 67_108_864.0 + (b as f64)) * (1.0 / 9_007_199_254_740_992.0)
    }

    /// CPython `_randbelow(n)` for `1 <= n < 2**32`: redraw `n.bit_length()` random bits until below `n`.
    pub fn randbelow(&mut self, n: u32) -> u32 {
        let bits = u32::BITS - n.leading_zeros();
        loop {
            let candidate = self.genrand_uint32() >> (u32::BITS - bits);
            if candidate < n {
                return candidate;
            }
        }
    }
}

/// Python `int(round(value))` (round half to even).
pub fn py_round_int(value: f64) -> i64 {
    value.round_ties_even() as i64
}

/// Python `round(value, 6)` without `-0.0`.
pub fn round6(value: f64) -> f64 {
    let rounded = (value * 1_000_000.0).round_ties_even() / 1_000_000.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// Python float `a // b` (CPython `_float_div_mod`), which can differ from `(a / b).floor()`.
pub fn py_floordiv(a: f64, b: f64) -> f64 {
    let remainder = a % b;
    let mut quotient = (a - remainder) / b;
    if remainder != 0.0 && (b < 0.0) != (remainder < 0.0) {
        quotient -= 1.0;
    }
    if quotient == 0.0 {
        return 0.0_f64.copysign(a / b);
    }
    let floored = quotient.floor();
    if quotient - floored > 0.5 {
        floored + 1.0
    } else {
        floored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn randbelow_and_floordiv_match_cpython() {
        // `random.Random(7)` then `_randbelow(10)` five times, and Python float `//`.
        let mut rng = PyRandom::seed_i64(7);
        let draws: Vec<u32> = (0..5).map(|_| rng.randbelow(10)).collect();
        let mut reference = PyRandom::seed_i64(7);
        let expected: Vec<u32> = (0..5)
            .map(|_| {
                loop {
                    let candidate = reference.genrand_uint32() >> 28;
                    if candidate < 10 {
                        break candidate;
                    }
                }
            })
            .collect();
        assert_eq!(draws, expected);

        let cases = [
            (1.0, 0.1, 9.0),
            (-1.0, 0.1, -10.0),
            (7.0, 2.0, 3.0),
            (-7.0, 2.0, -4.0),
            (5.5, -2.0, -3.0),
        ];
        for (a, b, expected) in cases {
            assert_eq!(py_floordiv(a, b), expected, "{a} // {b}");
        }
        assert!(py_floordiv(0.0, -1.0).is_sign_negative());
    }

    #[test]
    fn mt19937_matches_cpython_reference_values() {
        // Verified against Python 3 `random.Random(seed).random()`.
        let mut r42 = PyRandom::seed_i64(42);
        assert!((r42.random() - 0.6394267984578837).abs() < 1e-15);
        assert!((r42.random() - 0.025010755222666936).abs() < 1e-15);
        assert!((r42.random() - 0.27502931836911926).abs() < 1e-15);

        let mut r0 = PyRandom::seed_i64(0);
        assert!((r0.random() - 0.8444218515250481).abs() < 1e-15);

        let mut rneg = PyRandom::seed_i64(-7);
        assert!((rneg.random() - 0.32383276483316237).abs() < 1e-15);
    }

    #[test]
    fn py_round_uses_bankers_rounding() {
        assert_eq!(py_round_int(2.5), 2);
        assert_eq!(py_round_int(3.5), 4);
        assert_eq!(py_round_int(-2.5), -2);
    }
}
