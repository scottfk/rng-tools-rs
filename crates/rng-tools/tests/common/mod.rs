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
//! What's compared: the exit status (or the signal that ended the process), stdout
//! and stderr. With `DIFFTEST_KEEP=1`, each run's output is kept beside the case's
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
}

impl Prog {
    fn name(self) -> &'static str {
        match self {
            Prog::Rngtest => "rngtest",
            Prog::Randstat => "randstat",
        }
    }

    pub fn path(self, imp: Impl) -> PathBuf {
        match (imp, self) {
            (Impl::C, Prog::Randstat) => reference_dir().join("contrib/randstat"),
            (Impl::C, p) => reference_dir().join(p.name()),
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
}

/// What a run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// `exit N` or `signal N`.
    pub status: String,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Outcome {
    pub fn stderr_str(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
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
    let run_as = format!("./{}", case.prog.name());
    let mut cmd;
    if let Some(setup) = &case.namespace {
        cmd = Command::new("unshare");
        cmd.args(["--user", "--map-root-user", "--mount", "--", "/bin/sh", "-c"]);
        cmd.arg(format!("{setup}\nexec \"$@\""));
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
    cmd.env("LD_PRELOAD", tool_so("fakeclock"));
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
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if start.elapsed() > RUN_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{}: {} timed out", case.name, imp.tag());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    feeder.join().unwrap();
    let outcome = Outcome {
        status: match (status.code(), status.signal()) {
            (Some(c), _) => format!("exit {c}"),
            (_, Some(s)) => format!("signal {s}"),
            _ => "unknown".into(),
        },
        stdout: out_reader.join().unwrap(),
        stderr: err_reader.join().unwrap(),
    };
    if std::env::var_os("DIFFTEST_KEEP").is_some() {
        let base = case_dir(&case.name);
        std::fs::write(base.with_extension(format!("{}.out", imp.tag())), &outcome.stdout).unwrap();
        std::fs::write(base.with_extension(format!("{}.err", imp.tag())), &outcome.stderr).unwrap();
    }
    outcome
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
    assert!(c.stderr == r.stderr, "{}: stderr\n--- C\n{}\n--- Rust\n{}", case.name, show(&c.stderr), show(&r.stderr));
    assert!(c.stdout == r.stdout, "{}: stdout\n--- C\n{}\n--- Rust\n{}", case.name, show(&c.stdout), show(&r.stdout));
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
