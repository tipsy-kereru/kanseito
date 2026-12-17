//! 개인 설치본과 외부 테마에 같은 원음 검증을 적용한다.
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

pub fn read(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(2_000_000)
        .read_to_end(&mut bytes)
        .ok()?;
    (format!("{:x}", Sha256::digest(&bytes))
        == "9ad2215bc4b83a76cf4a904c52c71f93407c18259e4bacc3af938a05409a3944")
        .then_some(bytes)
}
