//! DPAPI sealing (current-user scope) + OS CSPRNG.
//!
//! Security rules:
//! - `CryptProtectData` bound to the current user only (never
//!   `CRYPTPROTECT_LOCAL_MACHINE`), `CRYPTPROTECT_UI_FORBIDDEN` always set.
//! - Description is a constant generic string, never sensitive data.
//! - Returned DPAPI buffers are zeroized before `LocalFree`; errors never
//!   include plaintext or OS detail that could leak it.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    BCryptGenRandom, CryptProtectData, CryptUnprotectData, BCRYPTGENRANDOM_FLAGS,
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use xon_core::snippets::crypto::zeroize_bytes;
use xon_core::snippets::generator::RngSource;
use xon_core::snippets::SecretSealer;

const DESC: &str = "xon snippet secret\0";

pub struct DpapiSealer;

impl SecretSealer for DpapiSealer {
    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        unsafe {
            let input = CRYPT_INTEGER_BLOB {
                cbData: plaintext.len() as u32,
                pbData: plaintext.as_ptr() as *mut u8,
            };
            let mut out = CRYPT_INTEGER_BLOB::default();
            let desc: Vec<u16> = DESC.encode_utf16().collect();
            CryptProtectData(
                &input,
                PCWSTR(desc.as_ptr()),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
            .map_err(|_| "DPAPI 加密失败".to_string())?;
            let result = if out.pbData.is_null() || out.cbData == 0 {
                Err("DPAPI 加密失败".to_string())
            } else {
                Ok(std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec())
            };
            if !out.pbData.is_null() {
                let slice = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
                zeroize_bytes(slice);
                let _ = LocalFree(Some(HLOCAL(out.pbData as *mut core::ffi::c_void)));
            }
            result
        }
    }

    fn unseal(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        if ciphertext.is_empty() {
            return Err("DPAPI 解密失败".to_string());
        }
        unsafe {
            let input = CRYPT_INTEGER_BLOB {
                cbData: ciphertext.len() as u32,
                pbData: ciphertext.as_ptr() as *mut u8,
            };
            let mut out = CRYPT_INTEGER_BLOB::default();
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
            .map_err(|_| "DPAPI 解密失败".to_string())?;
            let result = if out.pbData.is_null() {
                Err("DPAPI 解密失败".to_string())
            } else {
                Ok(std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec())
            };
            if !out.pbData.is_null() {
                // Zero the DPAPI-allocated plaintext before freeing it.
                let slice = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
                zeroize_bytes(slice);
                let _ = LocalFree(Some(HLOCAL(out.pbData as *mut core::ffi::c_void)));
            }
            result
        }
    }
}

/// Windows system CSPRNG (BCryptGenRandom with the preferred RNG).
pub struct OsRng;

impl RngSource for OsRng {
    fn fill_bytes(&mut self, buf: &mut [u8]) -> Result<(), String> {
        if buf.is_empty() {
            return Ok(());
        }
        unsafe {
            let status = BCryptGenRandom(
                None,
                buf,
                BCRYPTGENRANDOM_FLAGS(BCRYPT_USE_SYSTEM_PREFERRED_RNG.0),
            );
            if status.0 >= 0 {
                Ok(())
            } else {
                Err("系统随机源不可用".to_string())
            }
        }
    }
}

pub fn random_key_32() -> Result<[u8; 32], String> {
    let mut k = [0u8; 32];
    OsRng.fill_bytes(&mut k)?;
    Ok(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_and_tamper_fails() {
        let sealer = DpapiSealer;
        let plain = b"dpapi-test-secret-value";
        let sealed = sealer.seal(plain).unwrap();
        assert_ne!(sealed, plain);
        assert!(!sealed.windows(plain.len()).any(|w| w == plain));
        let opened = sealer.unseal(&sealed).unwrap();
        assert_eq!(opened, plain);
        let mut bad = sealed.clone();
        bad[0] ^= 0x55;
        let err = sealer.unseal(&bad).unwrap_err();
        assert!(err.contains("DPAPI"));
        assert!(!err.contains("dpapi-test-secret-value"));
        assert!(sealer.unseal(&[]).is_err());
    }

    #[test]
    fn pending_password_persists_with_real_dpapi_across_reload() {
        use std::path::PathBuf;
        use xon_core::snippets::crypto::PlainSecret;
        use xon_core::snippets::{Book, JsonSnippetStorage, LoadReport, StoredDoc};
        let dir: PathBuf = std::env::temp_dir().join(format!("xon-snip-dpapi-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let storage = JsonSnippetStorage::new(&dir);
        let sealer = DpapiSealer;
        let mut rng = || random_key_32().unwrap();
        let mut book = Book::from_doc(StoredDoc::default(), &sealer, &mut LoadReport::default());
        let path = vec!["银行".to_string(), "密码".to_string()];
        book.ensure_branch_path(&path[..1]).unwrap();
        book.create_secret_leaf(&path, &PlainSecret::from_str("old-dpapi-secret"), &sealer, 100, &mut rng).unwrap();
        book.begin_pending(&path, &PlainSecret::from_str("new-dpapi-secret"), &sealer, 200, &mut rng).unwrap();
        assert_eq!(book.secret_at(&path).unwrap().modified_at, 100, "pending must not touch modified_at");
        book.save(&storage).unwrap();
        let file = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!file.contains("old-dpapi-secret") && !file.contains("new-dpapi-secret"));
        // Simulate process restart: only the JSON file survives.
        let (mut reloaded, report) = Book::load(&storage, &sealer);
        assert!(!report.has_problems(), "report={report:?}");
        assert!(reloaded.secret_at(&path).unwrap().pending_enc.is_some());
        assert_eq!(reloaded.decrypt_value(&path, &sealer).unwrap().as_str().unwrap(), "old-dpapi-secret");
        assert_eq!(reloaded.decrypt_pending(&path, &sealer).unwrap().as_str().unwrap(), "new-dpapi-secret");
        reloaded.confirm_pending(&path, &sealer, 300, &mut rng).unwrap();
        reloaded.save(&storage).unwrap();
        let (after, report) = Book::load(&storage, &sealer);
        assert!(!report.has_problems());
        assert!(after.secret_at(&path).unwrap().pending_enc.is_none());
        assert_eq!(after.secret_at(&path).unwrap().modified_at, 300);
        assert_eq!(after.decrypt_value(&path, &sealer).unwrap().as_str().unwrap(), "new-dpapi-secret");
        // Move/delete the directory: Make sure no plaintext temp leftovers are inside.
        let leftovers: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
            .collect();
        assert!(leftovers.iter().all(|n| n == "snippets.json" || n == "snippets.json.bak"), "{leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn os_rng_produces_varying_output() {
        let mut a = [0u8; 32];
        let mut b = [0u8; 32];
        OsRng.fill_bytes(&mut a).unwrap();
        OsRng.fill_bytes(&mut b).unwrap();
        assert_ne!(a, b);
        assert!(a.iter().any(|x| *x != 0));
    }
}
