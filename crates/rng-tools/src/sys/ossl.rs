//! libcrypto's AES-128-CBC, as `ossl_helpers.c` uses it.

use core::ffi::{c_int, c_void};

#[link(name = "crypto")]
unsafe extern "C" {
    fn EVP_CIPHER_CTX_new() -> *mut c_void;
    fn EVP_aes_128_cbc() -> *const c_void;
    fn EVP_EncryptInit_ex(
        ctx: *mut c_void,
        cipher: *const c_void,
        engine: *mut c_void,
        key: *const u8,
        iv: *const u8,
    ) -> c_int;
    fn EVP_EncryptUpdate(ctx: *mut c_void, out: *mut u8, outl: *mut c_int, input: *const u8, inl: c_int) -> c_int;
    fn EVP_EncryptFinal_ex(ctx: *mut c_void, out: *mut u8, outl: *mut c_int) -> c_int;
}

/// An `EVP_CIPHER_CTX`.
#[derive(Debug)]
pub struct CipherCtx(*mut c_void);

// SAFETY: the context is only used from the thread that owns the value.
unsafe impl Send for CipherCtx {}

impl CipherCtx {
    /// `EVP_CIPHER_CTX_new()`.
    pub fn new() -> Option<CipherCtx> {
        // SAFETY: plain call.
        let c = unsafe { EVP_CIPHER_CTX_new() };
        if c.is_null() { None } else { Some(CipherCtx(c)) }
    }

    /// `ossl_aes_encrypt()`: AES-128-CBC with padding, initialized afresh with `key`
    /// and `iv`; the ciphertext's length (`plaintext.len()` rounded up to the next
    /// block), or 0 on failure. `ciphertext` needs room for one block more.
    pub fn encrypt(&mut self, key: &[u8; 16], iv: &[u8; 16], plaintext: &[u8], ciphertext: &mut [u8]) -> c_int {
        assert!(ciphertext.len() >= plaintext.len() + 16);
        let (mut len, mut flen) = (0, 0);
        // SAFETY: a context from EVP_CIPHER_CTX_new(); a 16-byte key and IV; the
        // output has room for the input plus a block, all CBC with padding writes.
        unsafe {
            if EVP_EncryptInit_ex(self.0, EVP_aes_128_cbc(), core::ptr::null_mut(), key.as_ptr(), iv.as_ptr()) != 1 {
                return 0;
            }
            if EVP_EncryptUpdate(
                self.0,
                ciphertext.as_mut_ptr(),
                &mut len,
                plaintext.as_ptr(),
                plaintext.len() as c_int,
            ) != 1
            {
                return 0;
            }
            if EVP_EncryptFinal_ex(self.0, ciphertext.as_mut_ptr().add(len as usize), &mut flen) != 1 {
                return 0;
            }
        }
        len + flen
    }
}
