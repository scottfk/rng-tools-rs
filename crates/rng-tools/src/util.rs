//! `util.c`: the pid file.

use crate::rngd::{LOG_DAEMON, LOG_ERR, cat, message};
use crate::sys;
use core::ffi::c_int;

/// `write_pid_file()`: open (creating, mode 0600), lock and write the pid file; the
/// descriptor, kept open to hold the lock, or `-errno`. The messages have no newline.
///
/// QUIRK: the file isn't truncated, so a longer old pid file keeps its tail.
pub fn write_pid_file(pid_fn: &[u8]) -> c_int {
    let s = format!("{}\n", sys::getpid() as u32).into_bytes();
    let fd = sys::open_mode(pid_fn, libc::O_WRONLY | libc::O_CREAT, libc::S_IRUSR | libc::S_IWUSR);
    if fd < 0 {
        let err = sys::errno();
        message(LOG_DAEMON | LOG_ERR, &cat(&[b"Cannot open PID file ", pid_fn, b": ", &sys::strerror(err)]));
        return -err;
    }
    if sys::lock_whole_file(fd) != 0 {
        let err = sys::errno();
        if err == libc::EAGAIN {
            message(LOG_DAEMON | LOG_ERR, &cat(&[b"PID file ", pid_fn, b" is already locked"]));
        } else {
            message(LOG_DAEMON | LOG_ERR, &cat(&[b"Cannot lock PID file ", pid_fn, b": ", &sys::strerror(err)]));
        }
        sys::close(fd);
        return -err;
    }
    let mut off = 0;
    let err = 'err: {
        while off < s.len() {
            let rc = sys::write(fd, &s[off..]);
            if rc < 0 {
                let err = sys::errno();
                message(LOG_DAEMON | LOG_ERR, &cat(&[b"PID number write failed: ", &sys::strerror(err)]));
                break 'err err;
            }
            off += rc as usize;
        }
        if sys::fsync(fd) < 0 {
            let err = sys::errno();
            message(LOG_DAEMON | LOG_ERR, &cat(&[b"PID file fsync failed: ", &sys::strerror(err)]));
            break 'err err;
        }
        return fd;
    };
    sys::unlink(pid_fn);
    sys::close(fd);
    -err
}
