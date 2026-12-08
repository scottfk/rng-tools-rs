//! `randstat`: `contrib/randstat.c`.
//!
//! Prints the kernel's entropy count (`RNDGETENTCNT` on `/dev/random`); exits 1,
//! silently, if it can't.

#![cfg_attr(not(test), no_main)]

use core::ffi::c_int;
use rng_tools::sys::{self, Args};

rng_tools::c_main!(main);

fn main(_args: Args) -> c_int {
    let random_fd = sys::open(c"/dev/random", libc::O_RDONLY);
    if random_fd < 0 {
        return 1;
    }
    let (r, ent_count) = sys::ioctl_rndgetentcnt(random_fd);
    if r != 0 {
        return 1;
    }
    // printf() to the buffered stdout, written at exit; a failed write isn't noticed.
    let line = format!("{ent_count}\n");
    let mut off = 0;
    while off < line.len() {
        let w = sys::write(1, &line.as_bytes()[off..]);
        if w <= 0 {
            break;
        }
        off += w as usize;
    }
    0
}
