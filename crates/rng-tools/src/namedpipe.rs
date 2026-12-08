//! `rngd_namedpipe.c`: the `namedpipe` source, which reads a named pipe (or any file)
//! with a timeout, opening it again at end of file.

use crate::rngd::{LOG_DAEMON, LOG_DEBUG, Rng, cat, message_entsrc, num};
use crate::sys;
use core::ffi::c_int;

/// `xread_namedpipe()`: fill `buf`, waiting at most `timeout` seconds in all; 0 or -1.
/// At end of file the path is opened again, and if that fails the source is
/// disabled.
pub fn xread_namedpipe(src: &mut Rng, path: &[u8], timeout: c_int, buf: &mut [u8]) -> c_int {
    let mut off = 0;
    let mut size = buf.len();
    // Set once: select() takes off the time it waited.
    let mut tval = (i64::from(timeout), 0i64);
    while size > 0 {
        if src.rng_fd >= libc::FD_SETSIZE as c_int {
            message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, b"file descriptor exceeds FD_SETSIZE limit\n");
            return -1;
        }
        let sr = sys::select_read(src.rng_fd, &mut tval);
        if sr == 1 {
            let r = sys::read(src.rng_fd, &mut buf[off..off + size]);
            if r > 0 {
                off += r as usize;
                size -= r as usize;
                continue;
            } else if r == 0 {
                message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, b"EOF, reopening named pipe\n");
                sys::close(src.rng_fd);
                src.rng_fd = sys::open_bytes(path, libc::O_RDONLY | libc::O_NOCTTY | libc::O_NONBLOCK);
                if src.rng_fd == -1 {
                    message_entsrc(
                        src.rng_sname,
                        LOG_DAEMON | LOG_DEBUG,
                        &cat(&[b"Unable to open named pipe (", &num(sys::errno()), b"): ", path, b"\n"]),
                    );
                    src.disabled = true;
                    return -1;
                }
                continue;
            } else {
                let e = sys::errno();
                if e == libc::EINTR || e == libc::EAGAIN {
                    continue;
                }
                message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, &cat(&[b"read error (", &num(e), b")\n"]));
                return -1;
            }
        } else if sr == 0 {
            message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, b"timeout\n");
            return -1;
        } else {
            let e = sys::errno();
            if e == libc::EINTR {
                continue;
            }
            message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, &cat(&[b"select error ", &num(e), b"\n"]));
            return -1;
        }
    }
    0
}

/// `init_namedpipe_entropy_source()`: the `path` option must be set, open, and give
/// 16 bytes. 0, 1 (no path, or it doesn't open) or -1 (no data).
pub fn init_namedpipe_entropy_source(src: &mut Rng, path: &[u8], timeout: c_int) -> c_int {
    if path.is_empty() {
        message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, b"No named pipe path configured\n");
        return 1;
    }
    src.rng_fd = sys::open_bytes(path, libc::O_RDONLY | libc::O_NOCTTY | libc::O_NONBLOCK);
    if src.rng_fd == -1 {
        message_entsrc(
            src.rng_sname,
            LOG_DAEMON | LOG_DEBUG,
            &cat(&[b"Unable to open named pipe (", &num(sys::errno()), b"): ", path, b"\n"]),
        );
        return 1;
    }
    let mut buf = [0u8; 16];
    if xread_namedpipe(src, path, timeout, &mut buf) != 0 {
        return -1;
    }
    0
}
