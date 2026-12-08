//! Differential test harness: run the C reference and the port the same way and
//! compare everything they do.
//!
//! # Running
//!
//! A [`Case`] is a program, a command line, standard input and how the standard
//! streams are set up. Each implementation runs it in its own directory,
//! `target/difftest/<case>.<c|rust>`, as `./<program>` (a link there, so `argv[0]`,
//! which `argp` prints, is the same), with `LC_ALL=C`, and with `tests/tools/fakeclock.c` preloaded:
//! `gettimeofday()` advances by a fixed step at each call, so timing statistics come
//! out the same. Cases that need it run with address space randomization off
//! (`setarch -R`), or in a private user and mount namespace with files bound over
//! `/dev` and `/proc` paths.
//!
//! `rngd` cases always run in the namespace, with what they send to syslog captured
//! through a datagram socket bound over `/dev/log` (so none of it reaches the host's
//! syslog), and can give the case's directory files before the run. In the
//! namespace, the case's directory is also `/tmp`, so absolute paths in messages are
//! the same on both sides. Daemon cases run in a private pid namespace too, so the
//! daemon's pid is the same on both sides, and the run lasts until every process in
//! it is done; the namespace dies with `unshare` if a run times out. Every process a
//! run starts is marked in its environment: one still running after the run is
//! killed, and fails the case.
//! `Prog::RngdFake` is `rngd` with `RDRAND`, `RDSEED` and `CPUID` replaced by
//! `tests/tools/fakerdrand.c` on both sides: the C reference rebuilt from its
//! objects with a patched `rdrand_asm.S` and `rngd_rdrand.c`, and the port built
//! with its `fake-rdrand` feature.
//!
//! What's compared: the exit status (or the signal that ended the process), stdout
//! and stderr, the syslog messages (timestamps blanked) and the files named. With `DIFFTEST_KEEP=1`, each run's output is kept beside the case's
//! directory as `<case>.c.out`, `<case>.rust.err` and so on.
//!
//! # The programs
//!
//! The reference's, from `$RNG_TOOLS_REFERENCE` (default `../rng-tools`, built by
//! tools/build-reference.sh), against the port's from `target/release`.

#![allow(dead_code)]

use std::io::Write;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// How long one run may take.
const RUN_TIMEOUT: Duration = Duration::from_secs(30);

pub fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn workspace_dir() -> PathBuf {
    manifest_dir().join("../..").canonicalize().unwrap()
}

/// The C reference tree.
pub fn reference_dir() -> PathBuf {
    std::env::var_os("RNG_TOOLS_REFERENCE").map_or_else(|| workspace_dir().join("../rng-tools"), PathBuf::from)
}

/// The implementations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Impl {
    C,
    Rust,
}

impl Impl {
    fn tag(self) -> &'static str {
        match self {
            Impl::C => "c",
            Impl::Rust => "rust",
        }
    }
}

/// The programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prog {
    Rngtest,
    Randstat,
    Rngd,
    RngdFake,
}

impl Prog {
    fn name(self) -> &'static str {
        match self {
            Prog::Rngtest => "rngtest",
            Prog::Randstat => "randstat",
            Prog::Rngd | Prog::RngdFake => "rngd",
        }
    }

    pub fn path(self, imp: Impl) -> PathBuf {
        match (imp, self) {
            (Impl::C, Prog::Randstat) => reference_dir().join("contrib/randstat"),
            (Impl::C, Prog::RngdFake) => c_fake_rngd(),
            (Impl::C, p) => reference_dir().join(p.name()),
            (Impl::Rust, Prog::RngdFake) => rust_fake_rngd(),
            (Impl::Rust, p) => rust_bin(p.name()),
        }
    }
}

/// The port's binary, built once per test process (`cargo test` builds the test
/// profile, so the release binaries are built here).
fn rust_bin(name: &str) -> PathBuf {
    static BUILT: OnceLock<()> = OnceLock::new();
    BUILT.get_or_init(|| {
        let st = Command::new(env!("CARGO"))
            .args(["build", "--release", "--bins", "--quiet"])
            .current_dir(workspace_dir())
            .status()
            .expect("cargo build");
        assert!(st.success(), "cargo build --release failed");
    });
    workspace_dir().join("target/release").join(name)
}

/// The port's `rngd` built with the `fake-rdrand` feature, in its own target
/// directory.
fn rust_fake_rngd() -> PathBuf {
    static BUILT: OnceLock<()> = OnceLock::new();
    let target = workspace_dir().join("target/fake-rdrand");
    BUILT.get_or_init(|| {
        let st = Command::new(env!("CARGO"))
            .args(["build", "--release", "--quiet", "--features", "fake-rdrand", "--bin", "rngd", "--target-dir"])
            .arg(&target)
            .current_dir(workspace_dir())
            .status()
            .expect("cargo build");
        assert!(st.success(), "cargo build --features fake-rdrand failed");
    });
    target.join("release/rngd")
}

/// The C reference's `rngd` with the instructions replaced (see the module doc):
/// linked from the reference build's objects, as its Makefile links `rngd`, with
/// `rngd_rdrand.c` and `rdrand_asm.S` patched copies.
fn c_fake_rngd() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let r = reference_dir();
            let dir = workspace_dir().join("target/difftest/.tools/c-fake-rngd");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let tools = manifest_dir().join("tests/tools");
            let mut c = std::fs::read_to_string(r.join("rngd_rdrand.c")).unwrap();
            let head = "static void cpuid(unsigned int leaf, unsigned int subleaf, struct cpuid *out)\n{\n";
            assert_eq!(c.matches(head).count(), 1);
            c = c.replace(
                head,
                &format!("{head}\textern void fake_cpuid(unsigned, unsigned, struct cpuid *);\n\tfake_cpuid(leaf, subleaf, out);\n\treturn;\n"),
            );
            std::fs::write(dir.join("rngd_rdrand.c"), c).unwrap();
            let mut a = std::fs::read_to_string(r.join("rdrand_asm.S")).unwrap();
            for (insn, stub) in
                [("rdrand\t%rdx", "fake_rdrand_rdx"), ("rdseed\t%rax", "fake_rdseed_rax"), ("rdrand\t%rax", "fake_rdrand_rax")]
            {
                assert_eq!(a.matches(insn).count(), 1, "{insn}");
                a = a.replace(insn, &format!("call\t{stub}"));
            }
            std::fs::write(dir.join("rdrand_asm.S"), a).unwrap();
            use std::ffi::OsString;
            let cc = |args: Vec<OsString>| {
                let st = Command::new("cc").args(&args).current_dir(&dir).status().expect("cc");
                assert!(st.success(), "cc {args:?}");
            };
            let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
            let inc = format!("-I{}", r.display());
            let mut v = os(&["-DHAVE_CONFIG_H", &inc, "-pthread", "-O3", "-pipe", "-march=native", "-c", "rngd_rdrand.c"]);
            cc(std::mem::take(&mut v));
            cc(os(&["-O3", "-pipe", "-march=native", "-c", "rdrand_asm.S"]));
            let mut v = os(&["-c"]);
            v.push(tools.join("fakerdrand_stub.S").into());
            cc(v);
            let mut v = os(&["-O2", "-c"]);
            v.push(tools.join("fakerdrand.c").into());
            cc(v);
            let objs = [
                "rngd-rngd.o",
                "rngd-rngd_entsource.o",
                "rngd-rngd_linux.o",
                "rngd-util.o",
                "rngd-ossl_helpers.o",
                "rngd-rngd_namedpipe.o",
            ];
            let mut link: Vec<std::ffi::OsString> = ["-pthread", "-O3", "-o", "rngd"].iter().map(Into::into).collect();
            link.extend(objs.iter().map(|o| r.join(o).into_os_string()));
            link.extend(["rngd_rdrand.o", "rdrand_asm.o", "fakerdrand_stub.o", "fakerdrand.o"].iter().map(Into::into));
            link.push(r.join("librngd.a").into_os_string());
            link.extend(["-lssl", "-lcrypto", "-lcap"].iter().map(Into::into));
            let st = Command::new("cc").args(&link).current_dir(&dir).status().expect("cc");
            assert!(st.success(), "linking the C fake rngd");
            dir.join("rngd")
        })
        .clone()
}

/// A shared object built from `tests/tools/<name>.c`, once, into
/// `target/difftest/.tools` (atomically, as several test binaries may race).
pub fn tool_so(name: &str) -> PathBuf {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = workspace_dir().join("target/difftest/.tools");
    std::fs::create_dir_all(&dir).unwrap();
    let src = manifest_dir().join("tests/tools").join(format!("{name}.c"));
    let out = dir.join(format!("{name}.so"));
    let fresh = out.metadata().and_then(|m| m.modified()).ok() >= src.metadata().and_then(|m| m.modified()).ok();
    if !(out.exists() && fresh) {
        let tmp = dir.join(format!("{name}.so.{}", std::process::id()));
        let st = Command::new("cc")
            .args(["-O2", "-shared", "-fPIC", "-Wall", "-o"])
            .arg(&tmp)
            .arg(&src)
            .arg("-ldl")
            .arg("-Wno-unused-result")
            .status()
            .expect("cc");
        assert!(st.success(), "building {}", src.display());
        std::fs::rename(&tmp, &out).unwrap();
    }
    out
}

/// Where stdin comes from.
#[derive(Debug, Clone)]
pub enum Stdin {
    /// These bytes, through a pipe closed after them.
    Bytes(Vec<u8>),
    /// These bytes through a pipe; then, after a pause for the program to read them
    /// and block, this signal; then the pipe is closed.
    BytesThenSignal(Vec<u8>, i32),
    /// A file of these bytes.
    File(Vec<u8>),
    /// A directory (reads fail with `EISDIR`).
    Directory,
    /// Closed (reads fail with `EBADF`).
    Closed,
}

/// Where stdout goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stdout {
    /// Captured.
    Capture,
    /// `/dev/full` (writes fail with `ENOSPC`).
    Full,
    /// Closed (writes fail with `EBADF`).
    Closed,
    /// A pipe whose reader is gone (writes raise `SIGPIPE`).
    BrokenPipe,
}

/// One test case.
#[derive(Debug, Clone)]
pub struct Case {
    pub name: String,
    pub prog: Prog,
    pub args: Vec<Vec<u8>>,
    pub stdin: Stdin,
    pub stdout: Stdout,
    pub env: Vec<(String, String)>,
    /// Run with address space randomization off.
    pub no_aslr: bool,
    /// Run in a private user (mapped to root) and mount namespace, after this shell
    /// script sets it up (`$CASE` is the case's directory).
    pub namespace: Option<String>,
    /// In the namespace, map the user's subordinate ids too (as uids and gids 1 and
    /// up), so `setgroups()` and other ids work.
    pub map_auto: bool,
    /// Files put in the case's directory first.
    pub files: Vec<(String, Vec<u8>)>,
    /// Files of the case's directory compared afterwards (missing: compared as such).
    pub compare: Vec<String>,
    /// Capture syslog (needs the namespace).
    pub syslog: bool,
    /// A private pid namespace: the run lasts until every process in it is gone.
    /// (`unshare` ignores `SIGTERM` and `SIGINT` then: [`Case::kill_when`] doesn't
    /// reach the program.)
    pub pid_ns: bool,
    /// Send a signal when a condition holds.
    pub kill_when: Option<(When, i32)>,
    /// Remove a file of the case's directory when a condition holds.
    pub remove_when: Option<(When, String)>,
    /// The run is cut short at a time that isn't the same on both sides (a signal
    /// while it's busy): stderr, syslog and the files are compared up to where the
    /// shorter ends.
    pub cut: bool,
}

/// When to send [`Case::kill_when`]'s signal.
#[derive(Debug, Clone)]
pub enum When {
    /// This long after the start.
    After(Duration),
    /// Once the case's file has at least this many bytes (then after a pause).
    FileAtLeast(String, u64),
}

impl Case {
    pub fn new(name: &str, prog: Prog) -> Case {
        Case {
            name: name.into(),
            prog,
            args: Vec::new(),
            stdin: Stdin::Bytes(Vec::new()),
            stdout: Stdout::Capture,
            env: Vec::new(),
            no_aslr: false,
            namespace: None,
            map_auto: false,
            files: Vec::new(),
            compare: Vec::new(),
            syslog: false,
            pid_ns: false,
            kill_when: None,
            remove_when: None,
            cut: false,
        }
    }

    pub fn args(mut self, args: &[&str]) -> Case {
        self.args = args.iter().map(|a| a.as_bytes().to_vec()).collect();
        self
    }

    pub fn stdin(mut self, s: Stdin) -> Case {
        self.stdin = s;
        self
    }

    pub fn input(self, b: Vec<u8>) -> Case {
        self.stdin(Stdin::Bytes(b))
    }

    pub fn stdout(mut self, s: Stdout) -> Case {
        self.stdout = s;
        self
    }

    pub fn env(mut self, k: &str, v: &str) -> Case {
        self.env.push((k.into(), v.into()));
        self
    }

    pub fn no_aslr(mut self) -> Case {
        self.no_aslr = true;
        self
    }

    pub fn namespace(mut self, setup: &str) -> Case {
        self.namespace = Some(setup.into());
        self
    }

    /// A file put in the case's directory before the run.
    pub fn file(mut self, name: &str, data: &[u8]) -> Case {
        self.files.push((name.into(), data.to_vec()));
        self
    }

    pub fn compare(mut self, names: &[&str]) -> Case {
        self.compare.extend(names.iter().map(|n| n.to_string()));
        self
    }

    pub fn map_auto(mut self) -> Case {
        self.map_auto = true;
        self
    }

    /// Capture syslog; runs in the namespace.
    pub fn syslog(mut self) -> Case {
        self.syslog = true;
        if self.namespace.is_none() {
            self.namespace = Some(String::new());
        }
        self
    }

    /// A private pid namespace (and the mount and user namespaces).
    pub fn pid_ns(mut self) -> Case {
        self.pid_ns = true;
        if self.namespace.is_none() {
            self.namespace = Some(String::new());
        }
        self
    }

    pub fn kill_when(mut self, w: When, sig: i32) -> Case {
        self.kill_when = Some((w, sig));
        self
    }

    pub fn remove_when(mut self, w: When, file: &str) -> Case {
        self.remove_when = Some((w, file.into()));
        self
    }

    /// See [`Case::cut`].
    pub fn cut(mut self) -> Case {
        self.cut = true;
        self
    }

    pub fn prog(mut self, p: Prog) -> Case {
        self.prog = p;
        self
    }
}

/// What a run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// `exit N` or `signal N`.
    pub status: String,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// The syslog messages, one per line, timestamps replaced by `TIMESTAMP`.
    pub syslog: Vec<u8>,
    /// The compared files' contents (`None`: missing).
    pub files: Vec<(String, Option<Vec<u8>>)>,
}

impl Outcome {
    pub fn stderr_str(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }

    pub fn syslog_str(&self) -> String {
        String::from_utf8_lossy(&self.syslog).into_owned()
    }

    /// A compared file's contents.
    pub fn file(&self, name: &str) -> Option<&[u8]> {
        self.files.iter().find(|(n, _)| n == name).and_then(|(_, d)| d.as_deref())
    }
}

fn case_dir(name: &str) -> PathBuf {
    workspace_dir().join("target/difftest").join(name)
}

/// Run `case` with one implementation.
pub fn run(case: &Case, imp: Impl) -> Outcome {
    let dir = case_dir(&format!("{}.{}", case.name, imp.tag()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let prog = case.prog.path(imp);
    assert!(prog.exists(), "{} missing (run tools/build-reference.sh?)", prog.display());

    // The program runs as ./<name>, a link in the case's directory, so argv[0] (which
    // argp prints in some messages) is the same for both implementations.
    let link = dir.join(case.prog.name());
    std::os::unix::fs::symlink(&prog, &link).unwrap();
    for (name, data) in &case.files {
        std::fs::write(dir.join(name), data).unwrap();
    }
    // Every rngd run is in the namespace with its syslog captured, so nothing it
    // does (daemonizing in a case that didn't expect it) reaches the host's syslog.
    let is_rngd = matches!(case.prog, Prog::Rngd | Prog::RngdFake);
    let ns_setup = case.namespace.clone().or_else(|| is_rngd.then(String::new));
    let capture_log = case.syslog || is_rngd;
    let syslog_sock = capture_log.then(|| {
        let s = std::os::unix::net::UnixDatagram::bind(dir.join("log")).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        s
    });
    let run_as = format!("./{}", case.prog.name());
    let mut cmd;
    if let Some(setup) = &ns_setup {
        cmd = Command::new("unshare");
        cmd.args(["--user", "--map-root-user", "--mount"]);
        if case.map_auto {
            cmd.arg("--map-auto");
        }
        if case.pid_ns {
            // --kill-child: if unshare is killed (a timeout), its pid namespace
            // goes with it.
            cmd.args(["--pid", "--fork", "--kill-child", "--mount-proc"]);
        }
        cmd.args(["--", "/bin/sh", "-c"]);
        // The case's directory is also /tmp, a path both implementations share.
        let mut script = String::from("mount --bind \"$CASE\" /tmp\n");
        if capture_log {
            script.push_str("mount --bind \"$CASE/log\" /dev/log\n");
        }
        script.push_str(setup);
        if case.pid_ns {
            // Run it (unless the setup does), then wait for the daemon: until sh
            // (pid 1) is alone (the glob is the shell's own, so nothing else runs
            // while it's taken).
            if !setup.contains("\"$@\"") {
                script.push_str("\n\"$@\"");
            }
            script.push_str(
                "\nst=$?\nwhile :; do set -- /proc/[0-9]*; [ $# -le 1 ] && break; sleep 0.02; done\nexit $st",
            );
        } else {
            script.push_str("\nexec \"$@\"");
        }
        cmd.arg(script);
        cmd.arg("sh");
        if case.no_aslr {
            cmd.args(["setarch", "-R"]);
        }
        cmd.arg(&run_as);
    } else if case.no_aslr {
        cmd = Command::new("setarch");
        cmd.arg("-R").arg(&run_as);
    } else {
        cmd = Command::new(&link);
        cmd.arg0(&run_as);
    }
    for a in &case.args {
        use std::os::unix::ffi::OsStrExt;
        cmd.arg(std::ffi::OsStr::from_bytes(a));
    }
    cmd.current_dir(&dir).env_clear().env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin").env("LC_ALL", "C");
    cmd.env("CASE", &dir);
    // Marks every process of this run, for `sweep()`.
    cmd.env(RUN_MARK, &dir);
    let mut preload = vec![tool_so("fakeclock")];
    if matches!(case.prog, Prog::Rngd | Prog::RngdFake) {
        preload.push(tool_so("fakerandom"));
    }
    if case.prog == Prog::RngdFake {
        preload.push(tool_so("fakerdrand"));
    }
    cmd.env("LD_PRELOAD", preload.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" "));
    for (k, v) in &case.env {
        cmd.env(k, v);
    }

    match &case.stdin {
        Stdin::Bytes(_) | Stdin::BytesThenSignal(..) => {
            cmd.stdin(Stdio::piped());
        }
        Stdin::File(b) => {
            let f = dir.join("stdin.bin");
            std::fs::write(&f, b).unwrap();
            cmd.stdin(std::fs::File::open(&f).unwrap());
        }
        Stdin::Directory => {
            cmd.stdin(std::fs::File::open(&dir).unwrap());
        }
        Stdin::Closed => {
            cmd.stdin(Stdio::null());
        }
    }
    match case.stdout {
        Stdout::Capture | Stdout::BrokenPipe => {
            cmd.stdout(Stdio::piped());
        }
        Stdout::Full => {
            cmd.stdout(std::fs::OpenOptions::new().write(true).open("/dev/full").unwrap());
        }
        Stdout::Closed => {
            cmd.stdout(Stdio::null());
        }
    }
    cmd.stderr(Stdio::piped());
    // Closing a standard descriptor must happen in the child.
    let close_in = matches!(case.stdin, Stdin::Closed);
    let close_out = case.stdout == Stdout::Closed;
    // SAFETY: close() is async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            if close_in {
                libc::close(0);
            }
            if close_out {
                libc::close(1);
            }
            // The default SIGPIPE disposition, whatever cargo's test runner set.
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            Ok(())
        });
    }

    let mut child = cmd.spawn().expect("spawn");
    let mut stdout_pipe = child.stdout.take();
    if case.stdout == Stdout::BrokenPipe {
        drop(stdout_pipe.take());
    }
    let stdin_pipe = child.stdin.take();
    let pid = child.id() as i32;
    let feeder = {
        let stdin = case.stdin.clone();
        std::thread::spawn(move || {
            let Some(mut p) = stdin_pipe else { return };
            match stdin {
                Stdin::Bytes(b) => {
                    let _ = p.write_all(&b);
                }
                Stdin::BytesThenSignal(b, sig) => {
                    let _ = p.write_all(&b);
                    std::thread::sleep(Duration::from_millis(500));
                    // SAFETY: signaling our own child.
                    unsafe { libc::kill(pid, sig) };
                    std::thread::sleep(Duration::from_millis(500));
                }
                _ => {}
            }
        })
    };
    let out_reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(mut p) = stdout_pipe {
            use std::io::Read;
            let _ = p.read_to_end(&mut v);
        }
        v
    });
    let mut err_pipe = child.stderr.take().unwrap();
    let err_reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut v = Vec::new();
        let _ = err_pipe.read_to_end(&mut v);
        v
    });
    let start = Instant::now();
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let syslog_reader = syslog_sock.map(|s| {
        let done = done.clone();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut buf = vec![0u8; 65536];
            let mut quiet_since_done = 0;
            loop {
                match s.recv(&mut buf) {
                    Ok(n) => {
                        let mut m = buf[..n].to_vec();
                        // "<pri>Mmm dd hh:mm:ss ident: msg": blank the timestamp.
                        if let Some(gt) = m.iter().position(|&c| c == b'>')
                            && m.len() >= gt + 16
                        {
                            m.splice(gt + 1..gt + 16, b"TIMESTAMP".iter().copied());
                        }
                        out.extend_from_slice(&m);
                        if !m.ends_with(b"\n") {
                            out.push(b'\n');
                        }
                    }
                    Err(_) => {
                        if done.load(std::sync::atomic::Ordering::SeqCst) {
                            quiet_since_done += 1;
                            if quiet_since_done > 2 {
                                break;
                            }
                        }
                    }
                }
            }
            out
        })
    });
    let mut killed = false;
    let mut removed = false;
    let holds = |w: &When| match w {
        When::After(d) => start.elapsed() >= *d,
        When::FileAtLeast(f, n) => {
            std::fs::metadata(dir.join(f)).map(|m| m.len() >= *n).unwrap_or(false) && {
                std::thread::sleep(Duration::from_millis(100));
                true
            }
        }
    };
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if let (Some((w, f)), false) = (&case.remove_when, removed)
            && holds(w)
        {
            let _ = std::fs::remove_file(dir.join(f));
            removed = true;
        }
        if let (Some((w, sig)), false) = (&case.kill_when, killed)
            && holds(w)
        {
            // SAFETY: signaling our own child.
            unsafe { libc::kill(pid, *sig) };
            killed = true;
        }
        if start.elapsed() > RUN_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            sweep(&dir);
            panic!("{}: {} timed out", case.name, imp.tag());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    // A process the run left behind (a daemon outside a pid namespace) would hold
    // stdout or stderr open and get away: kill it, and fail the case.
    let left = sweep(&dir);
    assert!(left == 0, "{}: {}: left {left} process(es) running", case.name, imp.tag());
    feeder.join().unwrap();
    let outcome = Outcome {
        status: match (status.code(), status.signal()) {
            (Some(c), _) => format!("exit {c}"),
            (_, Some(s)) => format!("signal {s}"),
            _ => "unknown".into(),
        },
        stdout: out_reader.join().unwrap(),
        stderr: err_reader.join().unwrap(),
        syslog: {
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            syslog_reader.map(|t| t.join().unwrap()).unwrap_or_default()
        },
        files: case.compare.iter().map(|f| (f.clone(), std::fs::read(dir.join(f)).ok())).collect(),
    };
    if std::env::var_os("DIFFTEST_KEEP").is_some() {
        let base = case_dir(&case.name);
        std::fs::write(base.with_extension(format!("{}.out", imp.tag())), &outcome.stdout).unwrap();
        std::fs::write(base.with_extension(format!("{}.err", imp.tag())), &outcome.stderr).unwrap();
    }
    outcome
}

/// Where two outputs part, with some context.
/// The environment variable that marks a run's processes, set to its directory.
const RUN_MARK: &str = "RNG_TOOLS_DIFFTEST_RUN";

/// Kills every process of ours marked with this run's directory; returns how many.
fn sweep(dir: &Path) -> usize {
    let mut mark = format!("{RUN_MARK}=").into_bytes();
    mark.extend_from_slice(dir.as_os_str().as_encoded_bytes());
    mark.push(0);
    let mut n = 0;
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|p| p.parse::<i32>().ok()) else { continue };
        let Ok(env) = std::fs::read(e.path().join("environ")) else { continue };
        if env.windows(mark.len()).any(|w| w == mark) {
            // SAFETY: a process of ours that this run started.
            unsafe { libc::kill(pid, libc::SIGKILL) };
            n += 1;
        }
    }
    n
}

fn first_diff(a: &[u8], b: &[u8]) -> String {
    let at = a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
    let line_start = |v: &[u8]| v[..at.min(v.len())].iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
    let ctx = |v: &[u8]| {
        let s = line_start(v).saturating_sub(300);
        String::from_utf8_lossy(&v[s..(at + 300).min(v.len())]).into_owned()
    };
    format!(
        "first difference at byte {at} (lengths {} and {})\n--- C\n{}\n--- Rust\n{}",
        a.len(),
        b.len(),
        ctx(a),
        ctx(b)
    )
}

fn show(b: &[u8]) -> String {
    if b.len() > 4000 { format!("{} bytes", b.len()) } else { String::from_utf8_lossy(b).into_owned() }
}

/// Run `case` with both implementations and require the same outcome; returns it.
pub fn check(case: Case) -> Outcome {
    let c = run(&case, Impl::C);
    let r = run(&case, Impl::Rust);
    assert_eq!(
        c.status,
        r.status,
        "{}: exit status\nC stderr:\n{}\nRust stderr:\n{}",
        case.name,
        show(&c.stderr),
        show(&r.stderr)
    );
    // A cut run's messages: the lines after the work (from the first "Shutting
    // down") must match exactly; before them, up to where the shorter ends.
    if case.cut {
        let split = |v: &[u8]| -> (Vec<u8>, Vec<u8>) {
            let text = String::from_utf8_lossy(v);
            match text.find("Shutting down") {
                Some(i) => {
                    let start = text[..i].rfind('\n').map_or(0, |j| j + 1);
                    (v[..start].to_vec(), v[start..].to_vec())
                }
                None => (v.to_vec(), Vec::new()),
            }
        };
        for (what, cv, rv) in [("stderr", &c.stderr, &r.stderr), ("syslog", &c.syslog, &r.syslog)] {
            let ((ch, ct), (rh, rt)) = (split(cv), split(rv));
            assert!(ct == rt, "{}: {what} at the end: {}", case.name, first_diff(&ct, &rt));
            let n = ch.len().min(rh.len());
            assert!(ch[..n] == rh[..n], "{}: {what}: {}", case.name, first_diff(&ch, &rh));
        }
    }
    // Up to where the shorter ends, for a cut run.
    let cut = |a: &[u8], b: &[u8]| -> (Vec<u8>, Vec<u8>) {
        if case.cut {
            let n = a.len().min(b.len());
            (a[..n].to_vec(), b[..n].to_vec())
        } else {
            (a.to_vec(), b.to_vec())
        }
    };
    if !case.cut {
        assert!(c.stderr == r.stderr, "{}: stderr: {}", case.name, first_diff(&c.stderr, &r.stderr));
        assert!(c.syslog == r.syslog, "{}: syslog: {}", case.name, first_diff(&c.syslog, &r.syslog));
    }
    assert!(c.stdout == r.stdout, "{}: stdout\n--- C\n{}\n--- Rust\n{}", case.name, show(&c.stdout), show(&r.stdout));
    for ((name, cf), (_, rf)) in c.files.iter().zip(&r.files) {
        let (cf, rf) = match (cf, rf) {
            (Some(a), Some(b)) => {
                let (a, b) = cut(a, b);
                (Some(a), Some(b))
            }
            _ => (cf.clone(), rf.clone()),
        };
        assert!(
            cf == rf,
            "{}: file {name}\n--- C\n{}\n--- Rust\n{}",
            case.name,
            cf.as_deref().map_or("(missing)".into(), show),
            rf.as_deref().map_or("(missing)".into(), show)
        );
    }
    c
}

/// Deterministic pseudo-random bytes (xorshift64*), different for each seed.
pub fn random_bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        out.extend_from_slice(&x.wrapping_mul(0x2545_F491_4F6C_DD1D).to_le_bytes());
    }
    out.truncate(len);
    out
}

/// Does `path` exist (for skipping what the host can't do)?
pub fn exists(path: &str) -> bool {
    Path::new(path).exists()
}
