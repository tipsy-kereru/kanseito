//! Windows 실행 파일 리소스에 앱 아이콘(`assets/icons/seal-timer.ico`)을 임베딩한다(N12 요구 3).
//! 비-Windows 타깃에서는 아무것도 하지 않는다.

#[cfg(windows)]
fn main() {
    println!("cargo:rerun-if-changed=assets/icons/seal-timer.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icons/seal-timer.ico");
    if let Err(e) = res.compile() {
        panic!("Windows 아이콘 리소스 임베딩 실패: {e}");
    }
}

#[cfg(not(windows))]
fn main() {}
