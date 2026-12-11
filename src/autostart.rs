//! 로그인 자동 시작 등록(`seal-timer autostart`). Windows는 `HKCU\...\Run` 값, macOS는 LaunchAgent plist다.
//! 등록은 사용자가 `autostart on|off`를 실행할 때만 바뀐다. 등록 명령은 현재 exe 절대 경로 + `--hidden`.
//! 기존 값이 seal-timer 형식(exe 이름 `seal-timer`, 인자 `--hidden` 하나)이 아니면 건드리지 않는다.

use std::path::Path;

use serde::Serialize;

/// Run 값 이름이자 LaunchAgent 식별자.
pub const NAME: &str = "seal-timer";

#[derive(Debug)]
pub enum Error {
    /// 입력이 잘못됨(exit 1).
    Input(String),
    /// 기존 상태 때문에 거부(exit 2): 다른 프로그램의 값, 알 수 없는 형식.
    Refused(String),
    /// OS/레지스트리 오류(exit 3).
    Failed(String),
}

/// 읽어 온 등록 값. `display`는 사람이 보는 원문, `argv`는 실행 인자로 나눈 것.
#[derive(Debug, PartialEq, Eq)]
pub struct Registered {
    pub display: String,
    pub argv: Vec<String>,
}

/// 등록 상태 보고. `command`가 없으면 미등록.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub registered: bool,
    pub command: Option<String>,
    /// 등록된 명령이 지금 실행 파일을 가리킨다. false면 경로가 바뀌었거나 다른 프로그램 값이다.
    pub matches_current: bool,
}

/// 등록 명령 줄. exe 경로에 공백이 있을 수 있으므로 항상 인용한다.
pub fn command_for(exe: &str) -> String {
    format!("\"{exe}\" --hidden")
}

/// 실행 파일 경로를 등록 값에 넣을 수 있는 형태로 검증·정규화한다(`\\?\` 접두어 제거).
pub fn exe_arg(exe: &Path) -> Result<String, Error> {
    if !exe.is_absolute() {
        return Err(Error::Input("실행 파일 경로는 절대 경로여야 함".into()));
    }
    let s = exe
        .to_str()
        .ok_or_else(|| Error::Input("UTF-8이 아닌 실행 파일 경로는 등록할 수 없음".into()))?;
    let s = match s.strip_prefix(r"\\?\") {
        Some(r) if !r.starts_with(r"UNC\") => r,
        _ => s,
    };
    if s.chars().any(|c| c == '"' || c.is_control()) {
        return Err(Error::Input(
            "실행 파일 경로에 큰따옴표·제어 문자를 쓸 수 없음".into(),
        ));
    }
    Ok(s.to_string())
}

/// 개발 빌드·임시 폴더에서 등록하면 경고할 문구(등록 자체는 막지 않는다).
pub fn location_warning(exe: &str, temp: &Path) -> Option<&'static str> {
    let norm = |s: &str| s.replace('/', "\\").to_ascii_lowercase();
    let e = norm(exe);
    let mut t = norm(&temp.to_string_lossy());
    if !t.ends_with('\\') {
        t.push('\\');
    }
    let build = e.contains("\\target\\debug\\") || e.contains("\\target\\release\\");
    (build || e.starts_with(&t)).then_some("실행 파일이 빌드·임시 위치에 있습니다. 설치 위치로 옮긴 뒤 다시 `autostart on`을 권장합니다.")
}

/// seal-timer가 만든 값인지: 실행 파일 이름이 `seal-timer`(.exe)이고 인자가 `--hidden` 하나뿐.
fn is_ours(argv: &[String]) -> bool {
    let [exe, flag] = argv else { return false };
    flag == "--hidden"
        && Path::new(exe)
            .file_name()
            .and_then(|f| f.to_str())
            .is_some_and(|f| {
                let f = f.to_ascii_lowercase();
                f == NAME || f == format!("{NAME}.exe")
            })
}

fn ensure_ours(reg: &Registered) -> Result<(), Error> {
    if is_ours(&reg.argv) {
        Ok(())
    } else {
        Err(Error::Refused(format!(
            "기존 {NAME} 값이 seal-timer 형식이 아니라 건드리지 않음: {}",
            reg.display
        )))
    }
}

/// 레지스트리·plist 값과 현재 exe를 비교해 상태를 만든다(순수 함수).
pub fn judge(reg: Option<Registered>, exe: &str) -> Status {
    let matches_current = reg.as_ref().is_some_and(|r| r.argv == [exe, "--hidden"]);
    Status {
        registered: reg.is_some(),
        command: reg.map(|r| r.display),
        matches_current,
    }
}

/// 현재 exe를 로그인 시 `--hidden`으로 실행하도록 등록(seal-timer 값이면 덮어쓴다).
pub fn on(exe: &Path) -> Result<(), Error> {
    let exe = exe_arg(exe)?;
    if let Some(reg) = platform::read()? {
        ensure_ours(&reg)?;
    }
    platform::write(&exe)
}

/// 등록 제거. 반환값 false는 원래 등록이 없었음(no-op).
pub fn off() -> Result<bool, Error> {
    match platform::read()? {
        Some(reg) => {
            ensure_ours(&reg)?;
            platform::delete()
        }
        None => Ok(false),
    }
}

pub fn status(exe: &Path) -> Result<Status, Error> {
    let exe = exe_arg(exe)?;
    Ok(judge(platform::read()?, &exe))
}

/// Windows 명령 줄을 실행 인자로 나눈다(우리가 쓰는 `"<exe>" --hidden` 형태와 따옴표 없는 값 모두).
#[cfg(any(windows, test))]
pub fn parse_cmdline(s: &str) -> Vec<String> {
    let s = s.trim_start();
    let (first, rest) = match s.strip_prefix('"') {
        Some(r) => match r.split_once('"') {
            Some((a, b)) => (a, b),
            None => (r, ""),
        },
        None => match s.split_once(char::is_whitespace) {
            Some((a, b)) => (a, b),
            None => (s, ""),
        },
    };
    let mut v = vec![first.to_string()];
    v.extend(rest.split_whitespace().map(str::to_string));
    v
}

#[cfg(any(target_os = "macos", test))]
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(any(target_os = "macos", test))]
fn unesc(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// LaunchAgent plist 본문. 인자는 `<exe>`, `--hidden`.
#[cfg(any(target_os = "macos", test))]
pub fn plist_xml(exe: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\"><dict>\n\
<key>Label</key><string>com.{NAME}</string>\n\
<key>ProgramArguments</key><array><string>{}</string><string>--hidden</string></array>\n\
<key>RunAtLoad</key><true/>\n\
</dict></plist>\n",
        esc(exe)
    )
}

/// plist의 `ProgramArguments` 배열 원소를 전부 읽는다. 형식이 깨졌으면 `None`.
#[cfg(any(target_os = "macos", test))]
pub fn plist_argv(xml: &str) -> Option<Vec<String>> {
    let after = xml.split_once("<key>ProgramArguments</key>")?.1;
    let mut rest = after
        .trim_start()
        .strip_prefix("<array>")?
        .split_once("</array>")?
        .0
        .trim();
    let mut out = Vec::new();
    while !rest.is_empty() {
        // <string>만 허용: 다른 요소·깨진 태그·남는 텍스트는 None(변조로 보고 등록 판정에서 제외).
        let (v, tail) = rest.strip_prefix("<string>")?.split_once("</string>")?;
        if v.contains('<') {
            return None;
        }
        out.push(unesc(v));
        rest = tail.trim_start();
    }
    Some(out)
}

#[cfg(windows)]
mod platform {
    use std::ffi::OsStr;
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE,
        REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW,
        RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::core::PCWSTR;

    use super::{Error, NAME, Registered, command_for, parse_cmdline};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(once(0)).collect()
    }

    fn fail(rc: WIN32_ERROR, what: &str) -> Error {
        Error::Failed(format!("레지스트리 {what} 실패(코드 {})", rc.0))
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

    /// Run 키를 연다. 없으면 `None`, `create`면 만든다(HKCU Run은 보통 있지만 없어도 된다).
    fn open(access: REG_SAM_FLAGS, create: bool) -> Result<Option<Key>, Error> {
        let mut h = HKEY(std::ptr::null_mut());
        let sub = wide(RUN);
        let rc = if create {
            // SAFETY: `sub`은 NUL 종료 UTF-16이고 `h`는 쓰기 가능한 출력 포인터다.
            unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(sub.as_ptr()),
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    access,
                    None,
                    &mut h,
                    None,
                )
            }
        } else {
            // SAFETY: 위와 같다.
            unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(sub.as_ptr()),
                    None,
                    access,
                    &mut h,
                )
            }
        };
        if !create && rc == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if rc != ERROR_SUCCESS {
            return Err(fail(rc, "키 열기"));
        }
        Ok(Some(Key(h)))
    }

    pub fn read() -> Result<Option<Registered>, Error> {
        let Some(key) = open(KEY_READ, false)? else {
            return Ok(None);
        };
        let name = wide(NAME);
        let mut ty = REG_VALUE_TYPE(0);
        let mut len: u32 = 0;
        // SAFETY: 데이터 포인터 없이 형식과 필요한 바이트 수만 받는다.
        let rc = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut ty),
                None,
                Some(&mut len),
            )
        };
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if rc != ERROR_SUCCESS {
            return Err(fail(rc, "읽기"));
        }
        if ty != REG_SZ && ty != REG_EXPAND_SZ {
            return Err(Error::Refused(format!(
                "Run의 {NAME} 값 형식이 알 수 없음(레지스트리 타입 {})",
                ty.0
            )));
        }
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        let mut got = len;
        // SAFETY: `buf`은 `got` 바이트 이상이다.
        let rc = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr().cast::<u8>()),
                Some(&mut got),
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(fail(rc, "읽기"));
        }
        buf.truncate(got as usize / 2);
        while buf.last() == Some(&0) {
            buf.pop();
        }
        let display = String::from_utf16_lossy(&buf);
        Ok(Some(Registered {
            argv: parse_cmdline(&display),
            display,
        }))
    }

    pub fn write(exe: &str) -> Result<(), Error> {
        let Some(key) = open(KEY_SET_VALUE, true)? else {
            return Err(Error::Failed("Run 키를 만들지 못함".into()));
        };
        let name = wide(NAME);
        // REG_SZ는 UTF-16LE + 끝 NUL 바이트열이다.
        let data: Vec<u8> = wide(&command_for(exe))
            .iter()
            .flat_map(|c| c.to_le_bytes())
            .collect();
        // SAFETY: 이름·데이터는 이 호출 동안 살아 있는 버퍼이고 `key`는 열린 핸들이다.
        let rc = unsafe { RegSetValueExW(key.0, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&data)) };
        if rc != ERROR_SUCCESS {
            return Err(fail(rc, "쓰기"));
        }
        Ok(())
    }

    pub fn delete() -> Result<bool, Error> {
        let Some(key) = open(KEY_SET_VALUE, false)? else {
            return Ok(false);
        };
        let name = wide(NAME);
        // SAFETY: `name`은 NUL 종료 UTF-16이고 `key`는 열린 핸들이다.
        let rc = unsafe { RegDeleteValueW(key.0, PCWSTR(name.as_ptr())) };
        match rc {
            ERROR_SUCCESS => Ok(true),
            ERROR_FILE_NOT_FOUND => Ok(false),
            _ => Err(fail(rc, "삭제")),
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::path::PathBuf;

    use super::{Error, NAME, Registered, plist_argv, plist_xml};

    fn plist() -> Result<PathBuf, Error> {
        let home = std::env::home_dir()
            .ok_or_else(|| Error::Failed("홈 디렉터리를 찾을 수 없음".into()))?;
        Ok(home.join(format!("Library/LaunchAgents/com.{NAME}.plist")))
    }

    pub fn read() -> Result<Option<Registered>, Error> {
        let p = plist()?;
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Error::Failed(format!("{}: {e}", p.display()))),
        };
        let argv = plist_argv(&text)
            .ok_or_else(|| Error::Refused("LaunchAgent plist 형식이 깨짐".into()))?;
        let display = argv
            .iter()
            .map(|a| format!("\"{a}\""))
            .collect::<Vec<_>>()
            .join(" ");
        Ok(Some(Registered { display, argv }))
    }

    pub fn write(exe: &str) -> Result<(), Error> {
        let p = plist()?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| Error::Failed(e.to_string()))?;
        }
        std::fs::write(&p, plist_xml(exe))
            .map_err(|e| Error::Failed(format!("{}: {e}", p.display())))
    }

    pub fn delete() -> Result<bool, Error> {
        match std::fs::remove_file(plist()?) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(Error::Failed(e.to_string())),
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::{Error, Registered};

    const MSG: &str = "이 OS는 자동 시작을 지원하지 않음";

    pub fn read() -> Result<Option<Registered>, Error> {
        Err(Error::Failed(MSG.into()))
    }

    pub fn write(_: &str) -> Result<(), Error> {
        Err(Error::Failed(MSG.into()))
    }

    pub fn delete() -> Result<bool, Error> {
        Err(Error::Failed(MSG.into()))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn reg(s: &str) -> Option<Registered> {
        Some(Registered {
            display: s.into(),
            argv: parse_cmdline(s),
        })
    }

    #[test]
    fn command_quotes_path_with_spaces() {
        assert_eq!(
            command_for(r"C:\Program Files\seal timer\seal-timer.exe"),
            r#""C:\Program Files\seal timer\seal-timer.exe" --hidden"#
        );
    }

    #[test]
    fn judge_off_when_nothing_registered() {
        let s = judge(None, r"C:\a\seal-timer.exe");
        assert_eq!(
            s,
            Status {
                registered: false,
                command: None,
                matches_current: false
            }
        );
    }

    #[test]
    fn judge_matches_only_same_exe_and_flag() {
        let exe = r"C:\a b\seal-timer.exe";
        assert!(judge(reg(&command_for(exe)), exe).matches_current);
        // 경로가 바뀌었으면 재등록이 필요하다.
        assert!(!judge(reg(&command_for(exe)), r"C:\old\seal-timer.exe").matches_current);
        // --hidden이 없거나 인자가 더 있으면 같은 exe라도 다르다.
        assert!(!judge(reg(&format!("\"{exe}\"")), exe).matches_current);
        assert!(!judge(reg(&format!("\"{exe}\" --hidden --x")), exe).matches_current);
    }

    #[test]
    fn status_json_keys_are_fixed() {
        let s = judge(
            reg(&command_for(r"C:\a\seal-timer.exe")),
            r"C:\a\seal-timer.exe",
        );
        let v = serde_json::to_value(&s).unwrap();
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["command", "matchesCurrent", "registered"]);
    }

    #[test]
    fn parse_cmdline_quoted_and_bare() {
        assert_eq!(
            parse_cmdline(r#""C:\a b\seal-timer.exe" --hidden"#),
            [r"C:\a b\seal-timer.exe", "--hidden"]
        );
        assert_eq!(
            parse_cmdline(r"C:\a\seal-timer.exe --hidden"),
            [r"C:\a\seal-timer.exe", "--hidden"]
        );
    }

    #[test]
    fn ownership_accepts_only_seal_timer_shape() {
        // `is_ours`는 `Path::file_name`으로 이름을 본다. 경로 구분자가 OS마다 달라 테스트 폴더도 OS 형식으로 쓴다.
        const DIR: &str = if cfg!(windows) { r"C:\x\" } else { "/x/" };
        let own = |s: &str| is_ours(&parse_cmdline(s));
        assert!(own(&format!(r#""{DIR}seal-timer.exe" --hidden"#)));
        assert!(own(&format!(r#""{DIR}SEAL-TIMER.EXE" --hidden"#)));
        assert!(
            !own(&format!(r#""{DIR}other.exe" --hidden"#)),
            "다른 프로그램"
        );
        assert!(!own(&format!(r#""{DIR}seal-timer.exe""#)), "--hidden 없음");
        assert!(
            !own(&format!(r#""{DIR}seal-timer.exe" --hidden --x"#)),
            "추가 인자"
        );
        // macOS 실행 파일은 확장자가 없다.
        #[cfg(not(windows))]
        assert!(own(r#""/x/seal-timer" --hidden"#));
        assert!(
            !own(r"C:\Program Files\seal-timer.exe --hidden"),
            "따옴표 없는 공백 경로"
        );
    }

    // `Path::is_absolute`는 OS 규칙을 따르므로(Windows `C:\`, Unix `/`) 경로 예시를 OS별로 둔다.
    #[cfg(windows)]
    #[test]
    fn exe_arg_validates_and_strips_verbatim_prefix() {
        assert_eq!(
            exe_arg(Path::new(r"\\?\C:\a\seal-timer.exe")).unwrap(),
            r"C:\a\seal-timer.exe"
        );
        assert!(exe_arg(Path::new(r"relative\seal-timer.exe")).is_err());
        assert!(exe_arg(Path::new("C:\\a\"b\\seal-timer.exe")).is_err());
        assert!(exe_arg(Path::new("C:\\a\u{7}\\seal-timer.exe")).is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn exe_arg_validates_unix_paths() {
        assert_eq!(
            exe_arg(Path::new("/a b/seal-timer")).unwrap(),
            "/a b/seal-timer"
        );
        assert!(exe_arg(Path::new("relative/seal-timer")).is_err());
        assert!(exe_arg(Path::new("/a\"b/seal-timer")).is_err());
        assert!(exe_arg(Path::new("/a\u{7}/seal-timer")).is_err());
    }

    #[test]
    fn location_warning_for_build_and_temp() {
        let temp = Path::new(r"C:\Users\u\AppData\Local\Temp");
        assert!(location_warning(r"D:\w\target\release\seal-timer.exe", temp).is_some());
        assert!(location_warning(r"D:\w\target/debug/seal-timer.exe", temp).is_some());
        assert!(
            location_warning(r"C:\Users\u\AppData\Local\Temp\x\seal-timer.exe", temp).is_some()
        );
        assert!(location_warning(r"C:\Users\u\AppData\Local\Temp2\seal-timer.exe", temp).is_none());
        assert!(location_warning(r"C:\Program Files\seal-timer\seal-timer.exe", temp).is_none());
    }

    #[test]
    fn plist_roundtrip_and_tamper_detection() {
        let exe = r"C:\a & <b>\seal-timer";
        let argv = plist_argv(&plist_xml(exe)).unwrap();
        assert_eq!(argv, [exe, "--hidden"]);
        assert!(
            judge(
                Some(Registered {
                    display: String::new(),
                    argv
                }),
                exe
            )
            .matches_current
        );

        // --hidden이 빠진 변조 plist는 일치하지 않는다.
        let no_flag = plist_xml(exe).replace("<string>--hidden</string>", "");
        assert_eq!(plist_argv(&no_flag).unwrap(), [exe]);
        // 추가 인자는 실제 배열 그대로 보인다.
        let extra = plist_xml(exe).replace(
            "<string>--hidden</string>",
            "<string>--hidden</string><string>--evil</string>",
        );
        assert_eq!(plist_argv(&extra).unwrap().len(), 3);
        // ProgramArguments가 없거나 배열이 깨지면 오류.
        assert!(plist_argv("<plist><dict></dict></plist>").is_none());
        assert!(plist_argv("<key>ProgramArguments</key><string>x</string>").is_none());
    }

    #[test]
    fn plist_argv_rejects_non_string_and_broken_elements() {
        let arr = |body: &str| format!("<key>ProgramArguments</key><array>{body}</array>");
        // 비-string 요소가 섞이면 전체를 거부한다.
        assert!(
            plist_argv(&arr(
                "<string>a</string><integer>1</integer><string>--hidden</string>"
            ))
            .is_none()
        );
        // 깨진 태그·남는 텍스트·중첩 태그.
        assert!(plist_argv(&arr("<string>a</string")).is_none());
        assert!(plist_argv(&arr("<string>a</string>junk")).is_none());
        assert!(plist_argv(&arr("<string>a<string>b</string>")).is_none());
        // 정상 배열(공백 포함)은 그대로 읽는다.
        assert_eq!(
            plist_argv(&arr(
                "\n  <string>a</string>\n  <string>--hidden</string>\n"
            ))
            .unwrap(),
            ["a", "--hidden"]
        );
    }
}
