//! Windows DPAPI / macOS 로그인 키체인. 용도마다 별도 키, 실패 시 평문 대체 금지.
use rand::{RngCore, rngs::OsRng};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

const LOCKED: &str = "KEY_UNAVAILABLE";

pub fn key(home: &Path, purpose: &str) -> Result<[u8; 32], String> {
    fs::create_dir_all(home).map_err(|_| LOCKED)?;
    let label = format!("{:x}", Sha256::digest(purpose.as_bytes()));
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(home.join("keys.lock"))
        .map_err(|_| LOCKED)?;
    lock.lock().map_err(|_| LOCKED)?;
    platform_key(home, &label)
}

#[cfg(windows)]
fn platform_key(home: &Path, label: &str) -> Result<[u8; 32], String> {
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
    } else {
        rand::random::<[u8; 32]>().to_vec()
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
fn platform_key(home: &Path, label: &str) -> Result<[u8; 32], String> {
    use security_framework::passwords::{get_generic_password, set_generic_password};
    let account = format!(
        "{:x}-{label}",
        Sha256::digest(home.as_os_str().as_encoded_bytes())
    );
    let service = "seal-timer.network";
    match get_generic_password(service, &account) {
        Ok(data) => data.try_into().map_err(|_| LOCKED.into()),
        Err(e) if e.code() == -25300 => {
            let fresh = rand::random::<[u8; 32]>();
            set_generic_password(service, &account, &fresh).map_err(|_| LOCKED)?;
            Ok(fresh)
        }
        Err(_) => Err(LOCKED.into()),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform_key(_: &Path, _: &str) -> Result<[u8; 32], String> {
    Err(LOCKED.into())
}

fn cipher(home: &Path, purpose: &str) -> Result<LessSafeKey, String> {
    let key = key(home, "sealing")?;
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
    let tag = cipher(home, purpose)?
        .seal_in_place_separate_tag(
            Nonce::assume_unique_for_key(iv),
            Aad::empty(),
            &mut result[12..],
        )
        .map_err(|_| LOCKED)?;
    result.extend_from_slice(tag.as_ref());
    Ok(result)
}

pub fn open(home: &Path, purpose: &str, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    let (iv, body) = ciphertext.split_at_checked(12).ok_or(LOCKED)?;
    let mut data = body.to_vec();
    let count = cipher(home, purpose)?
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
