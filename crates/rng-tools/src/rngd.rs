//! `rngd.h`: an entropy source, its options, and `rngd`'s messages.

use crate::fips::{FIPS_RNG_BUFFER_SIZE, FipsCtx};
use crate::sys;
use core::ffi::c_int;
use std::sync::atomic::{AtomicBool, Ordering};

/// Failures before a source is disabled.
pub const MAX_RNG_FAILURES: c_int = 25;
/// Good blocks that take one failure back (~1:1250 false positives).
pub const RNG_OK_CREDIT: c_int = 1000;

/// `LOG_ERR`.
pub const LOG_ERR: c_int = 3;
/// `LOG_WARNING`.
pub const LOG_WARNING: c_int = 4;
/// `LOG_INFO`.
pub const LOG_INFO: c_int = 6;
/// `LOG_DEBUG`.
pub const LOG_DEBUG: c_int = 7;
/// `LOG_CONS`: an `openlog()` option, which the C code also ORs into priorities.
///
/// As a priority bit it changes the level: `LOG_CONS|LOG_WARNING` is `LOG_INFO`.
/// (Only option parsing uses it, before any syslog, so nothing shows it.)
pub const LOG_CONS: c_int = 2;
/// `LOG_DAEMON`.
pub const LOG_DAEMON: c_int = 3 << 3;

/// `am_daemon`: messages go to syslog.
pub static AM_DAEMON: AtomicBool = AtomicBool::new(false);
/// `msg_squash`: no messages on the console.
pub static MSG_SQUASH: AtomicBool = AtomicBool::new(false);
/// `quiet`: no messages at all.
pub static QUIET: AtomicBool = AtomicBool::new(false);
/// `arguments->debug`: debug messages too.
pub static DEBUG: AtomicBool = AtomicBool::new(false);

/// The `message()` macro: to syslog when a daemon, else to stderr, unless quiet,
/// squashed, or a debug message without `-d`. Doesn't allocate for messages under
/// 256 bytes (it's called from a signal handler, as in C).
pub fn message(priority: c_int, msg: &[u8]) {
    if QUIET.load(Ordering::SeqCst) {
        return;
    }
    if !DEBUG.load(Ordering::SeqCst) && priority & 7 == LOG_DEBUG {
        return;
    }
    if AM_DAEMON.load(Ordering::SeqCst) {
        sys::syslog(priority, msg);
    } else if !MSG_SQUASH.load(Ordering::SeqCst) {
        sys::eprint(msg);
    }
}

/// The `message_entsrc()` macro: `message()` with `"[%-6s]: "` and the source's
/// short name first.
pub fn message_entsrc(sname: &[u8], priority: c_int, msg: &[u8]) {
    if QUIET.load(Ordering::SeqCst) {
        return;
    }
    let mut m = Vec::with_capacity(msg.len() + 16);
    m.push(b'[');
    m.extend_from_slice(sname);
    m.resize(m.len() + 6usize.saturating_sub(sname.len()), b' ');
    m.extend_from_slice(b"]: ");
    m.extend_from_slice(msg);
    message(priority, &m);
}

/// Concatenates message parts.
pub fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// `%d` and the like.
pub fn num(n: impl core::fmt::Display) -> Vec<u8> {
    n.to_string().into_bytes()
}

/// The entropy sources, in the table's order (`entropy_indexes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Hwrng,
    Tpm,
    Rdrand,
    Darn,
    Rndr,
    Nist,
    Jitter,
    Pkcs11,
    Rtlsdr,
    Qrypt,
    Namedpipe,
}

/// `ENT_MAX`.
pub const ENT_MAX: usize = 11;

/// The option tables (`drng_options` and so on), indexed by [`Rng::options`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptTable {
    Drng,
    Darn,
    Jitter,
    Pkcs11,
    Nist,
    Rtlsdr,
    Qrypt,
    Namedpipe,
}

/// An option's value (`VAL_INT` or `VAL_STRING`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptVal {
    Int(c_int),
    Str(Vec<u8>),
}

/// `struct rng_option`.
#[derive(Debug, Clone)]
pub struct RngOption {
    pub key: &'static [u8],
    pub val: OptVal,
}

fn int(key: &'static [u8], v: c_int) -> RngOption {
    RngOption { key, val: OptVal::Int(v) }
}

fn string(key: &'static [u8], v: &[u8]) -> RngOption {
    RngOption { key, val: OptVal::Str(v.to_vec()) }
}

/// `DRNG_OPT_AES`.
pub const DRNG_OPT_AES: usize = 0;
/// `NAMEDPIPE_OPT_PATH`.
pub const NAMEDPIPE_OPT_PATH: usize = 0;
/// `NAMEDPIPE_OPT_TIMEOUT`.
pub const NAMEDPIPE_OPT_TIMEOUT: usize = 1;

/// All the option tables, with their defaults.
#[derive(Debug, Clone)]
pub struct Options {
    pub tables: Vec<Vec<RngOption>>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            tables: vec![
                vec![int(b"use_aes", 0)],
                vec![int(b"use_aes", 1)],
                vec![
                    int(b"thread_count", 4),
                    int(b"buffer_size", 16535),
                    int(b"refill_thresh", 16535),
                    int(b"retry_count", 1),
                    int(b"retry_delay", -1),
                    int(b"use_aes", 1),
                    int(b"force_soft_timer", 0),
                    int(b"timeout", 5),
                ],
                vec![string(b"engine_path", b"/usr/lib64/opensc-pkcs11.so"), int(b"chunk_size", 1)],
                vec![int(b"use_aes", 1)],
                vec![
                    int(b"device_id", 0),
                    int(b"freq_min", 90000000),
                    int(b"freq_max", 110000000),
                    int(b"sample_min", 1000000),
                    int(b"sample_max", 2800000),
                ],
                vec![string(b"tokenfile", b"/etc/qrypt.token"), int(b"delay", 28800)],
                vec![string(b"path", b""), int(b"timeout", 5)],
            ],
        }
    }
}

impl Options {
    pub fn table(&self, t: OptTable) -> &[RngOption] {
        &self.tables[t as usize]
    }

    pub fn table_mut(&mut self, t: OptTable) -> &mut [RngOption] {
        &mut self.tables[t as usize]
    }

    /// An integer option's value.
    pub fn int(&self, t: OptTable, i: usize) -> c_int {
        match self.table(t)[i].val {
            OptVal::Int(v) => v,
            OptVal::Str(_) => unreachable!(),
        }
    }

    /// A string option's value.
    pub fn str(&self, t: OptTable, i: usize) -> &[u8] {
        match &self.table(t)[i].val {
            OptVal::Str(v) => v,
            OptVal::Int(_) => unreachable!(),
        }
    }
}

/// `struct entropy_buf`: a source's block before it's mixed with the others.
#[derive(Debug, Clone)]
pub struct EntropyBuf {
    pub entropy: Vec<u8>,
    pub valid: bool,
    pub used_pos: usize,
}

/// `struct rng`: one entropy source.
#[derive(Debug, Clone)]
pub struct Rng {
    pub kind: Kind,
    pub rng_name: &'static [u8],
    pub rng_sname: &'static [u8],
    pub rng_fname: Vec<u8>,
    pub rng_fd: c_int,
    pub disabled: bool,
    pub failed_init: bool,
    pub failures: c_int,
    pub success: c_int,
    /// Slow sources take a long time to produce entropy.
    pub slow_source: bool,
    /// Intermittent sources may sometimes fail to produce entropy.
    pub intermittent_source: bool,
    pub entropy_buf: EntropyBuf,
    /// Whether this build has the source's `init` and `xread` (both or neither).
    pub built: bool,
    pub fipsctx: Option<FipsCtx>,
    pub options: Option<OptTable>,
}

impl Rng {
    #[allow(clippy::too_many_arguments)]
    fn new(
        kind: Kind,
        name: &'static [u8],
        sname: &'static [u8],
        fname: &[u8],
        slow: bool,
        intermittent: bool,
        built: bool,
        disabled: bool,
        options: Option<OptTable>,
    ) -> Rng {
        Rng {
            kind,
            rng_name: name,
            rng_sname: sname,
            rng_fname: fname.to_vec(),
            rng_fd: -1,
            disabled,
            failed_init: false,
            failures: 0,
            success: 0,
            slow_source: slow,
            intermittent_source: intermittent,
            entropy_buf: EntropyBuf { entropy: vec![0; FIPS_RNG_BUFFER_SIZE], valid: false, used_pos: 0 },
            built,
            fipsctx: None,
            options,
        }
    }

    /// `entropy_sources[]` as Gentoo's x86-64 build has it: `jitter`, `nist`,
    /// `pkcs11`, `rtlsdr` and `qrypt` configured out, `darn` and `rndr` other
    /// architectures'; `tpm`, `nist` and `qrypt` disabled by default.
    pub fn table() -> Vec<Rng> {
        use Kind::*;
        vec![
            Rng::new(Hwrng, b"Hardware RNG Device", b"hwrng", b"/dev/hwrng", false, false, true, false, None),
            Rng::new(Tpm, b"TPM RNG Device", b"tpm", b"/dev/tpm0", false, false, true, true, None),
            Rng::new(
                Rdrand,
                b"Intel RDRAND Instruction RNG",
                b"rdrand",
                b"",
                false,
                false,
                true,
                false,
                Some(OptTable::Drng),
            ),
            Rng::new(
                Darn,
                b"Power9 DARN Instruction RNG",
                b"darn",
                b"",
                false,
                false,
                false,
                true,
                Some(OptTable::Darn),
            ),
            Rng::new(
                Rndr,
                b"ARM v8.5 RNDR Instruction RNG",
                b"rndr",
                b"",
                false,
                false,
                false,
                true,
                Some(OptTable::Drng),
            ),
            Rng::new(Nist, b"NIST Network Entropy Beacon", b"nist", b"", true, true, false, true, Some(OptTable::Nist)),
            Rng::new(
                Jitter,
                b"JITTER Entropy generator",
                b"jitter",
                b"",
                true,
                false,
                false,
                true,
                Some(OptTable::Jitter),
            ),
            Rng::new(
                Pkcs11,
                b"PKCS11 Entropy generator",
                b"pkcs11",
                b"",
                true,
                false,
                false,
                true,
                Some(OptTable::Pkcs11),
            ),
            Rng::new(
                Rtlsdr,
                b"RTLSDR software defined radio generator",
                b"rtlsdr",
                b"",
                false,
                false,
                false,
                true,
                Some(OptTable::Rtlsdr),
            ),
            Rng::new(
                Qrypt,
                b"Qrypt quantum entropy beacon",
                b"qrypt",
                b"",
                false,
                true,
                false,
                true,
                Some(OptTable::Qrypt),
            ),
            Rng::new(
                Namedpipe,
                b"Named pipe entropy input",
                b"namedpipe",
                b"",
                false,
                false,
                true,
                false,
                Some(OptTable::Namedpipe),
            ),
        ]
    }
}
