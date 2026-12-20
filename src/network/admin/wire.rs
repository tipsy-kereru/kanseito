//! 관리 채널 전송. Windows는 원격 거부·소유자 전용 ACL named pipe, macOS는 0700 폴더의 0600 Unix socket과
//! 양쪽 peer uid 확인. TCP 대체 경로는 없다.
//!
//! 상호 인증(연결당 요청 한 건): C→S `nonce_c‖profile` · S→C `nonce_s‖HMAC(K,server…)` ·
//! 클라이언트가 서버 증명을 확인한 뒤에만 C→S `HMAC(K,client…‖요청)‖요청` · S→C `HMAC(K,response…‖응답)‖응답`.
//! K는 프로필별 32바이트 키로 `secret::seal`(OS 키)로 봉인해 `admin/profiles/<이름>.key`에 둔다.
//! 기한: 읽기는 양쪽 모두 기한을 지킨다. Windows 쓰기는 블로킹이라 상대가 읽어야 끝난다(같은 계정만 접속 가능).
//! 공유 계정 한계: 같은 OS 계정의 프로세스는 모든 프로필 키를 열 수 있다. 봇 격리는 별도 OS 계정이 필요하다.

use crate::network::secret;
use hmac::{Hmac, Mac};
use interprocess::local_socket::{Listener, ListenerOptions, Name, Stream, prelude::*};
use rand::RngCore;
use rand::rngs::OsRng;
use serde_json::{Value, json};
use std::io::{ErrorKind, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

type HmacSha = Hmac<sha2::Sha256>;
pub type Handler = Arc<dyn Fn(&str, Value) -> Result<Value, String> + Send + Sync>;

/// 요청 본문 상한.
pub const MAX_REQUEST: usize = 64 * 1024;
/// 응답 본문 상한. 넘으면 서버가 TOO_LARGE로 바꾼다.
const MAX_RESPONSE: usize = 4 * 1024 * 1024;
/// 동시 연결 상한. 넘으면 새 연결은 바로 닫는다.
const MAX_CONNS: usize = 8;
/// 인사·요청 수신 제한(느린 클라이언트가 스레드를 오래 쥐지 못함).
const HANDSHAKE_BUDGET: Duration = Duration::from_secs(5);
const WRITE_BUDGET: Duration = Duration::from_secs(5);
/// 클라이언트가 응답을 기다리는 최대 시간.
const CALL_BUDGET: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(2);
const NONCE: usize = 32;
const TAG: usize = 32;
const KEY: usize = 32;
const MAX_PROFILE: usize = 32;

/// 클라이언트 실패: 코드(종료 코드·JSON용)와 stderr 진단.
pub struct Fail {
    pub code: &'static str,
    pub diag: String,
}

fn fail(code: &'static str, diag: impl ToString) -> Fail {
    Fail {
        code,
        diag: diag.to_string(),
    }
}

/// 프로필 이름: 소문자·숫자로 시작, 소문자·숫자·`-`·`_`, 최대 32자(파일 이름으로 쓴다).
pub fn valid_profile(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=MAX_PROFILE).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

/// handler 오류 코드 정리. 형식이 아니면 INTERNAL(서버 내부 문구가 밖으로 새지 않게).
pub fn code(s: &str) -> &str {
    let ok = (1..=48).contains(&s.len())
        && s.as_bytes()[0].is_ascii_uppercase()
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    if ok { s } else { "INTERNAL" }
}

// ───── 자격(프로필 키) ─────

fn purpose(name: &str) -> String {
    format!("admin-profile:{name}")
}

fn profiles_dir(home: &Path) -> PathBuf {
    home.join("admin").join("profiles")
}

fn key_path(home: &Path, name: &str) -> PathBuf {
    profiles_dir(home).join(format!("{name}.key"))
}

/// 폴더를 만들고 unix에서는 0700으로 맞춘다.
fn private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("폴더 생성 실패 {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("권한 설정 실패 {}: {e}", dir.display()))?;
    }
    Ok(())
}

/// GUI 전용: 프로필 키를 새로 만들어 교체한다. 이전 키로는 즉시 인증되지 않는다.
pub fn issue(home: &Path, name: &str) -> Result<(), String> {
    if !valid_profile(name) {
        return Err(format!("프로필 이름 형식 오류: {name:?}"));
    }
    let dir = profiles_dir(home);
    private_dir(&home.join("admin"))?;
    private_dir(&dir)?;
    let mut key = [0u8; KEY];
    OsRng.fill_bytes(&mut key);
    let sealed = secret::seal(home, &purpose(name), &key)?;
    key.fill(0);
    let tmp = dir.join(format!(".{name}.{:016x}.tmp", OsRng.next_u64()));
    let written =
        write_new(&tmp, &sealed).and_then(|()| std::fs::rename(&tmp, key_path(home, name)));
    if let Err(e) = written {
        // 실패한 임시 파일만 지운다. 지우기 실패는 원래 오류와 함께 알린다.
        let cleanup = match std::fs::remove_file(&tmp) {
            Err(c) if c.kind() != ErrorKind::NotFound => format!(" (임시 파일 삭제 실패: {c})"),
            _ => String::new(),
        };
        return Err(format!("프로필 자격 저장 실패: {e}{cleanup}"));
    }
    Ok(())
}

fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// GUI 전용: 프로필 키를 폐기한다. 없으면 변경 없이 성공. 다음 요청(구독 포함)부터 거부된다.
pub fn revoke(home: &Path, name: &str) -> Result<(), String> {
    if !valid_profile(name) {
        return Err(format!("프로필 이름 형식 오류: {name:?}"));
    }
    match std::fs::remove_file(key_path(home, name)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(format!("프로필 자격 폐기 실패: {e}")),
        _ => Ok(()),
    }
}

/// `Ok(None)`: 발급된 키 없음. CLI는 승인 창이나 키 생성 락을 기다리지 않는다.
fn load_key(home: &Path, name: &str, client: bool) -> Result<Option<[u8; KEY]>, Fail> {
    let sealed = match std::fs::read(key_path(home, name)) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(fail(
                "CREDENTIAL_UNREADABLE",
                format!("프로필 자격 읽기 실패: {e}"),
            ));
        }
    };
    let purpose = purpose(name);
    let plain = if client {
        secret::open_non_interactive(home, &purpose, &sealed).map_err(|err| match err {
            secret::OpenError::KeyUnavailable => fail("KEY_UNAVAILABLE", ""),
            secret::OpenError::DecryptFailed => {
                fail("CREDENTIAL_UNREADABLE", "프로필 자격 복호화 실패")
            }
        })?
    } else {
        secret::open(home, &purpose, &sealed).map_err(|e| fail("CREDENTIAL_UNREADABLE", e))?
    };
    <[u8; KEY]>::try_from(plain.as_slice())
        .map(Some)
        .map_err(|_| fail("CREDENTIAL_UNREADABLE", "프로필 자격 길이 오류"))
}

fn mac(key: &[u8; KEY], label: &[u8], name: &str, nc: &[u8], ns: &[u8], body: &[u8]) -> HmacSha {
    let mut m = <HmacSha as Mac>::new_from_slice(key).expect("HMAC은 모든 키 길이를 받는다");
    // 라벨·이름은 NUL로 끝나고 nonce는 고정 길이라 경계가 모호하지 않다.
    // `seal-admin/v1/`은 이전 이름의 프로토콜 도메인 라벨이며 와이어 호환을 위해 유지한다.
    for part in [
        b"seal-admin/v1/".as_slice(),
        label,
        b"\0",
        name.as_bytes(),
        b"\0",
        nc,
        ns,
        body,
    ] {
        m.update(part);
    }
    m
}

// ───── 엔드포인트 ─────

#[cfg(windows)]
fn endpoint(home: &Path) -> Result<Name<'static>, String> {
    use interprocess::local_socket::GenericNamespaced;
    use sha2::{Digest, Sha256};
    let p = std::fs::canonicalize(home)
        .or_else(|_| std::path::absolute(home))
        .map_err(|e| format!("데이터 폴더 경로 오류: {e}"))?;
    let digest = Sha256::digest(p.to_string_lossy().to_lowercase().as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("kanseito-admin-{hex}")
        .to_ns_name::<GenericNamespaced>()
        .map_err(|e| format!("파이프 이름 오류: {e}"))
}

#[cfg(unix)]
fn sock_path(home: &Path) -> PathBuf {
    home.join("admin").join("admin.sock")
}

#[cfg(unix)]
fn endpoint(home: &Path) -> Result<Name<'static>, String> {
    use interprocess::local_socket::GenericFilePath;
    let p = sock_path(home);
    // sockaddr_un.sun_path는 macOS에서 104바이트.
    if p.as_os_str().len() >= 104 {
        return Err(format!("소켓 경로가 너무 김: {}", p.display()));
    }
    p.to_fs_name::<GenericFilePath>()
        .map_err(|e| format!("소켓 이름 오류: {e}"))
}

/// 현재 사용자 SID에게만 모든 권한, 네트워크 로그온은 명시 거부, 상속 차단.
#[cfg(windows)]
fn owner_only() -> Result<interprocess::os::windows::security_descriptor::SecurityDescriptor, String>
{
    use interprocess::os::windows::security_descriptor::{
        AsSecurityDescriptorExt, BorrowedSecurityDescriptor,
    };
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, PSECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let last = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    // SAFETY: 각 호출의 출력 버퍼·핸들은 여기서 만들고 반환 전에 해제한다.
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(last("OpenProcessToken"));
        }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        // u64 버퍼로 TOKEN_USER 정렬을 맞춘다.
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len);
        let got = (ok != 0)
            .then_some(())
            .ok_or_else(|| last("GetTokenInformation"));
        CloseHandle(token);
        got?;
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut wide = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut wide) == 0 {
            return Err(last("ConvertSidToStringSidW"));
        }
        let n = (0..).take_while(|&i| *wide.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(wide, n));
        LocalFree(wide.cast());
        let sddl: Vec<u16> = format!("D:P(D;;GA;;;NU)(A;;GA;;;{sid})")
            .encode_utf16()
            .chain([0])
            .collect();
        let mut psd: PSECURITY_DESCRIPTOR = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut psd,
            null_mut(),
        ) == 0
        {
            return Err(last("ConvertStringSecurityDescriptorToSecurityDescriptorW"));
        }
        let owned = BorrowedSecurityDescriptor::from_ptr(psd).to_owned_sd();
        LocalFree(psd);
        owned.map_err(|e| format!("보안 설명자 복사 실패: {e}"))
    }
}

#[cfg(windows)]
/// 두 번째 값은 unix의 잠금 파일: 살아 있는 동안만 소켓을 소유한다(죽은 소켓 파일 회수용).
fn listen(home: &Path) -> Result<(Listener, Option<std::fs::File>), String> {
    use interprocess::os::windows::local_socket::ListenerOptionsExt;
    // 첫 인스턴스 플래그와 원격 거부는 interprocess 기본값이다. 이미 있으면 실패한다(이름 점유 방지).
    let l = ListenerOptions::new()
        .name(endpoint(home)?)
        .security_descriptor(owner_only()?)
        .create_sync()
        .map_err(|e| format!("관리 채널을 열 수 없음(이미 실행 중이거나 이름이 점유됨): {e}"))?;
    Ok((l, None))
}

#[cfg(unix)]
/// 두 번째 값은 unix의 잠금 파일: 살아 있는 동안만 소켓을 소유한다(죽은 소켓 파일 회수용).
fn listen(home: &Path) -> Result<(Listener, Option<std::fs::File>), String> {
    use std::os::unix::fs::PermissionsExt;
    let dir = home.join("admin");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("admin.lock"))
        .map_err(|e| format!("관리 채널 잠금 파일 오류: {e}"))?;
    lock.try_lock()
        .map_err(|e| format!("관리 채널이 이미 실행 중: {e}"))?;
    // 잠금을 가졌으므로 남은 소켓은 죽은 서버의 것이다.
    match std::fs::remove_file(sock_path(home)) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            return Err(format!("이전 소켓 삭제 실패: {e}"));
        }
        _ => {}
    }
    // interprocess의 mode()는 macOS에서 Unsupported다. 0700 폴더가 bind~chmod 사이를 막는다.
    let l = ListenerOptions::new()
        .name(endpoint(home)?)
        .create_sync()
        .map_err(|e| format!("관리 채널을 열 수 없음: {e}"))?;
    std::fs::set_permissions(sock_path(home), std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("소켓 권한 설정 실패: {e}"))?;
    Ok((l, Some(lock)))
}

/// 상대 프로세스가 같은 실효 uid인지(unix). Windows는 파이프 ACL이 같은 역할을 한다.
#[cfg(unix)]
fn same_user(s: &Stream) -> Result<(), String> {
    let peer = s
        .peer_creds()
        .map_err(|e| format!("peer 확인 실패: {e}"))?
        .euid();
    // SAFETY: 인자 없는 libc 호출.
    let me = unsafe { libc::geteuid() };
    match peer == Some(me) {
        true => Ok(()),
        false => Err(format!("다른 사용자 프로세스(uid {peer:?})")),
    }
}

#[cfg(windows)]
fn same_user(_: &Stream) -> Result<(), String> {
    Ok(())
}

// ───── 프레임(4바이트 BE 길이 + 본문), 기한 있는 읽기 ─────

/// unix는 논블로킹 읽기로 기한을 지킨다. Windows는 블로킹을 유지한다: interprocess가 PIPE_NOWAIT의
/// "데이터 없음"(ERROR_NO_DATA)을 EOF로 바꿔 끊김과 구분할 수 없어서 `wait_readable`로 대신 기다린다.
fn prepare(s: &Stream) -> std::io::Result<()> {
    #[cfg(unix)]
    s.set_nonblocking(true)?;
    #[cfg(windows)]
    let _ = s;
    Ok(())
}

/// 읽을 바이트가 생길 때까지 기한 안에서 기다린다. 끊긴 파이프는 EOF.
#[cfg(windows)]
fn wait_readable(s: &Stream, deadline: Instant) -> std::io::Result<()> {
    use std::os::windows::io::{AsHandle, AsRawHandle};
    use windows_sys::Win32::Foundation::ERROR_BROKEN_PIPE;
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;
    let Stream::NamedPipe(np) = s;
    let h = np.inner().as_handle().as_raw_handle();
    loop {
        let mut avail = 0u32;
        let null = std::ptr::null_mut();
        // SAFETY: `s`가 빌린 살아 있는 파이프 핸들, 출력은 지역 변수 하나뿐이다.
        if unsafe { PeekNamedPipe(h, null, 0, null.cast(), &mut avail, null.cast()) } == 0 {
            let e = std::io::Error::last_os_error();
            return Err(match e.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
                true => ErrorKind::UnexpectedEof.into(),
                false => e,
            });
        }
        if avail > 0 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ErrorKind::TimedOut.into());
        }
        std::thread::sleep(POLL);
    }
}

fn read_full(s: &mut Stream, buf: &mut [u8], deadline: Instant) -> std::io::Result<()> {
    let mut off = 0;
    while off < buf.len() {
        #[cfg(windows)]
        wait_readable(s, deadline)?;
        match s.read(&mut buf[off..]) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => off += n,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(ErrorKind::TimedOut.into());
                }
                std::thread::sleep(POLL);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn write_full(s: &mut Stream, buf: &[u8], deadline: Instant) -> std::io::Result<()> {
    let mut off = 0;
    while off < buf.len() {
        match s.write(&buf[off..]) {
            Ok(n) if n > 0 => off += n,
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
        if off < buf.len() {
            if Instant::now() >= deadline {
                return Err(ErrorKind::TimedOut.into());
            }
            std::thread::sleep(POLL);
        }
    }
    Ok(())
}

fn read_frame(s: &mut Stream, max: usize, deadline: Instant) -> std::io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    read_full(s, &mut len, deadline)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > max {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "프레임 크기 초과",
        ));
    }
    let mut buf = vec![0u8; len];
    read_full(s, &mut buf, deadline)?;
    Ok(buf)
}

fn write_frame(s: &mut Stream, parts: &[&[u8]], deadline: Instant) -> std::io::Result<()> {
    let len: usize = parts.iter().map(|p| p.len()).sum();
    let len = u32::try_from(len)
        .map_err(|_| std::io::Error::new(ErrorKind::InvalidData, "프레임 크기 초과"))?;
    let mut buf = Vec::with_capacity(4 + len as usize);
    buf.extend_from_slice(&len.to_be_bytes());
    for p in parts {
        buf.extend_from_slice(p);
    }
    write_full(s, &buf, deadline)
}

// ───── 서버 ─────

// The unstarted closure also owns the permit: a failed spawn returns the slot on drop.
fn admit(slots: Arc<Semaphore>, task: impl FnOnce()) -> Option<impl FnOnce()> {
    let permit = slots.try_acquire_owned().ok()?;
    Some(move || {
        let _permit = permit;
        task();
    })
}

/// 관리 채널을 열고(bind) 반환한다. 연결마다 별도 스레드에서 인증 후 `handler(프로필, 요청)`을 부른다.
pub fn serve(home: &Path, handler: Handler) -> Result<(), String> {
    private_dir(&home.join("admin"))?;
    let (listener, guard) = listen(home)?;
    let home = home.to_path_buf();
    std::thread::Builder::new()
        .name("kanseito-admin".into())
        .spawn(move || {
            let _guard = guard;
            let slots = Arc::new(Semaphore::new(MAX_CONNS));
            for conn in listener.incoming() {
                let conn = match conn {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("관리 채널 연결 수락 실패: {e}");
                        std::thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                };
                let (home, handler) = (home.clone(), handler.clone());
                let Some(task) = admit(slots.clone(), move || {
                    if let Err(e) = session(conn, &home, &handler) {
                        eprintln!("관리 채널 요청 종료: {e}");
                    }
                }) else {
                    continue;
                };
                if let Err(e) = std::thread::Builder::new()
                    .name("kanseito-admin-conn".into())
                    .spawn(task)
                {
                    eprintln!("관리 채널 스레드 생성 실패: {e}");
                }
            }
        })
        .map_err(|e| format!("관리 채널 스레드 생성 실패: {e}"))?;
    Ok(())
}

fn session(mut conn: Stream, home: &Path, handler: &Handler) -> Result<(), String> {
    prepare(&conn).map_err(|e| e.to_string())?;
    same_user(&conn)?;
    let deadline = Instant::now() + HANDSHAKE_BUDGET;
    let hello =
        read_frame(&mut conn, NONCE + MAX_PROFILE, deadline).map_err(|e| format!("인사: {e}"))?;
    let (nc, name) = hello.split_at(hello.len().min(NONCE));
    let name = std::str::from_utf8(name)
        .ok()
        .filter(|n| nc.len() == NONCE && valid_profile(n))
        .ok_or("인사 형식 오류")?;
    // 없는 프로필도 같은 흐름(무작위 키)으로 처리해 클라이언트 쪽에서 똑같이 실패하게 한다.
    let key = match load_key(home, name, false) {
        Ok(Some(k)) => k,
        Ok(None) => random_key(),
        Err(e) => {
            eprintln!("프로필 {name} 자격을 열 수 없음: {}", e.diag);
            random_key()
        }
    };
    let mut ns = [0u8; NONCE];
    OsRng.fill_bytes(&mut ns);
    let proof = mac(&key, b"server", name, nc, &ns, &[])
        .finalize()
        .into_bytes();
    write_frame(&mut conn, &[&ns, &proof], Instant::now() + WRITE_BUDGET)
        .map_err(|e| e.to_string())?;
    let msg =
        read_frame(&mut conn, TAG + MAX_REQUEST, deadline).map_err(|e| format!("요청: {e}"))?;
    if msg.len() < TAG {
        return Err("요청 형식 오류".into());
    }
    let (tag, body) = msg.split_at(TAG);
    mac(&key, b"client", name, nc, &ns, body)
        .verify_slice(tag)
        .map_err(|_| format!("프로필 {name} 인증 실패"))?;
    let reply = match parse_request(body) {
        Ok(req) => match catch_unwind(AssertUnwindSafe(|| handler(name, req))) {
            Ok(Ok(data)) => json!({"ok": true, "data": data}),
            Ok(Err(c)) => json!({"ok": false, "code": code(&c)}),
            Err(_) => json!({"ok": false, "code": "INTERNAL"}),
        },
        Err(c) => json!({"ok": false, "code": c}),
    };
    let mut out = serde_json::to_vec(&reply).map_err(|e| e.to_string())?;
    if out.len() > MAX_RESPONSE {
        out = br#"{"ok":false,"code":"TOO_LARGE"}"#.to_vec();
    }
    let tag = mac(&key, b"response", name, nc, &ns, &out)
        .finalize()
        .into_bytes();
    write_frame(&mut conn, &[&tag, &out], Instant::now() + WRITE_BUDGET).map_err(|e| e.to_string())
}

fn random_key() -> [u8; KEY] {
    let mut k = [0u8; KEY];
    OsRng.fill_bytes(&mut k);
    k
}

/// 서버 쪽 재검사: CLI가 아닌 클라이언트가 보낸 요청도 같은 허용 목록을 통과해야 한다.
fn parse_request(body: &[u8]) -> Result<Value, &'static str> {
    let v: Value = serde_json::from_slice(body).map_err(|_| "INVALID_INPUT")?;
    let m = v.as_object().ok_or("INVALID_INPUT")?;
    super::args::check(m).map_err(|_| "INVALID_INPUT")?;
    Ok(v)
}

// ───── 클라이언트 ─────

/// 요청 한 건을 보내고 원시 data를 받는다. 서버 신원을 확인하기 전에는 요청을 보내지 않는다.
pub fn call(home: &Path, profile: &str, req: &Value) -> Result<Value, Fail> {
    let key = load_key(home, profile, true)?.ok_or_else(|| {
        fail(
            "NO_CREDENTIAL",
            format!("프로필 {profile:?}의 자격 파일 없음"),
        )
    })?;
    let body = serde_json::to_vec(req).map_err(|e| fail("INVALID_INPUT", e))?;
    if body.len() > MAX_REQUEST {
        return Err(fail(
            "TOO_LARGE",
            format!("요청 {}바이트 > {MAX_REQUEST}", body.len()),
        ));
    }
    let name = endpoint(home).map_err(|e| fail("SERVER_UNAVAILABLE", e))?;
    let mut conn = Stream::connect(name).map_err(|e| fail("SERVER_UNAVAILABLE", e))?;
    prepare(&conn).map_err(|e| fail("SERVER_UNAVAILABLE", e))?;
    same_user(&conn).map_err(|e| fail("UNAUTHENTICATED", e))?;
    let io = |e: std::io::Error| match e.kind() {
        ErrorKind::TimedOut => fail("TIMEOUT", e),
        _ => fail("SERVER_UNAVAILABLE", e),
    };
    let deadline = Instant::now() + HANDSHAKE_BUDGET;
    let mut nc = [0u8; NONCE];
    OsRng.fill_bytes(&mut nc);
    write_frame(&mut conn, &[&nc, profile.as_bytes()], deadline).map_err(io)?;
    let r = read_frame(&mut conn, NONCE + TAG, deadline).map_err(io)?;
    if r.len() != NONCE + TAG {
        return Err(fail("PROTOCOL", "서버 증명 길이 오류"));
    }
    let (ns, proof) = r.split_at(NONCE);
    mac(&key, b"server", profile, &nc, ns, &[])
        .verify_slice(proof)
        .map_err(|_| {
            fail(
                "UNAUTHENTICATED",
                "서버 증명 불일치(자격 폐기·교체 또는 다른 서버)",
            )
        })?;
    let tag = mac(&key, b"client", profile, &nc, ns, &body)
        .finalize()
        .into_bytes();
    write_frame(&mut conn, &[&tag, &body], Instant::now() + WRITE_BUDGET).map_err(io)?;
    let resp =
        read_frame(&mut conn, TAG + MAX_RESPONSE, Instant::now() + CALL_BUDGET).map_err(io)?;
    if resp.len() < TAG {
        return Err(fail("PROTOCOL", "응답 형식 오류"));
    }
    let (tag, out) = resp.split_at(TAG);
    mac(&key, b"response", profile, &nc, ns, out)
        .verify_slice(tag)
        .map_err(|_| fail("PROTOCOL", "응답 무결성 확인 실패"))?;
    let v: Value = serde_json::from_slice(out).map_err(|e| fail("PROTOCOL", e))?;
    match (
        v.get("ok").and_then(Value::as_bool),
        v.get("code").and_then(Value::as_str),
    ) {
        (Some(true), _) => Ok(v.get("data").cloned().unwrap_or(Value::Null)),
        (Some(false), Some(c)) => Err(Fail {
            code: known(code(c)),
            diag: String::new(),
        }),
        _ => Err(fail("PROTOCOL", "응답 형식 오류")),
    }
}

/// `Fail.code`는 정적 문자열이라 알려진 코드는 그대로, 나머지는 서버 거부로 묶는다.
fn known(c: &str) -> &'static str {
    super::CODES
        .iter()
        .map(|(k, ..)| *k)
        .find(|k| *k == c)
        .unwrap_or("REJECTED")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn echo() -> Handler {
        Arc::new(|who: &str, req: Value| match req["op"].as_str() {
            Some("status") => Ok(json!({"who": who, "req": req})),
            Some("device.list") => Err("FORBIDDEN".into()),
            Some("device.show") => Err("secret path C:\\x leaked".into()),
            Some("audit.list") => panic!("handler bug"),
            Some("events.list") => Ok(json!({"big": "x".repeat(MAX_RESPONSE)})),
            _ => Err("NOT_FOUND".into()),
        })
    }

    fn op(o: &str) -> Value {
        json!({ "op": o })
    }

    #[test]
    fn profile_names_are_file_safe() {
        for ok in ["dinner", "a", "bot-1_x", &"a".repeat(32)] {
            assert!(valid_profile(ok), "{ok}");
        }
        for bad in [
            "",
            "Dinner",
            "-a",
            "../x",
            "a/b",
            "a.b",
            "a b",
            &"a".repeat(33),
            "한글",
        ] {
            assert!(!valid_profile(bad), "{bad}");
        }
        let h = home();
        assert!(issue(h.path(), "../evil").is_err());
        assert!(revoke(h.path(), "a\\b").is_err());
    }

    #[test]
    fn codes_are_sanitized() {
        assert_eq!(code("STALE_VERSION"), "STALE_VERSION");
        assert_eq!(code("forbidden"), "INTERNAL");
        assert_eq!(code("FORBIDDEN: C:\\Users\\x"), "INTERNAL");
        assert_eq!(code(""), "INTERNAL");
        assert_eq!(code(&"A".repeat(49)), "INTERNAL");
        assert_eq!(known("SOMETHING_NEW"), "REJECTED");
        assert_eq!(known("RATE_LIMITED"), "RATE_LIMITED");
    }

    #[test]
    fn round_trip_auth_errors_and_limits() {
        let h = home();
        let p = h.path();
        assert!(matches!(
            call(p, "dinner", &op("status")),
            Err(Fail {
                code: "NO_CREDENTIAL",
                ..
            })
        ));
        issue(p, "dinner").unwrap();
        assert!(matches!(
            call(p, "dinner", &op("status")),
            Err(Fail {
                code: "SERVER_UNAVAILABLE",
                ..
            })
        ));
        serve(p, echo()).unwrap();
        // 같은 home에 두 번째 서버는 거부(이름 점유·중복 실행 방지).
        assert!(serve(p, echo()).is_err());

        let v = call(p, "dinner", &json!({"op":"status","requestId":"r-1"}))
            .ok()
            .unwrap();
        assert_eq!(
            v,
            json!({"who":"dinner","req":{"op":"status","requestId":"r-1"}})
        );
        assert!(matches!(
            call(p, "dinner", &op("device.list")),
            Err(Fail {
                code: "FORBIDDEN",
                ..
            })
        ));
        assert!(matches!(
            call(p, "dinner", &json!({"op":"device.show","id":"d"})),
            Err(Fail {
                code: "INTERNAL",
                ..
            })
        ));
        assert!(matches!(
            call(p, "dinner", &op("audit.list")),
            Err(Fail {
                code: "INTERNAL",
                ..
            })
        ));
        assert!(matches!(
            call(p, "dinner", &op("events.list")),
            Err(Fail {
                code: "TOO_LARGE",
                ..
            })
        ));
        // 서버도 허용 목록을 다시 검사한다.
        assert!(matches!(
            call(p, "dinner", &json!({"op":"profile.add","profileSpec":{}})),
            Err(Fail {
                code: "INVALID_INPUT",
                ..
            })
        ));
        let big = json!({"op":"status","requestId":"x".repeat(MAX_REQUEST)});
        assert!(matches!(
            call(p, "dinner", &big),
            Err(Fail {
                code: "TOO_LARGE",
                ..
            })
        ));
        // 서버가 살아 있어도 다음 요청은 정상.
        assert!(call(p, "dinner", &op("status")).is_ok());

        // 교체: 옛 키를 가진 클라이언트는 서버 증명을 확인하지 못해 요청을 보내지 않는다.
        let old = load_key(p, "dinner", false).ok().unwrap().unwrap();
        issue(p, "dinner").unwrap();
        assert_ne!(old, load_key(p, "dinner", false).ok().unwrap().unwrap());
        assert!(call(p, "dinner", &op("status")).is_ok());
        let mut s = Stream::connect(endpoint(p).unwrap()).unwrap();
        prepare(&s).unwrap();
        let soon = Instant::now() + Duration::from_secs(10);
        write_frame(&mut s, &[&[1u8; NONCE], b"dinner"], soon).unwrap();
        let r = read_frame(&mut s, NONCE + TAG, soon).unwrap();
        let (ns, proof) = r.split_at(NONCE);
        assert!(
            mac(&old, b"server", "dinner", &[1u8; NONCE], ns, &[])
                .verify_slice(proof)
                .is_err()
        );
        drop(s);

        issue(p, "other").unwrap();
        revoke(p, "dinner").unwrap();
        revoke(p, "dinner").unwrap();
        assert!(matches!(
            call(p, "dinner", &op("status")),
            Err(Fail {
                code: "NO_CREDENTIAL",
                ..
            })
        ));
        assert!(call(p, "other", &op("status")).is_ok());
    }

    #[test]
    fn server_rejects_forged_and_slow_clients() {
        let h = home();
        let p = h.path();
        issue(p, "bot").unwrap();
        serve(p, echo()).unwrap();
        let connect = || {
            let s = Stream::connect(endpoint(p).unwrap()).unwrap();
            prepare(&s).unwrap();
            s
        };
        let soon = || Instant::now() + Duration::from_secs(10);

        // 키 없이 서버 증명은 받을 수 있으나, 위조한 클라이언트 증명에는 응답하지 않고 끊는다.
        let mut s = connect();
        write_frame(&mut s, &[&[7u8; NONCE], b"bot"], soon()).unwrap();
        assert_eq!(read_frame(&mut s, 64, soon()).unwrap().len(), NONCE + TAG);
        write_frame(&mut s, &[&[0u8; TAG], br#"{"op":"status"}"#], soon()).unwrap();
        assert!(read_frame(&mut s, MAX_RESPONSE, soon()).is_err());

        // 크기 초과 인사는 바로 끊는다.
        let mut s = connect();
        write_frame(&mut s, &[&[0u8; NONCE + MAX_PROFILE + 1]], soon()).unwrap();
        assert!(read_frame(&mut s, 64, soon()).is_err());

        // 말 없는 클라이언트는 기한 뒤 끊긴다.
        let mut s = connect();
        let t = Instant::now();
        assert!(read_frame(&mut s, 64, soon()).is_err());
        assert!(t.elapsed() >= HANDSHAKE_BUDGET - Duration::from_millis(500));

        // 그 뒤에도 정상 요청은 처리된다.
        assert!(call(p, "bot", &op("status")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn unix_paths_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let h = home();
        let p = h.path();
        issue(p, "bot").unwrap();
        serve(p, echo()).unwrap();
        let mode = |q: PathBuf| std::fs::metadata(q).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(p.join("admin")), 0o700);
        assert_eq!(mode(profiles_dir(p)), 0o700);
        assert_eq!(mode(key_path(p, "bot")), 0o600);
        assert_eq!(mode(sock_path(p)) & 0o077, 0);
    }

    #[test]
    fn client_distinguishes_missing_sealing_key_from_corrupt_profile_key() {
        let orphan = home();
        let dir = profiles_dir(orphan.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(key_path(orphan.path(), "orphan"), vec![0u8; 60]).unwrap();
        let err = call(orphan.path(), "orphan", &op("status")).unwrap_err();
        assert_eq!(err.code, "KEY_UNAVAILABLE");

        let h = home();
        issue(h.path(), "dinner").unwrap();
        std::fs::write(key_path(h.path(), "dinner"), vec![0u8; 60]).unwrap();
        let err = call(h.path(), "dinner", &op("status")).unwrap_err();
        assert_eq!(err.code, "CREDENTIAL_UNREADABLE");
    }

    #[test]
    fn unstarted_connection_releases_its_slot() {
        let slots = Arc::new(Semaphore::new(1));
        let pending = admit(slots.clone(), || panic!("must not run")).unwrap();
        assert!(admit(slots.clone(), || {}).is_none());
        drop(pending);
        admit(slots.clone(), || {}).unwrap()();
        assert_eq!(slots.available_permits(), 1);
    }
}
