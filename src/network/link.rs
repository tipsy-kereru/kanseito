//! 기기 연결 전송층(NET-01): 서버 `Host`와 기기 `Peer`.
//! 초대는 5분·1회용이며 서버 인증서 지문을 담는다. 기기는 지문을 TLS로 먼저 확인한 뒤에만 초대를 제출한다.
//! 기기 키는 기기에서 만들고, 운영자 승인 후 서버가 기기 인증서를 발급한다. 이후 요청은 상호 TLS로만 받는다.
//! 관리·CLI 경로는 기기 네트워크에 두지 않는다. 자격은 `secret`(OS 키)로 봉인해 `<home>/link/`에 둔다.
//! 오류 문자열 중 대문자 코드(`PENDING`, `REJECTED`, `INVITE_INVALID` 등)는 호출 측이 번역한다.
pub mod discovery;
mod host;
mod peer;
mod pki;
#[cfg(test)]
mod tests;

pub use host::{Handler, Host};
pub use peer::Peer;

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use rand::RngCore;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 기기가 허용할 수 있는 확인 방식.
pub const MODES: [&str; 3] = ["normal", "pin", "server"];

const HOST_FILE: &str = "host.json";
const DEVICES_FILE: &str = "devices.json";
const PEER_FILE: &str = "peer.json";
const INVITE_PREFIX: &str = "KANSEITO1.";

fn file(home: &Path, name: &str) -> PathBuf {
    home.join("link").join(name)
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

fn b64e(b: &[u8]) -> String {
    STANDARD.encode(b)
}

fn b64d(s: &str) -> Result<Vec<u8>, String> {
    STANDARD
        .decode(s)
        .map_err(|e| format!("base64 해독 실패: {e}"))
}

fn sha(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b
}

/// 기기 ID: 기기 공개키 SHA-256 앞 8바이트(16진). 양쪽 화면에서 같은 값을 대조한다.
fn device_id(public_key: &[u8]) -> String {
    sha(public_key)[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 기기 공개키 전체 지문(대문자 16진 4자리 묶음).
fn fingerprint(public_key: &[u8]) -> String {
    let hex: String = sha(public_key).iter().map(|b| format!("{b:02X}")).collect();
    hex.as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// 사설 LAN·Tailscale(100.64/10, ULA)·루프백만 허용. 공개·미지정 주소는 거부.
pub fn allowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_loopback() || v.is_private() || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// 서버 바인드 주소. 포트 0은 임시 포트(격리 테스트).
fn bind_addr(s: &str) -> Result<SocketAddr, String> {
    let a: SocketAddr = s
        .parse()
        .map_err(|_| format!("바인드 주소 형식 오류: {s}"))?;
    if !allowed_ip(a.ip()) {
        return Err(format!(
            "사설 LAN·Tailscale·루프백 주소만 바인드할 수 있음: {s}"
        ));
    }
    Ok(a)
}

/// 기기가 접속할 서버 주소. 초대나 고정 서버 응답에서만 온다.
fn peer_addr(s: &str) -> Result<SocketAddr, String> {
    match s.parse::<SocketAddr>() {
        Ok(a) if allowed_ip(a.ip()) && a.port() != 0 => Ok(a),
        _ => Err("INVITE_INVALID".into()),
    }
}

/// 한 줄 일반 텍스트: 제어·방향 조작 문자, 앞뒤 공백 금지.
fn plain_text(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.chars().count() <= max
        && s.trim() == s
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
}

fn modes_ok(modes: &[String]) -> bool {
    !modes.is_empty()
        && modes.iter().all(|m| MODES.contains(&m.as_str()))
        && modes
            .iter()
            .enumerate()
            .all(|(i, m)| !modes[..i].contains(m))
}

fn tz_ok(tz: &str) -> bool {
    tz.len() <= 64 && jiff::tz::TimeZone::get(tz).is_ok()
}

/// 등록 요청의 기기명·확인 방식·시간대 검사(서버와 기기가 같은 규칙을 쓴다).
fn enrollment_ok(name: &str, modes: &[String], tz: &str) -> bool {
    plain_text(name, 64) && modes_ok(modes) && tz_ok(tz)
}

/// 초대 본문: 서버 주소, 서버 인증서 SHA-256, 1회용 비밀, 만료(UNIX 초).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Invite {
    a: Vec<String>,
    p: String,
    s: String,
    e: i64,
}

fn encode_invite(i: &Invite) -> Result<String, String> {
    let json = serde_json::to_vec(i).map_err(|e| e.to_string())?;
    Ok(format!("{INVITE_PREFIX}{}", URL_SAFE_NO_PAD.encode(json)))
}

fn decode_invite(s: &str) -> Result<Invite, String> {
    let body = s
        .trim()
        .strip_prefix(INVITE_PREFIX)
        .filter(|b| b.len() <= 2048)
        .ok_or("INVITE_INVALID")?;
    let json = URL_SAFE_NO_PAD.decode(body).map_err(|_| "INVITE_INVALID")?;
    let i: Invite = serde_json::from_slice(&json).map_err(|_| "INVITE_INVALID")?;
    if i.a.is_empty() || i.a.len() > 8 || i.a.iter().any(|a| peer_addr(a).is_err()) {
        return Err("INVITE_INVALID".into());
    }
    Ok(i)
}

pub fn server_identity(invite: &str) -> Result<String, String> {
    let target = decode_invite(invite)?;
    pin32(&target.s)?;
    let pin = pin32(&target.p)?;
    let hex = pin
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<String>();
    Ok(format!("{}   /   SHA256  {}", target.a.join(", "), hex))
}

fn pin32(s: &str) -> Result<[u8; 32], String> {
    b64d(s)?.try_into().map_err(|_| "INVITE_INVALID".into())
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|e| format!("{} 해석 실패: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} 읽기 실패: {e}", path.display())),
    }
}

fn write_json<T: Serialize>(path: &Path, v: &T) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{} 생성 실패: {e}", dir.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
    crate::store::write_atomic(path, &bytes)
        .map_err(|e| format!("{} 저장 실패: {e}", path.display()))
}
