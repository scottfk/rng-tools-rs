//! Privileges: libcap (as the C program links it), `prctl()` and the set*id calls,
//! for `rngd --drop-privileges`.

use core::ffi::{c_int, c_void};

#[link(name = "cap")]
unsafe extern "C" {
    fn cap_get_bound(cap: c_int) -> c_int;
    fn cap_init() -> *mut c_void;
    fn cap_set_flag(caps: *mut c_void, flag: c_int, ncap: c_int, values: *const c_int, value: c_int) -> c_int;
    fn cap_set_proc(caps: *mut c_void) -> c_int;
    fn cap_free(p: *mut c_void) -> c_int;
}

/// `CAP_SYS_ADMIN`.
pub const CAP_SYS_ADMIN: c_int = 21;
/// `CAP_EFFECTIVE`.
pub const CAP_EFFECTIVE: c_int = 0;
/// `CAP_PERMITTED`.
pub const CAP_PERMITTED: c_int = 1;
/// `CAP_SET`.
const CAP_SET: c_int = 1;

/// `CAP_IS_SUPPORTED(cap)`: `cap_get_bound(cap) >= 0`.
pub fn cap_is_supported(cap: c_int) -> bool {
    // SAFETY: plain call.
    unsafe { cap_get_bound(cap) >= 0 }
}

/// A libcap capability set (`cap_t`).
#[derive(Debug)]
pub struct Caps(*mut c_void);

impl Caps {
    /// `cap_init()`: an empty set, or `None` with `errno`.
    pub fn init() -> Option<Caps> {
        // SAFETY: plain call.
        let p = unsafe { cap_init() };
        if p.is_null() { None } else { Some(Caps(p)) }
    }

    /// `cap_set_flag(caps, flag, 1, {cap}, CAP_SET)`.
    pub fn set_flag(&mut self, flag: c_int, cap: c_int) -> c_int {
        // SAFETY: a set from cap_init(); one value.
        unsafe { cap_set_flag(self.0, flag, 1, &cap, CAP_SET) }
    }

    /// `cap_set_proc(caps)`.
    pub fn set_proc(&self) -> c_int {
        // SAFETY: a set from cap_init().
        unsafe { cap_set_proc(self.0) }
    }

    /// `cap_free(caps)`.
    pub fn free(self) -> c_int {
        // SAFETY: a set from cap_init(), freed once.
        unsafe { cap_free(self.0) }
    }
}

/// `prctl(PR_SET_KEEPCAPS, keep)`.
pub fn set_keepcaps(keep: libc::c_ulong) -> c_int {
    // SAFETY: plain call.
    unsafe { libc::prctl(libc::PR_SET_KEEPCAPS, keep) }
}

/// `setgroups(1, &gid)`.
pub fn setgroups1(gid: libc::gid_t) -> c_int {
    // SAFETY: one gid.
    unsafe { libc::setgroups(1, &gid) }
}

/// `setresgid(gid, gid, gid)`.
pub fn setresgid(gid: libc::gid_t) -> c_int {
    // SAFETY: plain call.
    unsafe { libc::setresgid(gid, gid, gid) }
}

/// `setresuid(uid, uid, uid)`.
pub fn setresuid(uid: libc::uid_t) -> c_int {
    // SAFETY: plain call.
    unsafe { libc::setresuid(uid, uid, uid) }
}

/// `geteuid()`.
pub fn geteuid() -> libc::uid_t {
    // SAFETY: plain call.
    unsafe { libc::geteuid() }
}

/// `getegid()`.
pub fn getegid() -> libc::gid_t {
    // SAFETY: plain call.
    unsafe { libc::getegid() }
}

/// `seteuid(uid)`.
pub fn seteuid(uid: libc::uid_t) -> c_int {
    // SAFETY: plain call.
    unsafe { libc::seteuid(uid) }
}

/// `setegid(gid)`.
pub fn setegid(gid: libc::gid_t) -> c_int {
    // SAFETY: plain call.
    unsafe { libc::setegid(gid) }
}

/// `getgroups(1, &gid)`: (result, gid), gid keeping `gid_before` if none is stored.
pub fn getgroups1(gid_before: libc::gid_t) -> (c_int, libc::gid_t) {
    let mut g = gid_before;
    // SAFETY: room for one gid.
    let r = unsafe { libc::getgroups(1, &mut g) };
    (r, g)
}
