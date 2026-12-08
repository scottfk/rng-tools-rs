//! `rngtest`, C against the port: options, the FIPS tests on good and bad input,
//! statistics, pipe mode, signals, and input and output errors.

mod common;

use common::{Case, Prog, Stdin, Stdout, check, random_bytes};
use rng_tools::fips::{
    FIPS_RNG_BUFFER_SIZE, FIPS_RNG_CONTINUOUS_RUN, FIPS_RNG_LONGRUN, FIPS_RNG_MONOBIT, FIPS_RNG_POKER, FIPS_RNG_RUNS,
    FipsCtx,
};

const B: usize = FIPS_RNG_BUFFER_SIZE;

fn rngtest(name: &str) -> Case {
    Case::new(name, Prog::Rngtest)
}

/// 4 bytes of bootstrap and `blocks` good-looking blocks.
fn good(seed: u64, blocks: usize) -> Vec<u8> {
    random_bytes(seed, 4 + blocks * B)
}

// ---- options ----

#[test]
fn options_help_and_version() {
    for (name, args) in [
        ("opt_help", &["--help"][..]),
        ("opt_help_short", &["-?"]),
        ("opt_usage", &["--usage"]),
        ("opt_version", &["--version"]),
        ("opt_version_short", &["-V"]),
        ("opt_help_after_bad_count", &["-c", "5", "--help"]),
    ] {
        check(rngtest(name).args(args));
    }
}

#[test]
fn options_errors() {
    for (name, args) in [
        ("opt_unknown_short", &["-x"][..]),
        ("opt_unknown_long", &["--bogus"]),
        ("opt_ambiguous_long", &["--block=3"]),
        ("opt_missing_arg", &["-c"]),
        ("opt_missing_arg_long", &["--timedstats"]),
        ("opt_arg_to_flag", &["--pipe=yes"]),
        ("opt_extra_arg", &["extra"]),
        ("opt_count_letters", &["-c", "abc"]),
        ("opt_count_negative", &["-c", "-1"]),
        ("opt_blockstats_negative", &["-b", "-7"]),
        ("opt_timedstats_negative", &["-t", "-0x10"]),
        ("opt_count_sign_only", &["-c", "-"]),
    ] {
        check(rngtest(name).args(args).input(good(1, 2)));
    }
}

#[test]
fn options_numbers() {
    // sscanf("%i"): decimal, octal, hex, C23 binary, trailing junk, blanks, overflow.
    for (name, arg) in [
        ("num_dec", "3"),
        ("num_hex", "0x3"),
        ("num_octal", "010"),
        ("num_octal_bad_digit", "09"),
        ("num_binary", "0b11"),
        ("num_trailing_junk", "2blocks"),
        ("num_leading_blanks", "  \t2"),
        ("num_plus", "+2"),
        ("num_zero", "0"),
        ("num_int_max", "2147483647"),
        ("num_wraps_negative", "2147483648"),
        ("num_overflow_long", "99999999999"),
        ("num_huge", "123456789012345678901234567890"),
    ] {
        check(rngtest(&format!("{name}_c")).args(&["-c", arg]).input(good(2, 12)));
        check(rngtest(&format!("{name}_b")).args(&["-b", arg]).input(good(3, 12)));
    }
    check(rngtest("num_t_wraps").args(&["-t", "4294967295"]).input(good(4, 3)));
    check(rngtest("opt_long_forms").args(&["--blockcount=2", "--blockstats", "1", "--timedstats=0"]).input(good(5, 4)));
    check(rngtest("opt_repeated_last_wins").args(&["-c", "1", "-c", "3"]).input(good(6, 5)));
    check(rngtest("opt_bundled").args(&["-pc2"]).input(good(7, 4)));
}

#[test]
fn options_nothing_to_convert() {
    // QUIRK: sscanf() returns EOF and the uninitialized count is used; with address
    // space randomization off, it is the same 21845 in both.
    for (name, args) in [
        ("empty_c", &["-c", ""][..]),
        ("empty_b", &["-b", ""]),
        ("empty_t", &["-t", ""]),
        ("blank_c", &["-c", "   "]),
        ("empty_long_eq", &["--blockcount="]),
        ("empty_after_set", &["-c", "5", "-c", ""]),
        ("empty_b_pipe", &["-p", "-b", ""]),
    ] {
        check(rngtest(name).args(args).input(good(8, 3)).no_aslr());
    }
    // 21845 blocks: -b '' dumps after that many.
    check(rngtest("empty_b_reached").args(&["-b", "", "-c", "21846"]).input(good(9, 21846)).no_aslr());
}

// ---- input sizes and good data ----

#[test]
fn input_lengths() {
    for (name, len) in [
        ("len_0", 0),
        ("len_3", 3),
        ("len_4", 4),
        ("len_5", 5),
        ("len_one_block_short", 4 + B - 1),
        ("len_one_block", 4 + B),
        ("len_one_block_plus", 4 + B + 1),
        ("len_seven_blocks", 4 + 7 * B),
    ] {
        check(rngtest(name).input(random_bytes(10, len)));
        check(rngtest(&format!("{name}_pipe")).args(&["-p"]).input(random_bytes(10, len)));
    }
}

#[test]
fn good_data_statistics() {
    check(rngtest("stats_none").input(good(11, 30)));
    check(rngtest("stats_every_block").args(&["-b", "1"]).input(good(12, 5)));
    check(rngtest("stats_every_7").args(&["-b", "7"]).input(good(13, 40)));
    check(rngtest("stats_count").args(&["-c", "9"]).input(good(14, 40)));
    check(rngtest("stats_count_and_blocks").args(&["-c", "9", "-b", "3"]).input(good(15, 40)));
    // Timed statistics: 50 ms per clock call, a dump at least every 2 s.
    check(rngtest("stats_timed").args(&["-t", "2"]).input(good(16, 60)).env("FAKECLOCK_STEP", "50000"));
    check(
        rngtest("stats_timed_and_blocks")
            .args(&["-t", "1", "-b", "5"])
            .input(good(17, 60))
            .env("FAKECLOCK_STEP", "30000"),
    );
    // Slow and fast clocks scale the speeds through Kibits, Mibits, Gibits...
    for (name, step) in [("speed_1us", "1"), ("speed_0us", "0"), ("speed_1s", "1000000"), ("speed_1000s", "1000000000")]
    {
        check(rngtest(name).args(&["-b", "4"]).input(good(18, 9)).env("FAKECLOCK_STEP", step));
    }
    // Block times that differ: the reads take 19.8 s and 1 ms, so the slowest speed
    // is just under 1024 bits/s and the unit isn't scaled, though the others are
    // well over. (5 clock calls per block: the read is the 3rd and 8th step.)
    check(
        rngtest("speed_mixed_unscaled")
            .args(&["-c", "2"])
            .input(good(26, 3))
            .env("FAKECLOCK_STEPS", "1,1,19800000,1,1,1,1,1000,1,1"),
    );
    check(
        rngtest("speed_mixed_scaled")
            .args(&["-c", "2"])
            .input(good(27, 3))
            .env("FAKECLOCK_STEPS", "1,1,19000000,1,1,1,1,1000,1,1"),
    );
    // The clock going back within a second: elapsed_time() wraps around.
    check(rngtest("clock_back").args(&["-b", "2"]).input(good(19, 9)).env("FAKECLOCK_BACK", "3"));
    check(rngtest("clock_start_late").input(good(20, 3)).env("FAKECLOCK_START", "4102444800"));
}

#[test]
fn pipe_mode() {
    check(rngtest("pipe_good").args(&["-p"]).input(good(21, 20)));
    check(rngtest("pipe_stats").args(&["-p", "-b", "4"]).input(good(22, 20)));
    let mut mixed = good(23, 3);
    mixed.extend(vec![0u8; B]);
    mixed.extend(random_bytes(24, 3 * B));
    mixed.extend(vec![0xffu8; B]);
    mixed.extend(random_bytes(25, 2 * B));
    check(rngtest("pipe_mixed").args(&["-p"]).input(mixed.clone()));
    check(rngtest("pipe_mixed_count").args(&["-p", "-c", "5"]).input(mixed.clone()));
    check(rngtest("mixed").input(mixed));
}

// ---- the FIPS tests ----

/// The result of each block of `blocks` after 4 bootstrap bytes `boot`.
fn results(boot: u32, blocks: &[Vec<u8>]) -> Vec<u32> {
    let mut ctx = FipsCtx::new(boot);
    blocks.iter().map(|b| ctx.run_rng_test(b.as_slice().try_into().unwrap())).collect()
}

/// A block that, after `prefix`, fails exactly `target`: a random block changed
/// step by step by `mutate` until the tests say so.
fn craft(boot: u32, prefix: &[Vec<u8>], target: u32, seed: u64, mutate: impl Fn(&mut Vec<u8>, u64)) -> Vec<u8> {
    for attempt in 0..200u64 {
        let mut block = random_bytes(seed * 1000 + attempt, B);
        for step in 0..20000u64 {
            let mut all = prefix.to_vec();
            all.push(block.clone());
            let r = *results(boot, &all).last().unwrap();
            if r == target {
                return block;
            }
            if r & !target != 0 {
                break;
            }
            mutate(&mut block, attempt * 1_000_003 + step);
        }
    }
    panic!("no block fails exactly {target:#x}");
}

fn h(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Each FIPS test failing on its own, in the middle of good blocks.
#[test]
fn each_test_alone() {
    let boot = 0x1234_5678;
    let pre = vec![random_bytes(30, B)];
    let monobit = craft(boot, &pre, FIPS_RNG_MONOBIT, 1, |b, s| {
        // Set one more bit.
        let i = (h(s) % (B as u64 * 8)) as usize;
        b[i / 8] |= 1 << (i % 8);
    });
    let poker = craft(boot, &pre, FIPS_RNG_POKER, 2, |b, s| {
        // Swap a nibble for another with as many bits set (ones stay put).
        let i = (h(s) % (B as u64 * 2)) as usize;
        let n = if i.is_multiple_of(2) { b[i / 2] & 15 } else { b[i / 2] >> 4 };
        let to = match n {
            0x5 | 0x6 | 0x9 | 0xa | 0xc => 0x3,
            0x2 | 0x4 | 0x8 => 0x1,
            0xb | 0xd | 0xe => 0x7,
            x => x,
        };
        b[i / 2] = if i.is_multiple_of(2) { (b[i / 2] & 0xf0) | to } else { (b[i / 2] & 0x0f) | (to << 4) };
    });
    let runs = craft(boot, &pre, FIPS_RNG_RUNS, 3, |b, s| {
        // Swap two whole bytes: ones and poker stay put, the runs between change.
        let i = (h(s) % B as u64) as usize;
        let j = (h(s ^ 0xabc) % B as u64) as usize;
        b.swap(i, j);
        let k = (h(s ^ 0x55) % B as u64) as usize;
        if b[k] == 0x0f || b[k] == 0xf0 {
            b[k] ^= 0xff;
        } else if b[k].count_ones() == 4 && (h(s) & 1) == 0 {
            b[k] = 0x0f;
        }
    });
    let longrun = craft(boot, &pre, FIPS_RNG_LONGRUN, 4, |b, s| {
        // A run of zeros, 26 bits and growing.
        let start = 100 + (h(s) % 8) as usize;
        let len = 26 + (s % 7) as usize;
        for bit in start * 8..start * 8 + len {
            b[bit / 8] &= !(1 << (7 - bit % 8));
        }
    });
    let continuous = craft(boot, &pre, FIPS_RNG_CONTINUOUS_RUN, 5, |b, s| {
        // Repeat an aligned 32-bit word.
        let w = 4 * (1 + (h(s) % (B as u64 / 4 - 2)) as usize);
        let (a, c) = b.split_at_mut(w);
        c[..4].copy_from_slice(&a[w - 4..w]);
    });
    for (name, blk, mask) in [
        ("fips_monobit", &monobit, FIPS_RNG_MONOBIT),
        ("fips_poker", &poker, FIPS_RNG_POKER),
        ("fips_runs", &runs, FIPS_RNG_RUNS),
        ("fips_longrun", &longrun, FIPS_RNG_LONGRUN),
        ("fips_continuous", &continuous, FIPS_RNG_CONTINUOUS_RUN),
    ] {
        let mut input = boot.to_le_bytes().to_vec();
        input.extend(&pre[0]);
        input.extend(blk.iter());
        input.extend(random_bytes(31, 2 * B));
        let out = check(rngtest(name).input(input.clone()));
        // The case did what it says: one failure, of that test.
        let line = |t: &str| out.stderr_str().lines().find(|l| l.contains(t)).unwrap_or_default().to_string();
        assert!(line("FIPS 140-2 failures").ends_with(": 1"), "{name}: {}", out.stderr_str());
        let idx = mask.trailing_zeros() as usize;
        assert!(line(rng_tools::fips::FIPS_TEST_NAMES[idx]).ends_with(": 1"), "{name}: {}", out.stderr_str());
        check(rngtest(&format!("{name}_pipe")).args(&["-p"]).input(input));
    }
}

/// Patterns that fail several tests at once, and the state carried between blocks.
#[test]
fn bad_patterns() {
    let boot = random_bytes(40, 4);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("zeros", vec![0; 3 * B]),
        ("ones", vec![0xff; 3 * B]),
        ("alternating_bits", vec![0x55; 2 * B]),
        ("alternating_bytes", (0..2 * B).map(|i| if i.is_multiple_of(2) { 0 } else { 0xff }).collect()),
        ("counter", (0..3 * B).map(|i| i as u8).collect()),
        ("nibble_counter", (0..2 * B).map(|i| (i as u8 & 15) * 17).collect()),
        ("repeated_word", [0xde, 0xad, 0xbe, 0xef].repeat(B / 2)),
        ("biased_bits", random_bytes(41, 3 * B).iter().zip(random_bytes(42, 3 * B)).map(|(a, b)| a | b).collect()),
    ];
    for (name, body) in cases {
        let mut input = boot.clone();
        input.extend(&body);
        input.extend(random_bytes(43, 2 * B));
        check(rngtest(&format!("bad_{name}")).input(input.clone()));
        check(rngtest(&format!("bad_{name}_pipe")).args(&["-p", "-b", "2"]).input(input));
    }
    // A word equal to the bootstrap's, or to the previous block's last word, at the
    // start of a block.
    let mut input = vec![1, 2, 3, 4, 1, 2, 3, 4];
    input.extend(random_bytes(44, B - 4));
    let last: Vec<u8> = input[input.len() - 4..].to_vec();
    input.extend(&last);
    input.extend(random_bytes(45, B - 4));
    check(rngtest("continuous_across_blocks").input(input));
    // QUIRK: 50 zero bits in a row, 25 at the end of one block and 25 at the start
    // of the next, pass the long run test: runs aren't counted across blocks.
    let mut a = random_bytes(46, 4 + B);
    let n = a.len();
    a[n - 3..].fill(0);
    a[n - 4] = (a[n - 4] & 0xfc) | 0x02;
    let mut b2 = random_bytes(47, B);
    b2[..3].fill(0);
    b2[3] = 0x40 | (b2[3] & 0x3f);
    a.extend(b2);
    let out = check(rngtest("longrun_across_blocks").input(a));
    assert!(out.stderr_str().contains("Long run: 0"), "{}", out.stderr_str());
}

// ---- signals and I/O errors ----

#[test]
fn signals() {
    for (name, sig) in [("sigint", libc::SIGINT), ("sigterm", libc::SIGTERM)] {
        check(rngtest(name).stdin(Stdin::BytesThenSignal(good(50, 5), sig)));
        check(rngtest(&format!("{name}_pipe")).args(&["-p"]).stdin(Stdin::BytesThenSignal(good(51, 5), sig)));
        check(rngtest(&format!("{name}_before_bootstrap")).stdin(Stdin::BytesThenSignal(vec![1, 2], sig)));
        check(
            rngtest(&format!("{name}_mid_block"))
                .stdin(Stdin::BytesThenSignal(good(52, 2)[..4 + B + 100].to_vec(), sig)),
        );
    }
    // Signals rngtest doesn't catch.
    check(rngtest("sighup").stdin(Stdin::BytesThenSignal(good(53, 2), libc::SIGHUP)));
    check(rngtest("sigusr1").stdin(Stdin::BytesThenSignal(good(54, 2), libc::SIGUSR1)));
}

#[test]
fn io_errors() {
    check(rngtest("stdin_directory").stdin(Stdin::Directory));
    check(rngtest("stdin_directory_pipe").args(&["-p"]).stdin(Stdin::Directory));
    check(rngtest("stdin_closed").stdin(Stdin::Closed));
    check(rngtest("stdin_file").stdin(Stdin::File(good(60, 6))));
    check(rngtest("stdout_full").args(&["-p"]).input(good(61, 4)).stdout(Stdout::Full));
    check(rngtest("stdout_closed").args(&["-p"]).input(good(62, 4)).stdout(Stdout::Closed));
    check(rngtest("stdout_broken_pipe").args(&["-p"]).input(good(63, 4)).stdout(Stdout::BrokenPipe));
    check(rngtest("stdout_full_not_pipe").input(good(64, 4)).stdout(Stdout::Full));
}

// ---- the limits of each test ----

/// What the FIPS tests measure in one block, computed here independently of the
/// port's `fips` module: ones, the poker sum, the run counts (the block's last run
/// included) and whether a run reached 26. `last_bit` is the previous block's last
/// bit, carried over as `fips.c` carries it.
#[derive(Debug, Clone, PartialEq)]
struct Metrics {
    ones: i32,
    poker: i32,
    runs: [i32; 12],
    longrun: bool,
}

fn metrics(block: &[u8], mut last_bit: i32) -> Metrics {
    let mut poker = [0i32; 16];
    let mut runs = [0i32; 12];
    let (mut ones, mut rlength, mut current, mut longrun) = (0, -1i32, 0, false);
    for &byte in block {
        poker[(byte >> 4) as usize] += 1;
        poker[(byte & 15) as usize] += 1;
        for j in (0..8).rev() {
            current = ((byte >> j) & 1) as i32;
            ones += current;
            if current != last_bit {
                if rlength > 4 {
                    runs[(5 + 6 * last_bit) as usize] += 1;
                } else if rlength >= 0 {
                    runs[(rlength + 6 * last_bit) as usize] += 1;
                }
                longrun |= rlength >= 25;
                rlength = 0;
                last_bit = current;
            } else {
                rlength += 1;
            }
        }
    }
    if rlength < 5 {
        runs[(rlength + 6 * current) as usize] += 1;
    } else {
        runs[(5 + 6 * current) as usize] += 1;
        longrun |= rlength >= 25;
    }
    Metrics { ones, poker: poker.iter().map(|p| p * p).sum(), runs, longrun }
}

const RUN_LIMITS: [(i32, i32); 6] = [(2315, 2685), (1114, 1386), (527, 723), (240, 384), (103, 209), (103, 209)];

/// Which tests the metrics fail (no continuous run test: the blocks avoid it).
fn fails(m: &Metrics) -> u32 {
    let mut r = 0;
    if m.ones >= 10275 || m.ones <= 9725 {
        r |= FIPS_RNG_MONOBIT;
    }
    if m.poker > 1576928 || m.poker < 1563176 {
        r |= FIPS_RNG_POKER;
    }
    if m.runs.iter().enumerate().any(|(k, &v)| v < RUN_LIMITS[k % 6].0 || v > RUN_LIMITS[k % 6].1) {
        r |= FIPS_RNG_RUNS;
    }
    if m.longrun {
        r |= FIPS_RNG_LONGRUN;
    }
    r
}

/// A block, after one ending in `last_bit`, whose `value(metrics)` is exactly
/// `target` and that fails exactly `want`: a random block, changed by single bit
/// flips that bring the value closer without failing anything else. The last
/// `tail_bits` bits are left as they are.
fn hill_climb(
    seed: u64,
    last_bit: i32,
    value: impl Fn(&Metrics) -> i32,
    target: i32,
    want: u32,
    tail: &[u8],
) -> Vec<u8> {
    for attempt in 0..50u64 {
        let mut b = random_bytes(seed * 7919 + attempt, B);
        b[B - tail.len()..].copy_from_slice(tail);
        let free_bits = (B - tail.len()) * 8;
        let mut m = metrics(&b, last_bit);
        let mut stuck = 0;
        while stuck < 20000 {
            if value(&m) == target && fails(&m) == want {
                return b;
            }
            let i = (h(seed ^ attempt << 40 ^ stuck as u64 ^ (m.ones as u64) << 20) % free_bits as u64) as usize;
            b[i / 8] ^= 1 << (i % 8);
            let m2 = metrics(&b, last_bit);
            let d = |x: &Metrics| (value(x) - target).abs();
            // Keep the flip if it gets closer, or stays as close, without failing
            // anything the target doesn't.
            let other = fails(&m2) & !want & !(fails(&m) & !want);
            if d(&m2) < d(&m) && other == 0 || d(&m2) == d(&m) && fails(&m2) & !want == 0 && stuck % 3 == 0 {
                m = m2;
                stuck = if d(&m) < d(&metrics(&b, last_bit)) { 0 } else { stuck + 1 };
            } else {
                b[i / 8] ^= 1 << (i % 8);
                stuck += 1;
            }
        }
    }
    panic!("no block with value {target} failing exactly {want:#x}");
}

/// Run each crafted block after a good one, alone, and in pipe mode, and check
/// that the C reference sees what the block was made for.
fn check_block(name: &str, block: &[u8], want: u32) {
    // A good first block that ends in a 0 bit, so the crafted block's last_bit is 0.
    let mut first = random_bytes(70, B);
    first[B - 1] &= 0xfe;
    let mut input = 0xa5a5_a5a5u32.to_le_bytes().to_vec();
    input.extend(&first);
    input.extend(block);
    let out = check(rngtest(name).input(input.clone()));
    let line = out.stderr_str().lines().find(|l| l.contains("FIPS 140-2 failures")).unwrap_or_default().to_string();
    assert!(line.ends_with(if want == 0 { ": 0" } else { ": 1" }), "{name}: {}", out.stderr_str());
    check(rngtest(&format!("{name}_pipe")).args(&["-p"]).input(input));
}

#[test]
fn limits_monobit() {
    for (k, (ones, want)) in
        [(9725, FIPS_RNG_MONOBIT), (9726, 0), (10274, 0), (10275, FIPS_RNG_MONOBIT)].iter().enumerate()
    {
        let b = hill_climb(100 + k as u64, 0, |m| m.ones, *ones, *want, &[]);
        check_block(&format!("limit_ones_{ones}"), &b, *want);
    }
}

#[test]
fn limits_poker() {
    // The poker sum is always even: 16 counts adding up to 5000.
    for (k, (j, want)) in
        [(1563174, FIPS_RNG_POKER), (1563176, 0), (1576928, 0), (1576930, FIPS_RNG_POKER)].iter().enumerate()
    {
        let b = hill_climb(200 + k as u64, 0, |m| m.poker, *j, *want, &[]);
        check_block(&format!("limit_poker_{j}"), &b, *want);
    }
}

#[test]
fn limits_runs() {
    for bucket in 0..12usize {
        let (lo, hi) = RUN_LIMITS[bucket % 6];
        for (k, (v, want)) in [(lo - 1, FIPS_RNG_RUNS), (lo, 0), (hi, 0), (hi + 1, FIPS_RNG_RUNS)].iter().enumerate() {
            let b = hill_climb(300 + (bucket * 4 + k) as u64, 0, move |m| m.runs[bucket], *v, *want, &[]);
            check_block(&format!("limit_runs{bucket}_{v}"), &b, *want);
        }
    }
}

#[test]
fn limits_last_run() {
    // The block's last run, of exactly 5 zeros, counts in runs[4]: at its lower
    // limit, it passes only because that run is counted there.
    let tail = [0b1000_0010u8, 0b1010_0000]; // ...1 then 00000 at the very end
    let b = hill_climb(400, 0, |m| m.runs[4], 103, 0, &tail);
    check_block("limit_last_run_counts", &b, 0);
    let b = hill_climb(401, 0, |m| m.runs[4], 102, FIPS_RNG_RUNS, &tail);
    check_block("limit_last_run_short", &b, FIPS_RNG_RUNS);
}
