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

## Where the port differs

Nothing yet.
