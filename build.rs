//! 개인용 원음은 명시적으로 요청한 빌드에만 포함한다.
#[path = "src/ui/code102.rs"]
mod code102;

use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/ui/code102.rs");
    println!("cargo:rerun-if-env-changed=SEAL_TIMER_CODE102_WAV");
    let wav = env::var_os("SEAL_TIMER_CODE102_WAV")
        .map(|path| {
            let path = PathBuf::from(path);
            println!("cargo:rerun-if-changed={}", path.display());
            code102::read(&path).expect("CODE 102 원음 파일을 읽거나 검증할 수 없습니다")
        })
        .unwrap_or_default();
    std::fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("code102.wav"),
        wav,
    )
    .expect("CODE 102 빌드 리소스 저장 실패");
    #[cfg(windows)]
    windows_icon();
}

#[cfg(windows)]
fn windows_icon() {
    println!("cargo:rerun-if-changed=assets/icons/seal-timer.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icons/seal-timer.ico");
    if let Err(e) = res.compile() {
        panic!("Windows 아이콘 리소스 임베딩 실패: {e}");
    }
}
