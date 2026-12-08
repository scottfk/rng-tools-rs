# rng-tools-rs

A drop-in port/reimplementation, in Rust, of [rng-tools](https://github.com/nhorman/rng-tools)'
entropy daemon `rngd`, its FIPS 140-2 checker `rngtest`, and the small `randstat`
helper. Currently just something fun for me to tinker with in Claude, and the follow-on
to [chrony-rs](https://github.com/scottfk/chrony-rs),
[fuse-rs](https://github.com/scottfk/fuse-rs) and the ports before them.

`rngd` runs as root from boot. It reads random bytes from hardware sources (on hydra,
the TPM's `/dev/hwrng` and the CPU's RDRAND instruction), runs them through the FIPS
140-2 tests, and hands the bytes that pass to the kernel's random pool with
`RNDADDENTROPY`, crediting the kernel with entropy. It keeps `CAP_SYS_ADMIN` for that
ioctl. A source that misbehaves, or a bug in the checks, could feed the kernel's pool
predictable bytes and claim they're random. That trust, and the daemon running as root
for the machine's whole uptime, is the reason for this port.

## Goals

- **Drop-in compatible with rng-tools 6.17** (Gentoo's `sys-apps/rng-tools`), as built
  for hydra: the same command lines and `-O source:key:value` options, the same
  messages on stderr and syslog, exit statuses, pid file, the same bytes and entropy
  credits passed to the kernel, the same `rngtest` statistics and pipe output, and the
  same `randstat` output. Upstream quirks are reproduced on purpose and listed in
  QUIRKS.md. Improvements come later, as deliberate changes.
- **Linux on x86-64 only**, which is what hydra is.
- **Small and boring:** `libc` as the only outside crate dependency, one thread as in C
  (only the sources hydra's build leaves out start threads), and `unsafe` confined to
  `sys` modules. The C libraries rng-tools already links stay, through FFI:
  - glibc's `argp`, so `--help`, `--usage` and option errors come out byte for byte
  - OpenSSL's libcrypto, for the AES whitening of RDRAND output and the key it uses
  - libcap, for the capabilities kept when dropping privileges

## Status

All three phases are done (2026-12-08): `rngd`, `rngtest` and `randstat` are complete
and match C byte for byte, and the ebuild that installs them over Gentoo's has been
rehearsed on the test VM. On hydra since 2026-12-08: the Rust `rngd` runs from the
default runlevel, and its start-up log is C's, line for line.

- **`rngtest` and `randstat`:** 263 cases in 17 differential tests. They cover:
  - options and numbers
  - every FIPS test failing alone and with the others
  - blocks that sit exactly on each test's limits and one past them
  - statistics with steady, mixed and backwards clocks
  - pipe mode, signals, and input and output errors
  - `randstat` with `/dev/random` missing, replaced by a file, `/dev/null`, a directory
    or `/dev/urandom`

  Mutation check: 16 of 20 changes caught; the other four can't change behavior.
- **`rngd`:** 390 cases in 20 differential tests. They cover:
  - every option and its numbers, and `-O`, `-x`, `-n` and `-l` with each source
  - FIPS failures, retries and disabling, and the failure credit
  - the mixing into the kernel, with each kind of answer from the ioctls
  - the pool size and watermark files
  - test mode's statistics and forced reseeds
  - daemon mode, with syslog and the pid file
  - privilege dropping, signals
  - the `tpm`, `namedpipe` and `rdrand` sources, including RDSEED and the AES path

  Mutation check: 39 of 46 changes caught. Six of the rest can't change behavior,
  and one is a race no test can set up.
- **Quirks:** 29 upstream quirks are listed in QUIRKS.md. Among them:
  - an uninitialized `int` behind empty option numbers
  - long runs that escape the FIPS test by straddling two blocks
  - a crash when a source the build lacks is enabled
  - a `namedpipe` hang that only `SIGKILL` ends
  - an AES "whitening" that hands out plain RDRAND output

The reference is the `rng-tools-6.17` release tarball (GitHub's archive of tag `v6.17`),
with `sys-apps/rng-tools-6.17-r1`'s `src_prepare` (a sed on a test script; the ebuild
applies no patches), built as the ebuild builds it
([tools/build-reference.sh](tools/build-reference.sh)): `eautoreconf`, then `econf`
with hydra's USE flags, which are none of them:

- `--disable-jitterentropy --without-nistbeacon --without-pkcs11 --without-rtlsdr
  --without-qrypt`
- hydra's CFLAGS (`-O3 -pipe -march=native`) and LDFLAGS

On x86-64 that compiles in the `hwrng`, `tpm` (disabled by default), `rdrand` and
`namedpipe` sources; `darn` and `rndr` are other architectures'. The reference's
`rngd` and `rngtest` need the same libraries (`NEEDED`) and import the same symbols as
the installed ones.

### How hydra uses it

`rngd` is in the default runlevel, started by Gentoo's init script as `rngd --pid-file
/run/rngd.pid --background`. `/etc/conf.d/rngd` sets nothing, so every source is at its
default. At boot it logs:

    [hwrng ]: Initialized
    [rdrand]: Enabling RDRAND rng support
    [rdrand]: Initialized
    [namedpipe]: Initialization Failed

`/dev/hwrng` is the TPM (`tpm-rng-0`), and the CPU has RDRAND and AES-NI but not RDSEED.

### Installing

[contrib/gentoo](contrib/gentoo) has `sys-apps/rng-tools-6.17_p9999`, also in hydra's
localrepo. It builds Gentoo's `sys-apps/rng-tools-6.17-r1` as that ebuild does, with
hydra's USE flags (none), and installs the three Rust programs over C's; the init
script, `conf.d` file, systemd unit and man pages are Gentoo's. It's a live ebuild
(`main` of this repository), so it needs `**` keywords, and a mask keeps Gentoo's
builds from replacing it:

    echo '=sys-apps/rng-tools-6.17_p9999 **' > /etc/portage/package.accept_keywords/rng-tools-rs
    echo 'sys-apps/rng-tools::gentoo' > /etc/portage/package.mask/rng-tools-rs
    emerge -1 sys-apps/rng-tools
    rc-service rngd restart

To go back to C, remove the mask and `emerge -1 =sys-apps/rng-tools-6.17-r1`.

## Layout

Upstream's code in scope is about 4,400 lines: what the build above compiles into
`rngd`, `rngtest` and `randstat`. The plan is one workspace:

| Path | What |
|---|---|
| `crates/rng-tools/src/bin/rngd.rs` | `rngd.c` |
| `crates/rng-tools/src/bin/rngtest.rs` | `rngtest.c` |
| `crates/rng-tools/src/bin/randstat.rs` | `contrib/randstat.c` |
| `crates/rng-tools/src/` | one module per upstream file: `fips`, `stats`, `rngd` (`rngd.h`), `entsource`, `linux`, `namedpipe`, `rdrand` (with `ossl_helpers.c`), `util`, `exits` |
| `crates/rng-tools/src/sys/` | every call into C or the CPU: `argp`, libcrypto, libcap, the random-device ioctls, RDRAND and CPUID |
| `crates/rng-tools/tests/` | differential tests and the harness |
| `contrib/gentoo/` | the ebuild, `sys-apps/rng-tools-6.17_p9999` |
| `tools/` | the reference build and the VM rehearsal's check |

## Testing

Each test runs the C reference and the port side by side on the same input and compares
everything they do:

- **Unprivileged, on the host,** in a private user and mount namespace:
  - **`rngtest`** reads stdin and writes statistics and blocks, so it is compared
    directly: good, biased, stuck and short input, every FIPS test failing on its own,
    blocks exactly on each test's limits, pipe mode, and block and timed statistics.
    A preloaded fake `gettimeofday()` (`tests/tools/fakeclock.c`) makes the timings
    the same on both sides.
  - **`rngd`** runs with files, FIFOs and devices as its sources and a regular file as
    its output. Where `RNDADDENTROPY` fails with `ENOTTY`, `rngd` writes the mixed data
    plainly, and the file is compared.
    - **System files:** `/proc/sys/kernel/random/*`, `rng_available`, `/dev/tpm0`,
      `/etc/passwd` and `/etc/group` are files bound over the real ones.
    - **Syslog:** a daemon's syslog is captured through a socket bound over
      `/dev/log`, in a private pid namespace.
    - **Privileges:** `--drop-privileges` runs in a user namespace with the
      subordinate ids mapped (`unshare --map-auto`).
    - **The kernel interface** (`RNDADDENTROPY`, `RNDGETENTCNT` and `poll()`) goes
      through a preloaded shim (`tests/tools/fakerandom.c`) where a case needs the
      ioctls to work. It logs every call, with the bytes and entropy count, and answers
      as the case asks.
    - **Test mode and reseeds:** `alarm()` becomes a countdown in `read()` calls, and
      the monotonic clock a fixed step (`fakeclock.c`). So test mode's statistics and
      forced reseeds happen at the same point on both sides.
    - **RDRAND, RDSEED and CPUID** are instructions, so they can't be intercepted.
      Each side gets a test build where they're deterministic stand-ins
      (`fakerdrand.c`). For C, it's the reference's objects relinked with a copy of
      `rdrand_asm.S` that calls the stand-ins in place of the instructions. For the
      port, it's its `fake-rdrand` feature. The loops around the instructions and the
      AES path are each side's own, so they're compared too.

    The comparison covers exit status, stderr, syslog, what's fed to the kernel and
    the files left behind. A run stopped by a signal while it's busy is compared up to
    where the shorter one ends, plus its shutdown messages.
- **Hostile input:** sources that return short reads, errors, end-of-file or
  stuck bytes, a FIFO that closes, oversized and malformed options, and an unreadable or
  missing random device.
- **Root on a test VM:** the packaging rehearsal, with the real `/dev/random` and
  hydra's configuration. [tools/vm-rngcheck.sh](tools/vm-rngcheck.sh) records:
  - the installed files, their modes and the libraries they need
  - the service started at boot, restarted and stopped through OpenRC, with its
    process, capabilities, pid file, open files and log messages
  - `rngd` in the foreground feeding the real kernel: with each source alone, the AES
    path, a missing TPM, a bigger step and watermark, `/dev/urandom` and a missing
    device as output, test mode, an unbuilt source (the crash), and
    `--drop-privileges` to `nobody` (keeping only `CAP_SYS_ADMIN`)
  - `rngtest` on fixed input, good and all zeros, and in pipe mode
  - `randstat` as root and as `nobody`

  It ran on C (from Gentoo's binary host), on rng-tools-rs (twice, with a reboot
  between, after which the Rust `rngd` started from the default runlevel), and on C
  again after going back. The runs are identical apart from two lines: the Rust
  programs also need `libgcc_s` (Rust's unwinder), and the shell's report of the
  crash names a different pid.

## Roadmap

1. **Groundwork, `rngtest` and `randstat` (done, 2026-12-08):** the workspace, the reference harness, `argp`
   through FFI, `fips.c` and `stats.c`, then `rngtest` and `randstat` complete.
2. **`rngd` (done, 2026-12-08):**
   - the options and `-O` parsing, the source table and `-l`
   - the `hwrng`, `tpm`, `rdrand` (with the libcrypto AES whitening) and `namedpipe`
     sources
   - the feeding loop and the kernel interface, test mode (`-t`)
   - statistics and signals, daemonizing, the pid file, privilege dropping
   - hostile input
3. **Packaging (done, 2026-12-08):** a Gentoo ebuild, `sys-apps/rng-tools-6.17_p9999`
   (`contrib/gentoo`, also in localrepo), that builds Gentoo's package and installs the
   Rust programs over C's; a rehearsal on the test VM (above); and portwatch, which now
   follows `sys-apps/rng-tools` in Gentoo. On hydra since 2026-12-08.

Not planned: the sources hydra's build leaves out (`jitter`, `nist`, `pkcs11`, `rtlsdr`,
`qrypt`) and other architectures' (`darn`, `rndr`). As in C, they stay in the source table, so
`-l`, `-n` and `-x` know them, and whatever C does when one is asked for is reproduced.

## License

GPL-2.0-only, as rng-tools (see [LICENSE](LICENSE), upstream's `COPYING`): most of
upstream is GPL-2.0-or-later, but `rngd_rdrand.c` is version 2 only.
