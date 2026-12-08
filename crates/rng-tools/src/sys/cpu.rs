//! The x86 instructions `rngd`'s `rdrand` source uses: `CPUID`, `RDRAND` and
//! `RDSEED`, and `rdrand_asm.S`'s loops around them.
//!
//! With the `fake-rdrand` feature (for the differential tests only), the three
//! instructions are replaced by `fake_cpuid()`, `fake_rdrand64()` and
//! `fake_rdseed64()` from a preloaded `tests/tools/fakerdrand.c`, the same functions
//! the tests' build of the C reference calls in their place. Everything around them
//! is the same code either way.

/// `RDRAND_RETRY_LIMIT`: tries before the loops give up.
const RDRAND_RETRY_LIMIT: u32 = 10;

/// `struct cpuid`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Cpuid {
    pub eax: u32,
    pub ecx: u32,
    pub edx: u32,
    pub ebx: u32,
}

#[cfg(not(feature = "fake-rdrand"))]
mod insn {
    use super::Cpuid;
    use core::arch::x86_64 as arch;

    pub fn cpuid(leaf: u32, subleaf: u32) -> Cpuid {
        #[allow(unused_unsafe)]
        // SAFETY: CPUID exists on every x86-64 processor.
        let r = unsafe { arch::__cpuid_count(leaf, subleaf) };
        Cpuid { eax: r.eax, ecx: r.ecx, edx: r.edx, ebx: r.ebx }
    }

    #[target_feature(enable = "rdrand")]
    fn rdrand_insn() -> Option<u64> {
        let mut v = 0;
        (arch::_rdrand64_step(&mut v) == 1).then_some(v)
    }

    #[target_feature(enable = "rdseed")]
    fn rdseed_insn() -> Option<u64> {
        let mut v = 0;
        (arch::_rdseed64_step(&mut v) == 1).then_some(v)
    }

    pub fn rdrand() -> Option<u64> {
        // SAFETY: only reached after CPUID reported RDRAND (init_drng_entropy_source).
        unsafe { rdrand_insn() }
    }

    pub fn rdseed() -> Option<u64> {
        // SAFETY: only reached after CPUID reported RDSEED.
        unsafe { rdseed_insn() }
    }
}

#[cfg(feature = "fake-rdrand")]
mod insn {
    use super::Cpuid;
    use core::ffi::{c_char, c_int, c_void};
    use std::sync::OnceLock;

    fn sym(name: &'static core::ffi::CStr) -> *mut c_void {
        // SAFETY: dlsym() with a NUL-terminated name.
        let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr() as *const c_char) };
        assert!(!p.is_null(), "fake-rdrand: {name:?} not preloaded");
        p
    }

    type Insn = unsafe extern "C" fn(*mut u64) -> c_int;

    fn insn(cell: &'static OnceLock<usize>, name: &'static core::ffi::CStr) -> Option<u64> {
        let f = *cell.get_or_init(|| sym(name) as usize);
        let mut v = 0;
        // SAFETY: the preloaded function has this signature.
        (unsafe { core::mem::transmute::<usize, Insn>(f)(&mut v) } != 0).then_some(v)
    }

    pub fn cpuid(leaf: u32, subleaf: u32) -> Cpuid {
        static F: OnceLock<usize> = OnceLock::new();
        let f = *F.get_or_init(|| sym(c"fake_cpuid") as usize);
        let mut out = [0u32; 4];
        // SAFETY: fake_cpuid(leaf, subleaf, uint32_t[4]: eax, ecx, edx, ebx).
        unsafe {
            core::mem::transmute::<usize, unsafe extern "C" fn(u32, u32, *mut u32)>(f)(leaf, subleaf, out.as_mut_ptr())
        };
        Cpuid { eax: out[0], ecx: out[1], edx: out[2], ebx: out[3] }
    }

    pub fn rdrand() -> Option<u64> {
        static F: OnceLock<usize> = OnceLock::new();
        insn(&F, c"fake_rdrand64")
    }

    pub fn rdseed() -> Option<u64> {
        static F: OnceLock<usize> = OnceLock::new();
        insn(&F, c"fake_rdseed64")
    }
}

/// `cpuid(leaf, subleaf, &out)`.
pub fn cpuid(leaf: u32, subleaf: u32) -> Cpuid {
    insn::cpuid(leaf, subleaf)
}

fn pause() {
    core::hint::spin_loop();
}

fn store(buf: &mut [u8], off: &mut usize, v: u64) {
    buf[*off..*off + 8].copy_from_slice(&v.to_le_bytes());
    *off += 8;
}

/// `x86_rdrand_bytes(ptr, count)`: fills `buf` 8 bytes at a time (so it writes
/// `count` rounded up to 8: `buf` must have room), retrying a failed `RDRAND` up to
/// `RDRAND_RETRY_LIMIT` times in a row; returns the bytes written, rounded up, as
/// the assembly computes it (`count` minus what's left, in 32 bits).
///
/// Only called once CPUID has reported `RDRAND`.
pub fn x86_rdrand_bytes(buf: &mut [u8], count: u32) -> u32 {
    let mut left = count;
    let mut off = 0;
    'outer: loop {
        let mut tries = RDRAND_RETRY_LIMIT;
        loop {
            if let Some(v) = insn::rdrand() {
                store(buf, &mut off, v);
                let (l, borrow) = left.overflowing_sub(8);
                left = l;
                if borrow || l == 0 {
                    break 'outer;
                }
                continue 'outer;
            }
            tries -= 1;
            pause();
            if tries == 0 {
                break 'outer;
            }
        }
    }
    count.wrapping_sub(left)
}

/// `x86_rdseed_or_rdrand_bytes(seed, &seed_cnt, rand, &rand_cnt)`: `RDSEED` into
/// `seed`, or `RDRAND` into `rand` when it fails, until either is full or both fail
/// `RDRAND_RETRY_LIMIT` times in a row; the counts come back as the bytes written.
pub fn x86_rdseed_or_rdrand_bytes(seed: &mut [u8], seed_cnt: &mut u32, rand: &mut [u8], rand_cnt: &mut u32) {
    let (mut sleft, mut rleft) = (*seed_cnt, *rand_cnt);
    let (mut soff, mut roff) = (0, 0);
    'outer: loop {
        let mut tries = RDRAND_RETRY_LIMIT;
        loop {
            if let Some(v) = insn::rdseed() {
                store(seed, &mut soff, v);
                let (l, borrow) = sleft.overflowing_sub(8);
                sleft = l;
                if borrow || l == 0 {
                    break 'outer;
                }
                continue 'outer;
            }
            if let Some(v) = insn::rdrand() {
                store(rand, &mut roff, v);
                let (l, borrow) = rleft.overflowing_sub(8);
                rleft = l;
                if borrow || l == 0 {
                    break 'outer;
                }
                continue 'outer;
            }
            tries -= 1;
            pause();
            if tries == 0 {
                break 'outer;
            }
        }
    }
    *seed_cnt = seed_cnt.wrapping_sub(sleft);
    *rand_cnt = rand_cnt.wrapping_sub(rleft);
}
