//! `rngd_entsource.c`: the `hwrng` and `tpm` sources, which read a device.

use crate::rngd::{LOG_CONS, LOG_DAEMON, LOG_DEBUG, LOG_ERR, LOG_INFO, Rng, cat, message_entsrc};
use crate::sys;
use core::ffi::c_int;

/// The overhead the TPM's answer to `TPM_ORD_GetRandom` carries (TCG spec).
const TPM_GET_RNG_OVERHEAD: usize = 14;

/// Where the kernel lists the hardware RNGs behind `/dev/hwrng`.
const RNG_AVAIL: &[u8] = b"/sys/devices/virtual/misc/hw_random/rng_available";

/// `xread()`: fill `buf` from the source's descriptor, retrying after `EINTR`; 0, or
/// -1 at end of file or an error (what was read stays in `buf`).
pub fn xread(src: &mut Rng, buf: &mut [u8]) -> c_int {
    let mut off = 0;
    let mut size = buf.len();
    while size > 0 {
        let r = loop {
            let r = sys::read(src.rng_fd, &mut buf[off..off + size]);
            if !(r == -1 && sys::errno() == libc::EINTR) {
                break r;
            }
        };
        if r <= 0 {
            break;
        }
        off += r as usize;
        size -= r as usize;
    }
    if size != 0 {
        message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, b"read error\n");
        return -1;
    }
    0
}

/// `xread_tpm()`: a TPM 1.2 `TPM_ORD_GetRandom` command, written to the device opened
/// afresh, and its answer read back, until `buf` is full.
///
/// QUIRK: its error messages are `LOG_ERR|LOG_INFO`, which is `LOG_DEBUG`: only
/// shown with `-d`.
pub fn xread_tpm(src: &mut Rng, buf: &mut [u8]) -> c_int {
    let size = buf.len();
    let mut rng_cmd: [u8; 14] = [
        0, 193, // TPM_TAG_RQU_COMMAND
        0, 0, 0, 14, // length
        0, 0, 0, 70, // TPM_ORD_GetRandom
        0, 0, 0, 0, // number of bytes to return
    ];
    src.rng_fd = sys::open_bytes(&src.rng_fname, libc::O_RDWR);
    if src.rng_fd == -1 {
        message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, &cat(&[b"Unable to open file: ", &src.rng_fname, b"\n"]));
        return -1;
    }
    let mut temp_buf = vec![0u8; size + TPM_GET_RNG_OVERHEAD];
    rng_cmd[10..14].copy_from_slice(&(size as u32).to_be_bytes());
    let mut offset = 0;
    let mut bytes_read = 0usize;
    let retval = 'out: {
        while bytes_read < size {
            let mut r = 0usize;
            while r < rng_cmd.len() {
                let w = sys::write(src.rng_fd, &rng_cmd[r..]);
                if w < 0 {
                    message_entsrc(src.rng_sname, LOG_ERR | LOG_INFO, &cat(&[b"Error writing ", src.rng_name, b"\n"]));
                    break 'out -1;
                }
                r += w as usize;
            }
            let r = sys::read(src.rng_fd, &mut temp_buf[..size]) - TPM_GET_RNG_OVERHEAD as isize;
            if r <= 0 {
                message_entsrc(src.rng_sname, LOG_ERR | LOG_INFO, b"Error reading from TPM, no entropy gathered\n");
                break 'out -1;
            }
            let r = r as usize;
            bytes_read += r;
            if bytes_read > size {
                let n = r - (bytes_read - size);
                buf[offset..offset + n].copy_from_slice(&temp_buf[TPM_GET_RNG_OVERHEAD..TPM_GET_RNG_OVERHEAD + n]);
                break;
            }
            buf[offset..offset + r].copy_from_slice(&temp_buf[TPM_GET_RNG_OVERHEAD..TPM_GET_RNG_OVERHEAD + r]);
            offset += r;
        }
        0
    };
    sys::close(src.rng_fd);
    retval
}

/// `init_entropy_source()` for `hwrng`: open the device and read 16 bytes from it;
/// if that fails, the source is still taken when the kernel lists an RNG behind it.
/// 0, or 1 when the source can't be used.
pub fn init_entropy_source(src: &mut Rng) -> c_int {
    src.rng_fd = sys::open_bytes(&src.rng_fname, libc::O_RDONLY | libc::O_NOCTTY);
    if src.rng_fd == -1 {
        message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, &cat(&[b"Unable to open file: ", &src.rng_fname, b"\n"]));
        return 1;
    }
    let mut buf = [0u8; 16];
    if xread(src, &mut buf) == 0 {
        return 0;
    }
    // RHEL7: /dev/hwrng exists even without an RNG behind it, so an empty
    // rng_available means there's none.
    let fd = sys::open_bytes(RNG_AVAIL, libc::O_RDONLY | libc::O_NOCTTY);
    if fd == -1 {
        message_entsrc(
            src.rng_sname,
            LOG_DAEMON | LOG_DEBUG,
            &cat(&[b"Unable to open sysfs file: ", RNG_AVAIL, b"\n"]),
        );
        return 1;
    }
    let ret = sys::read(fd, &mut buf);
    if ret < 0 {
        message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, &cat(&[b"Error reading sysfs file: ", RNG_AVAIL, b"\n"]));
        sys::close(fd);
        return 1;
    }
    if ret == 0 || buf[0] == b'\n' {
        message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, b"No available rng device\n");
        sys::close(fd);
        return 1;
    }
    sys::close(fd);
    0
}

/// `init_tpm_entropy_source()`: the device must open read-write.
pub fn init_tpm_entropy_source(src: &mut Rng) -> c_int {
    message_entsrc(
        src.rng_sname,
        LOG_CONS | LOG_INFO,
        b"The TPM entropy source only supports TPM1.2 hardware and is deprecated.  TPM2.0 and later hardware exports entropy via /dev/hwrng, which can be collected via the hwrng entropy source in rngd\n",
    );
    src.rng_fd = sys::open_bytes(&src.rng_fname, libc::O_RDWR);
    if src.rng_fd == -1 {
        message_entsrc(src.rng_sname, LOG_DAEMON | LOG_DEBUG, &cat(&[b"Unable to open file: ", &src.rng_fname, b"\n"]));
        return 1;
    }
    sys::close(src.rng_fd);
    0
}
