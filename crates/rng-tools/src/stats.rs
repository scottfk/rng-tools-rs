//! `stats.c`: statistics helpers.
//!
//! The dumps are formatted by glibc's `snprintf()`, through [`sys::snprintf`], so
//! numbers (`%.3f` above all) and truncation come out exactly as in C.

use crate::sys::{self, Fmt, Timeval};
use std::sync::Mutex;

/// `struct rng_stat`: a min-max statistic.
#[derive(Debug, Clone, Copy, Default)]
pub struct RngStat {
    /// Highest value seen.
    pub max: u64,
    /// Lowest value seen.
    pub min: u64,
    /// Number of samples.
    pub num_samples: u64,
    /// Sum of all samples.
    pub sum: u64,
}

/// `stat_prefix`: `char[20]`, NUL-terminated.
static STAT_PREFIX: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// `set_stat_prefix()`: a prefix for all stat dumps, at most 19 bytes (`strncpy()`
/// into 19 bytes: the copy stops at a NUL).
pub fn set_stat_prefix(prefix: &[u8]) {
    let n = prefix.iter().position(|&b| b == 0).unwrap_or(prefix.len()).min(19);
    *STAT_PREFIX.lock().unwrap() = prefix[..n].to_vec();
}

fn stat_prefix() -> Vec<u8> {
    STAT_PREFIX.lock().unwrap().clone()
}

/// `scale_mult_unit()`: scale the three values down by 1024 while all are at least
/// 1024, and name the unit (`KiB`, `Mibits`...). Returns the unit, as the C string
/// in a `unitsize`-byte buffer.
///
/// QUIRK: the loop runs while `mult < sizeof(multchar)`, which counts the string's
/// NUL, so a seventh step would take the NUL as the multiplier and the unit would
/// come out empty. Not reachable: it needs speeds of at least 2^70.
fn scale_mult_unit(unitsize: usize, baseunit: &[u8], min: &mut f64, avg: &mut f64, max: &mut f64) -> Vec<u8> {
    const MULTCHAR: &[u8; 7] = b"KMGTPE\0";
    let mut mult = 0usize;
    while *min >= 1024.0 && *avg >= 1024.0 && *max >= 1024.0 && mult < MULTCHAR.len() {
        mult += 1;
        *min /= 1024.0;
        *max /= 1024.0;
        *avg /= 1024.0;
    }
    if mult != 0 {
        sys::snprintf(unitsize, c"%ci%s", &[Fmt::Char(MULTCHAR[mult - 1]), Fmt::Str(baseunit)])
    } else {
        // strncpy(unit, baseunit, unitsize-1), with unit[unitsize-1] = 0.
        baseunit[..baseunit.len().min(unitsize - 1)].to_vec()
    }
}

/// `elapsed_time()`: the time from `start` to `stop`, in microseconds; 0 if `stop`'s
/// second is before `start`'s.
///
/// QUIRK: within the same second, a `stop` earlier than `start` wraps around to
/// nearly 2^64 microseconds (the clock went back).
pub fn elapsed_time(start: &Timeval, stop: &Timeval) -> u64 {
    if stop.tv_sec < start.tv_sec {
        return 0;
    }
    let mut diff = ((stop.tv_sec - start.tv_sec) as u64).wrapping_mul(1_000_000);
    if stop.tv_usec > start.tv_usec {
        diff = diff.wrapping_add((stop.tv_usec - start.tv_usec) as u64);
    } else {
        diff = diff.wrapping_sub((start.tv_usec - stop.tv_usec) as u64);
    }
    diff
}

/// `update_stat()`: add a sample.
pub fn update_stat(stat: &mut RngStat, value: u64) {
    let overflow = stat.num_samples;
    if stat.min == 0 || value < stat.min {
        stat.min = value;
    }
    if value > stat.max {
        stat.max = value;
    }
    stat.num_samples = stat.num_samples.wrapping_add(1);
    if stat.num_samples > overflow {
        stat.sum = stat.sum.wrapping_add(value);
    } else {
        stat.sum = value;
        stat.num_samples = 1;
    }
}

/// `update_usectimer_stat()`.
pub fn update_usectimer_stat(stat: &mut RngStat, start: &Timeval, stop: &Timeval) {
    update_stat(stat, elapsed_time(start, stop));
}

/// `dump_stat_counter()`: a simple counter, as the C string in a `size`-byte buffer.
pub fn dump_stat_counter(size: usize, msg: &[u8], value: u64) -> Vec<u8> {
    // snprintf(buf, size-1, ...).
    sys::snprintf(size - 1, c"%s%s: %llu", &[Fmt::Str(&stat_prefix()), Fmt::Str(msg), Fmt::U64(value)])
}

/// `dump_stat_stat()`: a min-max time statistic.
pub fn dump_stat_stat(size: usize, msg: &[u8], unit: &[u8], stat: &RngStat) -> Vec<u8> {
    let mut avg = 0.0;
    if stat.num_samples > 0 {
        avg = stat.sum as f64 / stat.num_samples as f64;
    }
    sys::snprintf(
        size - 1,
        c"%s%s: (min=%llu; avg=%.3f; max=%llu)%s",
        &[
            Fmt::Str(&stat_prefix()),
            Fmt::Str(msg),
            Fmt::U64(stat.min),
            Fmt::F64(avg),
            Fmt::U64(stat.max),
            Fmt::Str(unit),
        ],
    )
}

/// `dump_stat_bw()`: a min-max speed statistic; the samples are microseconds per
/// `blocksize` units.
pub fn dump_stat_bw(size: usize, msg: &[u8], unit: &[u8], stat: &RngStat, blocksize: u64) -> Vec<u8> {
    let (mut bw_avg, mut bw_min, mut bw_max) = (0.0, 0.0, 0.0);
    if stat.max > 0 {
        bw_min = (1000000.0 * blocksize as f64) / stat.max as f64;
    }
    if stat.min > 0 {
        bw_max = (1000000.0 * blocksize as f64) / stat.min as f64;
    }
    if stat.num_samples > 0 {
        bw_avg = (1000000.0 * blocksize as f64 * stat.num_samples as f64) / stat.sum as f64;
    }
    let unitscaled = scale_mult_unit(20, unit, &mut bw_min, &mut bw_avg, &mut bw_max);
    sys::snprintf(
        size - 1,
        c"%s%s: (min=%.3f; avg=%.3f; max=%.3f)%s/s",
        &[
            Fmt::Str(&stat_prefix()),
            Fmt::Str(msg),
            Fmt::F64(bw_min),
            Fmt::F64(bw_avg),
            Fmt::F64(bw_max),
            Fmt::Str(&unitscaled),
        ],
    )
}
