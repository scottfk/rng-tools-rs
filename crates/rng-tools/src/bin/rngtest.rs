//! `rngtest`: `rngtest.c`.
//!
//! Reads 20,000-bit blocks from stdin, runs the FIPS 140-2 tests on each, and reports
//! statistics on stderr; in pipe mode, echoes the blocks that pass to stdout.

#![cfg_attr(not(test), no_main)]

use core::ffi::c_int;
use rng_tools::exits::{EXIT_FAIL, EXIT_IOERR, EXIT_OSERR, EXIT_SUCCESS, EXIT_USAGE};
use rng_tools::fips::{FIPS_RNG_BUFFER_SIZE, FIPS_TEST_MASK, FIPS_TEST_NAMES, FipsCtx, N_FIPS_TESTS};
use rng_tools::stats::{self, RngStat};
use rng_tools::sys::argp::{self, ARGP_ERR_UNKNOWN, Opt};
use rng_tools::sys::{self, Args, CAUGHT_SIGNAL, Timeval};
use std::sync::atomic::Ordering;

rng_tools::c_main!(main);

const LOGPREFIX: &[u8] = b"rngtest: ";

/// `argp_program_version`.
const PROGRAM_VERSION: &core::ffi::CStr = c"rngtest 6.17\nCopyright (c) 2004 by Henrique de Moraes Holschuh\nThis is free software; see the source for copying conditions.  There is NO warranty; not even for MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.";

const DOC: &core::ffi::CStr = c"Check the randomness of data using FIPS 140-2 RNG tests.\n\x0bFIPS tests operate on 20000-bit blocks.  Data is read from stdin.  Statistics and messages are sent to stderr.\n\nIf no errors happen nor any blocks fail the FIPS tests, the program will return exit status 0.  If any blocks fail the tests, the exit status will be 1.\n";

const OPTIONS: [Opt; 4] = [
    Opt::new(c"blockcount", b'c', Some(c"n"), c"Exit after processing n blocks (default: 0)"),
    Opt::new(c"pipe", b'p', None, c"Enable pipe mode: work silently, and echo to stdout all good blocks"),
    Opt::new(c"timedstats", b't', Some(c"n"), c"Dump statistics every n secods (default: 0)"),
    Opt::new(c"blockstats", b'b', Some(c"n"), c"Dump statistics every n blocks (default: 0)"),
];

/// `struct arguments`.
#[derive(Debug, Default)]
struct Arguments {
    blockstats: c_int,
    /// Microseconds.
    timedstats: u64,
    pipemode: bool,
    blockcount: c_int,
}

/// The statistics.
#[derive(Debug, Default)]
struct RngStats {
    /// Blocks reproved by FIPS 140-2.
    bad_fips_blocks: u64,
    /// Blocks approved by FIPS 140-2.
    good_fips_blocks: u64,
    /// Block failures per FIPS test.
    fips_failures: [u64; N_FIPS_TESTS],
    /// Bytes read from input.
    bytes_received: u64,
    /// Bytes sent to output.
    bytes_sent: u64,
    /// Block-receive time.
    source_blockfill: RngStat,
    /// FIPS run time.
    fips_blockfill: RngStat,
    /// Block-send time.
    sink_blockfill: RngStat,
    /// Program start time.
    progstart: Timeval,
}

#[derive(Debug)]
struct Rngtest {
    arguments: Arguments,
    rng_stats: RngStats,
    fipsctx: FipsCtx,
    exitstatus: c_int,
}

fn gotsigterm() -> bool {
    CAUGHT_SIGNAL.load(Ordering::SeqCst) != 0
}

/// `parse_opt()`'s `sscanf(arg, "%i", &n)` into an uninitialized `n`: (ok, n), where
/// ok is false for `argp_usage()`.
///
/// QUIRK: an argument with nothing to convert (empty, or only blanks) makes `sscanf()`
/// return EOF, not 0, so the check passes and the never-set `n` is used; see
/// [`sys::stale_stack_int`]. In the reference build that's a positive number around
/// 21,900.
fn parse_count(arg: Option<&[u8]>) -> (bool, c_int) {
    let (r, n) = sys::sscanf_int(arg.unwrap_or_default(), sys::stale_stack_int());
    (!(r == 0 || n < 0), n)
}

/// `init_sighandlers()`.
fn init_sighandlers() {
    // Handle SIGTERM and SIGINT the same way.
    if sys::catch_signal(libc::SIGTERM) < 0 {
        let mut m = b"unable to install signal handler for SIGTERM: ".to_vec();
        m.extend(sys::strerror(sys::errno()));
        sys::eprint(&m);
        sys::exit(EXIT_OSERR);
    }
    if sys::catch_signal(libc::SIGINT) < 0 {
        let mut m = b"unable to install signal handler for SIGINT: ".to_vec();
        m.extend(sys::strerror(sys::errno()));
        sys::eprint(&m);
        sys::exit(EXIT_OSERR);
    }
}

fn message(parts: &[&[u8]]) {
    sys::eprint(&parts.concat());
}

impl Rngtest {
    /// `xread()`: fill `buf` from stdin; 0, or -1 at a signal, end of input or error.
    fn xread(&mut self, buf: &mut [u8]) -> c_int {
        let mut off = 0usize;
        let mut size = buf.len();
        while size != 0 {
            let r = sys::read(0, &mut buf[off..off + size]);
            if r < 0 {
                if gotsigterm() {
                    return -1;
                }
                let e = sys::errno();
                if e == libc::EAGAIN || e == libc::EINTR {
                    continue;
                }
                break;
            } else if r == 0 {
                if !self.arguments.pipemode {
                    message(&[LOGPREFIX, b"entropy source drained\n"]);
                }
                return -1;
            }
            off += r as usize;
            size -= r as usize;
            self.rng_stats.bytes_received = self.rng_stats.bytes_received.wrapping_add(r as u64);
        }
        if size != 0 {
            message(&[LOGPREFIX, b"error reading input: ", &sys::strerror(sys::errno()), b"\n"]);
            self.exitstatus = EXIT_IOERR;
            return -1;
        }
        0
    }

    /// `xwrite()`: write `buf` to stdout; 0, or -1 at a signal or error.
    fn xwrite(&mut self, buf: &[u8]) -> c_int {
        let mut off = 0usize;
        let mut size = buf.len();
        while size != 0 {
            let r = sys::write(1, &buf[off..off + size]);
            if r < 0 {
                if gotsigterm() {
                    return -1;
                }
                let e = sys::errno();
                if e == libc::EAGAIN || e == libc::EINTR {
                    continue;
                }
                break;
            } else if r == 0 {
                message(&[LOGPREFIX, b"write channel stuck\n"]);
                self.exitstatus = EXIT_IOERR;
                return -1;
            }
            off += r as usize;
            size -= r as usize;
            self.rng_stats.bytes_sent = self.rng_stats.bytes_sent.wrapping_add(r as u64);
        }
        if size != 0 {
            message(&[LOGPREFIX, b"error writing to output: ", &sys::strerror(sys::errno()), b"\n"]);
            self.exitstatus = EXIT_IOERR;
            return -1;
        }
        0
    }

    /// `init_rng_stats()`.
    fn init_rng_stats(&mut self) {
        self.rng_stats = RngStats::default();
        self.rng_stats.progstart = sys::gettimeofday();
        stats::set_stat_prefix(LOGPREFIX);
    }

    /// `dump_rng_stats()`.
    fn dump_rng_stats(&self) {
        const BUF: usize = 256;
        let s = &self.rng_stats;
        let line = |b: Vec<u8>| message(&[&b, b"\n"]);
        let bits = (FIPS_RNG_BUFFER_SIZE * 8) as u64;
        line(stats::dump_stat_counter(BUF, b"bits received from input", s.bytes_received.wrapping_mul(8)));
        if self.arguments.pipemode {
            line(stats::dump_stat_counter(BUF, b"bits sent to output", s.bytes_sent.wrapping_mul(8)));
        }
        line(stats::dump_stat_counter(BUF, b"FIPS 140-2 successes", s.good_fips_blocks));
        line(stats::dump_stat_counter(BUF, b"FIPS 140-2 failures", s.bad_fips_blocks));
        for j in 0..N_FIPS_TESTS {
            line(stats::dump_stat_counter(BUF, FIPS_TEST_NAMES[j].as_bytes(), s.fips_failures[j]));
        }
        line(stats::dump_stat_bw(BUF, b"input channel speed", b"bits", &s.source_blockfill, bits));
        line(stats::dump_stat_bw(BUF, b"FIPS tests speed", b"bits", &s.fips_blockfill, bits));
        if self.arguments.pipemode {
            line(stats::dump_stat_bw(BUF, b"output channel speed", b"bits", &s.sink_blockfill, bits));
        }
        let now = sys::gettimeofday();
        message(&[
            LOGPREFIX,
            b"Program run time: ",
            stats::elapsed_time(&s.progstart, &now).to_string().as_bytes(),
            b" microseconds\n",
        ]);
    }

    /// `discard_initial_data()`: 32 bits of bootstrap data.
    fn discard_initial_data(&mut self) -> u32 {
        let mut tempbuf = [0u8; 4];
        // Do full startup discards when in pipe mode.
        if self.arguments.pipemode && self.xread(&mut tempbuf) != 0 {
            sys::exit(EXIT_FAIL);
        }
        // Bootstrap data for FIPS tests.
        if self.xread(&mut tempbuf) != 0 {
            sys::exit(EXIT_FAIL);
        }
        u32::from_le_bytes(tempbuf)
    }

    /// `do_rng_fips_test_loop()`.
    fn do_rng_fips_test_loop(&mut self) {
        let mut rng_buffer = [0u8; FIPS_RNG_BUFFER_SIZE];
        let mut runs: c_int = 0;
        let mut statruns: c_int = 0;
        let mut statdump = sys::gettimeofday();
        while !gotsigterm() {
            let start = sys::gettimeofday();
            if self.xread(&mut rng_buffer) != 0 {
                return;
            }
            let stop = sys::gettimeofday();
            stats::update_usectimer_stat(&mut self.rng_stats.source_blockfill, &start, &stop);

            let start = sys::gettimeofday();
            let fips_result = self.fipsctx.run_rng_test(&rng_buffer);
            let stop = sys::gettimeofday();
            stats::update_usectimer_stat(&mut self.rng_stats.fips_blockfill, &start, &stop);

            if fips_result != 0 {
                self.rng_stats.bad_fips_blocks += 1;
                for j in 0..N_FIPS_TESTS {
                    if fips_result & FIPS_TEST_MASK[j] != 0 {
                        self.rng_stats.fips_failures[j] += 1;
                    }
                }
            } else {
                self.rng_stats.good_fips_blocks += 1;
                if self.arguments.pipemode {
                    let start = sys::gettimeofday();
                    if self.xwrite(&rng_buffer) != 0 {
                        return;
                    }
                    let stop = sys::gettimeofday();
                    stats::update_usectimer_stat(&mut self.rng_stats.sink_blockfill, &start, &stop);
                }
            }

            if self.arguments.blockcount != 0 {
                runs = runs.wrapping_add(1);
                if runs >= self.arguments.blockcount {
                    break;
                }
            }

            let now = sys::gettimeofday();
            let by_blocks = self.arguments.blockstats != 0 && {
                statruns = statruns.wrapping_add(1);
                statruns >= self.arguments.blockstats
            };
            if by_blocks
                || (self.arguments.timedstats != 0 && stats::elapsed_time(&statdump, &now) > self.arguments.timedstats)
            {
                self.dump_rng_stats();
                statdump = sys::gettimeofday();
                statruns = 0;
            }
        }
    }
}

fn main(args: Args) -> c_int {
    let mut arguments = Arguments::default();
    argp::set_program(PROGRAM_VERSION, rng_tools::PACKAGE_BUGREPORT, EXIT_USAGE);
    argp::parse(args, &OPTIONS, DOC, &mut |key, arg, state| {
        match key as u8 {
            b'c' => match parse_count(arg) {
                (true, n) => arguments.blockcount = n,
                _ => state.usage(),
            },
            b'b' => match parse_count(arg) {
                (true, n) => arguments.blockstats = n,
                _ => state.usage(),
            },
            b't' => match parse_count(arg) {
                (true, n) => arguments.timedstats = 1_000_000u64.wrapping_mul(n as u64),
                _ => state.usage(),
            },
            b'p' => arguments.pipemode = true,
            _ => return ARGP_ERR_UNKNOWN,
        }
        0
    });

    if !arguments.pipemode {
        message(&[PROGRAM_VERSION.to_bytes(), b"\n\n"]);
    }

    init_sighandlers();

    let mut t =
        Rngtest { arguments, rng_stats: RngStats::default(), fipsctx: FipsCtx::new(0), exitstatus: EXIT_SUCCESS };
    t.init_rng_stats();

    if !t.arguments.pipemode {
        message(&[LOGPREFIX, b"starting FIPS tests...\n"]);
    }

    // Bootstrap the FIPS tests.
    let last32 = t.discard_initial_data();
    t.fipsctx = FipsCtx::new(last32);

    t.do_rng_fips_test_loop();

    t.dump_rng_stats();

    if t.exitstatus == EXIT_SUCCESS && (t.rng_stats.bad_fips_blocks != 0 || t.rng_stats.good_fips_blocks == 0) {
        t.exitstatus = EXIT_FAIL;
    }

    sys::exit(t.exitstatus)
}
