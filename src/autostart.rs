//! 로그인 자동 시작 등록(`seal-timer autostart`). Windows는 `HKCU\...\Run` 값, macOS는 LaunchAgent plist다.
//! 등록은 사용자가 `autostart on|off`를 실행할 때만 바뀐다. 등록 명령은 현재 exe 절대 경로 + `--hidden`.

use std::path::Path;

use serde::Serialize;

/// Run 값 이름이자 LaunchAgent 식별자.
pub const NAME: &str = "seal-timer";

/// 등록 명령 줄. exe 경로에 공백이 있을 수 있으므로 항상 인용한다.
pub fn command_for(exe: &Path) -> String {
    format!("\"{}\" --hidden", exe.display())
}

/// 등록 상태. `command`가 없으면 미등록.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub registered: bool,
    pub command: Option<String>,
    /// 등록된 명령이 지금 실행 파일을 가리킨다. false면 경로가 바뀌었으니 `on`으로 다시 등록해야 한다.
    pub matches_current: bool,
}

/// 레지스트리·plist에서 읽은 명령과 현재 exe를 비교해 상태를 만든다(순수 함수).
pub fn judge(registered: Option<String>, exe: &Path) -> Status {
    let matches_current = registered.as_deref() == Some(command_for(exe).as_str());
    Status {
        registered: registered.is_some(),
        command: registered,
        matches_current,
    }
}

/// 현재 exe를 로그인 시 `--hidden`으로 실행하도록 등록(이미 있으면 덮어쓴다).
pub fn on(exe: &Path) -> Result<(), String> {
    platform::write(exe)
}

/// 등록 제거. 반환값 false는 원래 등록이 없었음(no-op).
pub fn off() -> Result<bool, String> {
    platform::delete()
}

pub fn status(exe: &Path) -> Result<Status, String> {
    Ok(judge(platform::read()?, exe))
}

#[cfg(windows)]
mod platform {
    use std::ffi::OsStr;
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SAM_FLAGS, REG_SZ, RegCloseKey,
        RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::core::PCWSTR;

    use super::{NAME, command_for};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(once(0)).collect()
    }

    fn check(rc: WIN32_ERROR, what: &str) -> Result<(), String> {
        if rc == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("레지스트리 {what} 실패(코드 {})", rc.0))
        }
    }

    /// 범위를 벗어나면 키 핸들을 닫는다.
    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: 이 구조체가 연 유효한 핸들을 한 번만 닫는다.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn open(access: REG_SAM_FLAGS, what: &str) -> Result<Key, String> {
        let mut h = HKEY(std::ptr::null_mut());
        let sub = wide(RUN);
        // SAFETY: `sub`은 NUL 종료 UTF-16이고 `h`는 쓰기 가능한 출력 포인터다.
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub.as_ptr()),
                None,
                access,
                &mut h,
            )
        };
        check(rc, what).map(|()| Key(h))
    }

    pub fn write(exe: &Path) -> Result<(), String> {
        let key = open(KEY_SET_VALUE, "열기")?;
        let name = wide(NAME);
        // REG_SZ는 UTF-16LE + 끝 NUL 바이트열이다.
        let data: Vec<u8> = wide(&command_for(exe))
            .iter()
            .flat_map(|c| c.to_le_bytes())
            .collect();
        // SAFETY: 이름·데이터는 이 호출 동안 살아 있는 버퍼이고 `key`는 열린 핸들이다.
        let rc = unsafe { RegSetValueExW(key.0, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&data)) };
        check(rc, "쓰기")
    }

    pub fn read() -> Result<Option<String>, String> {
        let key = open(KEY_READ, "열기")?;
        let name = wide(NAME);
        let mut len: u32 = 0;
        // SAFETY: 데이터 포인터 없이 필요한 바이트 수만 받는다.
        let rc = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                None,
                None,
                Some(&mut len),
            )
        };
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(rc, "읽기")?;
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        let mut got = len;
        // SAFETY: `buf`은 `got` 바이트 이상이다.
        let rc = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                None,
                Some(buf.as_mut_ptr().cast::<u8>()),
                Some(&mut got),
            )
        };
        check(rc, "읽기")?;
        buf.truncate(got as usize / 2);
        while buf.last() == Some(&0) {
            buf.pop();
        }
        Ok(Some(String::from_utf16_lossy(&buf)))
    }

    pub fn delete() -> Result<bool, String> {
        let key = open(KEY_SET_VALUE, "열기")?;
        let name = wide(NAME);
        // SAFETY: `name`은 NUL 종료 UTF-16이고 `key`는 열린 핸들이다.
        let rc = unsafe { RegDeleteValueW(key.0, PCWSTR(name.as_ptr())) };
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        check(rc, "삭제").map(|()| true)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::path::{Path, PathBuf};

    use super::{NAME, command_for};

    fn plist() -> Result<PathBuf, String> {
        let home = std::env::home_dir().ok_or("홈 디렉터리를 찾을 수 없음")?;
        Ok(home.join(format!("Library/LaunchAgents/com.{NAME}.plist")))
    }

    fn esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn unesc(s: &str) -> String {
        s.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
    }

    pub fn write(exe: &Path) -> Result<(), String> {
        let p = plist()?;
        let exe = esc(&exe.to_string_lossy());
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\"><dict>\n\
<key>Label</key><string>com.{NAME}</string>\n\
<key>ProgramArguments</key><array><string>{exe}</string><string>--hidden</string></array>\n\
<key>RunAtLoad</key><true/>\n\
</dict></plist>\n"
        );
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, body).map_err(|e| format!("{}: {e}", p.display()))
    }

    pub fn read() -> Result<Option<String>, String> {
        let p = plist()?;
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", p.display())),
        };
        // ProgramArguments의 첫 <string>이 exe다(Label의 <string>은 그 앞에 있다).
        let exe = text
            .split_once("ProgramArguments")
            .and_then(|(_, rest)| rest.split("<string>").nth(1))
            .and_then(|s| s.split("</string>").next())
            .ok_or("LaunchAgent plist 형식 오류")?;
        Ok(Some(command_for(Path::new(&unesc(exe)))))
    }

    pub fn delete() -> Result<bool, String> {
        match std::fs::remove_file(plist()?) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use std::path::Path;

    const MSG: &str = "이 OS는 자동 시작을 지원하지 않음";

    pub fn write(_: &Path) -> Result<(), String> {
        Err(MSG.into())
    }

    pub fn read() -> Result<Option<String>, String> {
        Err(MSG.into())
    }

    pub fn delete() -> Result<bool, String> {
        Err(MSG.into())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{command_for, judge};

    #[test]
    fn command_quotes_path_with_spaces() {
        let exe = Path::new(r"C:\Program Files\seal timer\seal-timer.exe");
        assert_eq!(
            command_for(exe),
            r#""C:\Program Files\seal timer\seal-timer.exe" --hidden"#
        );
    }

    #[test]
    fn judge_off_when_nothing_registered() {
        let s = judge(None, Path::new(r"C:\a\seal-timer.exe"));
        assert!(!s.registered);
        assert_eq!(s.command, None);
        assert!(!s.matches_current);
    }

    #[test]
    fn judge_matches_only_same_exe() {
        let exe = Path::new(r"C:\a b\seal-timer.exe");
        let reg = Some(command_for(exe));
        assert!(judge(reg.clone(), exe).matches_current);
        // 경로가 바뀌었으면 재등록이 필요하다.
        assert!(!judge(reg, Path::new(r"C:\old\seal-timer.exe")).matches_current);
    }

    #[test]
    fn judge_rejects_foreign_command() {
        let exe = Path::new(r"C:\a\seal-timer.exe");
        let s = judge(Some(r#""C:\a\seal-timer.exe""#.into()), exe);
        assert!(s.registered);
        assert!(!s.matches_current, "--hidden이 없으면 같은 exe라도 다르다");
    }
}
