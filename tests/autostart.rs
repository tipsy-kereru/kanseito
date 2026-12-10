//! 실제 레지스트리/LaunchAgent를 쓰는 왕복 테스트. 사용자 설정을 건드리므로 `#[ignore]`다.
//! 실행: `cargo test --test autostart -- --ignored --test-threads=1` (E2E 스크립트에서만).

use std::path::Path;

use seal_timer::autostart;

/// 테스트가 어떻게 끝나든(패닉 포함) 등록을 제거한다.
struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = autostart::off();
    }
}

#[test]
#[ignore = "실제 HKCU Run / LaunchAgent를 쓴다"]
fn on_status_off_roundtrip() {
    let _guard = Cleanup;
    let exe = Path::new(r"C:\seal test dir\seal-timer.exe");
    assert!(autostart::off().is_ok());
    assert!(!autostart::status(exe).unwrap().registered);

    autostart::on(exe).unwrap();
    let s = autostart::status(exe).unwrap();
    assert!(s.registered && s.matches_current, "{s:?}");
    assert_eq!(
        s.command.as_deref(),
        Some(r#""C:\seal test dir\seal-timer.exe" --hidden"#)
    );

    assert!(autostart::off().unwrap(), "제거는 true");
    assert!(!autostart::off().unwrap(), "두 번째 제거는 no-op");
    assert!(!autostart::status(exe).unwrap().registered);
}
