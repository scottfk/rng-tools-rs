//! `rngd_linux.c`: the kernel's entropy pool, through `/dev/random`.

use crate::exits::EXIT_USAGE;
use crate::rngd::{LOG_DAEMON, LOG_DEBUG, LOG_ERR, LOG_WARNING, cat, message, num};
use crate::sys::{self, CFile};
use core::ffi::c_int;

/// The pool size assumed when `/proc` doesn't say.
const DEFAULT_WATERMARK_GUESS: u32 = 256;

/// The output device and what's known about it.
#[derive(Debug)]
pub struct KernelRng {
    random_fd: c_int,
    /// `write_to_output`: the device isn't a random device (`RNDADDENTROPY` failed
    /// with `ENOTTY` in the foreground), so the data is written to it plainly.
    write_to_output: bool,
    /// `kent_pool_size`: the kernel's pool size in bits.
    pub kent_pool_size: c_int,
}

/// `init_kernel_rng()`: read the pool size, set the fill watermark (`-1` in
/// `fill_watermark` means 3/4 of the pool), open `randomdev` (exit 10 if it can't be)
/// and tell the kernel the watermark.
pub fn init_kernel_rng(randomdev: &[u8], fill_watermark: &mut c_int) -> KernelRng {
    let mut wm;
    match CFile::open(c"/proc/sys/kernel/random/poolsize", c"r") {
        None => {
            wm = DEFAULT_WATERMARK_GUESS;
            message(
                LOG_DAEMON | LOG_WARNING,
                &cat(&[b"can't open /proc/sys/kernel/random/poolsize: ", &sys::strerror(sys::errno()), b"\n"]),
            );
        }
        Some(mut f) => {
            let (r, v) = f.scan_u32(0);
            wm = v;
            if r < 1 {
                wm = DEFAULT_WATERMARK_GUESS;
                message(
                    LOG_DAEMON | LOG_WARNING,
                    &cat(&[b"can't read /proc/sys/kernel/random/poolsize: ", &sys::strerror(sys::errno()), b"\n"]),
                );
            }
            f.close();
        }
    }
    let kent_pool_size = wm as c_int;
    wm = wm.wrapping_mul(3) / 4;
    if *fill_watermark == -1 {
        *fill_watermark = wm as c_int;
    }

    let random_fd = sys::open_bytes(randomdev, libc::O_RDWR);
    if random_fd == -1 {
        // QUIRK: no newline.
        message(LOG_DAEMON | LOG_ERR, &cat(&[b"can't open ", randomdev, b": ", &sys::strerror(sys::errno())]));
        sys::exit(EXIT_USAGE);
    }
    let k = KernelRng { random_fd, write_to_output: false, kent_pool_size };

    if *fill_watermark == 0 {
        message(
            LOG_DAEMON | LOG_DEBUG,
            &cat(&[b"Kernel entropy pool size ", &num(kent_pool_size), b", pool watermark is not set\n"]),
        );
        return k;
    }
    let err = match CFile::open(c"/proc/sys/kernel/random/write_wakeup_threshold", c"w") {
        None => 1,
        Some(mut f) => {
            f.print_int_line(*fill_watermark);
            // Note | not ||: the file is always closed.
            f.error() | f.close()
        }
    };
    if err != 0 {
        message(
            LOG_DAEMON | LOG_WARNING,
            &cat(&[b"unable to adjust write_wakeup_threshold: ", &sys::strerror(sys::errno()), b"\n"]),
        );
    } else {
        message(
            LOG_DAEMON | LOG_DEBUG,
            &cat(&[
                b"Kernel entropy pool size ",
                &num(kent_pool_size),
                b", pool watermark ",
                &num(*fill_watermark),
                b"\n",
            ]),
        );
    }
    k
}

impl KernelRng {
    /// `random_add_entropy()`: give `buf` to the kernel, crediting `entropy_count`
    /// bits per byte; the pool's entropy count afterwards, or -1.
    ///
    /// QUIRK: when the device turns out not to be a random device, the block that
    /// found it out isn't written: only the next ones are.
    pub fn random_add_entropy(&mut self, buf: &[u8], entropy_count: c_int, daemon: bool) -> c_int {
        let mut ent_count = (buf.len() as c_int).wrapping_mul(entropy_count);
        if !self.write_to_output {
            if sys::ioctl_rndaddentropy(self.random_fd, ent_count, buf) < 0 {
                let e = sys::errno();
                if e == libc::ENOTTY && !daemon {
                    // Not a real random device: in the foreground, switch to plain
                    // output.
                    self.write_to_output = true;
                } else {
                    message(LOG_DAEMON | LOG_ERR, &cat(&[b"RNDADDENTROPY failed: ", &sys::strerror(e), b"\n"]));
                    return -1;
                }
            } else {
                let (r, count) = sys::ioctl_rndgetentcnt(self.random_fd);
                ent_count = count;
                if r != 0 {
                    message(LOG_DAEMON | LOG_ERR, b"Failed to get Entropy count!\n");
                    ent_count = 0;
                }
            }
        } else {
            sys::write(self.random_fd, buf);
        }
        ent_count
    }

    /// `random_sleep()`: wait until the device takes data again.
    pub fn random_sleep(&self) {
        sys::poll_out(self.random_fd);
    }
}
