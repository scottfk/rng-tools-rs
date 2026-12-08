//! `rngd` against the C reference.
//!
//! Most cases run in the foreground with `hwrng` reading a file (`-r hw`) and the
//! output going to a regular file (`-o out`): `RNDADDENTROPY` fails there with
//! `ENOTTY`, so `rngd` writes the mixed data to it instead, and the file is compared.
//! `tests/tools/fakerandom.c` stands in for the kernel where a case needs the ioctls
//! to work, `fakerdrand.c` for the CPU (`Prog::RngdFake`), and `fakeclock.c` makes
//! test mode's alarms and clock the same on both sides.

mod common;
use common::*;
use std::time::Duration;

const B: usize = 2500;

fn rngd(name: &str) -> Case {
    Case::new(name, Prog::Rngd)
}

/// What `hwrng` takes before the first block: 16 bytes to check the device, 4 to
/// discard, 4 to bootstrap the FIPS continuous test.
fn header(seed: u64) -> Vec<u8> {
    random_bytes(seed ^ 0xdead, 24)
}

/// The header and `blocks` good blocks.
fn good(seed: u64, blocks: usize) -> Vec<u8> {
    let mut v = header(seed);
    v.extend(random_bytes(seed, blocks * B));
    v
}

/// A block that fails the FIPS tests (all ones).
fn bad_block() -> Vec<u8> {
    vec![0xff; B]
}

/// A foreground run on `hw` as the hwrng source, no rdrand, into `out`, with more
/// options first.
fn fg_with(name: &str, opts: &[&str], hw: &[u8]) -> Case {
    let mut args: Vec<&str> = opts.to_vec();
    args.extend(["-f", "-x", "rdrand", "-r", "hw", "-o", "out"]);
    rngd(name).args(&args).file("hw", hw).file("out", b"").compare(&["out"])
}

fn fg(name: &str, hw: &[u8]) -> Case {
    fg_with(name, &[], hw)
}

/// The kernel stand-in, logging to `rnd.log` (compared).
fn fake_kernel(c: Case, log: &str) -> Case {
    let name = log.rsplit('/').next().unwrap().to_string();
    let mut c = c.env("FAKERANDOM_LOG", log);
    c.compare.push(name);
    c
}

#[test]
fn smoke() {
    let out = check(fg("smoke", &good(1, 12)));
    // Each block goes out 64 bytes at a time, its last 4 (2500 % 64) dropped; the
    // first step only finds out that out isn't a random device (QUIRK).
    let blocks = random_bytes(1, 12 * B);
    let want: Vec<u8> = blocks.chunks(B).flat_map(|b| b[..B - B % 64].to_vec()).skip(64).collect();
    assert_eq!(out.file("out").unwrap(), &want[..]);
    check(fg_with("smoke_debug", &["-d"], &good(1, 12)));
}

#[test]
fn options_help_version() {
    for (name, args) in [
        ("help", &["--help"][..]),
        ("usage", &["--usage"]),
        ("question", &["-?"]),
        ("unknown", &["--bogus"]),
        ("unknown_short", &["-Z"]),
        ("missing_arg", &["-x"]),
        ("missing_arg_long", &["--random-step"]),
        ("ambiguous", &["--r"]),
        ("extra_arg", &["-f", "extra"]),
        ("version", &["-v"]),
        ("version_long", &["--version"]),
        ("version_quiet", &["-q", "-v"]),
        ("version_then_quiet", &["-v", "-q"]),
        ("version_debug", &["-d", "-v"]),
        ("help_after_error", &["-x", "nope", "--help"]),
    ] {
        check(rngd(&format!("opt_{name}")).args(args));
    }
}

#[test]
fn options_numbers() {
    let hw = good(2, 3);
    for (opt, vals) in [
        (
            "-s",
            &["1", "7", "63", "65", "2500", "2501", "-1", "0x40", "0b111", "010", "x", "12abc", " 9", "99999999999"][..],
        ),
        ("-W", &["0", "1", "192", "256", "257", "-1", "x", "0x10", "1e3"]),
        ("-e", &["0", "1", "5", "8", "9", "-1", "x"]),
        ("-R", &["0", "5", "-1", "x", "2147483647"]),
        ("--random-step", &["32"]),
        ("--fill-watermark", &["100"]),
        ("--entropy-count", &["4"]),
        ("--force-reseed", &["9"]),
    ] {
        for v in vals {
            let name = format!("num{opt}_{v}").replace(['-', ' '], "_");
            check(fake_kernel(fg_with(&name, &["-d", opt, v], &hw), "rnd.log"));
        }
    }
    // QUIRK: nothing to convert leaves -s alone, and makes -W, -e and -R use an
    // uninitialized int (what it holds is compared, not printed).
    for (opt, v) in [("-s", ""), ("-s", "  "), ("-W", ""), ("-e", ""), ("-R", ""), ("--fill-watermark=", "")] {
        let name = format!("num_empty{opt}_{}", v.len()).replace(['-', '='], "_");
        let args: Vec<&str> = if opt.ends_with('=') { vec!["-d", opt] } else { vec!["-d", opt, v] };
        check(fg_with(&name, &args, &hw).no_aslr());
    }
}

#[test]
fn random_step_zero() {
    // QUIRK: -s 0 never takes anything from the blocks: rngd spins until stopped.
    check(
        fg_with("step_zero", &["-s", "0"], &good(3, 2))
            .kill_when(When::After(Duration::from_millis(700)), libc::SIGTERM),
    );
}

#[test]
fn source_selection() {
    let hw = good(4, 2);
    for (name, opts) in [
        ("x_name", &["-x", "hwrng"][..]),
        ("x_prefix_longer", &["-x", "hwrngXYZ"]),
        ("x_prefix_shorter", &["-x", "hwr"]),
        ("x_upper", &["-x", "HWRNG"]),
        ("x_unknown", &["-x", "foo"]),
        ("x_index", &["-x", "0"]),
        ("x_index_10", &["-x", "10"]),
        ("x_index_11", &["-x", "11"]),
        ("x_index_empty", &["-x", ""]),
        ("x_index_minus", &["-x", "-1"]),
        ("x_index_2_31", &["-x", "2147483648"]),
        ("x_index_2_32", &["-x", "4294967296"]),
        ("x_index_junk", &["-x", "2abc"]),
        ("x_index_space", &["-x", " 2"]),
        ("n_tpm", &["-n", "tpm"]),
        ("n_namedpipe_index", &["-n", "10"]),
        ("include_long", &["--include=namedpipe"]),
        ("exclude_long", &["--exclude=namedpipe"]),
        ("x_then_n", &["-x", "hwrng", "-n", "hwrng"]),
        ("slow", &["-u"]),
    ] {
        check(fg_with(&format!("src_{name}"), &[&["-d"], opts].concat(), &hw));
    }
    // QUIRK: a source this build doesn't have, enabled, is a NULL xread: a crash,
    // at once for a fast source, when the fast ones run dry for a slow one.
    for s in ["darn", "rndr", "nist", "jitter", "pkcs11", "rtlsdr", "qrypt"] {
        let out = check(fg_with(&format!("src_unbuilt_{s}"), &["-d", "-n", s], &hw));
        assert_eq!(out.status, "signal 11", "{s}");
        check(fg_with(&format!("src_unbuilt_{s}_slow"), &["-u", "-n", s], &hw));
    }
}

#[test]
fn list() {
    for (name, opts) in [
        ("plain", &[][..]),
        ("x_all", &["-x", "hwrng", "-x", "rdrand", "-x", "namedpipe"]),
        ("n_tpm", &["-n", "tpm"]),
        ("n_darn", &["-n", "darn"]),
        ("hw", &["-r", "hw"]),
        ("pipe", &["-O", "namedpipe:path:hw"]),
        ("debug", &["-d", "-r", "hw"]),
        ("quiet", &["-q"]),
        ("background", &["-b"]),
    ] {
        for (cpu, fake) in
            [("", "") as (&str, &str), ("_nordrand", "nordrand"), ("_rdseed", "rdseed"), ("_maxleaf0", "maxleaf=0")]
        {
            let c = rngd(&format!("list_{name}{cpu}"))
                .prog(Prog::RngdFake)
                .args(&[&["-l"], opts].concat())
                .file("hw", &good(5, 1))
                .env("FAKECPUID", fake);
            check(c);
        }
    }
}

#[test]
fn rng_options() {
    let srcs = ["hwrng", "tpm", "rdrand", "darn", "rndr", "nist", "jitter", "pkcs11", "rtlsdr", "qrypt", "namedpipe"];
    for s in srcs {
        check(rngd(&format!("o_list_{s}")).args(&["-O", s]));
    }
    for (name, args) in [
        ("index", &["-O", "2"][..]),
        ("index_set", &["-O", "2:use_aes:1", "-O", "2"]),
        ("unknown_src", &["-O", "foo:a:b"]),
        ("tuple", &["-O", "rdrand:use_aes"]),
        ("empty_key", &["-O", "rdrand::1"]),
        ("not_found", &["-O", "rdrand:nokey:1"]),
        ("no_options", &["-O", "hwrng:x:1"]),
        ("max", &["-O", "rdrand:use_aes:9223372036854775807"]),
        ("max_plus", &["-O", "rdrand:use_aes:9223372036854775808", "-O", "rdrand"]),
        ("wrap", &["-O", "rdrand:use_aes:4294967296", "-O", "rdrand"]),
        ("negative", &["-O", "namedpipe:timeout:-3", "-O", "namedpipe"]),
        ("junk", &["-O", "namedpipe:timeout:7x", "-O", "namedpipe"]),
        ("string", &["-O", "namedpipe:path:/a:b c", "-O", "namedpipe"]),
        ("string_empty", &["-O", "namedpipe:path:", "-O", "namedpipe"]),
        ("rndr_shares_drng", &["-O", "rdrand:use_aes:1", "-O", "rndr"]),
        ("darn", &["-O", "darn:use_aes:0", "-O", "darn"]),
        ("jitter", &["-O", "jitter:timeout:1", "-O", "jitter"]),
        ("pkcs11", &["-O", "pkcs11:engine_path:/x.so", "-O", "pkcs11"]),
        ("qrypt", &["-O", "qrypt:tokenfile:/t", "-O", "qrypt"]),
        ("empty", &["-O", ""]),
        ("colon", &["-O", ":"]),
        ("long", &["--option=rdrand"]),
    ] {
        check(rngd(&format!("o_{name}")).args(args));
    }
}

/// /etc/passwd and /etc/group for the -D cases, bound in the namespace.
fn with_users(c: Case) -> Case {
    c.file(
        "passwd",
        b"root:x:0:0:root:/root:/bin/sh\nrngd:x:5:7::/:/sbin/nologin\n1234:x:42:42::/:\nfar:x:70000:70000::/:\n",
    )
    .file("group", b"root:x:0:\nrng:x:7:\n1234:x:43:\nfar:x:70000:\n")
    .namespace("mount --bind \"$CASE/passwd\" /etc/passwd\nmount --bind \"$CASE/group\" /etc/group")
}

#[test]
fn drop_privileges_parse() {
    for (name, v) in [
        ("no_colon", "rngd"),
        ("no_user", ":rng"),
        ("no_group", "rngd:"),
        ("names", "rngd:rng"),
        ("numbers", "5:7"),
        ("name_number", "1234:1234"),
        ("missing_user", "nobody99:rng"),
        ("missing_group", "rngd:nogroup99"),
        ("missing_uid", "999:7"),
        ("missing_gid", "5:999"),
        ("junk_uid", "5x:7"),
        ("negative_uid", "-1:7"),
        ("two_colons", "rngd:rng:x"),
        ("colon_only", ":"),
    ] {
        check(with_users(rngd(&format!("dparse_{name}")).args(&["-d", "-D", v, "-l", "-x", "rdrand"])));
        check(with_users(rngd(&format!("dparse_{name}_nodebug")).args(&["-D", v, "-l", "-x", "rdrand"])));
    }
}

#[test]
fn drop_privileges() {
    let hw = good(6, 3);
    for (name, v, auto) in [
        ("to_rngd", "rngd:rng", true),
        ("to_rngd_list", "rngd:rng", true),
        ("to_root", "root:root", true),
        ("to_numbers", "5:7", true),
        ("unmapped_uid", "far:rng", true),
        ("unmapped_gid", "rngd:far", true),
        ("no_setgroups", "rngd:rng", false),
    ] {
        let mut c = with_users(fg_with(&format!("drop_{name}"), &["-d", "-D", v], &hw));
        if name.ends_with("_list") {
            c = c.args(&["-l", "-D", v]);
        }
        if auto {
            c = c.map_auto();
        }
        let out = check(c);
        if name == "to_rngd" {
            assert!(out.stderr_str().contains("Process privileges have been dropped to 5:7"), "{}", out.stderr_str());
            assert!(!out.file("out").unwrap().is_empty());
        }
    }
}

/// `blocks` (good or bad) after a header.
fn blocks(seed: u64, pattern: &str) -> Vec<u8> {
    let mut v = header(seed);
    for (i, c) in pattern.chars().enumerate() {
        v.extend(if c == 'g' { random_bytes(seed * 1000 + i as u64, B) } else { bad_block() });
    }
    v
}

#[test]
fn data_and_fips() {
    for (name, hw) in [
        ("empty", vec![]),
        ("short_15", random_bytes(7, 15)),
        ("check_only", random_bytes(7, 16)),
        ("discard_short", random_bytes(7, 20)),
        ("header_only", header(7)),
        ("partial_block", [header(7), random_bytes(8, 1000)].concat()),
        ("one_block", good(9, 1)),
        ("block_and_a_bit", [good(9, 1), random_bytes(10, 100)].concat()),
        ("bad_then_good", blocks(11, "bgggg")),
        ("six_bad", blocks(12, "bbbbbbgg")),
        ("seven_bad", blocks(13, "bbbbbbbggg")),
        ("many_bad", blocks(14, &"b".repeat(40))),
        ("bad_good_mix", blocks(15, &"bbbbbbbbbg".repeat(4))),
        // Good blocks take failures back only after 1000 of them (RNG_OK_CREDIT).
        ("credit", blocks(34, &format!("bbbbbb{}bgg", "g".repeat(10)))),
        ("credit_full", blocks(35, &format!("bbbbbbb{}bgg", "g".repeat(1001)))),
        ("stuck_word", [header(16), vec![0x5a; 4], random_bytes(16, B - 4)].concat()),
    ] {
        check(fg_with(&format!("data_{name}"), &["-d"], &hw));
        check(fg_with(&format!("data_{name}_quiet"), &[], &hw));
        check(fg_with(&format!("data_{name}_ignorefail"), &["-d", "-i"], &hw));
        check(fg_with(&format!("data_{name}_test"), &["-d", "-t"], &hw));
    }
    // The FIPS continuous test across the bootstrap word: a first block starting
    // with the 4 bootstrap bytes.
    let mut hw = header(17);
    let boot = hw[20..24].to_vec();
    hw.extend(&boot);
    hw.extend(random_bytes(17, B - 4));
    check(fg_with("data_bootstrap_repeat", &["-d"], &hw));
    for (name, dev) in [("zero", "/dev/zero"), ("null", "/dev/null"), ("dir", "."), ("missing", "nope")] {
        check(
            rngd(&format!("data_dev_{name}"))
                .args(&["-f", "-d", "-x", "rdrand", "-r", dev, "-o", "out"])
                .file("out", b""),
        );
    }
}

#[test]
fn hwrng_available() {
    // When the first read fails, rng_available decides.
    for (name, avail) in
        [("listed", Some("tpm-rng-0 none\n")), ("newline", Some("\n")), ("empty", Some("")), ("missing", None)]
    {
        let setup = match avail {
            Some(_) => "mount --bind \"$CASE/avail\" /sys/devices/virtual/misc/hw_random/rng_available",
            None => "mount -t tmpfs none /sys/devices/virtual/misc",
        };
        let mut c = rngd(&format!("avail_{name}"))
            .args(&["-f", "-d", "-x", "rdrand", "-r", "/dev/null", "-o", "out"])
            .file("out", b"")
            .namespace(setup);
        if let Some(a) = avail {
            c = c.file("avail", a.as_bytes());
        }
        check(c);
    }
}

#[test]
fn kernel_interface() {
    let hw = good(18, 3);
    for (name, opts, env) in [
        ("plain", &["-d"][..], &[][..]),
        ("counts_low", &["-d"], &[("FAKERANDOM_COUNTS", "0,100,191")][..]),
        ("counts_full", &["-d"], &[("FAKERANDOM_COUNTS", "192,4096")]),
        ("count_fails", &["-d"], &[("FAKERANDOM_COUNTS", "e5,10")]),
        ("add_fails", &["-d"], &[("FAKERANDOM_ADD", "ok,1,ok,22,ok")]),
        ("add_enotty", &["-d"], &[("FAKERANDOM_ADD", "ok,25")]),
        ("entropy_count", &["-e", "3"], &[]),
        ("step_1", &["-s", "1"], &[]),
        ("step_7", &["-s", "7"], &[]),
        ("step_2500", &["-s", "2500"], &[]),
        ("quiet", &["-q", "-d"], &[("FAKERANDOM_ADD", "1")]),
    ] {
        let mut c = fake_kernel(fg_with(&format!("kern_{name}"), opts, &hw), "rnd.log");
        for (k, v) in env {
            c = c.env(k, v);
        }
        check(c);
    }
    // The pool size and the watermark, through files bound over /proc's.
    for (name, pool, wm_opts) in [
        ("pool_4096", Some("4096\n"), &[][..]),
        ("pool_empty", Some(""), &[]),
        ("pool_junk", Some("junk\n"), &[]),
        ("pool_negative", Some("-5\n"), &[]),
        ("pool_huge", Some("4294967295\n"), &[]),
        ("pool_spaces", Some("  77 88\n"), &[]),
        ("pool_dir", None, &[]),
        ("pool_missing", Some("MISSING"), &[]),
        ("wm_set", Some("256\n"), &["-W", "100"]),
        ("wm_zero", Some("256\n"), &["-W", "0"]),
        ("wm_max", Some("256\n"), &["-W", "256"]),
    ] {
        let setup = match pool {
            Some("MISSING") => "mount -t tmpfs none /proc/sys/kernel/random".to_string(),
            Some(_) => "mount --bind \"$CASE/pool\" /proc/sys/kernel/random/poolsize\nmount --bind \"$CASE/wm\" /proc/sys/kernel/random/write_wakeup_threshold".to_string(),
            // A directory: it opens, and reading it fails.
            None => "mount -t tmpfs none /proc/sys/kernel/random\nmkdir /proc/sys/kernel/random/poolsize".to_string(),
        };
        let mut c = fake_kernel(fg_with(&format!("kern_{name}"), &[&["-d"], wm_opts].concat(), &hw), "rnd.log")
            .file("wm", b"original\n")
            .compare(&["wm"])
            .namespace(&setup);
        if let Some(p) = pool {
            c = c.file("pool", p.as_bytes());
        }
        check(c);
    }
}

#[test]
fn random_device() {
    let hw = good(19, 2);
    for (name, dev) in [("missing", "nope"), ("dir", "."), ("null", "/dev/null"), ("full", "/dev/full")] {
        check(rngd(&format!("dev_{name}")).args(&["-f", "-d", "-x", "rdrand", "-r", "hw", "-o", dev]).file("hw", &hw));
    }
    check(rngd("dev_readonly").args(&["-f", "-x", "rdrand", "-r", "hw", "-o", "/proc/version"]).file("hw", &hw));
}

/// A daemon case: a private pid namespace, syslog captured, paths under /tmp (the
/// case's directory).
fn daemon(name: &str, opts: &[&str], hw: &[u8]) -> Case {
    let mut args: Vec<&str> = opts.to_vec();
    args.extend(["-x", "rdrand", "-r", "/tmp/hw", "-o", "/tmp/out", "-p", "/tmp/rngd.pid"]);
    rngd(name).args(&args).file("hw", hw).file("out", b"").compare(&["out", "rngd.pid"]).syslog().pid_ns()
}

#[test]
fn daemon_mode() {
    let hw = good(20, 3);
    let out = check(daemon("daemon_plain", &[], &hw));
    assert!(out.syslog_str().contains("rngd: Initializing available sources"), "{}", out.syslog_str());
    // Only what's said while parsing options, before going daemon.
    assert_eq!(out.stderr_str(), "Disabling 2: Intel RDRAND Instruction RNG (rdrand)\n");
    assert_eq!(out.file("rngd.pid"), None, "removed at exit");
    check(daemon("daemon_debug", &["-d"], &hw));
    check(daemon("daemon_quiet", &["-q"], &hw));
    check(daemon("daemon_explicit", &["-b"], &hw));
    check(fake_kernel(daemon("daemon_kernel", &["-d"], &hw), "/tmp/rnd.log"));
    check(fake_kernel(daemon("daemon_kernel_fails", &["-d"], &hw), "/tmp/rnd.log").env("FAKERANDOM_ADD", "ok,1"));
    // QUIRK: the pid file isn't truncated.
    let out = check(daemon("daemon_no_sources_pid", &["-x", "hwrng"], &hw).file("rngd.pid", b"1234567890\nold\n"));
    // The new pid (one digit in the namespace) over the old file's start.
    let pid = out.file("rngd.pid").unwrap();
    assert!(pid[0].is_ascii_digit() && pid[1..] == b"\n34567890\nold\n"[..], "{pid:?}");
    check(daemon("daemon_pid_dir_missing", &["-p", "/tmp/nodir/rngd.pid"], &hw));
    check(daemon("daemon_pid_readonly", &["-p", "/proc/rngd.pid"], &hw));
    // daemon() moves to /: a relative source path doesn't open any more.
    check(
        rngd("daemon_relative")
            .args(&["-d", "-x", "rdrand", "-r", "hw", "-o", "/tmp/out", "-p", "/tmp/p"])
            .file("hw", &hw)
            .syslog()
            .pid_ns(),
    );
    check(daemon("daemon_no_sources", &["-x", "hwrng"], &hw));
    check(daemon("daemon_no_output", &["-o", "/tmp/nope"], &hw));
    // The pid file locked by a first daemon: the second stops. The first reads a
    // FIFO held open, so it waits once the data is gone, until it's stopped. (A
    // daemon doesn't write to a regular file: the kernel stand-in shows it's fed.)
    let c = rngd("daemon_locked")
        .args(&[
            "-x",
            "rdrand",
            "-x",
            "hwrng",
            "-O",
            "namedpipe:path:/tmp/fifo",
            "-O",
            "namedpipe:timeout:1",
            "-o",
            "/tmp/out",
            "-p",
            "/tmp/rngd.pid",
        ])
        .file("data", &random_bytes(33, 30000))
        .file("out", b"")
        .compare(&["out", "rngd.pid"])
        .syslog()
        .pid_ns()
        .namespace(
            "mkfifo /tmp/fifo\nexec 3<>/tmp/fifo\ncat /tmp/data >&3\n\"$@\"\n\
             while [ ! -s /tmp/rnd.log ]; do sleep 0.02; done\n\"$@\"\nsleep 0.2\nkill -TERM $(head -n1 /tmp/rngd.pid)",
        );
    let out = check(fake_kernel(c, "/tmp/rnd.log"));
    assert!(out.syslog_str().contains("is already locked"), "{}", out.syslog_str());
    assert!(out.syslog_str().contains("Shutting down"), "{}", out.syslog_str());
}

#[test]
fn test_mode() {
    // Alarms at fixed reads and a fixed clock make the statistics the same.
    let hw = good(21, 40);
    for (name, reads, step, opts) in [
        ("plain", "", "", &["-t"][..]),
        ("alarms", "5", "250000000", &["-t"]),
        ("alarms_fast", "2", "1000", &["-t"]),
        ("alarms_2mbits", "5", "50000000", &["-t"]),
        ("alarms_kbits", "7", "900000000000", &["-t"]),
        ("alarms_debug", "5", "250000000", &["-t", "-d"]),
        ("alarms_quiet", "5", "250000000", &["-t", "-q"]),
        ("alarms_ignorefail", "5", "250000000", &["-t", "-i"]),
    ] {
        let c = rngd(&format!("test_{name}"))
            .args(&[opts, &["-x", "rdrand", "-r", "hw"]].concat())
            .file("hw", &hw)
            .env("FAKEALARM_LOG", "alarms")
            .compare(&["alarms"]);
        let c = if reads.is_empty() { c } else { c.env("FAKEALARM_READS", reads).env("FAKECLOCK_MONO_STEP", step) };
        let out = check(c);
        if name == "alarms_fast" {
            assert!(out.stderr_str().contains("Entropy gathered: "), "{}", out.stderr_str());
            assert!(out.stderr_str().contains("Mbits/sec averaged over"), "{}", out.stderr_str());
        }
        if name == "alarms" {
            assert!(out.stderr_str().contains("Kbits/sec averaged over"), "{}", out.stderr_str());
        }
    }
    // Test mode as a daemon: the statistics go to syslog.
    let c =
        daemon("test_daemon", &["-t", "-b"], &hw).env("FAKEALARM_READS", "5").env("FAKECLOCK_MONO_STEP", "250000000");
    check(c);
}

#[test]
fn force_reseed() {
    let hw = good(22, 6);
    for (name, opts) in
        [("default", &[][..]), ("five", &["-R", "5"]), ("zero", &["-R", "0"]), ("debug", &["-d", "-R", "7"])]
    {
        let c = fake_kernel(fg_with(&format!("reseed_{name}"), opts, &hw), "rnd.log")
            .env("FAKEALARM_READS", "3")
            .env("FAKEALARM_LOG", "rnd.log");
        let out = check(c);
        let log = String::from_utf8_lossy(out.file("rnd.log").unwrap()).into_owned();
        match name {
            "five" => assert!(log.matches("alarm 5\n").count() >= 2, "{log}"),
            "zero" => assert!(!log.contains("alarm"), "{log}"),
            _ => {}
        }
    }
}

#[test]
fn signals() {
    // An endless source: the same file over and over through namedpipe.
    let data = random_bytes(23, 50000);
    for (name, sig) in [
        ("term", libc::SIGTERM),
        ("int", libc::SIGINT),
        ("hup", libc::SIGHUP),
        ("usr1", libc::SIGUSR1),
        ("alrm", libc::SIGALRM),
    ] {
        for (variant, opts) in [("", &[][..]), ("_noreseed", &["-R", "0"]), ("_test", &["-t"])] {
            // SIGALRM is caught unless -R 0 (and then it kills).
            if sig == libc::SIGALRM && variant != "_noreseed" {
                continue;
            }
            let c = rngd(&format!("sig_{name}{variant}"))
                .args(
                    &[opts, &["-f", "-x", "rdrand", "-x", "hwrng", "-O", "namedpipe:path:data", "-o", "out"]].concat(),
                )
                .file("data", &data)
                .file("out", b"")
                .compare(&["out"])
                .kill_when(When::FileAtLeast("out".into(), 100_000), sig)
                .cut();
            let c = if opts == ["-t"] { c.kill_when(When::After(Duration::from_millis(500)), sig) } else { c };
            check(c);
        }
    }
    // QUIRK: an enabled source this build doesn't have is "shut down" too (here a
    // slow one, which isn't read while the fast ones give data).
    let out = check(
        rngd("sig_term_unbuilt_jitter")
            .args(&["-f", "-n", "jitter", "-x", "rdrand", "-x", "hwrng", "-O", "namedpipe:path:data", "-o", "out"])
            .file("data", &data)
            .file("out", b"")
            .compare(&["out"])
            .kill_when(When::FileAtLeast("out".into(), 100_000), libc::SIGTERM)
            .cut(),
    );
    assert!(out.stderr_str().contains("[jitter]: Shutting down"), "{}", out.stderr_str());
}

/// The TPM 1.2 source, with a regular file bound over /dev/tpm0: each read opens it,
/// writes the 14-byte command at its start and reads on from there.
#[test]
fn tpm() {
    for (name, data, endless) in [
        ("long", random_bytes(24, 3000), true),
        ("exact", random_bytes(25, 2500 + 14), true),
        ("short", random_bytes(26, 1000), false),
        ("tiny", random_bytes(27, 10), false),
        ("empty", vec![], false),
    ] {
        for (variant, opts) in [("", &["-d"][..]), ("_quiet", &[])] {
            let mut c = rngd(&format!("tpm_{name}{variant}"))
                .args(&[opts, &["-f", "-n", "tpm", "-x", "hwrng", "-x", "rdrand", "-o", "out"]].concat())
                .file("tpm", &data)
                .file("out", b"")
                .compare(&["out", "tpm"])
                .namespace("mount --bind \"$CASE/tpm\" /dev/tpm0");
            if endless {
                c = c.kill_when(When::FileAtLeast("out".into(), 30_000), libc::SIGTERM).cut();
            }
            check(c);
        }
    }
    check(
        rngd("tpm_missing")
            .args(&["-f", "-d", "-n", "tpm", "-x", "hwrng", "-x", "rdrand", "-o", "out"])
            .file("out", b"")
            .namespace("mount -t tmpfs none /dev"),
    );
    check(
        rngd("tpm_list")
            .args(&["-l", "-n", "tpm", "-x", "rdrand"])
            .file("tpm", b"")
            .namespace("mount --bind \"$CASE/tpm\" /dev/tpm0"),
    );
}

#[test]
fn namedpipe() {
    // A FIFO filled beforehand and held open (fd 3, which rngd inherits): its data,
    // then nothing (timeout 0, so that's at once).
    let data = random_bytes(28, 60000);
    for (name, extra, hw) in [
        ("alone", &["-x", "hwrng"][..], None),
        ("with_hwrng", &["-r", "hw"], Some(good(29, 10))),
        ("with_hwrng_step_3", &["-r", "hw", "-s", "3"], Some(good(29, 10))),
    ] {
        for (variant, opts) in [("", &["-d"][..]), ("_quiet", &[])] {
            let mut c = rngd(&format!("pipe_{name}{variant}"))
                .args(
                    &[
                        opts,
                        &[
                            "-f",
                            "-x",
                            "rdrand",
                            "-O",
                            "namedpipe:path:/tmp/fifo",
                            "-O",
                            "namedpipe:timeout:0",
                            "-o",
                            "out",
                        ],
                        extra,
                    ]
                    .concat(),
                )
                .file("data", &data)
                .file("out", b"")
                .compare(&["out"])
                .namespace("mkfifo /tmp/fifo\nexec 3<>/tmp/fifo\ncat /tmp/data >&3");
            if let Some(hw) = &hw {
                c = c.file("hw", hw);
            }
            check(c);
        }
    }
    // A regular file: read to its end, then opened again, endlessly.
    check(
        rngd("pipe_file")
            .args(&["-f", "-d", "-x", "rdrand", "-x", "hwrng", "-O", "namedpipe:path:data", "-o", "out"])
            .file("data", &random_bytes(30, 7000))
            .file("out", b"")
            .compare(&["out"])
            .kill_when(When::FileAtLeast("out".into(), 40_000), libc::SIGTERM)
            .cut(),
    );
    // QUIRK: a path that's always at end of file is opened again and again, for
    // good: rngd hangs in its first read, before it handles signals.
    for (name, path) in [("devnull", "/dev/null"), ("empty_file", "empty")] {
        let p = format!("namedpipe:path:{path}");
        let out = check(
            rngd(&format!("pipe_hang_{name}"))
                .args(&["-f", "-x", "rdrand", "-x", "hwrng", "-O", &p, "-o", "out"])
                .file("empty", b"")
                .file("out", b"")
                .kill_when(When::After(Duration::from_millis(1000)), libc::SIGKILL),
        );
        assert_eq!(out.status, "signal 9");
    }
    for (name, path) in [("missing", "nope"), ("empty_path", ""), ("dir", ".")] {
        let p = format!("namedpipe:path:{path}");
        check(
            rngd(&format!("pipe_{name}"))
                .args(&["-f", "-d", "-x", "rdrand", "-x", "hwrng", "-O", &p, "-O", "namedpipe:timeout:0", "-o", "out"])
                .file("out", b""),
        );
    }
    // The file removed while it's read over and over: opening it again fails, and
    // the source is disabled.
    let out = check(
        rngd("pipe_file_removed")
            .args(&["-f", "-x", "rdrand", "-x", "hwrng", "-O", "namedpipe:path:data", "-o", "out"])
            .file("data", &random_bytes(36, 7000))
            .file("out", b"")
            .compare(&["out"])
            .remove_when(When::FileAtLeast("out".into(), 20_000), "data")
            .cut(),
    );
    // (When it's removed differs between the runs, so not with -d.)
    assert!(out.stderr_str().ends_with("No entropy sources working, exiting rngd\n"), "{}", out.stderr_str());
    assert_eq!(out.status, "exit 0");
    // The timeout is for the whole read: data every 2 seconds against a 3-second
    // timeout gives one piece, then "timeout".
    let out = check(
        rngd("pipe_trickle")
            .args(&[
                "-f",
                "-d",
                "-x",
                "rdrand",
                "-x",
                "hwrng",
                "-O",
                "namedpipe:path:/tmp/fifo",
                "-O",
                "namedpipe:timeout:3",
                "-o",
                "out",
            ])
            .file("data", &random_bytes(37, 20000))
            .file("out", b"")
            .namespace(
                "mkfifo /tmp/fifo\nexec 3<>/tmp/fifo\nhead -c 16 /tmp/data >&3\n\
                 (i=0; while [ $i -lt 6 ]; do sleep 2; head -c 1000 /tmp/data >&3; i=$((i+1)); done) &",
            )
            .kill_when(When::After(Duration::from_millis(7000)), libc::SIGTERM),
    );
    assert!(out.stderr_str().contains("[namedpipe]: timeout"), "{}", out.stderr_str());
    // The timeout: an empty FIFO held open, 1 second.
    check(
        rngd("pipe_timeout")
            .args(&[
                "-f",
                "-d",
                "-x",
                "rdrand",
                "-r",
                "hw",
                "-O",
                "namedpipe:path:/tmp/fifo",
                "-O",
                "namedpipe:timeout:1",
                "-o",
                "out",
            ])
            .file("hw", &good(31, 2))
            .file("out", b"")
            .compare(&["out"])
            .namespace("mkfifo /tmp/fifo\nexec 3<>/tmp/fifo\nhead -c 16 /dev/zero >&3")
            .kill_when(When::After(Duration::from_millis(3500)), libc::SIGTERM),
    );
}

fn fake(name: &str, opts: &[&str]) -> Case {
    rngd(name).prog(Prog::RngdFake).args(&[opts, &["-f", "-o", "out"]].concat()).file("out", b"").compare(&["out"])
}

#[test]
fn rdrand() {
    // Endless: cut when the output has grown.
    for (name, opts, env) in [
        ("plain", &["-x", "hwrng"][..], &[][..]),
        ("aes", &["-x", "hwrng", "-O", "rdrand:use_aes:1"], &[]),
        ("rdseed", &["-x", "hwrng"], &[("FAKECPUID", "rdseed")][..]),
        ("rdseed_aes", &["-x", "hwrng", "-O", "rdrand:use_aes:1"], &[("FAKECPUID", "rdseed")]),
        ("rdseed_maxleaf7", &["-x", "hwrng", "-O", "rdrand:use_aes:1"], &[("FAKECPUID", "rdseed,maxleaf=7")]),
        (
            // RDSEED rarely there, RDRAND every other time: a success of either
            // starts the retries afresh.
            "rdseed_aes_sparse",
            &["-x", "hwrng", "-O", "rdrand:use_aes:1"],
            &[("FAKECPUID", "rdseed"), ("FAKERDSEED_FAILS", "%40!0"), ("FAKERDRAND_FAILS", "%2=0,%7=1")],
        ),
        (
            "rdseed_aes_flaky",
            &["-x", "hwrng", "-O", "rdrand:use_aes:1"],
            &[
                ("FAKECPUID", "rdseed"),
                ("FAKERDSEED_FAILS", "0-30,40-2000,2100-2200"),
                ("FAKERDRAND_FAILS", "500-509,600-630"),
            ],
        ),
        ("with_hwrng", &["-r", "hw"], &[]),
        ("with_hwrng_aes", &["-r", "hw", "-O", "rdrand:use_aes:1"], &[]),
        ("flaky", &["-x", "hwrng"], &[("FAKERDRAND_FAILS", "100-108,400-409,410-419")]),
        ("flaky_aes", &["-x", "hwrng", "-O", "rdrand:use_aes:1"], &[("FAKERDRAND_FAILS", "3000-3020,5000-5009")]),
    ] {
        let mut c = fake(&format!("rdrand_{name}"), opts)
            .file("hw", &good(32, 40))
            .kill_when(When::FileAtLeast("out".into(), 60_000), libc::SIGTERM)
            .cut();
        for (k, v) in env {
            c = c.env(k, v);
        }
        check(c.clone());
        let mut d = c.args(&[&["-d"], opts, &["-f", "-o", "out"]].concat());
        d.name = format!("rdrand_{name}_debug");
        check(d);
    }
    // Initialization.
    for (name, env) in [
        ("no_rdrand", &[("FAKECPUID", "nordrand")][..]),
        ("maxleaf0", &[("FAKECPUID", "maxleaf=0")]),
        ("maxleaf1_rdseed", &[("FAKECPUID", "maxleaf=1,rdseed")]),
        ("key_fails", &[("FAKERDRAND_FAILS", "0-9")]),
        ("key_retried", &[("FAKERDRAND_FAILS", "0-8")]),
        ("iv_fails", &[("FAKERDRAND_FAILS", "2-11")]),
        ("bootstrap_fails", &[("FAKERDRAND_FAILS", "18-27")]),
        ("all_fail", &[("FAKERDRAND_FAILS", "all")]),
    ] {
        let mut c = fake(&format!("rdrand_init_{name}"), &["-d", "-x", "hwrng", "-x", "namedpipe"])
            .kill_when(When::FileAtLeast("out".into(), 30_000), libc::SIGTERM)
            .cut();
        for (k, v) in env {
            c = c.env(k, v);
        }
        check(c);
    }
}
