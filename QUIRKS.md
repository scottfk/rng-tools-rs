# Upstream quirks, kept on purpose

rng-tools-rs reproduces `rngd`, `rngtest` and `randstat` from rng-tools **6.17** (with
glibc), as Gentoo builds them, exactly, including behavior that looks like a bug. Each
item here is marked `QUIRK` in the source. Fixing one is a deliberate, separate change
(ideally upstream as well), not something to slip into the port.

Severity: **high** means a local user or a misbehaving entropy source can make rngd do
something it shouldn't (crash it, credit the kernel with entropy it didn't get, read or
change what they shouldn't); **medium** means it's surprising and user-visible; **low**
means it's cosmetic or hard to hit.

## The FIPS tests (fips.c)

- **A run split across two blocks isn't seen whole** (low; `fips_run_rng_test()`).
  Each block's runs are counted on their own: the block's last run is counted where
  it ends, and the next block starts a new run, though it keeps the last bit. So up to
  50 equal bits in a row, 25 on each side of a block boundary, pass the long run test.
  Test: `bad_patterns` (`longrun_across_blocks`).

## Statistics (stats.c)

- **The clock going back within a second makes a time of nearly 2^64 microseconds**
  (low; `elapsed_time()`). Only a `stop` in an earlier second counts as 0; within the
  same second, the difference wraps around, and the speed computed from it comes out
  as 0.000. Test: `good_data_statistics` (`clock_back`).
- **A block that takes no time at all gives an average speed of `inf`** (low;
  `dump_stat_bw()`). The average divides by the sum of the times, which can be 0,
  while the minimum and maximum skip a zero time. Test: `good_data_statistics`
  (`speed_0us`).
- **The unit could come out empty** (low, not reachable; `scale_mult_unit()`). The
  scaling loop counts the multiplier string's NUL (`mult < sizeof(multchar)`), so a
  seventh step would print the NUL as the multiplier and end the unit there. It needs
  every speed at 2^70 bits/s or more.

## rngtest (rngtest.c)

- **An option number with nothing to convert uses an uninitialized `int`** (medium;
  `parse_opt()`). `-c ''`, `-b '  '`, `-t ''` and `--blockcount=` make `sscanf("%i")`
  return EOF rather than 0, so the check for a bad number passes and the never-set
  `n` is used. In Gentoo's build that's what glibc's `argp` left in the stack slot:
  the upper half of an address in the executable, 21845 (0x5555) with address space
  randomization off and 0x55xx to 0x56xx with it on. The port takes the upper half
  of one of its own addresses, which gives the same values. Test:
  `options_nothing_to_convert` (run with randomization off).
- **Numbers are C's `%i`** (low; `parse_opt()`): `010` is 8, `0x10` and `0b10` (C23
  `sscanf()`) are 16 and 2, trailing text is ignored (`2blocks` is 2), and values
  past `int`'s range wrap (`2147483648` is negative, so it's a usage error). Test:
  `options_numbers`.
- **Running out of input before the 4 (or, with `-p`, 8) bootstrap bytes exits 1,
  even after a read error** (low; `discard_initial_data()`). A read error sets exit
  status 11 and prints "error reading input", but the bootstrap then exits with 1.
  Test: `io_errors` (`stdin_directory`).
- **`--help` says "Dump statistics every n secods"** (low).
- **The signal handler messages have no newline** (low, not reachable; `init_sighandlers()`).
  "unable to install signal handler for SIGTERM: ..." is printed without one, but
  `sigaction()` doesn't fail for these signals.

## rngd: options (rngd.c)

- **An option number with nothing to convert uses an uninitialized `int`** (medium;
  `parse_opt()`). As in `rngtest`, `-W ''`, `-e ''` and `-R ''` make `sscanf("%i")`
  return EOF, and the never-set `n` is used. Here it's the lower half of a pointer
  glibc's `argp` left on the stack, to the first block `malloc()` handed out. That's
  0x5557a010 with address space randomization off: `-W ''` and `-e ''` are usage
  errors, and `-R ''` sets the reseed interval to 1431805968 seconds. With
  randomization on, its sign is random, so `-R ''` is accepted half the time. `-s ''`
  leaves the step at 64. Test: `options_numbers` (`num_empty_*`).
- **`-s` doesn't reject what it can't use** (low; `parse_opt()`): a step over 2500 or
  below 0 becomes 2500, and **`-s 0` makes rngd spin**, feeding nothing, until it's
  stopped. Test: `random_step_zero`.
- **An entropy source index is `strtoul()` cut to an `int`** (low;
  `find_ent_src_idx()`). `-x ''` is source 0 (`hwrng`), and so is `4294967296`; `-1`
  (and `2147483648`) are negative: after the deprecation note, the option fails with
  no message and rngd exits 1. Test: `source_selection`.
- **A source's short name matches any argument that starts with it** (low): `-x
  hwrngXYZ` disables `hwrng`, `-O rdrandfoo:use_aes:1` sets `rdrand`'s option.
  Test: `source_selection`.
- **Enabling a source this build doesn't have crashes rngd** (medium; `do_loop()`).
  `-n darn` (or `rndr`, `nist`, `jitter`, `pkcs11`, `rtlsdr`, `qrypt`: Gentoo's build
  leaves them out) clears `disabled` on a source with no `xread`, and the loop calls
  the NULL pointer: a segmentation fault at once for a fast source, and for a slow
  one as soon as the fast ones give nothing (or at once with `-u`). Test:
  `source_selection` (`src_unbuilt_*`).
- **`-O` values are `strtoul()` too** (low): `-1` sets -1, `4294967296` sets 0,
  trailing text is ignored, and only `9223372036854775807` (`LONG_MAX`) is "not
  parsable". `rdrand` and `rndr` share one option table. Test: `rng_options`.
- **`-l` always exits 1** (low; `main()`), and says "initalization" (low).
  Test: `list`.
- **`-v` and the option messages go through `message()`** (low): an earlier `-q`
  silences `-v` (it still exits 0), and `-D`'s "Trying to drop privileges" shows only
  after a `-d`. Test: `options_help_version`, `drop_privileges_parse`.

## rngd: feeding the kernel (rngd.c, rngd_linux.c)

- **The first step written to a device that isn't a random device is lost** (low;
  `random_add_entropy()`). In the foreground, `RNDADDENTROPY` failing with `ENOTTY`
  switches to plain writes, but the step that failed isn't written. Test: `smoke`.
- **Each block's last `2500 % step` bytes are dropped** (low, by design: the code
  says so). With the default step of 64, that's 4 bytes of every 2500. Test: `smoke`.
- **The pool size is read with `%u`** (low; `init_kernel_rng()`). `-5` becomes a pool
  of -5 bits and a watermark of 1073741820, written to `write_wakeup_threshold`. An
  empty file gives "can't read /proc/sys/kernel/random/poolsize: Success" (the
  `errno` of nothing). Test: `kernel_interface` (`kern_pool_*`).
- **"can't open *device*: *error*" has no newline** (low; `init_kernel_rng()`), nor
  do the pid file messages (which go to syslog, where it doesn't matter). Test:
  `random_device`.

## rngd: sources (rngd_entsource.c, rngd_namedpipe.c, rngd_rdrand.c)

- **`namedpipe` hangs for good on a path that's always at end of file** (medium;
  `xread_namedpipe()`). `/dev/null` or an empty file reads 0 bytes, is opened again,
  reads 0 again, and so on, inside one read, with no timeout. The first such read
  happens during initialization, before rngd handles signals, so only `SIGKILL`
  stops it. Test: `namedpipe` (`pipe_hang_*`).
- **The AES "whitening" of `rdrand` doesn't whiten** (medium;
  `xread_drng_with_aes()`). With `-O rdrand:use_aes:1`, rngd collects 8,192 bytes of
  `RDRAND` output, encrypts only the first 16 and hands out the last 16, untouched:
  plain `RDRAND` output, at 1/512 of the speed. (AES-NI, which would encrypt all of
  them, is switched off in the code: "BACK OUT NH".) Test: `rdrand` (`rdrand_aes`,
  with stand-in instructions).
- **The `tpm` source's error messages are debug messages** (low;
  `xread_tpm()`). They're logged at `LOG_ERR|LOG_INFO`, which is `LOG_DEBUG`, so
  they show only with `-d`. Test: `tpm`.
- **`hwrng` is taken when its first read fails, if `rng_available` lists anything**
  (low, by design: for RHEL 7). Test: `hwrng_available`.

## rngd: running as a daemon (rngd.c, util.c)

- **The pid file isn't truncated** (low; `write_pid_file()`): a shorter pid is
  written over the start of an old, longer file, and the rest stays. Test:
  `daemon_mode` (`daemon_no_sources_pid`).
- **The pid file stays when rngd stops early** (low; `main()`): after "Can't open any
  entropy source", or a failed privilege drop, rngd returns without removing it.
  Test: `daemon_mode`.
- **Paths are taken after `daemon()` moves to `/`** (low): a relative `-r`, `-o` or
  `-O namedpipe:path:` no longer opens. Test: `daemon_mode` (`daemon_relative`).
- **The privilege drop checks say "successfull"** (low; `drop_privileges()`).

## Where the port differs

Only where nothing can tell:

- **Uninitialized bytes.** `ossl_aes_random_key()` mixes 16 uninitialized stack bytes
  ("stack junk") into the AES key, which is random anyway; the port leaves them out.
  When reads fail during `discard_initial_data()`, C bootstraps the FIPS continuous
  test from uninitialized bytes, and the port from zeros.
- **The uninitialized `int` of `-W ''`, `-e ''` and `-R ''`** is the same expression
  (the lower half of the heap's first block), but on the port's own heap. So it's
  the same kind of value (positive with randomization off), not the same number.
- **`-O`'s argument** is left cut at its first `:` in C's `argv` when the source name
  is unknown; the port doesn't change `argv`. Only `/proc/<pid>/cmdline` could show
  it, and rngd exits then.
