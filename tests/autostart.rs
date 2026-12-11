//! 실제 레지스트리/LaunchAgent를 쓰는 왕복 테스트. 사용자 설정을 건드리므로 `#[ignore]`이고,
//! `SEAL_TIMER_TEST_REAL_AUTOSTART=1`이 없으면 아무것도 하지 않고 건너뛴다.
//! 시작 시 `seal-timer` 값이 이미 있으면 건드리지 않고 실패한다(사용자 값 보존).
//! 실행: `SEAL_TIMER_TEST_REAL_AUTOSTART=1 cargo test --test autostart -- --ignored --test-threads=1`

use std::path::Path;

use seal_timer::autostart;

/// 이 테스트가 만든 값을 제거한다(시작 시점에 값이 없었음을 확인한 뒤에만 만든다).
struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = autostart::off();
    }
}

#[test]
#[ignore = "실제 HKCU Run / LaunchAgent를 쓴다"]
fn on_status_off_roundtrip() {
    if std::env::var("SEAL_TIMER_TEST_REAL_AUTOSTART").as_deref() != Ok("1") {
        eprintln!("건너뜀: SEAL_TIMER_TEST_REAL_AUTOSTART=1 이 필요");
        return;
    }
    // 등록 값 표시는 OS마다 다르다: Windows는 Run 값 원문, macOS는 plist 인자를 각각 인용해 잇는다.
    #[cfg(windows)]
    let (exe, shown) = (
        Path::new(r"C:\seal test dir\seal-timer.exe"),
        r#""C:\seal test dir\seal-timer.exe" --hidden"#,
    );
    #[cfg(not(windows))]
    let (exe, shown) = (
        Path::new("/seal test dir/seal-timer"),
        r#""/seal test dir/seal-timer" "--hidden""#,
    );
    let before = autostart::status(exe).expect("읽기 실패");
    assert!(
        !before.registered,
        "seal-timer 값이 이미 있음: 건드리지 않고 중단 {before:?}"
    );

    let _guard = Cleanup;
    autostart::on(exe).unwrap();
    let s = autostart::status(exe).unwrap();
    assert!(s.registered && s.matches_current, "{s:?}");
    assert_eq!(s.command.as_deref(), Some(shown));

    assert!(autostart::off().unwrap(), "제거는 true");
    assert!(!autostart::off().unwrap(), "두 번째 제거는 no-op");
    assert!(!autostart::status(exe).unwrap().registered);
}
