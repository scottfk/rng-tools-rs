//! `rngd`: `rngd.c`.
//!
//! Reads blocks from the entropy sources, checks each with the FIPS 140-2 tests, mixes
//! the good ones byte by byte and feeds them to the kernel's pool through
//! `/dev/random`; or, in test mode, only measures how fast the sources go.

#![cfg_attr(not(test), no_main)]

use core::ffi::{CStr, c_int};
use rng_tools::entsource;
use rng_tools::fips::{FIPS_RNG_BUFFER_SIZE, FipsCtx};
use rng_tools::linux::{self, KernelRng};
use rng_tools::namedpipe;
use rng_tools::rdrand::Drng;
use rng_tools::rngd::{
    AM_DAEMON, DEBUG, DRNG_OPT_AES, ENT_MAX, Kind, LOG_CONS, LOG_DAEMON, LOG_DEBUG, LOG_ERR, LOG_INFO, LOG_WARNING,
    MAX_RNG_FAILURES, MSG_SQUASH, NAMEDPIPE_OPT_PATH, NAMEDPIPE_OPT_TIMEOUT, OptTable, OptVal, Options, QUIET,
    RNG_OK_CREDIT, Rng, cat, message, message_entsrc, num,
};
use rng_tools::sys::argp::{self, ARGP_ERR_UNKNOWN, Opt};
use rng_tools::sys::caps::{self, CAP_EFFECTIVE, CAP_PERMITTED, CAP_SYS_ADMIN, Caps};
use rng_tools::sys::{self, Args, Fmt};
use rng_tools::util::write_pid_file;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::SeqCst};

rng_tools::c_main!(main);

const NSECS_IN_SECOND: f64 = 1.0e9;
const MEGABITS: f64 = 1048576.0;
const KILOBITS: f64 = 1024.0;

/// `rngd_program_version`, which `-v` prints (`argp_program_version` isn't set, so
/// argp has no `--version` of its own).
const RNGD_PROGRAM_VERSION: &[u8] = b"rngd 6.17\nCopyright 2001-2004 Jeff Garzik\nCopyright 2017 Neil Horman\nCopyright (c) 2001 by Philipp Rumpf\nThis is free software; see the source for copying conditions.  There is NO warranty; not even for MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.";

const DOC: &CStr = c"Check and feed random data from hardware device to kernel entropy pool.\n";

const OPTIONS: [Opt; 20] = [
    Opt::new(c"debug", b'd', None, c"Enable debug output"),
    Opt::new(c"foreground", b'f', None, c"Do not fork and become a daemon"),
    Opt::new(c"ignorefail", b'i', None, c"Ignore repeated fips failures"),
    Opt::new(c"background", b'b', None, c"Become a daemon (default)"),
    Opt::new(c"exclude", b'x', Some(c"n"), c"Disable the numbered entropy source specified"),
    Opt::new(c"include", b'n', Some(c"n"), c"Enable the numbered entropy source specified"),
    Opt::new(c"list", b'l', None, c"List the operational entropy sources on this system and exit"),
    Opt::new(c"option", b'O', Some(c"options"), c"rng specific options in the form source:key:value"),
    Opt::new(
        c"random-device",
        b'o',
        Some(c"file"),
        c"Kernel device used for random number output (default: /dev/random)",
    ),
    Opt::new(c"rng-device", b'r', Some(c"file"), c"Kernel device used for random number input (default: /dev/hwrng)"),
    Opt::new(c"test", b't', None, c"Enter test mode and report entropy production rates"),
    Opt::new(
        c"pid-file",
        b'p',
        Some(c"file"),
        c"File used for recording daemon PID, and multiple exclusion (default: /var/run/rngd.pid)",
    ),
    Opt::new(
        c"random-step",
        b's',
        Some(c"nnn"),
        c"Number of bytes written to random-device at a time (default: 64)",
    ),
    Opt::new(
        c"fill-watermark",
        b'W',
        Some(c"n"),
        c"Do not stop feeding entropy to random-device until at least n bits of entropy are available in the pool (default: 3/4 of poolsize), 0 <= n <= 256",
    ),
    Opt::new(c"quiet", b'q', None, c"Suppress all messages"),
    Opt::new(c"version", b'v', None, c"List rngd version"),
    Opt::new(c"entropy-count", b'e', Some(c"n"), c"Number of entropy bits to support (default: 8), 1 <= n <= 8"),
    Opt::new(c"force-reseed", b'R', Some(c"n"), c"Time in seconds to force adding entropy to the random device"),
    Opt::new(c"use-slow-sources", b'u', None, c"Always gather entropy from sources considered as \"slow\" too"),
    Opt::new(c"drop-privileges", b'D', Some(c"user:group"), c"Drop privileges to a user and group specified"),
];

/// `struct arguments`.
#[derive(Debug)]
struct Arguments {
    random_name: Vec<u8>,
    pid_file: Vec<u8>,
    random_step: c_int,
    fill_watermark: c_int,
    daemon: bool,
    test: bool,
    list: bool,
    ignorefail: bool,
    entropy_count: c_int,
    force_reseed: c_int,
    use_slow_sources: bool,
    drop_privs: bool,
    drop_uid: libc::uid_t,
    drop_gid: libc::gid_t,
}

impl Default for Arguments {
    fn default() -> Arguments {
        Arguments {
            random_name: b"/dev/random".to_vec(),
            pid_file: b"/var/run/rngd.pid".to_vec(),
            random_step: 64,
            fill_watermark: -1,
            daemon: true,
            test: false,
            list: false,
            ignorefail: false,
            entropy_count: 8,
            force_reseed: 60 * 5,
            use_slow_sources: false,
            drop_privs: false,
            drop_uid: 0,
            drop_gid: 0,
        }
    }
}

// What the signal handlers share with the loop.

/// `server_running`: cleared to stop.
static SERVER_RUNNING: AtomicBool = AtomicBool::new(true);
/// `do_reseed`: force a reseed.
static DO_RESEED: AtomicBool = AtomicBool::new(false);
/// Test mode: bytes gathered since the last alarm.
static ENT_GATHERED: AtomicU64 = AtomicU64::new(0);
static TEST_ITERATIONS: AtomicU64 = AtomicU64::new(0);
/// A `double`, as its bits.
static SUM_ENTROPY: AtomicU64 = AtomicU64::new(0);
static TEST_RUNNING: AtomicBool = AtomicBool::new(false);
static START_TEST: [AtomicI64; 2] = [AtomicI64::new(0), AtomicI64::new(0)];
static END_TEST: [AtomicI64; 2] = [AtomicI64::new(0), AtomicI64::new(0)];

fn store_now(t: &[AtomicI64; 2]) {
    let (s, ns) = sys::clock_monotonic();
    t[0].store(s, SeqCst);
    t[1].store(ns, SeqCst);
}

extern "C" fn term_signal(_: c_int) {
    SERVER_RUNNING.store(false, SeqCst);
}

extern "C" fn force_reseed_signal(_: c_int) {
    DO_RESEED.store(true, SeqCst);
}

/// `alarm_signal()`, in test mode: every second, the entropy gathered since the last.
/// As in C, it prints from the handler; it doesn't allocate.
extern "C" fn alarm_signal(_: c_int) {
    if !TEST_RUNNING.load(SeqCst) {
        store_now(&START_TEST);
        TEST_RUNNING.store(true, SeqCst);
    } else {
        let bits_gathered = ENT_GATHERED.load(SeqCst) as f64 * 8.0;
        let mut buf = [0u8; 128];
        let n = sys::snprintf_f64(&mut buf, c"Entropy gathered: %.6e bits\n", bits_gathered);
        message(LOG_CONS | LOG_INFO, &buf[..n]);
        let sum = f64::from_bits(SUM_ENTROPY.load(SeqCst)) + bits_gathered;
        SUM_ENTROPY.store(sum.to_bits(), SeqCst);
        TEST_ITERATIONS.fetch_add(1, SeqCst);
    }
    ENT_GATHERED.store(0, SeqCst);
    store_now(&END_TEST);
}

#[derive(Debug)]
struct Rngd {
    arguments: Arguments,
    entropy_sources: Vec<Rng>,
    options: Options,
    drng: Drng,
    kernel: Option<KernelRng>,
    /// `ignorefail`: ignore `MAX_RNG_FAILURES`.
    ignorefail: bool,
}

/// `isalpha()` in the C locale.
fn isalpha(c: u8) -> bool {
    c.is_ascii_alphabetic()
}

impl Rngd {
    fn find_ent_src_idx_by_sname(&self, sname: &[u8]) -> c_int {
        for (i, s) in self.entropy_sources.iter().enumerate() {
            if sname.starts_with(s.rng_sname) {
                return i as c_int;
            }
        }
        -1
    }

    /// `find_ent_src_idx()`: a short name (any name the argument starts with), or a
    /// deprecated index; the index or `-errno`.
    ///
    /// QUIRK: an index is `strtoul()` cut to an `int`, unchecked below 0: `''` is
    /// `hwrng`, `-1` or `4294967295` is -1, an error with no message.
    fn find_ent_src_idx(&self, name_idx: &[u8]) -> c_int {
        if name_idx.first().is_some_and(|&c| isalpha(c)) {
            let idx = self.find_ent_src_idx_by_sname(name_idx);
            if idx == -1 {
                message(LOG_CONS | LOG_WARNING, &cat(&[b"Unknown entropy source ", name_idx, b"\n"]));
                return -libc::EINVAL;
            }
            idx
        } else {
            let idx = sys::strtoul10(name_idx) as c_int;
            if idx >= ENT_MAX as c_int {
                message(LOG_CONS | LOG_INFO, &cat(&[b"option index out of range: ", &num(idx), b"\n"]));
                return -libc::ERANGE;
            }
            message(
                LOG_CONS | LOG_INFO,
                b"Note, reference of entropy sources by index is deprecated, use entropy source short name instead\n",
            );
            idx
        }
    }

    /// `-O source[:key:value]`.
    fn parse_rng_option(&mut self, arg: &[u8]) -> c_int {
        let colon = arg.iter().position(|&c| c == b':');
        let idx = self.find_ent_src_idx(&arg[..colon.unwrap_or(arg.len())]);
        if idx < 0 {
            return idx;
        }
        let src = &self.entropy_sources[idx as usize];
        let Some(colon) = colon else {
            message(
                LOG_CONS | LOG_INFO,
                &cat(&[b"Available options for ", src.rng_name, b" (", src.rng_sname, b")\n"]),
            );
            if let Some(t) = src.options {
                for o in self.options.table(t) {
                    let v = match &o.val {
                        OptVal::Int(v) => num(v),
                        OptVal::Str(s) => s.clone(),
                    };
                    message(LOG_CONS | LOG_INFO, &cat(&[b"key: [", o.key, b"]\tdefault value: [", &v, b"]\n"]));
                }
            }
            return -libc::ERANGE;
        };
        let rest = &arg[colon + 1..];
        let Some(c2) = rest.iter().position(|&c| c == b':') else {
            message(LOG_CONS | LOG_ERR, b"Options tuple not specified correctly\n");
            return -libc::EINVAL;
        };
        let (optkey, strval) = (&rest[..c2], &rest[c2 + 1..]);
        let val = sys::strtoul10(strval) as i64;
        if val == i64::MAX {
            message(LOG_CONS | LOG_INFO, b"rng option was not parsable\n");
            return -libc::ERANGE;
        }
        if let Some(t) = src.options {
            for o in self.options.table_mut(t) {
                if o.key == optkey {
                    o.val = match o.val {
                        OptVal::Int(_) => OptVal::Int(val as c_int),
                        OptVal::Str(_) => OptVal::Str(strval.to_vec()),
                    };
                    return 0;
                }
            }
        }
        message(LOG_CONS | LOG_INFO, &cat(&[b"Option ", optkey, b" not found for source idx ", &num(idx), b"\n"]));
        -libc::ERANGE
    }

    /// `-D user:group`: names, or numbers when no name matches.
    fn parse_drop_privileges(&mut self, arg: &[u8]) -> c_int {
        let Some(colon) = arg.iter().position(|&c| c == b':') else {
            message(LOG_CONS | LOG_ERR, b"No colon found in user:group tuple\n");
            return -libc::EINVAL;
        };
        if colon == 0 || colon + 1 == arg.len() {
            message(LOG_CONS | LOG_ERR, b"No user or group name found in user:group tuple\n");
            return -libc::EINVAL;
        }
        let (user, group) = (&arg[..colon], &arg[colon + 1..]);
        let usrent = match sys::getpwnam(user) {
            Some(u) => u,
            None => {
                let (nuid, junk) = sys::strtol10(user);
                match if junk { None } else { sys::getpwuid(nuid as libc::uid_t) } {
                    Some(u) => u,
                    None => {
                        message(LOG_CONS | LOG_ERR, &cat(&[b"User '", user, b"' not found\n"]));
                        return -libc::EINVAL;
                    }
                }
            }
        };
        let grpent = match sys::getgrnam(group) {
            Some(g) => g,
            None => {
                let (ngid, junk) = sys::strtol10(group);
                match if junk { None } else { sys::getgrgid(ngid as libc::gid_t) } {
                    Some(g) => g,
                    None => {
                        message(LOG_CONS | LOG_ERR, &cat(&[b"Group '", group, b"' not found\n"]));
                        return -libc::EINVAL;
                    }
                }
            }
        };
        self.arguments.drop_uid = usrent.1;
        self.arguments.drop_gid = grpent.1;
        self.arguments.drop_privs = true;
        message(
            LOG_CONS | LOG_DEBUG,
            &cat(&[
                b"Trying to drop privileges to ",
                &usrent.0,
                b"(",
                &num(usrent.1 as c_int),
                b")/",
                &grpent.0,
                b"(",
                &num(grpent.1 as c_int),
                b")\n",
            ]),
        );
        0
    }

    /// `parse_opt()`.
    fn parse_opt(&mut self, key: c_int, arg: Option<&[u8]>, state: &mut argp::State<'_>) -> c_int {
        let a = arg.unwrap_or_default();
        let Ok(k) = u8::try_from(key) else { return ARGP_ERR_UNKNOWN };
        let args = &mut self.arguments;
        match k {
            b'd' => DEBUG.store(true, SeqCst),
            b'o' => args.random_name = a.to_vec(),
            b'O' => return self.parse_rng_option(a),
            b'x' | b'n' => {
                let idx = self.find_ent_src_idx(a);
                if idx < 0 {
                    return idx;
                }
                let s = &mut self.entropy_sources[idx as usize];
                s.disabled = k == b'x';
                let what: &[u8] = if k == b'x' { b"Disabling " } else { b"Enabling " };
                message(LOG_CONS | LOG_INFO, &cat(&[what, &num(idx), b": ", s.rng_name, b" (", s.rng_sname, b")\n"]));
            }
            b'l' => args.list = true,
            b'p' => args.pid_file = a.to_vec(),
            b'r' => self.entropy_sources[Kind::Hwrng as usize].rng_fname = a.to_vec(),
            b'f' => args.daemon = false,
            b't' => {
                args.daemon = false;
                args.test = true;
            }
            b'b' => args.daemon = true,
            b'i' => args.ignorefail = true,
            b's' => {
                // Straight into arguments->random_step: nothing to convert leaves it.
                let (r, n) = sys::sscanf_int(a, args.random_step);
                if r == 0 {
                    state.usage();
                }
                args.random_step = n;
                if !(0..=FIPS_RNG_BUFFER_SIZE as c_int).contains(&args.random_step) {
                    args.random_step = FIPS_RNG_BUFFER_SIZE as c_int;
                }
            }
            b'W' | b'e' | b'R' => {
                // QUIRK: into an uninitialized int; see sys::stale_heap_int().
                let (r, n) = sys::sscanf_int(a, sys::stale_heap_int());
                let ok = match k {
                    b'W' => (0..=256).contains(&n),
                    b'e' => (0..=8).contains(&n),
                    _ => n >= 0,
                };
                if r == 0 || !ok {
                    state.usage();
                } else {
                    match k {
                        b'W' => args.fill_watermark = n,
                        b'e' => args.entropy_count = n,
                        _ => args.force_reseed = n,
                    }
                }
            }
            b'q' => QUIET.store(true, SeqCst),
            b'v' => {
                message(LOG_CONS | LOG_INFO, &cat(&[RNGD_PROGRAM_VERSION, b"\n"]));
                sys::exit(0);
            }
            b'u' => args.use_slow_sources = true,
            b'D' => return self.parse_drop_privileges(a),
            _ => return ARGP_ERR_UNKNOWN,
        }
        0
    }

    /// The source's `xread`; a source this build doesn't have has none, and C calls
    /// the NULL pointer.
    fn xread(&mut self, i: usize, buf: &mut [u8]) -> c_int {
        let src = &mut self.entropy_sources[i];
        match src.kind {
            Kind::Hwrng => entsource::xread(src, buf),
            Kind::Tpm => entsource::xread_tpm(src, buf),
            Kind::Rdrand => self.drng.xread_drng(self.options.int(OptTable::Drng, DRNG_OPT_AES) != 0, buf),
            Kind::Namedpipe => {
                let path = self.options.str(OptTable::Namedpipe, NAMEDPIPE_OPT_PATH).to_vec();
                let timeout = self.options.int(OptTable::Namedpipe, NAMEDPIPE_OPT_TIMEOUT);
                namedpipe::xread_namedpipe(src, &path, timeout, buf)
            }
            _ => sys::null_call(),
        }
    }

    /// The source's `init` (only called for the sources this build has).
    fn init(&mut self, i: usize) -> c_int {
        let src = &mut self.entropy_sources[i];
        match src.kind {
            Kind::Hwrng => entsource::init_entropy_source(src),
            Kind::Tpm => entsource::init_tpm_entropy_source(src),
            Kind::Rdrand => self.drng.init(src.rng_sname),
            Kind::Namedpipe => {
                let path = self.options.str(OptTable::Namedpipe, NAMEDPIPE_OPT_PATH).to_vec();
                let timeout = self.options.int(OptTable::Namedpipe, NAMEDPIPE_OPT_TIMEOUT);
                namedpipe::init_namedpipe_entropy_source(src, &path, timeout)
            }
            _ => unreachable!("init of a source this build doesn't have"),
        }
    }

    /// `discard_initial_data()`: throw away 32 bits of what is probably stale initial
    /// state, then return the next 32 (to bootstrap the FIPS continuous test). Read
    /// errors are ignored: the bytes are whatever is in the buffer.
    fn discard_initial_data(&mut self, i: usize) -> u32 {
        let mut tempbuf = [0u8; 4];
        self.xread(i, &mut tempbuf);
        self.xread(i, &mut tempbuf);
        u32::from_le_bytes(tempbuf)
    }

    /// `update_kernel_random()`: mix the sources' blocks byte by byte, `random_step`
    /// bytes at a time, into the kernel, until a block runs out.
    fn update_kernel_random(&mut self, random_step: c_int) -> c_int {
        let mut buf = [0u8; FIPS_RNG_BUFFER_SIZE];
        let step = random_step as usize;
        message(LOG_DAEMON | LOG_DEBUG, b"entropy successfully gathered, preparing it for the kernel\n");
        loop {
            if !SERVER_RUNNING.load(SeqCst) {
                return 0;
            }
            if DO_RESEED.load(SeqCst) {
                DO_RESEED.store(false, SeqCst);
                sys::alarm(self.arguments.force_reseed as u32);
            }
            // Mix the sources on byte level, so the kernel always gets data from all
            // of them, in case one isn't as random as expected.
            let mut p = 0;
            while p < step {
                let progress = p;
                for iter in self.entropy_sources.iter_mut() {
                    let eb = &mut iter.entropy_buf;
                    if !eb.valid {
                        continue;
                    }
                    buf[p] = eb.entropy[eb.used_pos];
                    p += 1;
                    eb.used_pos += 1;
                    if eb.used_pos == FIPS_RNG_BUFFER_SIZE {
                        eb.valid = false;
                    }
                    if p >= step {
                        break;
                    }
                }
                // No source added anything: they're all used up (the bytes of a
                // partial step are dropped).
                if p == progress {
                    return 0;
                }
            }
            let (entropy_count, daemon) = (self.arguments.entropy_count, self.arguments.daemon);
            let kernel = self.kernel.as_mut().unwrap();
            let rc = kernel.random_add_entropy(&buf[..step], entropy_count, daemon);
            if rc == -1 {
                // Not much to do but wait and try again.
                kernel.random_sleep();
                continue;
            }
            let pool = kernel.kent_pool_size;
            message(LOG_DAEMON | LOG_DEBUG, &cat(&[b"Added ", &num(rc), b"/", &num(pool), b" bits entropy\n"]));
            if rc >= pool.wrapping_sub(64) {
                message(LOG_DAEMON | LOG_DEBUG, &cat(&[b"Pool full at ", &num(pool), b", sleeping!\n"]));
                kernel.random_sleep();
            }
        }
    }

    /// `random_test_sink()`: count what was gathered, starting the alarm the first
    /// time.
    fn random_test_sink(&mut self, _random_step: c_int) -> c_int {
        if ENT_GATHERED.load(SeqCst) == 0 {
            sys::alarm(1);
        }
        for iter in &self.entropy_sources {
            if iter.entropy_buf.valid {
                ENT_GATHERED.fetch_add(FIPS_RNG_BUFFER_SIZE as u64, SeqCst);
            }
        }
        0
    }

    /// `do_loop()`.
    fn do_loop(&mut self, random_step: c_int) {
        let test = self.arguments.test;
        // continue_trying:
        loop {
            let mut no_work = 0;
            while no_work < 100 {
                let mut work_done = false;
                let mut buffers_filled = 0;
                // Slow sources (like jitterentropy) only when the fast ones gave
                // nothing in the last round, as they can block.
                let try_slow_sources = if no_work != 0 {
                    message(LOG_DAEMON | LOG_DEBUG, b"Couldn't get entropy in last loop, enabling slow sources\n");
                    true
                } else {
                    false
                };
                for i in 0..ENT_MAX {
                    {
                        let iter = &mut self.entropy_sources[i];
                        // Empty each buffer before gathering, even with bytes left.
                        iter.entropy_buf.valid = false;
                        iter.entropy_buf.used_pos = 0;
                        if !try_slow_sources && !self.arguments.use_slow_sources && iter.slow_source {
                            continue;
                        }
                    }
                    // retry_same:
                    loop {
                        if !SERVER_RUNNING.load(SeqCst) {
                            return;
                        }
                        if self.entropy_sources[i].disabled {
                            break; // failed, no work
                        }
                        message(
                            LOG_DAEMON | LOG_DEBUG,
                            &cat(&[b"Reading entropy from ", self.entropy_sources[i].rng_name, b"\n"]),
                        );
                        let mut buf = std::mem::take(&mut self.entropy_sources[i].entropy_buf.entropy);
                        let retval = self.xread(i, &mut buf);
                        let iter = &mut self.entropy_sources[i];
                        iter.entropy_buf.entropy = buf;
                        if retval != 0 {
                            break; // failed, no work
                        }
                        work_done = true;
                        if self.arguments.ignorefail || test {
                            iter.entropy_buf.valid = true;
                        } else {
                            message(LOG_DAEMON | LOG_DEBUG, b"Running FIPS test on entropy\n");
                            let block: &[u8; FIPS_RNG_BUFFER_SIZE] =
                                iter.entropy_buf.entropy.as_slice().try_into().unwrap();
                            let fipsret = iter.fipsctx.as_mut().unwrap().run_rng_test(block);
                            if fipsret != 0 {
                                message(
                                    LOG_DAEMON | LOG_DEBUG,
                                    &cat(&[b"FIPS test failed (return code ", &num(fipsret), b")\n"]),
                                );
                            } else {
                                iter.entropy_buf.valid = true;
                            }
                        }
                        if iter.entropy_buf.valid {
                            iter.success += 1;
                            buffers_filled += 1;
                            if iter.success >= RNG_OK_CREDIT {
                                if iter.failures != 0 {
                                    iter.failures -= 1;
                                }
                                iter.success = 0;
                            }
                            break; // succeeded
                        }
                        iter.failures += 1;
                        if iter.failures <= MAX_RNG_FAILURES / 4 {
                            // FIPS tests have false positives.
                            message(
                                LOG_DAEMON | LOG_DEBUG,
                                &cat(&[b"FIPS failure from ", iter.rng_name, b", retrying\n"]),
                            );
                            continue;
                        }
                        if iter.failures >= MAX_RNG_FAILURES && !self.ignorefail {
                            message(
                                LOG_DAEMON | LOG_ERR,
                                &cat(&[b"too many FIPS failures, disabling entropy source ", iter.rng_name, b"\n"]),
                            );
                            // (No source this build has needs closing.)
                            iter.disabled = true;
                        }
                        break;
                    }
                }
                if buffers_filled != 0 {
                    // Some entropy: mix it and feed it to the kernel.
                    if test {
                        self.random_test_sink(random_step);
                    } else {
                        self.update_kernel_random(random_step);
                    }
                }
                // Don't hog the CPU if no sources have returned data.
                if !work_done {
                    sys::sched_yield();
                }
                no_work = if work_done { 0 } else { no_work + 1 };
            }

            // No entropy in 100 rounds: disable whatever isn't slow or intermittent.
            let mut sources_left = 0;
            for iter in self.entropy_sources.iter_mut() {
                if !iter.slow_source && !iter.intermittent_source && !iter.disabled {
                    message(LOG_DAEMON | LOG_WARNING, &cat(&[b"Too Slow: Disabling ", iter.rng_name, b"\n"]));
                    iter.disabled = true;
                }
                if !iter.disabled {
                    sources_left += 1;
                }
            }
            if sources_left != 0 {
                message(LOG_DAEMON | LOG_WARNING, b"Entropy Generation is slow, consider tuning/adding sources\n");
                continue;
            }
            message(LOG_DAEMON | LOG_ERR, b"No entropy sources working, exiting rngd\n");
            return;
        }
    }

    /// `close_all_entropy_sources()`.
    ///
    /// QUIRK: "Shutting down" is said for every enabled source, including one this
    /// build doesn't have (`-n jitter`).
    fn close_all_entropy_sources(&mut self) {
        for s in &self.entropy_sources {
            if !s.disabled {
                message_entsrc(s.rng_sname, LOG_DAEMON | LOG_INFO, b"Shutting down\n");
            }
            // No source this build has has a close function.
        }
    }
}

/// `drop_privileges()`: to `drop_uid`/`drop_gid`, keeping only `CAP_SYS_ADMIN` (for
/// the `/dev/random` ioctls), then check it can't be undone. 0, or 1.
fn drop_privileges(drop_uid: libc::uid_t, drop_gid: libc::gid_t) -> c_int {
    let err = |what: &[u8]| {
        message(LOG_DAEMON | LOG_ERR, &cat(&[what, &sys::strerror(sys::errno()), b"\n"]));
        1
    };
    let curr_uid = caps::geteuid();
    let curr_gid = caps::getegid();
    if !caps::cap_is_supported(CAP_SYS_ADMIN) {
        message(LOG_DAEMON | LOG_ERR, b"Capability CAP_SYS_ADMIN is not present\n");
        return 1;
    }
    // Keep the capabilities across the identity change.
    if caps::set_keepcaps(1) != 0 {
        return err(b"Cannot keep capabilities after dropping privileges: ");
    }
    if caps::setgroups1(drop_gid) != 0 {
        return err(b"setgroups() failed: ");
    }
    if caps::setresgid(drop_gid) != 0 {
        return err(b"setresgid() failed: ");
    }
    if caps::setresuid(drop_uid) != 0 {
        return err(b"setresuid() failed: ");
    }
    // Drop every capability but CAP_SYS_ADMIN, effective and permitted.
    let Some(mut c) = Caps::init() else {
        return err(b"cap_init() failed: ");
    };
    if c.set_flag(CAP_PERMITTED, CAP_SYS_ADMIN) != 0 || c.set_flag(CAP_EFFECTIVE, CAP_SYS_ADMIN) != 0 {
        let r = err(b"Cannot manipulate capability data structure: ");
        c.free();
        return r;
    }
    if c.set_proc() != 0 {
        let r = err(b"Cannot set CAP_SYS_ADMIN capability: ");
        c.free();
        return r;
    }
    if c.free() != 0 {
        // We can continue with this error.
        message(LOG_DAEMON | LOG_DEBUG, &cat(&[b"cap_free() failed: ", &sys::strerror(sys::errno()), b"\n"]));
    }
    // Don't keep the capability over any further identity changes.
    if caps::set_keepcaps(0) != 0 {
        return err(b"prctl() failed: ");
    }
    // Check: the new user and group, and no way back to the old.
    if curr_gid != drop_gid && (caps::getegid() != drop_gid || caps::setegid(curr_gid) >= 0) {
        message(LOG_DAEMON | LOG_ERR, b"Group privileges drop was not successfull\n");
        return 1;
    }
    if curr_uid != drop_uid && (caps::geteuid() != drop_uid || caps::seteuid(curr_uid) >= 0) {
        message(LOG_DAEMON | LOG_ERR, b"User privileges drop was not successfull\n");
        return 1;
    }
    let (ret, supp_gid) = caps::getgroups1(drop_gid);
    if !(0..=1).contains(&ret) || (ret == 1 && supp_gid != drop_gid) {
        message(LOG_DAEMON | LOG_ERR, b"Supplemental groups drop was not successfull\n");
        return 1;
    }
    message(
        LOG_DAEMON | LOG_INFO,
        &cat(&[
            b"Process privileges have been dropped to ",
            &num(caps::geteuid() as c_int),
            b":",
            &num(caps::getegid() as c_int),
            b"\n",
        ]),
    );
    0
}

fn main(argv: Args) -> c_int {
    sys::openlog(c"rngd", LOG_DAEMON);
    argp::set_bug_address(rng_tools::PACKAGE_BUGREPORT);
    let mut d = Rngd {
        arguments: Arguments::default(),
        entropy_sources: Rng::table(),
        options: Options::default(),
        drng: Drng::default(),
        kernel: None,
        ignorefail: false,
    };
    if argp::parse(argv, &OPTIONS, DOC, &mut |k, a, s| d.parse_opt(k, a, s)) < 0 {
        return 1;
    }

    let mut pid_fd = -1;
    if d.arguments.daemon && !d.arguments.list {
        AM_DAEMON.store(true, SeqCst);
        if sys::daemon(0, 0) < 0 {
            message(LOG_CONS | LOG_INFO, &cat(&[b"can't daemonize: ", &sys::strerror(sys::errno()), b"\n"]));
            return 1;
        }
        // A valid, locked pid file is required.
        pid_fd = write_pid_file(&d.arguments.pid_file);
        if pid_fd < 0 {
            return 1;
        }
    }

    let list_line = |i: usize, s: &Rng| {
        message(LOG_CONS | LOG_INFO, &cat(&[&num(i), b": ", s.rng_name, b" (", s.rng_sname, b")\n"]));
    };
    if d.arguments.list {
        let mut found = false;
        message(LOG_CONS | LOG_INFO, b"Entropy sources that are available but disabled\n");
        for (i, s) in d.entropy_sources.iter_mut().enumerate() {
            if s.built && s.disabled {
                found = true;
                list_line(i, s);
                s.failed_init = false;
            }
        }
        if !found {
            message(LOG_CONS | LOG_INFO, b"None\n");
        }
        MSG_SQUASH.store(true, SeqCst);
    } else {
        message(LOG_DAEMON | LOG_INFO, b"Initializing available sources\n");
    }

    let mut ent_sources = 0;
    for i in 0..ENT_MAX {
        let s = &d.entropy_sources[i];
        if s.built && !s.disabled {
            if d.init(i) == 0 {
                ent_sources += 1;
                let last32 = d.discard_initial_data(i);
                let s = &mut d.entropy_sources[i];
                s.fipsctx = Some(FipsCtx::new(last32));
                message_entsrc(s.rng_sname, LOG_DAEMON | LOG_INFO, b"Initialized\n");
                s.failed_init = false;
            } else {
                let s = &mut d.entropy_sources[i];
                message_entsrc(s.rng_sname, LOG_DAEMON | LOG_ERR, b"Initialization Failed\n");
                s.disabled = true;
                s.failed_init = true;
            }
        }
    }

    if d.arguments.list {
        // QUIRK: always 1.
        let rc = 1;
        MSG_SQUASH.store(false, SeqCst);
        message(LOG_CONS | LOG_INFO, b"Available and enabled entropy sources:\n");
        for (i, s) in d.entropy_sources.iter().enumerate() {
            if s.built && !s.disabled {
                list_line(i, s);
            }
        }
        // QUIRK: "initalization".
        message(LOG_CONS | LOG_INFO, b"Available entropy sources that failed initalization:\n");
        for (i, s) in d.entropy_sources.iter().enumerate() {
            if s.built && s.disabled && s.failed_init {
                list_line(i, s);
            }
        }
        QUIET.store(true, SeqCst);
        d.close_all_entropy_sources();
        return rc;
    }

    if ent_sources == 0 {
        message(LOG_DAEMON | LOG_ERR, b"Can't open any entropy source\n");
        message(LOG_DAEMON | LOG_ERR, b"Maybe RNG device modules are not loaded\n");
        return 1;
    }
    // The entropy sink: open the random device.
    d.kernel = Some(linux::init_kernel_rng(&d.arguments.random_name, &mut d.arguments.fill_watermark));

    // Every privileged operation is done: drop privileges if asked to.
    if d.arguments.drop_privs && drop_privileges(d.arguments.drop_uid, d.arguments.drop_gid) != 0 {
        return 1;
    }

    // Always caught, to shut down gracefully.
    sys::signal(libc::SIGINT, term_signal);
    sys::signal(libc::SIGTERM, term_signal);
    if d.arguments.test {
        message(LOG_CONS | LOG_INFO, b"Entering test mode...no entropy will be delivered to the kernel\n");
        sys::signal(libc::SIGALRM, alarm_signal);
    } else if d.arguments.force_reseed != 0 {
        // The alarm wakes us up to force a reseed.
        sys::signal(libc::SIGALRM, force_reseed_signal);
        sys::alarm(d.arguments.force_reseed as u32);
    }
    if d.arguments.ignorefail {
        d.ignorefail = true;
    }

    d.do_loop(d.arguments.random_step);
    d.close_all_entropy_sources();

    let test_iterations = TEST_ITERATIONS.load(SeqCst);
    if d.arguments.test && test_iterations != 0 {
        let (s0, ns0) = (START_TEST[0].load(SeqCst), START_TEST[1].load(SeqCst));
        let (s1, ns1) = (END_TEST[0].load(SeqCst), END_TEST[1].load(SeqCst));
        let mut test_time = (s1 - s0) as f64;
        test_time = (test_time * NSECS_IN_SECOND + (ns1 - ns0) as f64) / NSECS_IN_SECOND;
        let sum_entropy = f64::from_bits(SUM_ENTROPY.load(SeqCst));
        let (fmt, rate) = if sum_entropy / test_time >= MEGABITS {
            (
                c"\nEntropy rate: %6.4g Mbits/sec averaged over %lu iterations for %6.4g seconds\n",
                sum_entropy / test_time / MEGABITS,
            )
        } else {
            (
                c"\nEntropy rate: %6.4g Kbits/sec averaged over %lu iterations for %6.4g seconds\n",
                sum_entropy / test_time / KILOBITS,
            )
        };
        let line = sys::snprintf(256, fmt, &[Fmt::F64(rate), Fmt::U64(test_iterations), Fmt::F64(test_time)]);
        message(LOG_CONS | LOG_INFO, &line);
    }

    if pid_fd >= 0 {
        sys::unlink(&d.arguments.pid_file);
    }
    0
}
