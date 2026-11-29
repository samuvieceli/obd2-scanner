//! Encryption of the files of the AI folder.
//!
//! In plain words: every file is locked with a 32-byte key made of random
//! numbers. The key itself is kept in `chave.bin`, locked again by Windows
//! (DPAPI) so that only the same Windows user on the same computer can open
//! it. No password: Windows opens it when that user is logged in.
//!
//! File layout: `OBDAI1` (6 bytes) + nonce (24 bytes) + encrypted data with
//! its 16-byte seal. The file name goes in as "associated data", so a file
//! copied over another one (same key, different name) is refused too.
//! XChaCha20-Poly1305 has a nonce long enough to be picked at random for
//! every write without any counter.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::{Error, Result};

const MAGIC: &[u8; 6] = b"OBDAI1";
const NONCE_LEN: usize = 24;
/// Length of the key, in bytes.
pub const KEY_LEN: usize = 32;

/// The key, wiped from memory when dropped.
pub struct Key(Zeroizing<[u8; KEY_LEN]>);

impl Key {
    /// A new random key.
    pub fn random() -> Result<Self> {
        let mut k = Zeroizing::new([0u8; KEY_LEN]);
        getrandom::fill(k.as_mut()).map_err(|_| Error::Random)?;
        Ok(Self(k))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; KEY_LEN] = bytes.try_into().map_err(|_| Error::KeyUnreadable)?;
        Ok(Self(Zeroizing::new(arr)))
    }

    pub fn bytes(&self) -> &[u8] {
        self.0.as_ref()
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new_from_slice(self.0.as_ref()).expect("32-byte key")
    }

    /// Locks `data`; `name` (the file name) must be the same to open it.
    pub fn seal(&self, name: &str, data: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|_| Error::Random)?;
        let sealed = self
            .cipher()
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: data,
                    aad: name.as_bytes(),
                },
            )
            .map_err(|_| Error::Damaged)?;
        let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + sealed.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Opens what [`seal`](Self::seal) locked. Any change to the bytes, a
    /// different key or a different name gives [`Error::Damaged`].
    pub fn open(&self, name: &str, file: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let rest = file.strip_prefix(MAGIC.as_slice()).ok_or(Error::Damaged)?;
        if rest.len() < NONCE_LEN {
            return Err(Error::Damaged);
        }
        let (nonce, sealed) = rest.split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into().map_err(|_| Error::Damaged)?;
        self.cipher()
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: sealed,
                    aad: name.as_bytes(),
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| Error::Damaged)
    }
}

/// Who keeps the key safe on disk.
pub trait KeyProtector {
    /// The key, locked so that only this protector can open it.
    fn protect(&self, key: &[u8]) -> Result<Vec<u8>>;
    /// The key back, or [`Error::KeyUnreadable`].
    fn unprotect(&self, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>>;
}

/// The protector of the operating system: DPAPI on Windows, tied to the
/// Windows user. On other systems (only used to develop and test the
/// program, which is made for Windows) the key is kept as it is.
pub struct SystemProtector;

/// Extra text mixed into the DPAPI lock, so another program that uses DPAPI
/// cannot open our key by mistake (a program that knows this text and runs
/// as the same user still can: see the honest limit in the crate docs).
#[cfg(windows)]
const ENTROPY: &[u8] = b"io.github.samuvieceli.obd2scanner/ia/v1";

impl KeyProtector for SystemProtector {
    #[cfg(windows)]
    fn protect(&self, key: &[u8]) -> Result<Vec<u8>> {
        dpapi::protect(key, ENTROPY).ok_or(Error::KeyUnreadable)
    }

    #[cfg(windows)]
    fn unprotect(&self, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        dpapi::unprotect(blob, ENTROPY).ok_or(Error::KeyUnreadable)
    }

    #[cfg(not(windows))]
    fn protect(&self, key: &[u8]) -> Result<Vec<u8>> {
        Ok(key.to_vec())
    }

    #[cfg(not(windows))]
    fn unprotect(&self, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        Ok(Zeroizing::new(blob.to_vec()))
    }
}

#[cfg(windows)]
mod dpapi {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use zeroize::Zeroizing;

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        }
    }

    /// Copies what Windows returned and frees its memory.
    ///
    /// SAFETY: `out` must have been filled by a successful DPAPI call.
    unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        // The plain key must not stay in memory Windows hands back.
        unsafe { std::ptr::write_bytes(out.pbData, 0, out.cbData as usize) };
        unsafe { LocalFree(out.pbData.cast()) };
        v
    }

    pub fn protect(data: &[u8], entropy: &[u8]) -> Option<Vec<u8>> {
        let input = blob(data);
        let extra = blob(entropy);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        // SAFETY: every pointer is valid for the call; DPAPI only reads the
        // inputs and allocates `out`, freed in `take`.
        let ok = unsafe {
            CryptProtectData(
                &input,
                null(),
                &extra,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        (ok != 0).then(|| unsafe { take(out) })
    }

    pub fn unprotect(data: &[u8], entropy: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let input = blob(data);
        let extra = blob(entropy);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        // SAFETY: as in `protect`.
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                null_mut(),
                &extra,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        (ok != 0).then(|| Zeroizing::new(unsafe { take(out) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_data_opens_only_with_the_same_key_and_name() {
        let key = Key::random().unwrap();
        let file = key.seal("a.bin", b"rpm 812").unwrap();
        assert_eq!(key.open("a.bin", &file).unwrap().as_slice(), b"rpm 812");
        // The text is not readable in the file.
        assert!(!file.windows(7).any(|w| w == b"rpm 812"));
        // Other name, other key, one changed byte, cut file: all refused.
        assert!(matches!(key.open("b.bin", &file), Err(Error::Damaged)));
        assert!(matches!(
            Key::random().unwrap().open("a.bin", &file),
            Err(Error::Damaged)
        ));
        let mut bad = file.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(matches!(key.open("a.bin", &bad), Err(Error::Damaged)));
        assert!(matches!(
            key.open("a.bin", &file[..20]),
            Err(Error::Damaged)
        ));
        assert!(matches!(key.open("a.bin", b""), Err(Error::Damaged)));
    }

    #[test]
    fn every_write_uses_a_new_nonce() {
        let key = Key::random().unwrap();
        assert_ne!(key.seal("a", b"x").unwrap(), key.seal("a", b"x").unwrap());
    }

    #[test]
    fn system_protector_gives_the_key_back() {
        let key = Key::random().unwrap();
        let blob = SystemProtector.protect(key.bytes()).unwrap();
        let back = SystemProtector.unprotect(&blob).unwrap();
        assert_eq!(back.as_slice(), key.bytes());
    }
}
