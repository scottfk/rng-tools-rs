# Upstream quirks, kept on purpose

rng-tools-rs reproduces `rngd`, `rngtest` and `randstat` from rng-tools **6.17** (with
glibc), as Gentoo builds them, exactly, including behavior that looks like a bug. Each
item here is marked `QUIRK` in the source. Fixing one is a deliberate, separate change
(ideally upstream as well), not something to slip into the port.

Severity: **high** means a local user or a misbehaving entropy source can make rngd do
something it shouldn't (crash it, credit the kernel with entropy it didn't get, read or
change what they shouldn't); **medium** means it's surprising and user-visible; **low**
means it's cosmetic or hard to hit.

None yet: the port hasn't started. Quirks are added as each phase finds them.

## Where the port differs

Nothing yet.
