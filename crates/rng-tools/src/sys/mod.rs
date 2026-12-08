//! Every call into C, the kernel or the CPU, behind safe functions.

pub mod argp;

use core::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::{AtomicI32, Ordering};

/// The program's `argc` and `argv`, as `main()` got them (see [`crate::c_main`]).
#[derive(Debug, Clone, Copy)]
pub struct Args {
    pub argc: c_int,
    pub argv: *mut *mut c_char,
}

/// `struct timeval`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timeval {
    pub tv_sec: i64,
    pub tv_usec: i64,
}

/// `gettimeofday()`. It's called through glibc's symbol, as C calls it, so the tests'
/// preloaded fake clock serves both.
pub fn gettimeofday() -> Timeval {
    let mut tv = libc::timeval { tv_sec: 0, tv_usec: 0 };
    // SAFETY: tv is a valid timeval; a NULL timezone is allowed.
    unsafe { libc::gettimeofday(&mut tv, core::ptr::null_mut()) };
    Timeval { tv_sec: tv.tv_sec, tv_usec: tv.tv_usec }
}

/// `errno`.
pub fn errno() -> c_int {
    // SAFETY: __errno_location() returns this thread's errno.
    unsafe { *libc::__errno_location() }
}

/// `strerror(errnum)`: glibc's message.
pub fn strerror(errnum: c_int) -> Vec<u8> {
    // SAFETY: strerror() returns a valid C string; it's copied before anything else
    // can call it.
    unsafe { CStr::from_ptr(libc::strerror(errnum)) }.to_bytes().to_vec()
}

/// `read(fd, buf, len)`: the count, or -1 with `errno`.
pub fn read(fd: c_int, buf: &mut [u8]) -> isize {
    // SAFETY: buf is valid for buf.len() bytes.
    unsafe { libc::read(fd, buf.as_mut_ptr().cast::<c_void>(), buf.len()) }
}

/// `write(fd, buf, len)`: the count, or -1 with `errno`.
pub fn write(fd: c_int, buf: &[u8]) -> isize {
    // SAFETY: buf is valid for buf.len() bytes.
    unsafe { libc::write(fd, buf.as_ptr().cast::<c_void>(), buf.len()) }
}

/// What one `fprintf(stderr, ...)` does to the unbuffered `stderr`: one `write()` of
/// the whole message (retried after a short write, as glibc does), errors ignored.
pub fn eprint(msg: &[u8]) {
    let mut off = 0;
    while off < msg.len() {
        let r = write(2, &msg[off..]);
        if r <= 0 {
            break;
        }
        off += r as usize;
    }
}

/// `exit(status)`: runs glibc's `atexit` handlers and flushes its streams, as C does.
pub fn exit(status: c_int) -> ! {
    // SAFETY: exit() doesn't return.
    unsafe { libc::exit(status) }
}

/// One argument for [`snprintf`].
#[derive(Debug, Clone, Copy)]
pub enum Fmt<'a> {
    /// `%s` (the bytes up to any NUL).
    Str(&'a [u8]),
    /// `%c`.
    Char(u8),
    /// `%llu`.
    U64(u64),
    /// `%f` and the like.
    F64(f64),
}

fn c_string(b: &[u8]) -> Vec<u8> {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let mut v = b[..n].to_vec();
    v.push(0);
    v
}

/// `snprintf(buf, size, fmt, ...)` by glibc, for the argument lists the port uses;
/// returns the C string it leaves in the buffer (truncated to `size - 1` bytes).
pub fn snprintf(size: usize, fmt: &CStr, args: &[Fmt<'_>]) -> Vec<u8> {
    let mut buf = vec![0u8; size.max(1)];
    let strs: Vec<Vec<u8>> = args.iter().map(|a| if let Fmt::Str(s) = a { c_string(s) } else { Vec::new() }).collect();
    let p = buf.as_mut_ptr().cast::<c_char>();
    let f = fmt.as_ptr();
    let s = |i: usize| strs[i].as_ptr().cast::<c_char>();
    // SAFETY: buf has `size` bytes; every %s gets a NUL-terminated string that lives
    // until the call returns; the argument types match the format's conversions,
    // which the match below spells out for each list the port passes.
    unsafe {
        match args {
            [Fmt::Str(_), Fmt::Str(_), Fmt::U64(v)] => libc::snprintf(p, size, f, s(0), s(1), *v),
            [Fmt::Str(_), Fmt::Str(_), Fmt::U64(a), Fmt::F64(b), Fmt::U64(c), Fmt::Str(_)] => {
                libc::snprintf(p, size, f, s(0), s(1), *a, *b, *c, s(5))
            }
            [Fmt::Str(_), Fmt::Str(_), Fmt::F64(a), Fmt::F64(b), Fmt::F64(c), Fmt::Str(_)] => {
                libc::snprintf(p, size, f, s(0), s(1), *a, *b, *c, s(5))
            }
            [Fmt::Char(c), Fmt::Str(_)] => libc::snprintf(p, size, f, *c as c_int, s(1)),
            _ => panic!("snprintf: unsupported argument list {args:?}"),
        };
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    buf.truncate(n);
    buf
}

/// `sscanf(arg, "%i", &n)` by glibc (C23's, which also takes `0b`), with `n` holding
/// `n_before` when nothing is converted. Returns (result, n).
pub fn sscanf_int(arg: &[u8], n_before: c_int) -> (c_int, c_int) {
    let arg = c_string(arg);
    let mut n = n_before;
    unsafe extern "C" {
        fn __isoc23_sscanf(s: *const c_char, format: *const c_char, ...) -> c_int;
    }
    // SAFETY: arg is NUL-terminated and %i stores an int into n.
    let r = unsafe { __isoc23_sscanf(arg.as_ptr().cast(), c"%i".as_ptr(), &mut n as *mut c_int) };
    (r, n)
}

/// What an uninitialized `int` on the stack of a short option callback holds in the
/// reference build: the upper half of an address in the executable, left there by
/// glibc's argp (0x5555 with address space randomization off, 0x55xx to 0x56xx with
/// it on). This binary is loaded the same way, so the same value comes from one of
/// its own addresses.
pub fn stale_stack_int() -> c_int {
    static ANCHOR: u8 = 0;
    ((&ANCHOR as *const u8 as usize) >> 32) as c_int
}

/// The signal number a handler installed by [`catch_signal`] last saw (0: none).
pub static CAUGHT_SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn record_signal(sig: c_int) {
    CAUGHT_SIGNAL.store(sig, Ordering::SeqCst);
}

/// `sigaction(sig, {handler, empty mask, flags 0})` for a handler that stores the
/// signal in [`CAUGHT_SIGNAL`]. Without `SA_RESTART`, a blocked `read()` or `write()`
/// fails with `EINTR`. Returns -1 with `errno` on failure.
pub fn catch_signal(sig: c_int) -> c_int {
    // SAFETY: an all-zero sigaction is valid; the handler only stores to an atomic.
    unsafe {
        let mut action: libc::sigaction = core::mem::zeroed();
        libc::sigemptyset(&mut action.sa_mask);
        action.sa_flags = 0;
        action.sa_sigaction = record_signal as extern "C" fn(c_int) as usize;
        libc::sigaction(sig, &action, core::ptr::null_mut())
    }
}

/// `open(path, flags)`: the descriptor, or -1 with `errno`.
pub fn open(path: &CStr, flags: c_int) -> c_int {
    // SAFETY: path is NUL-terminated.
    unsafe { libc::open(path.as_ptr(), flags) }
}

/// `RNDGETENTCNT`: `_IOR('R', 0x00, int)`.
pub const RNDGETENTCNT: libc::c_ulong = 0x8004_5200;

/// `ioctl(fd, RNDGETENTCNT, &count)`: (result, count).
pub fn ioctl_rndgetentcnt(fd: c_int) -> (c_int, c_int) {
    let mut count: c_int = 0;
    // SAFETY: RNDGETENTCNT writes one int.
    let r = unsafe { libc::ioctl(fd, RNDGETENTCNT, &mut count as *mut c_int) };
    (r, count)
}
