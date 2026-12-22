//! 기기 측 연결: 초대로 등록 요청, 승인 후 인증서 수령, 상호 TLS 요청. 동기 API(전용 스레드에서 호출).
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    PEER_FILE, b64d, b64e, decode_invite, device_id, enrollment_ok, file, now, peer_addr, pin32,
    pki, random, read_json, write_json,
};
use crate::network::secret;

// A late poll must not recreate a removed credential or replace a new enrollment.
static PEER_WRITE: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());
const KEY_PURPOSE: &str = "link-device-key";
const CLAIM_PURPOSE: &str = "link-enroll-claim";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_secs(45);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEAD: usize = 16 * 1024;
const MAX_REPLY: usize = 4 * 1024 * 1024;

/// `<home>/link/peer.json`. `cert`가 없으면 승인 대기.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    id: String,
    addrs: Vec<String>,
    pin: String,
    key: String,
    claim: String,
    #[serde(default)]
    cert: Option<String>,
}

impl Saved {
    // A TLS alert or a closed socket proves nothing about our credential. The existing
    // claim endpoint can answer even when the device certificate fails before HTTP.
    fn poll(&self, home: &Path, pin: [u8; 32]) -> Result<(Value, Option<Vec<String>>), String> {
        let claim = secret::open(home, CLAIM_PURPOSE, &b64d(&self.claim)?)?;
        let body = json!({ "id": self.id, "claim": b64e(&claim) });
        let reply = request(
            &pki::client_config(pin, None)?,
            &self.addrs,
            "POST",
            "/v1/enrollments/poll",
            Some(&body),
        )?;
        if reply.status != 200 {
            return Err("POLL_FAILED".into());
        }
        let v = reply.json()?;
        match v["status"].as_str() {
            Some("revoked") => Err("REVOKED".into()),
            Some("expired") => Err("EXPIRED".into()),
            _ => Ok((v, reply.addrs)),
        }
    }
}

fn save_approval(path: &Path, approved: Saved) -> Result<Saved, String> {
    let _guard = PEER_WRITE.lock().map_err(|_| "STORAGE_ERROR")?;
    let current = read_json::<Saved>(path)?
        .filter(|s| s.id == approved.id)
        .ok_or("NOT_ENROLLED")?;
    if current.cert.is_some() {
        return Ok(current);
    }
    write_json(path, &approved)?;
    Ok(approved)
}

/// 승인된 기기 연결.
pub struct Peer {
    home: PathBuf,
    cfg: Arc<ClientConfig>,
    saved: Mutex<Saved>,
}

impl Peer {
    /// 초대로 등록을 요청하고 대기 ID를 바로 돌려준다. 서버 지문 확인 전에는 초대를 보내지 않는다.
    pub fn enroll(
        home: &Path,
        invite: &str,
        name: &str,
        modes: &[String],
        tz: &str,
    ) -> Result<String, String> {
        let path = file(home, PEER_FILE);
        if read_json::<Saved>(&path)?.is_some() {
            return Err("ALREADY_ENROLLED".into());
        }
        if !enrollment_ok(name, modes, tz) {
            return Err("INVALID_REQUEST".into());
        }
        let inv = decode_invite(invite)?;
        if inv.e <= now() {
            return Err("INVITE_EXPIRED".into());
        }
        let pin = pin32(&inv.p)?;
        let (key, public) = pki::new_device_key()?;
        let claim = random::<32>();
        let id = device_id(&public);
        // 봉인을 먼저 해 OS 키 오류로 초대를 헛되이 쓰지 않는다.
        let sealed_key = secret::seal(home, KEY_PURPOSE, &key)?;
        let sealed_claim = secret::seal(home, CLAIM_PURPOSE, &claim)?;
        let body = json!({
            "invite": inv.s,
            "key": b64e(&public),
            "claim": b64e(&claim),
            "name": name,
            "modes": modes,
            "tz": tz,
        });
        let cfg = pki::client_config(pin, None)?;
        {
            let mut pending = PEER_WRITE.lock().map_err(|_| "STORAGE_ERROR")?;
            if pending.iter().any(|(p, _)| p == &path) || read_json::<Saved>(&path)?.is_some() {
                return Err("ALREADY_ENROLLED".into());
            }
            pending.push((path.clone(), id.clone()));
        }
        let result = request(&cfg, &inv.a, "POST", "/v1/enrollments", Some(&body));
        let mut pending = PEER_WRITE.lock().map_err(|_| "STORAGE_ERROR")?;
        let index = pending
            .iter()
            .position(|(p, i)| p == &path && i == &id)
            .ok_or("NOT_ENROLLED")?;
        pending.swap_remove(index);
        let reply = result?;
        if read_json::<Saved>(&path)?.is_some() {
            return Err("ALREADY_ENROLLED".into());
        }
        let addrs = reply.addrs.clone().unwrap_or(inv.a);
        if reply.json()?.get("id").and_then(Value::as_str) != Some(id.as_str()) {
            return Err("ID_MISMATCH".into());
        }
        let saved = Saved {
            id: id.clone(),
            addrs,
            pin: inv.p,
            key: b64e(&sealed_key),
            claim: b64e(&sealed_claim),
            cert: None,
        };
        write_json(&path, &saved)?;
        Ok(id)
    }

    /// 저장된 연결을 연다. 승인 대기면 서버에 한 번 묻고 아직이면 `Err("PENDING")`, 거절·만료면 `Err("REJECTED")`.
    pub fn load(home: &Path) -> Result<Self, String> {
        let path = file(home, PEER_FILE);
        let mut s: Saved = read_json(&path)?.ok_or("NOT_ENROLLED")?;
        let pin = pin32(&s.pin)?;
        if s.cert.is_none() {
            let (v, addrs) = s.poll(home, pin)?;
            match v.get("status").and_then(Value::as_str) {
                Some("pending") => return Err("PENDING".into()),
                Some("approved") => {
                    let cert = v
                        .get("cert")
                        .and_then(Value::as_str)
                        .ok_or("INVALID_RESPONSE")?;
                    b64d(cert)?;
                    s.cert = Some(cert.to_string());
                    if let Some(a) = addrs {
                        s.addrs = a;
                    }
                    s = save_approval(&path, s)?;
                }
                Some("rejected") => return Err("REJECTED".into()),
                _ => return Err("INVALID_RESPONSE".into()),
            }
        }
        let cert = b64d(s.cert.as_deref().ok_or("NOT_ENROLLED")?)?;
        let key = secret::open(home, KEY_PURPOSE, &b64d(&s.key)?)?;
        let cfg = pki::client_config(pin, Some((cert, key)))?;
        Ok(Peer {
            home: home.to_path_buf(),
            cfg,
            saved: Mutex::new(s),
        })
    }

    pub(in crate::network) fn load_for(home: &Path, id: &str) -> Result<Self, String> {
        let peer = Self::load(home)?;
        if peer.lock()?.id != id {
            return Err("NOT_ENROLLED".into());
        }
        Ok(peer)
    }

    /// Only explicit application rejections are terminal; even the same code on 5xx is retryable.
    pub(in crate::network) fn report(&self, payload: Value) -> Result<Option<String>, String> {
        self.exchange("events", payload)?.report_result()
    }

    /// `op`: "sync"(`{after:u64}`), "events", "pin"(`id` 포함), "device"(허용할 확인 방식과 앱 기능). 성공 시 서버 처리기의 JSON, 실패 시 오류 코드.
    pub fn call(&self, op: &str, payload: Value) -> Result<Value, String> {
        self.exchange(op, payload)?.json()
    }

    fn exchange(&self, op: &str, payload: Value) -> Result<Reply, String> {
        let (method, path, body) = match op {
            "sync" => {
                let after = payload
                    .get("after")
                    .and_then(Value::as_u64)
                    .ok_or("INVALID_REQUEST")?;
                ("GET", format!("/v1/sync?after={after}"), None)
            }
            "events" => ("POST", "/v1/events".to_string(), Some(payload)),
            "device" => ("POST", "/v1/device".to_string(), Some(payload)),
            "pin" => {
                let id = payload
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|i| path_safe(i))
                    .ok_or("INVALID_REQUEST")?;
                (
                    "POST",
                    format!("/v1/occurrences/{id}/verify-pin"),
                    Some(payload),
                )
            }
            _ => return Err("UNKNOWN_OP".into()),
        };
        let addrs = self.lock()?.addrs.clone();
        let reply = match request(&self.cfg, &addrs, method, &path, body.as_ref()) {
            Err(e) if matches!(e.as_str(), "LINK_CLOSED" | "TLS_FAILED") => {
                let s = self.lock()?.clone();
                if let Err(reason) = s.poll(&self.home, pin32(&s.pin)?)
                    && matches!(reason.as_str(), "EXPIRED" | "REVOKED")
                {
                    return Err(reason);
                }
                return Err(e);
            }
            result => result?,
        };
        if let Some(a) = reply.addrs.as_ref().filter(|a| **a != addrs) {
            // 주소 변경은 고정 지문을 통과한 서버 응답에서만 받는다.
            let mut s = self.lock()?;
            s.addrs = a.clone();
            let _guard = PEER_WRITE.lock().map_err(|_| "STORAGE_ERROR")?;
            let path = file(&self.home, PEER_FILE);
            if read_json::<Saved>(&path)?.is_some_and(|current| current.id == s.id) {
                write_json(&path, &*s)?;
            }
        }
        Ok(reply)
    }

    /// 이 기기의 연결 정보를 지운다(서버 기록은 서버에서 폐기).
    pub fn forget(home: &Path) -> Result<(), String> {
        let mut pending = PEER_WRITE.lock().map_err(|_| "STORAGE_ERROR")?;
        let path = file(home, PEER_FILE);
        pending.retain(|(p, _)| p != &path);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("{} 삭제 실패: {e}", path.display())),
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Saved>, String> {
        self.saved
            .lock()
            .map_err(|_| "연결 정보 잠금 실패".to_string())
    }
}

fn path_safe(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(super) struct Reply {
    pub(super) status: u16,
    pub(super) addrs: Option<Vec<String>>,
    pub(super) body: Vec<u8>,
}

impl Reply {
    fn report_result(&self) -> Result<Option<String>, String> {
        match self.json() {
            Ok(v) if v["ok"] == true => Ok(None),
            Ok(_) => Err("INVALID_RESPONSE".into()),
            Err(code) if self.status == 422 && crate::network::terminal_report_error(&code) => {
                Ok(Some(code))
            }
            Err(e) => Err(e),
        }
    }

    /// 2xx면 JSON 본문, 아니면 서버 오류 코드(없으면 `HTTP <상태>`).
    pub(super) fn json(&self) -> Result<Value, String> {
        if (200..300).contains(&self.status) {
            return serde_json::from_slice(&self.body).map_err(|_| "INVALID_RESPONSE".into());
        }
        let code = serde_json::from_slice::<Value>(&self.body)
            .ok()
            .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned));
        // Handler errors (422), proxy errors and bare 403s are not credential evidence.
        let code =
            code.filter(|c| self.status == 403 || !matches!(c.as_str(), "EXPIRED" | "REVOKED"));
        Err(code.unwrap_or_else(|| format!("HTTP {}", self.status)))
    }
}

/// 주소를 차례로 시도해 TCP 연결이 되는 첫 서버에 요청 하나를 보낸다(연결당 요청 1개).
pub(super) fn request(
    cfg: &Arc<ClientConfig>,
    addrs: &[String],
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<Reply, String> {
    let body = match body {
        Some(v) => serde_json::to_vec(v).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    for a in addrs {
        let sa: SocketAddr = peer_addr(a)?;
        if let Ok(tcp) = TcpStream::connect_timeout(&sa, CONNECT_TIMEOUT) {
            return exchange(cfg, tcp, method, path, &body);
        }
    }
    Err("UNREACHABLE".into())
}

fn exchange(
    cfg: &Arc<ClientConfig>,
    tcp: TcpStream,
    method: &str,
    path: &str,
    body: &[u8],
) -> Result<Reply, String> {
    let io = |e: std::io::Error| {
        use std::io::ErrorKind;
        if matches!(e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()),
            Some(rustls::Error::General(code)) if code == "SERVER_PIN_MISMATCH")
        {
            return "SERVER_PIN_MISMATCH".to_string();
        }
        match e.kind() {
            ErrorKind::InvalidData => "TLS_FAILED",
            ErrorKind::UnexpectedEof
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe => "LINK_CLOSED",
            _ => "LINK_IO",
        }
        .to_string()
    };
    tcp.set_read_timeout(Some(READ_TIMEOUT)).map_err(io)?;
    tcp.set_write_timeout(Some(WRITE_TIMEOUT)).map_err(io)?;
    let name = ServerName::try_from("kanseito").map_err(|e| e.to_string())?;
    let conn = rustls::ClientConnection::new(cfg.clone(), name).map_err(|e| e.to_string())?;
    let mut tls = rustls::StreamOwned::new(conn, tcp);
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: kanseito\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    if !body.is_empty() {
        head.push_str("Content-Type: application/json\r\n");
    }
    head.push_str("\r\n");
    tls.write_all(head.as_bytes()).map_err(io)?;
    tls.write_all(body).map_err(io)?;
    tls.flush().map_err(io)?;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let (start, len, status, addrs) = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let (status, len, addrs) = parse_head(&buf[..i])?;
            break (i + 4, len, status, addrs);
        }
        if buf.len() > MAX_HEAD {
            return Err("INVALID_RESPONSE".into());
        }
        let n = tls.read(&mut chunk).map_err(io)?;
        if n == 0 {
            return Err("LINK_CLOSED".into());
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    if len > MAX_REPLY {
        return Err("RESPONSE_TOO_LARGE".into());
    }
    while buf.len() < start + len {
        let n = tls.read(&mut chunk).map_err(io)?;
        if n == 0 {
            return Err("LINK_CLOSED".into());
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    buf.truncate(start + len);
    Ok(Reply {
        status,
        addrs,
        body: buf.split_off(start),
    })
}

/// 상태 줄과 `Content-Length`(필수), `x-kanseito-addrs`(선택). 청크 전송은 받지 않는다.
fn parse_head(head: &[u8]) -> Result<(u16, usize, Option<Vec<String>>), String> {
    let invalid = || "INVALID_RESPONSE".to_string();
    let text = std::str::from_utf8(head).map_err(|_| invalid())?;
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .and_then(|l| l.strip_prefix("HTTP/1.1 "))
        .and_then(|l| l.get(..3))
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or_else(invalid)?;
    let (mut len, mut addrs) = (None, None);
    for line in lines {
        let (k, v) = line.split_once(':').ok_or_else(invalid)?;
        let v = v.trim();
        if k.eq_ignore_ascii_case("content-length") {
            len = Some(v.parse::<usize>().map_err(|_| invalid())?);
        } else if k.eq_ignore_ascii_case("transfer-encoding") {
            return Err(invalid());
        } else if k.eq_ignore_ascii_case("x-kanseito-addrs") {
            let list: Vec<String> = v.split(',').map(str::to_owned).collect();
            if list.is_empty() || list.len() > 8 || list.iter().any(|a| peer_addr(a).is_err()) {
                return Err(invalid());
            }
            addrs = Some(list);
        }
    }
    Ok((status, len.ok_or_else(invalid)?, addrs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_event_rejections_are_terminal() {
        for (status, code) in [
            (500, "FORBIDDEN"),
            (403, "REVOKED"),
            (429, "RATE_LIMITED"),
            (422, "TIMEOUT"),
            (422, "STORAGE_ERROR"),
            (422, "UNKNOWN"),
        ] {
            let reply = Reply {
                status,
                addrs: None,
                body: json!({"error":code}).to_string().into_bytes(),
            };
            assert_eq!(reply.report_result(), Err(code.into()));
        }
    }

    #[test]
    fn only_explicit_credential_denials_stop_retrying() {
        for code in ["REVOKED", "EXPIRED"] {
            for status in [401, 403, 422, 500] {
                let reply = Reply {
                    status,
                    addrs: None,
                    body: json!({"error":code}).to_string().into_bytes(),
                };
                assert_eq!(reply.report_result().unwrap_err() == code, status == 403);
            }
        }
        let forbidden = Reply {
            status: 403,
            addrs: None,
            body: vec![],
        };
        assert_eq!(forbidden.report_result(), Err("HTTP 403".into()));
    }

    #[test]
    fn late_approval_cannot_restore_or_replace_a_peer() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), PEER_FILE);
        let mut saved = Saved {
            id: "old".into(),
            addrs: vec![],
            pin: String::new(),
            key: String::new(),
            claim: String::new(),
            cert: None,
        };
        write_json(&path, &saved).unwrap();
        Peer::forget(dir.path()).unwrap();
        let approved = Saved {
            cert: Some("late".into()),
            ..saved.clone()
        };
        assert!(save_approval(&path, approved.clone()).is_err());
        assert!(!path.exists());
        saved.id = "new".into();
        write_json(&path, &saved).unwrap();
        assert!(save_approval(&path, approved).is_err());
        let current = read_json::<Saved>(&path).unwrap().unwrap();
        assert_eq!(current.id, "new");
        assert!(current.cert.is_none());
    }
}
