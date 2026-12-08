//! rng-tools-rs: a drop-in Rust port of rng-tools 6.17's `rngd`, `rngtest` and
//! `randstat`, as Gentoo builds them.
//!
//! One module per upstream file. Everything that calls into C, the kernel or the CPU
//! is in [`sys`]; the rest is safe Rust.

pub mod entsource;
pub mod exits;
pub mod fips;
pub mod linux;
pub mod namedpipe;
pub mod rdrand;
pub mod rngd;
pub mod stats;
pub mod sys;
pub mod util;

/// The package version, as `VERSION` in the reference's `rng-tools-config.h`.
pub const VERSION: &str = "6.17";

/// `PACKAGE_BUGREPORT`.
pub const PACKAGE_BUGREPORT: &core::ffi::CStr = c"Neil Horman <nhorman@tuxdriver.com>";

/// Defines the C `main()` for a binary built with `#![cfg_attr(not(test), no_main)]`:
/// `rng_tools::c_main!(main);`, where `main` takes [`sys::Args`] and returns the exit
/// status.
///
/// Going through C's `main()` rather than Rust's keeps the process as C would have
/// it: the Rust runtime's start-up doesn't run, so `SIGPIPE` keeps the disposition
/// the process was started with, and `argv` is the array glibc's `argp` reorders.
#[macro_export]
macro_rules! c_main {
    ($main:path) => {
        #[cfg(not(test))]
        #[unsafe(export_name = "main")]
        extern "C" fn c_main(argc: core::ffi::c_int, argv: *mut *mut core::ffi::c_char) -> core::ffi::c_int {
            $main($crate::sys::Args { argc, argv })
        }
    };
}
