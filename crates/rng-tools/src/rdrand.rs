//! `rngd_rdrand.c` and `ossl_helpers.c`: the `rdrand` source, the x86 `RDRAND`
//! (or `RDSEED`) instruction, optionally run through AES (`-O rdrand:use_aes:1`).

use crate::rngd::{LOG_DAEMON, LOG_INFO, message_entsrc};
use crate::sys::cpu::{self, x86_rdrand_bytes, x86_rdseed_or_rdrand_bytes};
use crate::sys::{self, ossl::CipherCtx};
use core::ffi::c_int;

/// `AES_BLOCK`.
const AES_BLOCK: usize = 16;
/// `CHUNK_SIZE`: 8 parallel streams of AES blocks.
const CHUNK_SIZE: usize = AES_BLOCK * 8;
/// `RDRAND_ROUNDS`: 512:1 data reduction.
const RDRAND_ROUNDS: usize = 512;

/// The source's state, static in C.
#[derive(Debug)]
pub struct Drng {
    /// The AES data reduction key.
    key: [u8; AES_BLOCK],
    /// `ossl_ctx`.
    ctx: Option<CipherCtx>,
    iv_buf: [u8; CHUNK_SIZE],
    have_aesni: bool,
    have_rdseed: bool,
    rdrand_buf: Vec<u8>,
    rdrand_bytes: u32,
}

impl Default for Drng {
    fn default() -> Drng {
        Drng {
            key: [0; AES_BLOCK],
            ctx: None,
            iv_buf: [0; CHUNK_SIZE],
            have_aesni: false,
            have_rdseed: false,
            rdrand_buf: vec![0; CHUNK_SIZE * RDRAND_ROUNDS],
            rdrand_bytes: 0,
        }
    }
}

/// `ossl_aes_random_key()`: 16 bytes from `/dev/urandom`, the default key and the
/// pepper, XORed together.
///
/// The C code also XORs in 16 uninitialized bytes from its stack ("stack junk");
/// the port leaves that out (see QUIRKS.md: nothing can tell).
fn ossl_aes_random_key(key: &mut [u8; AES_BLOCK], pepper: &[u8; AES_BLOCK]) {
    const DEFAULT_KEY: [u8; AES_BLOCK] =
        [0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0, 0xf0];
    let fd = sys::open(c"/dev/urandom", libc::O_RDONLY);
    if fd >= 0 {
        sys::read(fd, key);
        sys::close(fd);
    }
    for i in 0..AES_BLOCK {
        key[i] ^= DEFAULT_KEY[i] ^ pepper[i];
    }
}

impl Drng {
    /// `ossl_aes_mangle(ossl_ctx, data, size)`: encrypt `data` in place (the
    /// ciphertext's first `data.len()` bytes); its full length, or -1.
    fn ossl_aes_mangle(&mut self, data_at: usize, size: usize) -> c_int {
        let Some(ctx) = self.ctx.as_mut() else { return -1 };
        let mut ciphertext = vec![0u8; size + AES_BLOCK];
        let iv: [u8; AES_BLOCK] = self.iv_buf[..AES_BLOCK].try_into().unwrap();
        let len = ctx.encrypt(&self.key, &iv, &self.rdrand_buf[data_at..data_at + size], &mut ciphertext);
        if len == 0 {
            return -1;
        }
        self.rdrand_buf[data_at..data_at + size].copy_from_slice(&ciphertext[..size]);
        len
    }

    /// `xread_drng_with_aes()`: 512 rounds of `RDRAND` reduced to one AES block each
    /// (or `RDSEED` output as it comes).
    ///
    /// QUIRK: only the buffer's first block is encrypted, and the block handed out is
    /// its last, untouched: the output is plain `RDRAND` output, 16 bytes in 8,192.
    fn xread_drng_with_aes(&mut self, buf: &mut [u8]) -> c_int {
        let mut p = 0;
        let mut size = buf.len();
        let mut rdseed_buf = [0u8; CHUNK_SIZE];
        while size > 0 {
            let full = if self.have_aesni { CHUNK_SIZE * RDRAND_ROUNDS } else { AES_BLOCK * RDRAND_ROUNDS } as u32;
            let mut rand_bytes = full - self.rdrand_bytes;
            let (from_seed, at, chunk);
            if rand_bytes == 0 {
                // A full rdrand_buf (have_aesni is always off: "BACK OUT NH").
                if self.ossl_aes_mangle(0, AES_BLOCK) >= 0 {
                    from_seed = false;
                    at = AES_BLOCK * (RDRAND_ROUNDS - 1);
                    chunk = AES_BLOCK;
                } else {
                    return -1;
                }
                self.rdrand_bytes = 0;
            } else {
                let start = self.rdrand_bytes as usize;
                let seed_bytes;
                if self.have_rdseed {
                    let mut sb = CHUNK_SIZE as u32;
                    x86_rdseed_or_rdrand_bytes(
                        &mut rdseed_buf,
                        &mut sb,
                        &mut self.rdrand_buf[start..],
                        &mut rand_bytes,
                    );
                    seed_bytes = sb;
                } else {
                    rand_bytes = x86_rdrand_bytes(&mut self.rdrand_buf[start..], rand_bytes);
                    seed_bytes = 0;
                }
                self.rdrand_bytes += rand_bytes;
                if seed_bytes == 0 {
                    continue; // no data ready yet
                }
                from_seed = true;
                at = 0;
                chunk = seed_bytes as usize;
            }
            let chunk = chunk.min(size);
            let data = if from_seed { &rdseed_buf[at..at + chunk] } else { &self.rdrand_buf[at..at + chunk] };
            buf[p..p + chunk].copy_from_slice(data);
            p += chunk;
            size -= chunk;
        }
        0
    }

    /// `xread_drng()`: `RDRAND` straight into `buf`, or through AES with `use_aes`.
    /// A failing `RDRAND` leaves what was in `buf`.
    pub fn xread_drng(&mut self, use_aes: bool, buf: &mut [u8]) -> c_int {
        if use_aes {
            return self.xread_drng_with_aes(buf);
        }
        let size = buf.len();
        if size > 7 {
            x86_rdrand_bytes(&mut buf[..size & !7], (size & !7) as u32);
        }
        if size & 7 != 0 {
            let mut tempbuf = [0u8; 8];
            x86_rdrand_bytes(&mut tempbuf, (size & 7) as u32);
            buf[size & !7..].copy_from_slice(&tempbuf[..size & 7]);
        }
        0
    }

    /// `init_drng_entropy_source()`: the CPU must have `RDRAND` (`RDSEED` is used if
    /// it's there too), then the AES key and IV are drawn. 0, or 1 when the source
    /// can't be used.
    pub fn init(&mut self, sname: &[u8]) -> c_int {
        const FEATURES_ECX1_RDRAND: u32 = 1 << 30;
        const FEATURES_ECX1_AESNI: u32 = 1 << 25;
        const FEATURES_EBX7_RDSEED: u32 = 1 << 18;
        // x86-64 always has CPUID.
        let max_cpuid_leaf = cpu::cpuid(0, 0).eax;
        if max_cpuid_leaf < 1 {
            return 1;
        }
        let info = cpu::cpuid(1, 0);
        if info.ecx & FEATURES_ECX1_RDRAND == 0 {
            return 1;
        }
        self.have_aesni = info.ecx & FEATURES_ECX1_AESNI != 0;
        self.have_aesni = false; // BACK OUT NH
        self.have_rdseed = false;
        if max_cpuid_leaf >= 7 && cpu::cpuid(7, 0).ebx & FEATURES_EBX7_RDSEED != 0 {
            self.have_rdseed = true;
        }
        // Randomize the AES data reduction key the best we can.
        let mut xkey = [0u8; AES_BLOCK];
        if x86_rdrand_bytes(&mut xkey, AES_BLOCK as u32) != AES_BLOCK as u32 {
            return 1;
        }
        ossl_aes_random_key(&mut self.key, &xkey);
        if x86_rdrand_bytes(&mut self.iv_buf, CHUNK_SIZE as u32) != CHUNK_SIZE as u32 {
            return 1;
        }
        self.ctx = CipherCtx::new();
        if self.have_rdseed {
            message_entsrc(sname, LOG_DAEMON | LOG_INFO, b"Enabling RDSEED rng support\n");
        } else {
            message_entsrc(sname, LOG_DAEMON | LOG_INFO, b"Enabling RDRAND rng support\n");
        }
        0
    }
}
