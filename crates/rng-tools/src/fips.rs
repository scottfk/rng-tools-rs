//! `fips.c`: the FIPS 140-1/140-2 RNG tests.
//!
//! The monobit, poker, runs and long run tests of FIPS 140-1 4.11.1, with the
//! intervals of FIPS 140-2's errata of 2001-10-10, and the continuous run test, on
//! blocks of [`FIPS_RNG_BUFFER_SIZE`] bytes.

/// Size of a FIPS test buffer, in bytes (20,000 bits).
pub const FIPS_RNG_BUFFER_SIZE: usize = 2500;

/// FIPS 140-2 2001-10-10 monobit.
pub const FIPS_RNG_MONOBIT: u32 = 0x0001;
/// FIPS 140-2 2001-10-10 poker.
pub const FIPS_RNG_POKER: u32 = 0x0002;
/// FIPS 140-2 2001-10-10 runs.
pub const FIPS_RNG_RUNS: u32 = 0x0004;
/// FIPS 140-2 2001-10-10 long run.
pub const FIPS_RNG_LONGRUN: u32 = 0x0008;
/// FIPS 140-2 continuous run.
pub const FIPS_RNG_CONTINUOUS_RUN: u32 = 0x0010;

/// `N_FIPS_TESTS`.
pub const N_FIPS_TESTS: usize = 5;

/// `fips_test_names`.
pub const FIPS_TEST_NAMES: [&str; N_FIPS_TESTS] = [
    "FIPS 140-2(2001-10-10) Monobit",
    "FIPS 140-2(2001-10-10) Poker",
    "FIPS 140-2(2001-10-10) Runs",
    "FIPS 140-2(2001-10-10) Long run",
    "FIPS 140-2(2001-10-10) Continuous run",
];

/// `fips_test_mask`.
pub const FIPS_TEST_MASK: [u32; N_FIPS_TESTS] =
    [FIPS_RNG_MONOBIT, FIPS_RNG_POKER, FIPS_RNG_RUNS, FIPS_RNG_LONGRUN, FIPS_RNG_CONTINUOUS_RUN];

/// `struct fips_ctx`: the state the tests carry from one block to the next.
#[derive(Debug, Clone, Default)]
pub struct FipsCtx {
    poker: [i32; 16],
    runs: [i32; 12],
    ones: i32,
    rlength: i32,
    current_bit: i32,
    last_bit: i32,
    longrun: i32,
    last32: u32,
}

impl FipsCtx {
    /// `fips_init()`: a context whose continuous run test starts from `last32`.
    pub fn new(last32: u32) -> FipsCtx {
        FipsCtx { rlength: -1, last32, ..FipsCtx::default() }
    }

    /// `fips_test_store()`: count 8 bits.
    fn test_store(&mut self, rng_data: u32) {
        self.poker[(rng_data >> 4) as usize] += 1;
        self.poker[(rng_data & 15) as usize] += 1;

        // rlength is always one less than the actual run length.
        for j in (0..=7).rev() {
            self.current_bit = ((rng_data >> j) & 1) as i32;
            self.ones += self.current_bit;
            if self.current_bit != self.last_bit {
                // Runs of 1-6: 0's in runs[0-5], 1's in runs[6-11].
                if self.rlength > 4 {
                    self.runs[(5 + 6 * self.last_bit) as usize] += 1;
                } else if self.rlength >= 0 {
                    self.runs[(self.rlength + 6 * self.last_bit) as usize] += 1;
                }
                // Did we just fail the long run test?
                if self.rlength >= 25 {
                    self.longrun = 1;
                }
                self.rlength = 0;
                // Flip the current run type.
                self.last_bit = self.current_bit;
            } else {
                self.rlength += 1;
            }
        }
    }

    /// `fips_run_rng_test()`: run the tests on one block; 0 if all passed, else the
    /// `FIPS_RNG_*` bits of the tests that failed.
    pub fn run_rng_test(&mut self, buf: &[u8; FIPS_RNG_BUFFER_SIZE]) -> u32 {
        let mut rng_test = 0;

        for i in (0..FIPS_RNG_BUFFER_SIZE).step_by(4) {
            let new32 =
                buf[i] as u32 | (buf[i + 1] as u32) << 8 | (buf[i + 2] as u32) << 16 | (buf[i + 3] as u32) << 24;
            if new32 == self.last32 {
                rng_test |= FIPS_RNG_CONTINUOUS_RUN;
            }
            self.last32 = new32;
            self.test_store(buf[i] as u32);
            self.test_store(buf[i + 1] as u32);
            self.test_store(buf[i + 2] as u32);
            self.test_store(buf[i + 3] as u32);
        }

        // Add in the last (possibly incomplete) run.
        if self.rlength < 5 {
            self.runs[(self.rlength + 6 * self.current_bit) as usize] += 1;
        } else {
            self.runs[(5 + 6 * self.current_bit) as usize] += 1;
            if self.rlength >= 25 {
                rng_test |= FIPS_RNG_LONGRUN;
            }
        }

        if self.longrun != 0 {
            rng_test |= FIPS_RNG_LONGRUN;
            self.longrun = 0;
        }

        // Ones test.
        if self.ones >= 10275 || self.ones <= 9725 {
            rng_test |= FIPS_RNG_MONOBIT;
        }
        // Poker calcs.
        let mut j = 0i32;
        for p in self.poker {
            j += p * p;
        }
        // 16/5000*1563176-5000 = 2.1632
        // 16/5000*1576928-5000 = 46.1696
        if !(1563176..=1576928).contains(&j) {
            rng_test |= FIPS_RNG_POKER;
        }

        const RUN_LIMITS: [(i32, i32); 6] =
            [(2315, 2685), (1114, 1386), (527, 723), (240, 384), (103, 209), (103, 209)];
        if self.runs.iter().enumerate().any(|(k, &r)| {
            let (lo, hi) = RUN_LIMITS[k % 6];
            r < lo || r > hi
        }) {
            rng_test |= FIPS_RNG_RUNS;
        }

        // Clear out the FIPS variables for the start of the next run.
        self.poker = [0; 16];
        self.runs = [0; 12];
        self.ones = 0;
        self.rlength = -1;
        self.current_bit = 0;

        rng_test
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zeros_fail_every_test() {
        let mut ctx = FipsCtx::new(0);
        let r = ctx.run_rng_test(&[0; FIPS_RNG_BUFFER_SIZE]);
        assert_eq!(r, FIPS_RNG_MONOBIT | FIPS_RNG_POKER | FIPS_RNG_RUNS | FIPS_RNG_LONGRUN | FIPS_RNG_CONTINUOUS_RUN);
    }
}
