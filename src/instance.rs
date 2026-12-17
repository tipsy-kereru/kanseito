//! 단일 인스턴스. 로컬 소켓이 받는 신호는 "창 보이기"(`show\n`) 하나뿐이다(결정 7 수정: 명령 IPC 없음).
//! 소켓 이름은 데이터 폴더 경로의 해시라 `SEAL_TIMER_HOME`이 다르면 서로 격리된다.

use futures::channel::mpsc::{Receiver, channel};
use interprocess::local_socket::{
    GenericNamespaced, ListenerOptions, Name, Stream, ToNsName, prelude::*,
};
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// 동시에 처리하는 연결 수. 넘으면 새 연결은 바로 닫는다.
const MAX_CONNS: usize = 8;
/// 신호 한 줄의 최대 바이트(`show\n` = 5).
const MAX_LINE: usize = 16;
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
    Ok(format!("seal-timer-{hex}.sock"))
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

/// 현재 `SEAL_TIMER_HOME`(또는 기본 폴더) 기준 `acquire_at`.
pub fn acquire(signal: bool) -> Result<Option<Receiver<()>>, String> {
    acquire_at(&crate::home()?, signal)
}

/// `Ok(Some(rx))` 첫 인스턴스("창 보이기" 수신기), `Ok(None)` 이미 실행 중(`signal`이면 창 보이기 신호 전달 성공),
/// `Err` 소켓을 얻지도 신호를 보내지도 못함(재시도 소진).
/// 서버 생성(bind)을 먼저 시도하므로 동시 실행에서도 정확히 하나만 서버가 된다.
pub fn acquire_at(home: &Path, signal: bool) -> Result<Option<Receiver<()>>, String> {
    let name = socket_name(home)?;
    #[cfg(target_os = "macos")]
    let _startup = mac_startup(home, &name).map_err(|e| e.to_string())?;
    let ns = ns_name(name)?;
    // 재실행한 쪽이 포그라운드 권한을 가진다. connect 전에 넘겨 기존 프로세스의 SetForegroundWindow와 경합하지 않게 한다.
    #[cfg(windows)]
    if signal {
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
            return Ok(Some(serve(listener)));
        }
        match Stream::connect(ns.clone()) {
            Ok(mut s) if signal => match s.write_all(b"show\n") {
                Ok(()) => return Ok(None),
                Err(e) => last_err = format!("write: {e}"),
            },
            Ok(_) => return Ok(None),
            Err(e) => last_err = format!("connect: {e}"),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("단일 인스턴스 확인 실패: {last_err}"))
}

/// 정확히 `show\n`을 제한 시간·길이 안에 받으면 true. `conn`은 논블로킹이어야 한다.
fn read_signal(mut conn: impl Read) -> bool {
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
            Err(_) => return false,
        }
    }
    &buf[..len] == b"show\n"
}

fn serve(listener: interprocess::local_socket::Listener) -> Receiver<()> {
    // 용량 1: 이미 "보이기" 요청이 대기 중이면 추가 요청은 버린다(UI 폭주 방지).
    let (tx, rx) = channel(0);
    let active = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
                active.fetch_sub(1, Ordering::SeqCst);
                continue; // conn drop = 연결 거부
            }
            let (mut tx, active) = (tx.clone(), active.clone());
            std::thread::spawn(move || {
                if conn.set_nonblocking(true).is_ok() && read_signal(conn) {
                    let _ = tx.try_send(());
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
        assert!(read_signal(Cursor::new(b"show\n".to_vec())));
        assert!(!read_signal(Cursor::new(b"show".to_vec())));
        assert!(!read_signal(Cursor::new(b"hide\n".to_vec())));
        assert!(!read_signal(Cursor::new(b"show\nshow\n".to_vec())));
        assert!(!read_signal(Cursor::new(vec![b'a'; 4096])));
        assert!(!read_signal(Cursor::new(Vec::new())));
    }
}
