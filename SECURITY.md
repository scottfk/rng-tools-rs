# Security

rng-tools-rs reimplements `rngd`, which runs as root for the machine's whole uptime,
keeps `CAP_SYS_ADMIN` after any privilege drop, and feeds the kernel's random pool,
crediting it with entropy. Keys, TLS sessions and everything else that asks the kernel
for random bytes trust that pool. Security bugs here matter, even though this is a
hobby project.

## Status and supported versions

rng-tools-rs is pre-release (0.x). There are no maintained release branches: only the
latest `main` gets fixes.

## What counts as a security issue

- **Entropy accounting.** Crediting the kernel with more entropy than C would, feeding
  it bytes that failed the FIPS tests, or feeding the same bytes twice.
- **The checks themselves.** A FIPS test, the continuous test or the AES whitening that
  passes or produces something different from C.
- **Source handling.** A crash, hang, memory growth or out-of-bounds access caused by a
  source (`/dev/hwrng`, the named pipe, the RDRAND path) or by the command line.
- **Privileges.** Keeping more than C does after `--drop-privileges`, or files (the pid
  file) written with different ownership or permissions.
- **Memory safety.** Unsoundness in the `unsafe` code, or anything reachable from safe
  code that causes undefined behavior.
- **Divergence from upstream that weakens security.** For example, a check C does and
  rng-tools-rs skips.

Upstream behavior reproduced on purpose is listed in QUIRKS.md. If the same bug is also
in **upstream rng-tools**, please report it to its maintainers as well (see
<https://github.com/nhorman/rng-tools>); upstream's fix is what rng-tools-rs will follow.

## How to report

For anything that could be exploited, **please don't put the details in a public issue.**
Email them to me instead:

    scone-void-baggage (at) duck (dot) com

(Replace `(at)` with `@` and `(dot)` with `.`, and remove the spaces.)

If you don't get a reply, open an issue on <https://github.com/scottfk/rng-tools-rs/issues>
that only says you've sent a security report, without any details.

Useful things to include: the commit you tested, the command line, what the sources
gave, what happened, and what C does at the pinned release.

## What to expect

This is a spare-time project, so I can't promise a response time, but I'll acknowledge
security reports as soon as I can, fix confirmed bugs on `main`, and credit you in the
commit unless you'd rather I didn't.
