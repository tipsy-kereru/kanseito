//! 단일 인스턴스. 로컬 소켓이 받는 줄은 "창 보이기"(`show\n`)와 검증된 초대 열기(`invite KANSEITO1.<본문>\n`)뿐이다
//! (결정 7 수정: 명령 IPC 없음). 초대는 동의 화면으로만 가고 어떤 명령도 실행하지 않는다.
//! 소켓 이름은 데이터 폴더 경로의 해시라 `KANSEITO_HOME`이 다르면 서로 격리된다.

use futures::channel::mpsc::{Receiver, channel};
use interprocess::local_socket::{
    GenericNamespaced, ListenerOptions, Name, Stream, ToNsName, prelude::*,
};
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 동시에 처리하는 연결 수. 넘으면 새 연결은 바로 닫는다.
const MAX_CONNS: usize = 8;
/// 초대 본문(base64url) 최대 길이. `network::link`의 초대 해석 한도와 같다.
const MAX_INVITE_BODY: usize = 2048;
const INVITE_PREFIX: &str = "KANSEITO1.";
const INVITE_TAG: &[u8] = b"invite ";
/// 신호 한 줄의 최대 바이트(`invite KANSEITO1.<2048>\n`).
const MAX_LINE: usize = INVITE_TAG.len() + INVITE_PREFIX.len() + MAX_INVITE_BODY + 1;
/// 연결당 읽기 제한 시간. 말 없는 클라이언트가 스레드를 오래 쥐지 못한다.
const READ_BUDGET: Duration = Duration::from_millis(500);

// shortcut: 소프트웨어 ACL 없음(같은 사용자 프로세스는 창 보이기만 유발 가능), 경로는 소문자 비교라
// 대소문자만 다른 두 폴더는 같은 소켓을 쓴다. 필요해지면 N5에서 ACL.
fn socket_name(home: &Path) -> Result<String, String> {
    let _ = std::fs::create_dir_all(home);
    let p = std::fs::canonicalize(home)
        .or_else(|_| std::path::absolute(home))
        .map_err(|e| format!("데이터 폴더 경로 오류: {e}"))?;
    let digest = Sha256::digest(p.to_string_lossy().to_lowercase().as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    Ok(format!("kanseito-{hex}.sock"))
}

fn ns_name(name: String) -> Result<Name<'static>, String> {
    name.to_ns_name::<GenericNamespaced>()
        .map_err(|e| format!("소켓 이름 오류: {e}"))
}

// macOS에서는 프로세스가 끝나도 /tmp의 소켓 파일이 남는다.
// 같은 홈의 동시 시작을 직렬화하고, 살아 있는 리스너는 절대 덮어쓰지 않는다.
#[cfg(target_os = "macos")]
fn mac_startup(home: &Path, name: &str) -> std::io::Result<std::fs::File> {
    use std::os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::UnixStream,
    };

    let dir = std::fs::File::open(home)?;
    dir.lock()?;
    let path = Path::new("/tmp").join(name);
    if let Ok(old) = path.symlink_metadata()
        && old.file_type().is_socket()
        && old.nlink() == 1
        && old.uid() == dir.metadata()?.uid()
        && UnixStream::connect(&path).is_err_and(|e| e.kind() == ErrorKind::ConnectionRefused)
        && let Ok(now) = path.symlink_metadata()
        && (now.dev(), now.ino()) == (old.dev(), old.ino())
    {
        std::fs::remove_file(path)?;
    }
    Ok(dir)
}

/// 앱(첫 인스턴스)이 떠 있는가. 연결만 하고 아무것도 보내지 않으므로 창은 뜨지 않는다.
pub fn is_running() -> bool {
    crate::home().is_ok_and(|h| connect_at(&h).is_ok())
}

/// `home`의 인스턴스 소켓에 연결(테스트·`is_running` 겸용).
pub fn connect_at(home: &Path) -> Result<Stream, String> {
    let name = socket_name(home)?;
    Stream::connect(ns_name(name)?).map_err(|e| e.to_string())
}

/// 이미 떠 있는 인스턴스에 보낼 말.
#[derive(Clone, Copy)]
pub enum Hello<'a> {
    /// 연결만 확인한다(창을 띄우지 않음).
    Quiet,
    /// `show\n`: 창 보이기.
    Show,
    /// `invite <초대>\n`: `valid_invite`를 통과한 정규 초대를 열고 창을 보인다.
    Invite(&'a str),
}

/// 정규 초대 문자열인가: `KANSEITO1.` + base64url(패딩 없음, 1~2048자) + 해석 가능한 초대.
/// 앞뒤 공백·다른 문자를 허용하지 않아 IPC·딥 링크에서 받은 값이 그대로 동의 화면에 간다.
pub fn valid_invite(t: &str) -> bool {
    t.strip_prefix(INVITE_PREFIX).is_some_and(|b| {
        (1..=MAX_INVITE_BODY).contains(&b.len())
            && b.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    }) && crate::network::link::server_identity(t).is_ok()
}

/// 현재 `KANSEITO_HOME`(또는 기본 폴더) 기준 `acquire_in`.
pub fn acquire(hello: Hello, on_invite: fn(String)) -> Result<Option<Receiver<()>>, String> {
    acquire_in(&crate::home()?, hello, on_invite)
}

/// 테스트용: 초대는 받지 않는다(`signal`이면 `Hello::Show`).
pub fn acquire_at(home: &Path, signal: bool) -> Result<Option<Receiver<()>>, String> {
    let hello = if signal { Hello::Show } else { Hello::Quiet };
    acquire_in(home, hello, |_| {})
}

/// `Ok(Some(rx))` 첫 인스턴스("창 보이기" 수신기, 받은 초대는 `on_invite`로), `Ok(None)` 이미 실행 중
/// (`hello` 전달 성공), `Err` 소켓을 얻지도 신호를 보내지도 못함(재시도 소진).
/// 서버 생성(bind)을 먼저 시도하므로 동시 실행에서도 정확히 하나만 서버가 된다.
pub fn acquire_in(
    home: &Path,
    hello: Hello,
    on_invite: fn(String),
) -> Result<Option<Receiver<()>>, String> {
    let line = match hello {
        Hello::Quiet => None,
        Hello::Show => Some(b"show\n".to_vec()),
        Hello::Invite(t) if valid_invite(t) => Some([INVITE_TAG, t.as_bytes(), b"\n"].concat()),
        Hello::Invite(_) => return Err("INVITE_INVALID".into()),
    };
    let name = socket_name(home)?;
    #[cfg(target_os = "macos")]
    let _startup = mac_startup(home, &name).map_err(|e| e.to_string())?;
    let ns = ns_name(name)?;
    // 재실행한 쪽이 포그라운드 권한을 가진다. connect 전에 넘겨 기존 프로세스의 SetForegroundWindow와 경합하지 않게 한다.
    #[cfg(windows)]
    if line.is_some() {
        // SAFETY: 인자 없는 Win32 호출.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                windows::Win32::UI::WindowsAndMessaging::ASFW_ANY,
            );
        }
    }
    let mut last_err = String::new();
    for _ in 0..20 {
        // 이미 실행 중이거나 일시 실패면 아래 connect 결과로 판단한다.
        if let Ok(listener) = ListenerOptions::new().name(ns.clone()).create_sync() {
            return Ok(Some(serve(listener, on_invite)));
        }
        match (Stream::connect(ns.clone()), &line) {
            (Ok(mut s), Some(line)) => match s.write_all(line) {
                Ok(()) => return Ok(None),
                Err(e) => last_err = format!("write: {e}"),
            },
            (Ok(_), None) => return Ok(None),
            (Err(e), _) => last_err = format!("connect: {e}"),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("단일 인스턴스 확인 실패: {last_err}"))
}

#[derive(Debug, PartialEq)]
enum Msg {
    Show,
    Invite(String),
}

/// 한 줄 전체가 정확히 `show\n` 또는 `invite <정규 초대>\n`일 때만 인정한다.
fn parse_line(line: &[u8]) -> Option<Msg> {
    if line == b"show\n" {
        return Some(Msg::Show);
    }
    let t = std::str::from_utf8(line.strip_prefix(INVITE_TAG)?.strip_suffix(b"\n")?).ok()?;
    valid_invite(t).then(|| Msg::Invite(t.to_owned()))
}

/// 제한 시간·길이 안에 받은 한 줄을 해석한다. `conn`은 논블로킹이어야 한다.
fn read_signal(mut conn: impl Read) -> Option<Msg> {
    let mut buf = [0u8; MAX_LINE];
    let mut len = 0;
    let deadline = Instant::now() + READ_BUDGET;
    while len < MAX_LINE && Instant::now() < deadline {
        match conn.read(&mut buf[len..]) {
            Ok(0) => break,
            Ok(n) => {
                len += n;
                if buf[..len].contains(&b'\n') {
                    break;
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    parse_line(&buf[..len])
}

fn serve(listener: interprocess::local_socket::Listener, on_invite: fn(String)) -> Receiver<()> {
    // 용량 1: 이미 "보이기" 요청이 대기 중이면 추가 요청은 버린다(UI 폭주 방지).
    // 송신자를 하나만 공유한다. futures mpsc는 clone마다 칸을 하나씩 더 주므로 연결마다 clone하면 대기열이 무한히 자란다.
    let (tx, rx) = channel(0);
    let tx = Arc::new(Mutex::new(tx));
    let active = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
                active.fetch_sub(1, Ordering::SeqCst);
                continue; // conn drop = 연결 거부
            }
            let (tx, active) = (tx.clone(), active.clone());
            std::thread::spawn(move || {
                let msg = conn
                    .set_nonblocking(true)
                    .ok()
                    .and_then(|()| read_signal(conn));
                if let Some(msg) = msg {
                    if let Msg::Invite(t) = msg {
                        on_invite(t); // 받는 쪽(UI)이 제한 길이 대기열로 넘침을 버린다.
                    }
                    if let Ok(mut tx) = tx.lock() {
                        let _ = tx.try_send(());
                    }
                }
                active.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_startup_only_reclaims_an_abandoned_socket() {
        use std::os::unix::{fs::symlink, net::UnixListener};
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let name = socket_name(home).unwrap();
        let path = Path::new("/tmp").join(&name);
        let bind = || mac_startup(home, &name).unwrap();
        let file = std::fs::File::create_new(&path).unwrap();
        drop(bind());
        assert!(path.is_file());
        drop(file);
        std::fs::remove_file(&path).unwrap();

        let target = home.join("target");
        drop(UnixListener::bind(&target).unwrap());
        symlink(&target, &path).unwrap();
        drop(bind());
        assert!(path.is_symlink() && target.exists());
        std::fs::remove_file(&path).unwrap();

        let live = UnixListener::bind(&path).unwrap();
        drop(bind());
        assert!(path.exists());
        drop(live);
        drop(bind());
        assert!(!path.exists());
    }

    #[test]
    fn only_exact_show_line_signals() {
        let read = |b: &[u8]| read_signal(Cursor::new(b.to_vec()));
        assert_eq!(read(b"show\n"), Some(Msg::Show));
        assert_eq!(read(b"show"), None);
        assert_eq!(read(b"hide\n"), None);
        assert_eq!(read(b"show\nshow\n"), None);
        assert_eq!(read(&[b'a'; 4096]), None);
        assert_eq!(read(b""), None);
    }

    /// 형식만 맞춘 초대(주소·지문·비밀·만료). 실제 서버는 없다.
    fn sample_invite() -> String {
        use base64::Engine;
        use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
        let json = serde_json::json!({
            "a": ["192.168.0.10:47100"],
            "p": STANDARD.encode([7u8; 32]),
            "s": STANDARD.encode([3u8; 32]),
            "e": 4_102_444_800i64,
        });
        format!(
            "{INVITE_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(json.to_string())
        )
    }

    #[test]
    fn invite_line_must_be_exact_and_canonical() {
        let t = sample_invite();
        assert!(valid_invite(&t));
        let line = |s: &str| [INVITE_TAG, s.as_bytes(), b"\n"].concat();
        let read = |b: Vec<u8>| read_signal(Cursor::new(b));
        assert_eq!(read(line(&t)), Some(Msg::Invite(t.clone())));
        for bad in [
            format!(" {t}"),
            format!("{t} "),
            format!("{t}="),
            format!("{t}\nshow"),
            t.replace("KANSEITO1.", "kanseito1."),
            "KANSEITO1.".into(),
            "KANSEITO1.AAAA".into(),
            format!("KANSEITO1.{}", "A".repeat(MAX_INVITE_BODY + 4)),
        ] {
            assert!(!valid_invite(&bad), "{bad}");
            assert_eq!(read(line(&bad)), None, "{bad}");
        }
        assert_eq!(read(line(&t)[..line(&t).len() - 1].to_vec()), None);
        assert_eq!(read([&b"INVITE "[..], t.as_bytes(), b"\n"].concat()), None);
    }

    #[test]
    fn invalid_invite_is_never_sent() {
        let dir = tempfile::tempdir().unwrap();
        assert!(acquire_in(dir.path(), Hello::Invite("KANSEITO1.x"), |_| {}).is_err());
    }

    #[test]
    fn invite_reaches_first_instance_and_shows() {
        use std::sync::mpsc;
        static GOT: Mutex<Option<mpsc::Sender<String>>> = Mutex::new(None);
        let (got_tx, got_rx) = mpsc::channel();
        *GOT.lock().unwrap() = Some(got_tx);
        let dir = tempfile::tempdir().unwrap();
        let on_invite: fn(String) = |t| {
            let _ = GOT.lock().unwrap().as_ref().unwrap().send(t);
        };
        let mut rx = acquire_in(dir.path(), Hello::Quiet, on_invite)
            .unwrap()
            .expect("서버");
        let t = sample_invite();
        assert!(
            acquire_in(dir.path(), Hello::Invite(&t), |_| {})
                .unwrap()
                .is_none()
        );
        assert_eq!(got_rx.recv_timeout(Duration::from_secs(2)).unwrap(), t);
        let deadline = Instant::now() + Duration::from_secs(2);
        while rx.try_recv().is_err() {
            assert!(Instant::now() < deadline, "창 보이기 신호 없음");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
