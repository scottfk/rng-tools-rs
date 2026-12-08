//! `randstat`, C against the port: the kernel's entropy count, and every way of not
//! getting it.

mod common;

use common::{Case, Prog, Stdout, check};

fn randstat(name: &str) -> Case {
    Case::new(name, Prog::Randstat)
}

#[test]
fn entropy_count() {
    let out = check(randstat("count"));
    assert_eq!(out.status, "exit 0");
    assert!(!out.stdout.is_empty());
    check(randstat("count_args_ignored").args(&["-x", "--help", "anything"]));
    check(randstat("count_stdout_full").stdout(Stdout::Full));
    check(randstat("count_stdout_closed").stdout(Stdout::Closed));
}

#[test]
fn no_entropy_count() {
    // /dev/random replaced, in a private mount namespace.
    for (name, setup, status) in [
        ("missing", "mount -t tmpfs none /dev", "exit 1"),
        ("regular_file", ": > \"$CASE/f\"; mount --bind \"$CASE/f\" /dev/random", "exit 1"),
        ("dev_null", "mount --bind /dev/null /dev/random", "exit 1"),
        ("directory", "mount -t tmpfs none /dev; mkdir /dev/random", "exit 1"),
        ("urandom", "mount --bind /dev/urandom /dev/random", "exit 0"),
    ] {
        let out = check(randstat(&format!("dev_{name}")).namespace(&format!("set -e\n{setup}")));
        assert_eq!(out.status, status, "{name}: {}", out.stderr_str());
        assert!(out.stderr.is_empty(), "{name}: {}", out.stderr_str());
    }
}
