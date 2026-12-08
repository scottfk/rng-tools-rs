# Contributing

Thanks for stopping by. This is a personal project, a Rust port of
[rng-tools](https://github.com/nhorman/rng-tools)' `rngd`, `rngtest` and `randstat`, that
I tinker with in my spare time, but contributions are welcome. Here's how things work.

## What this project is

rng-tools-rs aims to be a **drop-in replacement** for those programs. Given the same
command line, the same bytes from its entropy sources and the same answers from the
kernel, it should pass the same bytes and entropy credits to the kernel, print and log
the same messages, write the same files and exit the same way. It is not a redesign: if
upstream has an odd edge case, we copy the odd edge case and list it in QUIRKS.md.

The upstream release we track is pinned in `tools/REFERENCE_TAG`, built the way Gentoo
builds it (see the README). Behavior is checked against a build of that release, not
against the documentation or what seems sensible.

## What's useful to contribute

- **Behavior differences.** If rng-tools-rs does something different from C at the
  pinned release, that's a bug. Please send the command line, what the sources gave
  (a few kilobytes of the input is ideal) and both results. A new differential test case
  is even better.
- **Quirk fixes, as separate changes.** Fixing something listed in QUIRKS.md is welcome,
  but as its own PR that says which quirk it fixes. Ideally it gets fixed upstream too.
- **Reference bumps.** Moving `tools/REFERENCE_TAG` to a newer upstream release, plus the
  fixes needed so the tests pass again.
- **Documentation.** Corrections or additions, especially install notes for other distros.

## What doesn't fit

- **"Improvements" that change behavior quietly.** New options, changed defaults and
  nicer messages belong upstream in rng-tools first. Once they ship in a release, we'll
  match them.
- **Changes to the randomness checks** (the FIPS tests, the entropy accounting, the AES
  whitening) that aren't upstream's: they're compared bit for bit.
- **New dependencies** without a strong reason. The only outside crate is `libc`; the C
  libraries rng-tools already uses (glibc's `argp`, OpenSSL's libcrypto, libcap) are
  reached through FFI.
- **`unsafe` outside the `sys` modules.** If you need a new system call, C function or
  CPU instruction, add a safe wrapper there.
- **Sources hydra's build leaves out** (jitterentropy, the NIST and Qrypt beacons,
  PKCS#11, RTL-SDR) and other architectures.

## Building and testing

You need Rust 1.88 or newer (edition 2024). For the tests you also need a C compiler,
autoconf and automake, and the development files of OpenSSL and libcap to build the
upstream reference, plus git and unprivileged user namespaces.

```sh
make                # release build
make reference      # build the C reference into ../rng-tools
make check          # build it if needed and run the tests
make clippy         # cargo clippy --all-targets -D warnings
make fmt            # cargo fmt
```

**Before sending a PR, please make sure `make check`, `make clippy` and `make fmt` are
clean.** `make vmcheck` runs the root tier and needs the test VM.

### Differential tests

Each case runs the C reference and rng-tools-rs side by side in private namespaces, with
the same entropy sources (files, FIFOs, named pipes and a deterministic RDRAND stand-in)
and the same fake kernel interface. The comparison covers everything they do: what's
fed to the kernel, messages, statistics, files written and exit status.

When you fix a difference or change behavior, add cases that cover it, including error
paths and malformed input.

## Code conventions

- **Port, don't paraphrase.** Each function's doc comment names the upstream function it
  ports. Keep the structure close enough to the C that someone can read the two side by
  side.
- **Bytes, not strings.** Paths, options and source data are `Vec<u8>`/`&[u8]`, as they
  are in C.
- **Bounds before trust.** Every length from a source, a file or the command line is
  checked against upstream's limits before it's used.
- **Mark quirks.** Reproduced upstream bugs get a `QUIRK:` comment in the code and an
  entry in QUIRKS.md.
- **Every `unsafe` block gets a `// SAFETY:` comment.** The lints enforce this.
- **US-English spelling** in comments, docs and identifiers, except where a name or string
  must match upstream.
- **Script headers.** Shell scripts, C helpers and the Makefile have a changelog comment
  at the top, one line per change: `YYYYMMDD - <description> - <author>`.

## How to submit changes

The repo lives at <https://github.com/scottfk/rng-tools-rs>.

1. Fork the repo and create a branch.
2. Make your change, with tests.
3. In the PR description, explain **what** changed and **why**.
4. If you bumped or tested against a different upstream release or kernel, say which.

There's no CLA. Contributions are accepted under the project's license (see
[LICENSE](LICENSE)), the same as upstream's.

## Issues

You can open issues for questions, not just bugs. I can't promise a fast response, but I
do read them.

## Code of conduct

Be straightforward and respectful. That's the whole policy. See
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
