//! glibc's `argp`, through FFI.
//!
//! Both programs parse their command lines with `argp_parse()`, which also writes
//! `--help`, `--usage`, `--version` and the error messages, and exits on its own.
//! Calling glibc's keeps all of that byte for byte.

use super::Args;
use core::ffi::{CStr, c_char, c_int, c_uint, c_void};

/// `struct argp_option`.
#[repr(C)]
#[derive(Debug)]
struct ArgpOption {
    name: *const c_char,
    key: c_int,
    arg: *const c_char,
    flags: c_int,
    doc: *const c_char,
    group: c_int,
}

type Parser = unsafe extern "C" fn(key: c_int, arg: *mut c_char, state: *mut ArgpState) -> c_int;

/// `struct argp`.
#[repr(C)]
#[derive(Debug)]
struct RawArgp {
    options: *const ArgpOption,
    parser: Option<Parser>,
    args_doc: *const c_char,
    doc: *const c_char,
    children: *const c_void,
    help_filter: *const c_void,
    argp_domain: *const c_char,
}

/// `struct argp_state`, up to the fields the port uses.
#[repr(C)]
#[derive(Debug)]
pub struct ArgpState {
    root_argp: *const RawArgp,
    argc: c_int,
    argv: *mut *mut c_char,
    next: c_int,
    flags: c_uint,
    arg_num: c_uint,
    quoted: c_int,
    input: *mut c_void,
    child_inputs: *mut *mut c_void,
    hook: *mut c_void,
    name: *mut c_char,
    err_stream: *mut libc::FILE,
    out_stream: *mut libc::FILE,
    pstate: *mut c_void,
}

unsafe extern "C" {
    fn argp_parse(
        argp: *const RawArgp,
        argc: c_int,
        argv: *mut *mut c_char,
        flags: c_uint,
        arg_index: *mut c_int,
        input: *mut c_void,
    ) -> c_int;
    fn argp_state_help(state: *const ArgpState, stream: *mut libc::FILE, flags: c_uint);
    static mut argp_program_version: *const c_char;
    static mut argp_program_bug_address: *const c_char;
    static mut argp_err_exit_status: c_int;
    static mut stderr: *mut libc::FILE;
}

/// `ARGP_ERR_UNKNOWN`.
pub const ARGP_ERR_UNKNOWN: c_int = libc::E2BIG;

/// `ARGP_HELP_STD_USAGE`: `ARGP_HELP_SHORT_USAGE | ARGP_HELP_SEE | ARGP_HELP_EXIT_ERR`.
const ARGP_HELP_STD_USAGE: c_uint = 0x02 | 0x04 | 0x100;

/// An option, as in a C `struct argp_option` table.
#[derive(Debug, Clone, Copy)]
pub struct Opt {
    pub name: Option<&'static CStr>,
    pub key: c_int,
    pub arg: Option<&'static CStr>,
    pub flags: c_int,
    pub doc: Option<&'static CStr>,
    pub group: c_int,
}

impl Opt {
    /// `{ name, key, arg, 0, doc }`.
    pub const fn new(name: &'static CStr, key: u8, arg: Option<&'static CStr>, doc: &'static CStr) -> Opt {
        Opt { name: Some(name), key: key as c_int, arg, flags: 0, doc: Some(doc), group: 0 }
    }
}

/// The parsing callback's view of the state.
#[derive(Debug)]
pub struct State<'a> {
    raw: &'a mut ArgpState,
}

impl State<'_> {
    /// `argp_usage(state)`: the short usage message on `stderr`, then exit with
    /// `argp_err_exit_status`.
    pub fn usage(&mut self) {
        // SAFETY: state came from argp_parse; stderr is glibc's stream.
        unsafe { argp_state_help(self.raw, stderr, ARGP_HELP_STD_USAGE) }
    }
}

/// What a callback gets: the key and its argument, if any.
type Callback<'a> = dyn FnMut(c_int, Option<&[u8]>, &mut State<'_>) -> c_int + 'a;

unsafe extern "C" fn trampoline(key: c_int, arg: *mut c_char, state: *mut ArgpState) -> c_int {
    // SAFETY: argp passes the state it made, whose input is the callback that
    // `parse` put there and that outlives the argp_parse() call.
    unsafe {
        let state = &mut *state;
        let cb = &mut *(state.input as *mut &mut Callback<'_>);
        let arg = if arg.is_null() { None } else { Some(CStr::from_ptr(arg).to_bytes()) };
        cb(key, arg, &mut State { raw: state })
    }
}

/// The program-wide argp settings: `argp_program_version`,
/// `argp_program_bug_address` and `argp_err_exit_status`.
pub fn set_program(version: &'static CStr, bug_address: &'static CStr, err_exit_status: c_int) {
    // SAFETY: glibc's variables, set before any argp call, from the only thread.
    unsafe {
        argp_program_version = version.as_ptr();
        argp_program_bug_address = bug_address.as_ptr();
        argp_err_exit_status = err_exit_status;
    }
}

/// Only `argp_program_bug_address`, for a program that leaves the others alone.
pub fn set_bug_address(bug_address: &'static CStr) {
    // SAFETY: glibc's variable, set before any argp call, from the only thread.
    unsafe { argp_program_bug_address = bug_address.as_ptr() };
}

/// `argp_parse(&argp, argc, argv, 0, 0, input)`, with `parser` as the parsing
/// function. glibc handles `--help`, `--usage`, `--version` and errors itself.
pub fn parse(args: Args, options: &[Opt], doc: &'static CStr, parser: &mut Callback<'_>) -> c_int {
    let mut table: Vec<ArgpOption> = options
        .iter()
        .map(|o| ArgpOption {
            name: o.name.map_or(core::ptr::null(), CStr::as_ptr),
            key: o.key,
            arg: o.arg.map_or(core::ptr::null(), CStr::as_ptr),
            flags: o.flags,
            doc: o.doc.map_or(core::ptr::null(), CStr::as_ptr),
            group: o.group,
        })
        .collect();
    table.push(ArgpOption {
        name: core::ptr::null(),
        key: 0,
        arg: core::ptr::null(),
        flags: 0,
        doc: core::ptr::null(),
        group: 0,
    });
    let argp = RawArgp {
        options: table.as_ptr(),
        parser: Some(trampoline),
        args_doc: core::ptr::null(),
        doc: doc.as_ptr(),
        children: core::ptr::null(),
        help_filter: core::ptr::null(),
        argp_domain: core::ptr::null(),
    };
    let mut cb: &mut Callback<'_> = parser;
    // SAFETY: argp and table outlive the call; argv is main()'s; input points to the
    // callback the trampoline expects.
    unsafe {
        argp_parse(&argp, args.argc, args.argv, 0, core::ptr::null_mut(), (&mut cb as *mut &mut Callback<'_>).cast())
    }
}
