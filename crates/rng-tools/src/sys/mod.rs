//! Every call into C, the kernel or the CPU, behind safe functions.

pub mod argp;
pub mod caps;
pub mod cpu;
pub mod ossl;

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
            [Fmt::F64(a), Fmt::U64(b), Fmt::F64(c)] => libc::snprintf(p, size, f, *a, *b, *c),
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

/// What `snprintf(buf, sizeof buf, fmt, value)` leaves in a stack buffer, for one
/// `double`: the C string's length. Doesn't allocate (for signal handlers).
pub fn snprintf_f64(buf: &mut [u8], fmt: &CStr, value: f64) -> usize {
    // SAFETY: buf has buf.len() bytes; the format takes one double.
    let n = unsafe { libc::snprintf(buf.as_mut_ptr().cast::<c_char>(), buf.len(), fmt.as_ptr(), value) };
    (n.max(0) as usize).min(buf.len().saturating_sub(1))
}

/// What an uninitialized `int` on the stack of `rngd`'s option callback holds in the
/// reference build: the lower half of a pointer to the first block glibc's `malloc()`
/// handed out (the heap's start + 16), left there by glibc's argp. This process's
/// heap is laid out the same way, so the same expression on its own heap gives the
/// same kind of value: positive with address space randomization off, either sign
/// with it on.
pub fn stale_heap_int() -> c_int {
    // start_brk is the 47th field of /proc/self/stat; the command name (2nd) is in
    // parentheses and may hold spaces.
    let stat = std::fs::read("/proc/self/stat").unwrap_or_default();
    let after = stat.iter().rposition(|&c| c == b')').map_or(&stat[..], |i| &stat[i + 1..]);
    let start_brk = after
        .split(|&c| c == b' ')
        .filter(|f| !f.is_empty())
        .nth(47 - 3)
        .and_then(|f| std::str::from_utf8(f).ok()?.parse::<u64>().ok())
        .unwrap_or(0);
    start_brk.wrapping_add(16) as u32 as c_int
}

/// `openlog(ident, 0, facility)`.
pub fn openlog(ident: &'static CStr, facility: c_int) {
    // SAFETY: ident is static, as openlog() requires.
    unsafe { libc::openlog(ident.as_ptr(), 0, facility) }
}

/// `syslog(priority, "%s", msg)`. Doesn't allocate for short messages (signal handlers).
pub fn syslog(priority: c_int, msg: &[u8]) {
    let n = msg.iter().position(|&c| c == 0).unwrap_or(msg.len());
    let mut stack = [0u8; 256];
    let heap;
    let cstr: &[u8] = if n < stack.len() {
        stack[..n].copy_from_slice(&msg[..n]);
        &stack[..=n]
    } else {
        heap = c_string(msg);
        &heap
    };
    // SAFETY: "%s" takes the NUL-terminated string.
    unsafe { libc::syslog(priority, c"%s".as_ptr(), cstr.as_ptr().cast::<c_char>()) }
}

/// `daemon(nochdir, noclose)`.
pub fn daemon(nochdir: c_int, noclose: c_int) -> c_int {
    // SAFETY: plain call; the process has one thread.
    unsafe { libc::daemon(nochdir, noclose) }
}

/// `alarm(seconds)`.
pub fn alarm(seconds: u32) -> u32 {
    // SAFETY: plain call.
    unsafe { libc::alarm(seconds) }
}

/// `signal(sig, handler)`: glibc's, which installs with `SA_RESTART`.
pub fn signal(sig: c_int, handler: extern "C" fn(c_int)) {
    // SAFETY: the handlers this crate passes only touch atomics and do what the
    // C handlers do.
    unsafe { libc::signal(sig, handler as extern "C" fn(c_int) as libc::sighandler_t) };
}

/// `clock_gettime(CLOCK_MONOTONIC)`: (seconds, nanoseconds).
pub fn clock_monotonic() -> (i64, i64) {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: ts is a valid timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    (ts.tv_sec, ts.tv_nsec)
}

/// `sched_yield()`.
pub fn sched_yield() {
    // SAFETY: plain call.
    unsafe { libc::sched_yield() };
}

/// `poll({fd, POLLOUT}, 1, -1)`.
pub fn poll_out(fd: c_int) {
    let mut pfd = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
    // SAFETY: one valid pollfd.
    unsafe { libc::poll(&mut pfd, 1, -1) };
}

/// `select(fd + 1, {fd}, NULL, NULL, tv)`: Linux updates `tv` to the time left.
/// `fd` must be below `FD_SETSIZE`.
pub fn select_read(fd: c_int, tv: &mut (i64, i64)) -> c_int {
    let mut t = libc::timeval { tv_sec: tv.0, tv_usec: tv.1 };
    // SAFETY: an fd_set zeroed by FD_ZERO, with fd < FD_SETSIZE set; t is valid.
    let r = unsafe {
        let mut set: libc::fd_set = core::mem::zeroed();
        libc::FD_ZERO(&mut set);
        libc::FD_SET(fd, &mut set);
        libc::select(fd + 1, &mut set, core::ptr::null_mut(), core::ptr::null_mut(), &mut t)
    };
    *tv = (t.tv_sec, t.tv_usec);
    r
}

/// `open(path, flags, mode)`.
pub fn open_mode(path: &[u8], flags: c_int, mode: libc::mode_t) -> c_int {
    let p = c_string(path);
    // SAFETY: p is NUL-terminated.
    unsafe { libc::open(p.as_ptr().cast::<c_char>(), flags, mode as libc::c_uint) }
}

/// `open(path, flags)` for a path given as bytes.
pub fn open_bytes(path: &[u8], flags: c_int) -> c_int {
    let p = c_string(path);
    // SAFETY: p is NUL-terminated.
    unsafe { libc::open(p.as_ptr().cast::<c_char>(), flags) }
}

/// `close(fd)`.
pub fn close(fd: c_int) -> c_int {
    // SAFETY: plain call.
    unsafe { libc::close(fd) }
}

/// `fsync(fd)`.
pub fn fsync(fd: c_int) -> c_int {
    // SAFETY: plain call.
    unsafe { libc::fsync(fd) }
}

/// `unlink(path)`.
pub fn unlink(path: &[u8]) -> c_int {
    let p = c_string(path);
    // SAFETY: p is NUL-terminated.
    unsafe { libc::unlink(p.as_ptr().cast::<c_char>()) }
}

/// `getpid()`.
pub fn getpid() -> libc::pid_t {
    // SAFETY: plain call.
    unsafe { libc::getpid() }
}

/// `fcntl(fd, F_SETLK, {F_WRLCK, SEEK_SET, 0, 0})`: a write lock on the whole file.
pub fn lock_whole_file(fd: c_int) -> c_int {
    // SAFETY: an all-zero flock is valid; the fields set are the C code's.
    unsafe {
        let mut lock: libc::flock = core::mem::zeroed();
        lock.l_type = libc::F_WRLCK as libc::c_short;
        lock.l_whence = libc::SEEK_SET as libc::c_short;
        libc::fcntl(fd, libc::F_SETLK, &lock as *const libc::flock)
    }
}

/// `RNDADDENTROPY`: `_IOW('R', 0x03, int[2])`.
pub const RNDADDENTROPY: libc::c_ulong = 0x4008_5203;

/// `ioctl(fd, RNDADDENTROPY, ent)` with `struct rand_pool_info { ent_count; size;
/// buf }`.
pub fn ioctl_rndaddentropy(fd: c_int, ent_count: c_int, buf: &[u8]) -> c_int {
    let mut ent = Vec::with_capacity(8 + buf.len());
    ent.extend_from_slice(&ent_count.to_ne_bytes());
    ent.extend_from_slice(&(buf.len() as c_int).to_ne_bytes());
    ent.extend_from_slice(buf);
    // SAFETY: ent is the struct the ioctl reads (it doesn't write to it).
    unsafe { libc::ioctl(fd, RNDADDENTROPY, ent.as_mut_ptr()) }
}

unsafe extern "C" {
    fn __isoc23_strtoul(s: *const c_char, end: *mut *mut c_char, base: c_int) -> libc::c_ulong;
    fn __isoc23_strtol(s: *const c_char, end: *mut *mut c_char, base: c_int) -> libc::c_long;
    fn __isoc23_fscanf(f: *mut libc::FILE, format: *const c_char, ...) -> c_int;
}

/// `strtoul(s, NULL, 10)` by glibc.
pub fn strtoul10(s: &[u8]) -> u64 {
    let p = c_string(s);
    // SAFETY: p is NUL-terminated; a NULL end pointer is allowed.
    unsafe { __isoc23_strtoul(p.as_ptr().cast::<c_char>(), core::ptr::null_mut(), 10) }
}

/// `strtol(s, &end, 10)` by glibc: (value, whether `*end` isn't the end of `s`).
pub fn strtol10(s: &[u8]) -> (i64, bool) {
    let p = c_string(s);
    let mut end: *mut c_char = core::ptr::null_mut();
    // SAFETY: p is NUL-terminated; end points into it afterwards.
    let v = unsafe { __isoc23_strtol(p.as_ptr().cast::<c_char>(), &mut end, 10) };
    // SAFETY: end points into p.
    (v, unsafe { *end } != 0)
}

/// A C stdio stream (`FILE *`).
#[derive(Debug)]
pub struct CFile(*mut libc::FILE);

impl CFile {
    /// `fopen(path, mode)`.
    pub fn open(path: &CStr, mode: &CStr) -> Option<CFile> {
        // SAFETY: both are NUL-terminated.
        let f = unsafe { libc::fopen(path.as_ptr(), mode.as_ptr()) };
        if f.is_null() { None } else { Some(CFile(f)) }
    }

    /// `fscanf(f, "%u", &n)`: (result, n), n keeping `n_before` when nothing is read.
    pub fn scan_u32(&mut self, n_before: u32) -> (c_int, u32) {
        let mut n = n_before;
        // SAFETY: %u stores one unsigned int.
        let r = unsafe { __isoc23_fscanf(self.0, c"%u".as_ptr(), &mut n as *mut u32) };
        (r, n)
    }

    /// `fprintf(f, "%d\n", n)`.
    pub fn print_int_line(&mut self, n: c_int) {
        // SAFETY: %d takes one int.
        unsafe { libc::fprintf(self.0, c"%d\n".as_ptr(), n) };
    }

    /// `ferror(f)`.
    pub fn error(&mut self) -> c_int {
        // SAFETY: a stream fopen() returned.
        unsafe { libc::ferror(self.0) }
    }

    /// `fclose(f)`.
    pub fn close(self) -> c_int {
        // SAFETY: a stream fopen() returned, closed once.
        unsafe { libc::fclose(self.0) }
    }
}

/// A user from the user database: (name, uid).
pub type User = (Vec<u8>, libc::uid_t);
/// A group: (name, gid).
pub type Group = (Vec<u8>, libc::gid_t);

fn user_from(p: *const libc::passwd) -> Option<User> {
    // SAFETY: getpw*() returned NULL or a valid entry, copied right away.
    unsafe { p.as_ref().map(|p| (CStr::from_ptr(p.pw_name).to_bytes().to_vec(), p.pw_uid)) }
}

fn group_from(g: *const libc::group) -> Option<Group> {
    // SAFETY: getgr*() returned NULL or a valid entry, copied right away.
    unsafe { g.as_ref().map(|g| (CStr::from_ptr(g.gr_name).to_bytes().to_vec(), g.gr_gid)) }
}

/// `getpwnam(name)`.
pub fn getpwnam(name: &[u8]) -> Option<User> {
    let n = c_string(name);
    // SAFETY: n is NUL-terminated.
    user_from(unsafe { libc::getpwnam(n.as_ptr().cast::<c_char>()) })
}

/// `getpwuid(uid)`.
pub fn getpwuid(uid: libc::uid_t) -> Option<User> {
    // SAFETY: plain call.
    user_from(unsafe { libc::getpwuid(uid) })
}

/// `getgrnam(name)`.
pub fn getgrnam(name: &[u8]) -> Option<Group> {
    let n = c_string(name);
    // SAFETY: n is NUL-terminated.
    group_from(unsafe { libc::getgrnam(n.as_ptr().cast::<c_char>()) })
}

/// `getgrgid(gid)`.
pub fn getgrgid(gid: libc::gid_t) -> Option<Group> {
    // SAFETY: plain call.
    group_from(unsafe { libc::getgrgid(gid) })
}

/// What calling a NULL function pointer does to the C program: a segmentation
/// fault, which kills it (no handler is installed for `SIGSEGV`).
pub fn null_call() -> ! {
    // SAFETY: restoring the default disposition and raising the signal ends the
    // process.
    unsafe {
        libc::signal(libc::SIGSEGV, libc::SIG_DFL);
        libc::raise(libc::SIGSEGV);
        libc::abort()
    }
}
