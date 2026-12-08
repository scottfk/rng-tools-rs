//! `exits.h`: exit statuses.

/// `EXIT_SUCCESS`.
pub const EXIT_SUCCESS: i32 = 0;
/// Exit due to error.
pub const EXIT_FAIL: i32 = 1;
/// Exit due to user error.
pub const EXIT_USAGE: i32 = 10;
/// Exit due to I/O error.
pub const EXIT_IOERR: i32 = 11;
/// Exit due to operating system error, resource starvation, or another non-app error.
pub const EXIT_OSERR: i32 = 12;
