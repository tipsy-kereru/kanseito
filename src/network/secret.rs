//! Windows DPAPI / macOS 로그인 키체인. 용도마다 별도 키, 실패 시 평문 대체 금지.
use rand::{RngCore, rngs::OsRng};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

const LOCKED: &str = "KEY_UNAVAILABLE";

fn label(purpose: &str) -> String {
    format!("{:x}", Sha256::digest(purpose.as_bytes()))
}

pub fn key(home: &Path, purpose: &str) -> Result<[u8; 32], String> {
    fs::create_dir_all(home).map_err(|_| LOCKED)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(home.join("keys.lock"))
        .map_err(|_| LOCKED)?;
    lock.lock().map_err(|_| LOCKED)?;
    platform_key(home, &label(purpose), true)
}

#[cfg(windows)]
fn platform_key(home: &Path, label: &str, create: bool) -> Result<[u8; 32], String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let path = home.join(format!("key-{label}"));
    let existing = path.try_exists().map_err(|_| LOCKED)?;
    let mut bytes = if existing {
        fs::read(&path).map_err(|_| LOCKED)?
    } else if create {
        rand::random::<[u8; 32]>().to_vec()
    } else {
        return Err(LOCKED.into());
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().map_err(|_| LOCKED)?,
        pbData: bytes.as_mut_ptr(),
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: label.len() as u32,
        pbData: label.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: DPAPI borrows the input slices and allocates a LocalFree-owned output on success.
    unsafe {
        let ok = if existing {
            CryptUnprotectData(
                &input,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptProtectData(
                &input,
                null(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            return Err(LOCKED.into());
        }
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize);
        let result = if existing {
            data.try_into().map_err(|_| LOCKED)
        } else {
            crate::store::write_atomic(&path, data)
                .map_err(|_| LOCKED)
                .and_then(|_| bytes.try_into().map_err(|_| LOCKED))
        };
        LocalFree(out.pbData.cast());
        result.map_err(String::from)
    }
}

#[cfg(target_os = "macos")]
fn platform_key(home: &Path, label: &str, create: bool) -> Result<[u8; 32], String> {
    use security_framework::passwords::{get_generic_password, set_generic_password};
    let account = format!(
        "{:x}-{label}",
        Sha256::digest(home.as_os_str().as_encoded_bytes())
    );
    let service = "kanseito.network";
    match get_generic_password(service, &account) {
        Ok(data) => data.try_into().map_err(|_| LOCKED.into()),
        Err(e) if create && e.code() == -25300 => {
            let fresh = rand::random::<[u8; 32]>();
            set_generic_password(service, &account, &fresh).map_err(|_| LOCKED)?;
            Ok(fresh)
        }
        Err(_) => Err(LOCKED.into()),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform_key(_: &Path, _: &str, _: bool) -> Result<[u8; 32], String> {
    Err(LOCKED.into())
}

fn cipher(key: [u8; 32], purpose: &str) -> Result<LessSafeKey, String> {
    let subkey = ring::hmac::sign(
        &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &key),
        purpose.as_bytes(),
    );
    Ok(LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, subkey.as_ref()).map_err(|_| LOCKED)?,
    ))
}

pub fn seal(home: &Path, purpose: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
    let mut iv = [0; 12];
    OsRng.fill_bytes(&mut iv);
    let mut result = Vec::with_capacity(plain.len() + 28);
    result.extend_from_slice(&iv);
    result.extend_from_slice(plain);
    let tag = cipher(key(home, "sealing")?, purpose)?
        .seal_in_place_separate_tag(
            Nonce::assume_unique_for_key(iv),
            Aad::empty(),
            &mut result[12..],
        )
        .map_err(|_| LOCKED)?;
    result.extend_from_slice(tag.as_ref());
    Ok(result)
}

// Never create a replacement key or wait on the creator's keys.lock while reading.
fn sealing_key(home: &Path) -> Result<[u8; 32], String> {
    platform_key(home, &label("sealing"), false)
}

#[cfg(any(target_os = "macos", test))]
fn bounded_lookup(
    timeout: std::time::Duration,
    lookup: impl FnOnce() -> Result<[u8; 32], String> + Send + 'static,
) -> Result<[u8; 32], String> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("kanseito-keychain".into())
        .spawn(move || {
            let _ = tx.send(lookup());
        })
        .map_err(|_| LOCKED)?;
    rx.recv_timeout(timeout).map_err(|_| LOCKED)?
}

#[cfg(target_os = "macos")]
fn cli_key(home: &Path) -> Result<[u8; 32], String> {
    use security_framework::os::macos::keychain::SecKeychain;
    use std::sync::Mutex;
    // The interaction setting is process-wide. Only the standalone CLI may change it.
    static INTERACTION: Mutex<()> = Mutex::new(());
    let home = home.to_owned();
    bounded_lookup(std::time::Duration::from_secs(5), move || {
        let _guard = INTERACTION.lock().map_err(|_| LOCKED)?;
        let _no_ui = if SecKeychain::user_interaction_allowed().map_err(|_| LOCKED)? {
            Some(SecKeychain::disable_user_interaction().map_err(|_| LOCKED)?)
        } else {
            None
        };
        sealing_key(&home)
    })
}

#[cfg(not(target_os = "macos"))]
use sealing_key as cli_key;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum OpenError {
    KeyUnavailable,
    DecryptFailed,
}

pub(super) fn open_non_interactive(
    home: &Path,
    purpose: &str,
    ciphertext: &[u8],
) -> Result<Vec<u8>, OpenError> {
    if ciphertext.len() < 28 {
        return Err(OpenError::DecryptFailed);
    }
    let key = cli_key(home).map_err(|_| OpenError::KeyUnavailable)?;
    decrypt(key, purpose, ciphertext).map_err(|_| OpenError::DecryptFailed)
}

pub fn open(home: &Path, purpose: &str, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    decrypt(sealing_key(home)?, purpose, ciphertext)
}

fn decrypt(key: [u8; 32], purpose: &str, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    let (iv, body) = ciphertext.split_at_checked(12).ok_or(LOCKED)?;
    let mut data = body.to_vec();
    let count = cipher(key, purpose)?
        .open_in_place(
            Nonce::try_assume_unique_for_key(iv).map_err(|_| LOCKED)?,
            Aad::empty(),
            &mut data,
        )
        .map_err(|_| LOCKED)?
        .len();
    data.truncate(count);
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_does_not_wait_for_a_blocked_key_provider() {
        use std::time::Duration;
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let result = bounded_lookup(Duration::from_millis(50), move || {
            let _ = wait.recv_timeout(Duration::from_secs(5));
            Ok([1; 32])
        });
        drop(release);
        assert_eq!(result, Err(LOCKED.into()));
        assert_eq!(
            bounded_lookup(Duration::from_secs(5), || Ok([2; 32])),
            Ok([2; 32])
        );
    }

    #[test]
    fn cli_only_opens_existing_keys_for_the_original_purpose() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        assert_eq!(
            open_non_interactive(home, "a", &[0; 60]),
            Err(OpenError::KeyUnavailable)
        );
        assert_eq!(fs::read_dir(home).unwrap().count(), 0);
        let mut sealed = seal(home, "a", b"test").unwrap();
        assert_eq!(open_non_interactive(home, "a", &sealed).unwrap(), b"test");
        assert_eq!(
            open_non_interactive(home, "b", &sealed),
            Err(OpenError::DecryptFailed)
        );
        sealed[12] ^= 1;
        assert_eq!(
            open_non_interactive(home, "a", &sealed),
            Err(OpenError::DecryptFailed)
        );
    }
}
