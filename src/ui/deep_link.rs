//! `kanseito://invite/<본문>` 딥 링크. 본문은 초대 `KANSEITO1.` 뒤의 base64url(패딩 없음) 그대로다.
//! URL은 믿지 않는다: 길이·문자·초대 해석을 모두 통과한 정규 초대만 관리 화면(`managed::open_invite`)의
//! 동의 단계로 넘기고, 나머지는 조용히 버린다(명령 실행·로그·출력 없음).
//! Windows: OS가 `"<exe>" "<url>"`로 새 프로세스를 띄운다(`from_args`). 이미 떠 있으면 단일 인스턴스 IPC로 넘긴다.
//! macOS: 번들 Info.plist의 `CFBundleURLTypes`로 등록되고 GPUI `on_open_urls`(`listen`)로 받는다.

use futures::StreamExt;
use futures::channel::mpsc::{Receiver, Sender, channel};
use std::ffi::OsString;
use std::sync::{LazyLock, Mutex};

const SCHEME: &str = "kanseito:";
/// 스킴·호스트는 대소문자를 무시하고 비교한다.
const PREFIX: &str = "kanseito://invite/";
/// URL 전체 상한: 접두 + 초대 본문 최대 2048 + 끝 `/`.
const MAX_URL: usize = PREFIX.len() + 2048 + 1;
/// UI가 아직 처리하지 않은 초대 수 상한(송신자 하나라 +1). 넘치면 버린다.
const QUEUE: usize = 4;

type Inbox = (Sender<String>, Option<Receiver<String>>);
static INBOX: LazyLock<Mutex<Inbox>> = LazyLock::new(|| {
    let (tx, rx) = channel(QUEUE);
    Mutex::new((tx, Some(rx)))
});

/// URL → 정규 초대 `KANSEITO1.<본문>`. 끝 `/` 하나만 허용하고 질의·조각·퍼센트 인코딩은 거부한다.
pub(crate) fn parse(url: &str) -> Option<String> {
    if url.len() > MAX_URL {
        return None;
    }
    let body = url
        .get(..PREFIX.len())
        .filter(|p| p.eq_ignore_ascii_case(PREFIX))
        .and(url.get(PREFIX.len()..))?;
    let ticket = format!("KANSEITO1.{}", body.strip_suffix('/').unwrap_or(body));
    kanseito::instance::valid_invite(&ticket).then_some(ticket)
}

/// 실행 인자가 딥 링크인가. `None` 일반 실행, `Some(None)` 딥 링크지만 거부, `Some(Some(초대))` 열 초대.
/// 등록 명령이 `"<exe>" "%1"`이라 URL은 항상 첫 인자다. 따옴표 주입으로 인자가 늘면 거부한다.
pub(crate) fn from_args(mut args: impl Iterator<Item = OsString>) -> Option<Option<String>> {
    let first = args.nth(1)?;
    let is_link = first
        .as_encoded_bytes()
        .get(..SCHEME.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(SCHEME.as_bytes()));
    if !is_link {
        return None;
    }
    Some(match (first.to_str(), args.next()) {
        (Some(url), None) => parse(url),
        _ => None,
    })
}

/// 검증된 초대를 UI 대기열에 넣는다(첫 실행 인자·단일 인스턴스 IPC·macOS 콜백). 가득 차면 버린다.
pub(crate) fn push(ticket: String) {
    if let Ok(mut q) = INBOX.lock() {
        let _ = q.0.try_send(ticket);
    }
}

/// OS가 여는 URL을 받는다(macOS; 다른 플랫폼은 호출되지 않는다).
/// `Application::run` 전에 불러야 콜드 런치 URL도 받는다. `init` 전에 온 것은 대기열에서 기다린다.
pub(crate) fn listen(app: &gpui::Application) {
    app.on_open_urls(|urls| {
        for ticket in urls.iter().take(QUEUE).filter_map(|u| parse(u)) {
            push(ticket);
        }
    });
}

/// 대기열을 관리 화면으로 연결한다. `managed::init` 뒤에 한 번 부른다(두 번째 호출은 무시).
pub(crate) fn init(cx: &mut gpui::App) {
    let Some(mut rx) = take_receiver() else {
        return;
    };
    cx.spawn(async move |cx| {
        while let Some(ticket) = rx.next().await {
            cx.update(|cx| super::window::managed::open_invite(ticket, cx));
        }
    })
    .detach();
}

fn take_receiver() -> Option<Receiver<String>> {
    INBOX.lock().ok()?.1.take()
}

/// Windows: 현재 사용자(HKCU)에 `kanseito:` 스킴을 이 실행 파일로 등록한다. 사용자가 명시적으로 고를 때만 부른다.
/// 격리 데이터 폴더(`KANSEITO_HOME`)·테스트에서는 거부한다(OS가 띄운 프로세스는 기본 폴더를 쓴다).
/// 오류 코드(호출 측 번역): `DEEP_LINK_ISOLATED`, `DEEP_LINK_EXE`, `DEEP_LINK_REGISTRY:<Win32 코드>`.
#[cfg(windows)]
pub(crate) fn register() -> Result<(), String> {
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    use windows::core::PCWSTR;

    const KEY: &str = r"Software\Classes\kanseito";
    if cfg!(test) || std::env::var_os("KANSEITO_HOME").is_some() {
        return Err("DEEP_LINK_ISOLATED".into());
    }
    let exe = std::env::current_exe().map_err(|_| "DEEP_LINK_EXE")?;
    let exe_w: Vec<u16> = exe.as_os_str().encode_wide().collect();
    // 따옴표는 명령 줄을 깨고, `%`는 셸 치환 대상이다.
    if !exe.is_absolute()
        || exe_w
            .iter()
            .any(|&c| c == u16::from(b'"') || c == u16::from(b'%'))
    {
        return Err("DEEP_LINK_EXE".into());
    }
    let wide = |s: &str| s.encode_utf16().chain(once(0)).collect::<Vec<u16>>();
    let command: Vec<u16> = "\""
        .encode_utf16()
        .chain(exe_w)
        .chain("\" \"%1\"".encode_utf16())
        .chain(once(0))
        .collect();
    let set = |key: &str, name: Option<&str>, value: &[u16]| {
        let (key, name) = (wide(key), name.map(wide));
        let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
        // SAFETY: 키·이름·값은 이 호출 동안 살아 있는 NUL 종료 UTF-16이고, 길이는 끝 NUL을 포함한 바이트 수다.
        // RegSetKeyValueW는 없는 하위 키를 만든다.
        let rc = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                name,
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                (value.len() * 2) as u32,
            )
        };
        if rc == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("DEEP_LINK_REGISTRY:{}", rc.0))
        }
    };
    // 명령을 먼저 쓴다: 중간에 실패해도 `URL Protocol` 표시가 없으면 스킴은 켜지지 않는다.
    set(&format!(r"{KEY}\shell\open\command"), None, &command)?;
    set(KEY, None, &wide("URL:Kanseito"))?;
    set(KEY, Some("URL Protocol"), &wide(""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};

    /// 형식만 맞춘 초대 본문(주소·지문·비밀·만료). 실제 서버는 없다.
    fn body() -> String {
        let json = serde_json::json!({
            "a": ["192.168.0.10:47100"],
            "p": STANDARD.encode([7u8; 32]),
            "s": STANDARD.encode([3u8; 32]),
            "e": 4_102_444_800i64,
        });
        URL_SAFE_NO_PAD.encode(json.to_string())
    }

    fn args(a: &[&str]) -> impl Iterator<Item = OsString> {
        let v: Vec<OsString> = a.iter().map(OsString::from).collect();
        v.into_iter()
    }

    #[test]
    fn parses_only_canonical_invite_urls() {
        let b = body();
        let want = Some(format!("KANSEITO1.{b}"));
        assert_eq!(parse(&format!("kanseito://invite/{b}")), want);
        assert_eq!(parse(&format!("KanSeiTo://INVITE/{b}")), want);
        assert_eq!(parse(&format!("kanseito://invite/{b}/")), want);
        for bad in [
            format!("kanseito://invite/{b}//"),
            format!("kanseito://invite/{b}?x=1"),
            format!("kanseito://invite/{b}#x"),
            format!("kanseito://invite/{b}%3D"),
            format!("kanseito://invite/ {b}"),
            format!("kanseito://invite/{b}\n"),
            format!("kanseito://invite//{b}"),
            format!("kanseito:///invite/{b}"),
            format!("kanseito:invite/{b}"),
            format!("kanseito://enroll/{b}"),
            format!("kanseito://invite/KANSEITO1.{b}"),
            format!("https://invite/{b}"),
            format!("kanseito://invite/{}", "A".repeat(2052)),
            "kanseito://invite/".into(),
            "kanseito://invite/AAAA".into(),
            "kanseito://invite/é".into(),
            String::new(),
        ] {
            assert_eq!(parse(&bad), None, "{bad:?}");
        }
    }

    #[test]
    fn launch_args_are_link_only_when_alone() {
        let b = body();
        let url = format!("kanseito://invite/{b}");
        assert_eq!(from_args(args(&["kanseito.exe"])), None);
        assert_eq!(from_args(args(&["kanseito.exe", "--hidden"])), None);
        assert_eq!(from_args(args(&["kanseito.exe", "list"])), None);
        assert_eq!(
            from_args(args(&["kanseito.exe", url.as_str()])),
            Some(Some(format!("KANSEITO1.{b}")))
        );
        assert_eq!(
            from_args(args(&["kanseito.exe", url.as_str(), "--hidden"])),
            Some(None)
        );
        assert_eq!(
            from_args(args(&["kanseito.exe", "KANSEITO:bogus"])),
            Some(None)
        );
    }

    #[test]
    fn queue_routes_validated_invites_and_drops_overflow() {
        let t = format!("KANSEITO1.{}", body());
        for _ in 0..QUEUE + 5 {
            push(t.clone());
        }
        let mut rx = take_receiver().expect("첫 수신기");
        assert!(take_receiver().is_none(), "init은 한 번만 연결된다");
        let mut got = 0;
        while let Ok(v) = rx.try_recv() {
            assert_eq!(v, t);
            got += 1;
        }
        assert_eq!(got, QUEUE + 1);
    }

    #[cfg(windows)]
    #[test]
    fn register_refuses_in_tests() {
        assert_eq!(register(), Err("DEEP_LINK_ISOLATED".into()));
    }
}
