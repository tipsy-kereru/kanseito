//! 서버 측 기기 연결: 초대·등록 대기·승인·폐기와 기기 요청 처리(Axum + rustls 상호 TLS).
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, watch};
use tokio_rustls::TlsAcceptor;

use super::{
    DEVICES_FILE, HOST_FILE, Invite, b64d, b64e, bind_addr, device_id, encode_invite,
    enrollment_ok, file, fingerprint, now, pki, random, read_json, sha, write_json,
};
use crate::network::{Contact, secret};

/// 인증된 기기 요청 처리기: (기기 ID, 동작 "sync"|"events"|"pin"|"device", JSON 본문) → JSON 응답.
pub type Handler = Arc<dyn Fn(&str, &str, Value) -> Result<Value, String> + Send + Sync>;

/// 연결 링크 등록 처리기: (기기 ID, `{link,name,modes,tz}`, 승인 함수). 서버는 자기 DB 트랜잭션 안에서
/// 승인 함수를 불러 기기 인증서를 발급한다(잠금 순서 서버 DB → 기기 목록). 실패하면 등록 전체가 실패한다.
pub type Linker =
    Arc<dyn Fn(&str, &Value, &dyn Fn() -> Result<(), String>) -> Result<(), String> + Send + Sync>;

const HOST_KEY_PURPOSE: &str = "link-host-key";
const INVITE_TTL: i64 = 300;
const PENDING_TTL: i64 = 3_600;
const CERT_TTL: i64 = 365 * 86_400;
const MAX_INVITES: usize = 8;
const MAX_DEVICE_CONNS: usize = 64;
pub(super) const MAX_ANONYMOUS: usize = 16;
pub(super) const MAX_ANONYMOUS_PER_IP: usize = 4;
const MAX_BODY: usize = 256 * 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
const CONN_LIFETIME: Duration = Duration::from_secs(60);
const CALL_TIMEOUT: Duration = Duration::from_secs(35);
const RATE_WINDOW: Duration = Duration::from_secs(60);
const ANON_PER_WINDOW: u32 = 30;
const DEVICE_PER_WINDOW: u32 = 240;

#[derive(Serialize, Deserialize)]
struct HostFile {
    key: String,
    cert: String,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Pending,
    Approved,
    Rejected,
    Revoked,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Device {
    id: String,
    name: String,
    modes: Vec<String>,
    tz: String,
    /// 기기 원시 공개키(base64).
    key: String,
    /// 등록 조회용 비밀의 SHA-256(base64).
    claim: String,
    status: Status,
    pub(super) created: i64,
    #[serde(skip)]
    last_poll: Option<Contact>,
    #[serde(default)]
    cert: Option<String>,
    #[serde(default)]
    cert_hash: Option<String>,
    #[serde(default)]
    expires: Option<i64>,
    /// 이 기기를 등록한 연결 링크의 공개 ID(수동 초대로 온 기기는 없음).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    link: Option<String>,
}

impl Device {
    fn pending_at(&self, now: i64) -> bool {
        self.status == Status::Pending && self.created + PENDING_TTL > now
    }

    fn responding(&self, at: Contact) -> Option<bool> {
        self.last_poll.map(|last| last.recent(at))
    }

    fn authorization(&self, now: i64) -> Result<(), &'static str> {
        match (self.status, self.expires) {
            (Status::Revoked, Some(_)) => Err("REVOKED"),
            // pki::issue sets notAfter to UTC midnight on the expiry date (inclusive).
            (Status::Approved, Some(e)) if now >= e || now > e - e.rem_euclid(86_400) => {
                Err("EXPIRED")
            }
            (Status::Approved, Some(_)) => Ok(()),
            _ => Err("UNAUTHORIZED"),
        }
    }
}

pub(super) struct Ticket {
    hash: [u8; 32],
    pub(super) expires: i64,
    /// 서버가 만든 연결 링크의 공개 ID. 있으면 첫 등록을 운영자 확인 없이 승인한다(요청 내용과 무관).
    link: Option<String>,
}

pub(super) struct Book {
    pub(super) devices: Vec<Device>,
    pub(super) invites: Vec<Ticket>,
    hits: HashMap<String, (Instant, u32)>,
}

pub(super) struct Shared {
    home: PathBuf,
    key: Vec<u8>,
    pub(super) pin: [u8; 32],
    pub(super) addrs: Vec<String>,
    addrs_header: HeaderValue,
    pub(super) book: Mutex<Book>,
    anonymous: Mutex<Vec<IpAddr>>,
    device_slots: Semaphore,
    handler: Handler,
    linker: OnceLock<Linker>,
    /// 폐기 때마다 증가. 열린 연결이 자기 기기 상태를 다시 확인한다.
    epoch: watch::Sender<u64>,
}

// 핸드셰이크 중이거나 인증서 없이 등록하는 연결. 모든 리스너가 같은 한도를 쓴다.
pub(super) struct Anonymous {
    shared: Arc<Shared>,
    ip: IpAddr,
}

impl Drop for Anonymous {
    fn drop(&mut self) {
        if let Ok(mut ips) = self.shared.anonymous.lock()
            && let Some(i) = ips.iter().position(|&ip| ip == self.ip)
        {
            ips.swap_remove(i);
        }
    }
}

type Fail = (StatusCode, String);

fn fail(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({ "error": code }))).into_response()
}

fn bad(code: &str) -> Fail {
    (StatusCode::BAD_REQUEST, code.into())
}

impl Shared {
    pub(super) fn admit(self: &Arc<Self>, ip: IpAddr) -> Option<Anonymous> {
        let mut ips = self.anonymous.lock().ok()?;
        if ips.len() >= MAX_ANONYMOUS
            || ips.iter().filter(|&&p| p == ip).count() >= MAX_ANONYMOUS_PER_IP
        {
            return None;
        }
        ips.push(ip);
        Some(Anonymous {
            shared: self.clone(),
            ip,
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Book>, String> {
        self.book
            .lock()
            .map_err(|_| "기기 목록 잠금 실패".to_string())
    }

    /// 목록 사본을 먼저 저장하고 성공하면 메모리에 반영한다.
    fn commit(&self, book: &mut Book, devices: Vec<Device>) -> Result<(), String> {
        write_json(&file(&self.home, DEVICES_FILE), &devices)?;
        book.devices = devices;
        Ok(())
    }

    /// 인증서 해시로 활성 기기 ID를 찾는다. 승인·미폐기·미만료만.
    fn device_by_cert(&self, cert: &[u8; 32]) -> Result<String, &'static str> {
        let h = b64e(cert);
        let book = self.book.lock().map_err(|_| "UNAUTHORIZED")?;
        let d = book
            .devices
            .iter()
            .find(|d| d.cert_hash.as_deref() == Some(h.as_str()))
            .ok_or("UNAUTHORIZED")?;
        d.authorization(now())?;
        Ok(d.id.clone())
    }

    /// 고정 창 요청 수 제한.
    fn allow(&self, key: String, max: u32) -> bool {
        let Ok(mut book) = self.book.lock() else {
            return false;
        };
        let t = Instant::now();
        if book.hits.len() > 1024 {
            book.hits
                .retain(|_, (start, _)| t.duration_since(*start) < RATE_WINDOW);
        }
        let e = book.hits.entry(key).or_insert((t, 0));
        if t.duration_since(e.0) >= RATE_WINDOW {
            *e = (t, 0);
        }
        e.1 += 1;
        e.1 <= max
    }

    fn ok(&self, v: Value) -> Response {
        let mut r = Json(v).into_response();
        r.headers_mut()
            .insert("x-kanseito-addrs", self.addrs_header.clone());
        r
    }

    fn enroll(&self, r: EnrollReq) -> Result<String, Fail> {
        let key = b64d(&r.key).map_err(|_| bad("INVALID_REQUEST"))?;
        let claim = b64d(&r.claim).map_err(|_| bad("INVALID_REQUEST"))?;
        let secret = b64d(&r.invite).map_err(|_| bad("INVALID_REQUEST"))?;
        if !pki::device_key_ok(&key)
            || claim.len() != 32
            || !enrollment_ok(&r.name, &r.modes, &r.tz)
            // The server's device-name rule, checked before an invite or link is spent.
            || !crate::network::valid(&r.name)
        {
            return Err(bad("INVALID_REQUEST"));
        }
        let internal = |e: String| (StatusCode::INTERNAL_SERVER_ERROR, e);
        let (hash, now) = (sha(&secret), now());
        let mut book = self.lock().map_err(internal)?;
        let Some(i) = book
            .invites
            .iter()
            .position(|t| t.hash == hash && t.expires > now)
        else {
            return Err((StatusCode::FORBIDDEN, "INVITE_INVALID".into()));
        };
        let id = device_id(&key);
        if book.devices.iter().any(|d| d.id == id) {
            return Err((StatusCode::CONFLICT, "DUPLICATE_DEVICE".into()));
        }
        // 초대는 저장 성공 여부와 관계없이 한 번만 쓴다.
        let ticket = book.invites.remove(i);
        let device = Device {
            id: id.clone(),
            name: r.name,
            modes: r.modes,
            tz: r.tz,
            key: b64e(&key),
            claim: b64e(&sha(&claim)),
            status: Status::Pending,
            created: now,
            last_poll: None,
            cert: None,
            cert_hash: None,
            expires: None,
            link: ticket.link,
        };
        let Some(link) = device.link.clone() else {
            let mut devices = book.devices.clone();
            devices.retain(|d| d.status != Status::Pending || d.pending_at(now));
            devices.push(device);
            self.commit(&mut book, devices).map_err(internal)?;
            return Ok(id);
        };
        // 서버 DB 잠금을 기기 목록 잠금보다 먼저 잡도록 놓고 처리기를 부른다.
        drop(book);
        let info =
            json!({"link": link, "name": device.name, "modes": device.modes, "tz": device.tz});
        let linker = self
            .linker
            .get()
            .ok_or_else(|| internal("LINK_UNAVAILABLE".into()))?;
        linker(&id, &info, &|| self.admit_linked(device.clone(), now)).map_err(|e| {
            match e.as_str() {
                "DUPLICATE_DEVICE" => (StatusCode::CONFLICT, "DUPLICATE_DEVICE".into()),
                "INVALID_INPUT" => bad("INVALID_REQUEST"),
                // 내부 오류 내용(경로 등)은 익명 요청자에게 보이지 않는다.
                _ => internal("ENROLL_FAILED".into()),
            }
        })?;
        Ok(id)
    }

    /// 연결 링크로 온 기기를 바로 승인한다. 처리기가 서버 DB 트랜잭션 안에서 부른다.
    fn admit_linked(&self, mut d: Device, now: i64) -> Result<(), String> {
        let mut book = self.lock()?;
        if book.devices.iter().any(|x| x.id == d.id) {
            return Err("DUPLICATE_DEVICE".into());
        }
        let expires = now + CERT_TTL;
        let cert = pki::issue(&self.key, &b64d(&d.key)?, &d.id, now, expires)?;
        d.cert_hash = Some(b64e(&sha(&cert)));
        d.cert = Some(b64e(&cert));
        d.expires = Some(expires);
        d.status = Status::Approved;
        let mut devices = book.devices.clone();
        devices.retain(|x| x.status != Status::Pending || x.pending_at(now));
        devices.push(d);
        self.commit(&mut book, devices)
    }

    fn poll(&self, r: PollReq) -> Result<Value, Fail> {
        let claim = b64d(&r.claim).map_err(|_| bad("INVALID_REQUEST"))?;
        let h = b64e(&sha(&claim));
        let mut book = self
            .lock()
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        let at = Contact::now();
        let now = at.wall.as_second();
        Ok(
            match book
                .devices
                .iter_mut()
                .find(|d| d.id == r.id && d.claim == h)
            {
                Some(d) if d.pending_at(now) => {
                    d.last_poll = Some(at);
                    json!({ "status": "pending" })
                }
                Some(d) => match d.authorization(now) {
                    Ok(()) => json!({ "status": "approved", "cert": d.cert }),
                    Err("REVOKED") => json!({ "status": "revoked" }),
                    Err("EXPIRED") => json!({ "status": "expired" }),
                    Err(_) => json!({ "status": "rejected" }),
                },
                _ => json!({ "status": "rejected" }),
            },
        )
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnrollReq {
    invite: String,
    key: String,
    claim: String,
    name: String,
    modes: Vec<String>,
    tz: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PollReq {
    id: String,
    claim: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncQuery {
    after: u64,
}

/// 연결 하나의 문맥: 제시된 기기 인증서 해시(없으면 등록 경로만 가능)와 원격 IP.
#[derive(Clone)]
struct Conn {
    shared: Arc<Shared>,
    cert: Option<[u8; 32]>,
    ip: IpAddr,
}

impl Conn {
    fn anon_allowed(&self) -> bool {
        self.shared
            .allow(format!("ip:{}", self.ip), ANON_PER_WINDOW)
    }

    /// 요청마다 인증서→기기 확인, 기기별 빈도 제한, 처리 시간 제한, 처리 후 폐기 재확인.
    async fn call(&self, op: &'static str, payload: Value) -> Response {
        let Some(cert) = self.cert else {
            return fail(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
        };
        let id = match self.shared.device_by_cert(&cert) {
            Ok(id) => id,
            Err(code) => return closing(fail(StatusCode::FORBIDDEN, code)),
        };
        if !self.shared.allow(format!("dev:{id}"), DEVICE_PER_WINDOW) {
            return fail(StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED");
        }
        let (handler, dev) = (self.shared.handler.clone(), id.clone());
        let out = tokio::time::timeout(
            CALL_TIMEOUT,
            tokio::task::spawn_blocking(move || handler(&dev, op, payload)),
        )
        .await;
        match self.shared.device_by_cert(&cert) {
            Ok(current) if current == id => {}
            Ok(_) => return closing(fail(StatusCode::UNAUTHORIZED, "UNAUTHORIZED")),
            Err(code) => return closing(fail(StatusCode::FORBIDDEN, code)),
        }
        match out {
            Ok(Ok(Ok(v))) => self.shared.ok(v),
            Ok(Ok(Err(m))) => fail(StatusCode::UNPROCESSABLE_ENTITY, &m),
            Ok(Err(_)) => fail(StatusCode::INTERNAL_SERVER_ERROR, "HANDLER_FAILED"),
            Err(_) => fail(StatusCode::GATEWAY_TIMEOUT, "TIMEOUT"),
        }
    }
}

fn closing(mut r: Response) -> Response {
    r.headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    r
}

async fn enroll(State(c): State<Conn>, Json(r): Json<EnrollReq>) -> Response {
    if !c.anon_allowed() {
        return fail(StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED");
    }
    // 연결 링크 등록은 서버 DB 잠금을 기다릴 수 있어 런타임 작업자를 막지 않는다.
    let shared = c.shared.clone();
    match tokio::task::spawn_blocking(move || shared.enroll(r)).await {
        Ok(Ok(id)) => c.shared.ok(json!({ "id": id })),
        Ok(Err((s, code))) => fail(s, &code),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "ENROLL_FAILED"),
    }
}

async fn poll(State(c): State<Conn>, Json(r): Json<PollReq>) -> Response {
    if !c.anon_allowed() {
        return fail(StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED");
    }
    match c.shared.poll(r) {
        Ok(v) => c.shared.ok(v),
        Err((s, code)) => fail(s, &code),
    }
}

async fn sync(State(c): State<Conn>, Query(q): Query<SyncQuery>) -> Response {
    c.call("sync", json!({ "after": q.after })).await
}

async fn events(State(c): State<Conn>, Json(v): Json<Value>) -> Response {
    c.call("events", v).await
}

async fn device(State(c): State<Conn>, Json(v): Json<Value>) -> Response {
    c.call("device", v).await
}

async fn verify_pin(
    State(c): State<Conn>,
    UrlPath(id): UrlPath<String>,
    Json(v): Json<Value>,
) -> Response {
    if v.get("id").and_then(Value::as_str) != Some(id.as_str()) {
        return fail(StatusCode::BAD_REQUEST, "INVALID_REQUEST");
    }
    c.call("pin", v).await
}

/// 기기용 경로만 둔다. 관리·CLI 경로는 없다.
fn router() -> Router<Conn> {
    Router::new()
        .route("/v1/enrollments", post(enroll))
        .route("/v1/enrollments/poll", post(poll))
        .route("/v1/sync", get(sync))
        .route("/v1/events", post(events))
        .route("/v1/device", post(device))
        .route("/v1/occurrences/{id}/verify-pin", post(verify_pin))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

async fn accept_loop(
    listener: TcpListener,
    tls: TlsAcceptor,
    shared: Arc<Shared>,
    app: Router<Conn>,
) {
    loop {
        let (tcp, remote) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                // 연결 직후 끊김·핸들 고갈 등. 잠시 쉬고 계속 받는다.
                eprintln!("kanseito-link accept 실패: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        if let Some(slot) = shared.admit(remote.ip()) {
            tokio::spawn(serve(tcp, slot, tls.clone(), app.clone()));
        }
    }
}

async fn serve(tcp: tokio::net::TcpStream, slot: Anonymous, tls: TlsAcceptor, app: Router<Conn>) {
    // 핸드셰이크 실패(지문 불일치·폐기 인증서·스캐너)와 시간 초과는 연결만 끊는다.
    let Ok(Ok(stream)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, tls.accept(tcp)).await else {
        return;
    };
    let cert = stream
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first())
        .map(|c| sha(c));
    let shared = slot.shared.clone();
    let conn = Conn {
        shared: shared.clone(),
        cert,
        ip: slot.ip,
    };
    // 승인 기기의 긴 동기화는 핸드셰이크·익명 등록 한도를 점유하지 않는다.
    let mut app = app;
    let device = if let Some(c) = cert {
        // 승인 확인과 감시 시작 사이에 폐기를 놓치지 않도록 먼저 구독한다.
        let rx = shared.epoch.subscribe();
        match shared.device_by_cert(&c) {
            Ok(_) => {
                let Ok(permit) = shared.device_slots.try_acquire() else {
                    return;
                };
                drop(slot);
                Some((permit, c, rx))
            }
            Err(code @ ("REVOKED" | "EXPIRED")) => {
                // Keep the anonymous slot and expose no routes, including enrollment.
                app = Router::new()
                    .fallback(move || async move { closing(fail(StatusCode::FORBIDDEN, code)) });
                None
            }
            Err(_) => return,
        }
    } else {
        None
    };
    let mut http = hyper::server::conn::http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIMEOUT);
    let served = http.serve_connection(
        TokioIo::new(stream),
        TowerToHyperService::new(app.with_state(conn)),
    );
    let revoked = async {
        match device {
            Some((_permit, c, mut rx)) => {
                while rx.changed().await.is_ok() {
                    if shared.device_by_cert(&c).is_err() {
                        break;
                    }
                }
            }
            None => std::future::pending().await,
        }
    };
    // 연결 종료 원인(수명 초과·폐기·상대 종료)은 더 처리할 일이 없다.
    tokio::select! {
        _ = tokio::time::timeout(CONN_LIFETIME, served) => {}
        _ = revoked => {}
    }
}

fn load_or_create_host(home: &Path) -> Result<(Vec<u8>, Vec<u8>), String> {
    let path = file(home, HOST_FILE);
    if let Some(h) = read_json::<HostFile>(&path)? {
        // 키를 열 수 없으면 새로 만들지 않는다(기존 기기의 서버 신뢰가 깨진다).
        let key = secret::open(home, HOST_KEY_PURPOSE, &b64d(&h.key)?)?;
        return Ok((key, b64d(&h.cert)?));
    }
    let (key, cert) = pki::new_host()?;
    let sealed = secret::seal(home, HOST_KEY_PURPOSE, &key)?;
    write_json(
        &path,
        &HostFile {
            key: b64e(&sealed),
            cert: b64e(&cert),
        },
    )?;
    Ok((key, cert))
}

/// 서버 연결 서비스. Drop하면 멈춘다.
pub struct Host {
    pub(super) shared: Arc<Shared>,
    rt: Option<tokio::runtime::Runtime>,
    advertisements: Vec<super::discovery::Session>,
}

impl Host {
    /// `bind`: 쉼표로 구분한 사설 LAN·Tailscale·루프백 `IP:포트`. 초대에는 실제로 바인드한 주소가 들어간다.
    pub fn start(home: &Path, bind: &str, handler: Handler) -> Result<Self, String> {
        let binds = bind
            .split(',')
            .map(|s| bind_addr(s.trim()))
            .collect::<Result<Vec<_>, _>>()?;
        let (key, cert) = load_or_create_host(home)?;
        let devices: Vec<Device> = read_json(&file(home, DEVICES_FILE))?.unwrap_or_default();
        let tls = TlsAcceptor::from(pki::server_config(&key, &cert)?);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("kanseito-link")
            .enable_all()
            .build()
            .map_err(|e| format!("네트워크 런타임 시작 실패: {e}"))?;
        let listeners = rt.block_on(async {
            let mut v = Vec::new();
            for a in &binds {
                v.push(
                    TcpListener::bind(a)
                        .await
                        .map_err(|e| format!("{a} 바인드 실패: {e}"))?,
                );
            }
            Ok::<_, String>(v)
        })?;
        let addrs = listeners
            .iter()
            .map(|l| l.local_addr().map(|a| a.to_string()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("바인드 주소 확인 실패: {e}"))?;
        let addrs_header = HeaderValue::from_str(&addrs.join(",")).map_err(|e| e.to_string())?;
        let shared = Arc::new(Shared {
            home: home.to_path_buf(),
            key,
            pin: sha(&cert),
            addrs,
            addrs_header,
            book: Mutex::new(Book {
                devices,
                invites: Vec::new(),
                hits: HashMap::new(),
            }),
            anonymous: Mutex::new(Vec::with_capacity(MAX_ANONYMOUS)),
            device_slots: Semaphore::new(MAX_DEVICE_CONNS),
            handler,
            linker: OnceLock::new(),
            epoch: watch::Sender::new(0),
        });
        let app = router();
        for l in listeners {
            rt.spawn(accept_loop(l, tls.clone(), shared.clone(), app.clone()));
        }
        Ok(Host {
            shared,
            rt: Some(rt),
            advertisements: Vec::new(),
        })
    }

    pub(in crate::network) fn advertising(&self) -> Option<bool> {
        self.shared
            .addrs
            .iter()
            .any(|addr| super::discovery::private_bind(addr).is_some())
            .then_some(!self.advertisements.is_empty())
    }

    pub(in crate::network) fn set_advertising(&mut self, enabled: bool) -> Result<(), String> {
        if !enabled {
            self.advertisements.clear();
        } else if self.advertisements.is_empty() {
            if self.advertising().is_none() {
                return Err("MDNS_LAN_REQUIRED".into());
            }
            self.advertisements = super::discovery::advertise(&self.shared.addrs)?;
        }
        Ok(())
    }

    pub(in crate::network) fn watch_presence(
        &self,
        sweep: impl Fn() -> Result<(), String> + Clone + Send + 'static,
    ) {
        if let Some(rt) = &self.rt {
            rt.spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    if !matches!(tokio::task::spawn_blocking(sweep.clone()).await, Ok(Ok(()))) {
                        eprintln!("kanseito: presence update failed");
                    }
                }
            });
        }
    }

    pub(in crate::network) fn expired_devices(
        &self,
    ) -> Result<std::collections::HashSet<String>, String> {
        let at = now();
        Ok(self
            .shared
            .lock()?
            .devices
            .iter()
            .filter(|d| d.authorization(at) == Err("EXPIRED"))
            .map(|d| d.id.clone())
            .collect())
    }

    /// 5분 유효·1회용 초대. 서버 주소와 서버 인증서 지문을 담는다. 등록은 운영자 승인을 기다린다.
    pub fn invite(&self) -> Result<String, String> {
        Ok(self.ticket(None)?.0)
    }

    fn ticket(&self, link: Option<String>) -> Result<(String, i64), String> {
        let now = now();
        let mut book = self.shared.lock()?;
        book.invites.retain(|t| t.expires > now);
        if book.invites.len() >= MAX_INVITES {
            return Err("TOO_MANY_INVITES".into());
        }
        let secret = random::<32>();
        let expires = now + INVITE_TTL;
        let invite = encode_invite(&Invite {
            a: self.shared.addrs.clone(),
            p: b64e(&self.shared.pin),
            s: b64e(&secret),
            e: expires,
        })?;
        book.invites.push(Ticket {
            hash: sha(&secret),
            expires,
            link,
        });
        Ok((invite, expires))
    }

    /// A replaced listener may still have an enrollment in spawn_blocking.
    pub(in crate::network) fn binding_check(&self) -> impl Fn(&Self) -> bool + use<> {
        let binding = Arc::downgrade(&self.shared);
        move |host| binding.as_ptr() == Arc::as_ptr(&host.shared)
    }

    pub(in crate::network) fn set_linker(&self, linker: Linker) {
        let _ = self.shared.linker.set(linker);
    }

    /// 1기기용 연결 링크: (공개 ID, `kanseito://invite/<초대 본문>`, 만료 UNIX 초). 비밀은 메모리에 해시로만 둔다.
    pub(in crate::network) fn link(&self) -> Result<(String, String, i64), String> {
        if self.shared.linker.get().is_none() {
            return Err("LINK_UNAVAILABLE".into());
        }
        let id: String = random::<16>().iter().map(|b| format!("{b:02x}")).collect();
        let (invite, expires) = self.ticket(Some(id.clone()))?;
        let body = invite
            .strip_prefix(super::INVITE_PREFIX)
            .ok_or("INVITE_INVALID")?;
        Ok((id, format!("kanseito://invite/{body}"), expires))
    }

    /// 아직 쓰이지 않은 유효 연결 링크 `[{id, expires}]`(자격 정보 없음).
    pub(in crate::network) fn links(&self) -> Result<Vec<Value>, String> {
        let now = now();
        Ok(self
            .shared
            .lock()?
            .invites
            .iter()
            .filter(|t| t.expires > now)
            .filter_map(|t| Some(json!({"id": t.link.as_ref()?, "expires": t.expires})))
            .collect())
    }

    /// 쓰이지 않은 유효 연결 링크를 취소한다. 이미 쓰였거나 만료·취소됐으면 `LINK_NOT_FOUND`.
    pub(in crate::network) fn cancel_link(&self, id: &str) -> Result<(), String> {
        let now = now();
        let mut book = self.shared.lock()?;
        let i = book
            .invites
            .iter()
            .position(|t| t.expires > now && t.link.as_deref() == Some(id))
            .ok_or("LINK_NOT_FOUND")?;
        book.invites.remove(i);
        Ok(())
    }

    /// 연결 링크로 등록된 기기 ID → 링크 공개 ID.
    pub(in crate::network) fn link_ids(&self) -> Result<HashMap<String, String>, String> {
        Ok(self
            .shared
            .lock()?
            .devices
            .iter()
            .filter_map(|d| Some((d.id.clone(), d.link.clone()?)))
            .collect())
    }

    /// 승인 대기 요청과 이번 실행 중의 조회 활동. 조회는 원래 만료 시각을 연장하지 않는다.
    pub fn pending(&self) -> Result<Vec<Value>, String> {
        let book = self.shared.lock()?;
        let at = Contact::now();
        let now = at.wall.as_second();
        book.devices
            .iter()
            .filter(|d| d.pending_at(now))
            .map(|d| {
                Ok(json!({
                    "id": d.id,
                    "name": d.name,
                    "modes": d.modes,
                    "fingerprint": fingerprint(&b64d(&d.key)?),
                    "tz": d.tz,
                    "requestedAt": d.created,
                    "lastPoll": d.last_poll.map(|last| last.wall.as_second()),
                    "responding": d.responding(at),
                    "remainingSecs": d.created + PENDING_TTL - now,
                }))
            })
            .collect()
    }

    /// 대기 요청을 승인(기기 인증서 발급)하거나 거절한다.
    pub fn approve(&self, id: &str, allow: bool) -> Result<(), String> {
        let now = now();
        let mut book = self.shared.lock()?;
        let mut devices = book.devices.clone();
        let d = devices
            .iter_mut()
            .find(|d| d.id == id && d.pending_at(now))
            .ok_or("NOT_PENDING")?;
        d.last_poll = None;
        if allow {
            let expires = now + CERT_TTL;
            let cert = pki::issue(&self.shared.key, &b64d(&d.key)?, id, now, expires)?;
            d.cert_hash = Some(b64e(&sha(&cert)));
            d.cert = Some(b64e(&cert));
            d.expires = Some(expires);
            d.status = Status::Approved;
        } else {
            d.status = Status::Rejected;
        }
        self.shared.commit(&mut book, devices)
    }

    /// 대기·승인 기기를 폐기한다. 열린 연결도 끊는다. 이미 폐기됐으면 그대로 성공.
    pub fn revoke(&self, id: &str) -> Result<(), String> {
        {
            let mut book = self.shared.lock()?;
            let mut devices = book.devices.clone();
            let d = devices
                .iter_mut()
                .find(|d| d.id == id)
                .ok_or("UNKNOWN_DEVICE")?;
            if d.status == Status::Revoked {
                return Ok(());
            }
            d.last_poll = None;
            d.status = Status::Revoked;
            self.shared.commit(&mut book, devices)?;
        }
        self.shared.epoch.send_modify(|e| *e += 1);
        Ok(())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.advertisements.clear();
        if let Some(rt) = self.rt.take() {
            rt.shutdown_timeout(Duration::from_secs(2));
        }
    }
}

#[test]
fn only_valid_pending_polls_update_volatile_activity_without_extending_expiry() {
    let home = tempfile::tempdir().unwrap();
    let start = || {
        Host::start(
            home.path(),
            "127.0.0.1:0",
            Arc::new(|_, _, _| unreachable!()),
        )
        .unwrap()
    };
    let host = start();
    let enroll = || {
        let invite = super::decode_invite(&host.invite().unwrap()).unwrap();
        let (_, public) = pki::new_device_key().unwrap();
        host.shared
            .enroll(EnrollReq {
                invite: invite.s,
                key: b64e(&public),
                claim: b64e(&[1; 32]),
                name: "A".into(),
                modes: vec!["normal".into()],
                tz: "UTC".into(),
            })
            .unwrap()
    };
    let id = enroll();
    let poll = |host: &Host, id: &str, byte| {
        host.shared
            .poll(PollReq {
                id: id.into(),
                claim: b64e(&[byte; 32]),
            })
            .unwrap()
    };
    assert_eq!(poll(&host, &id, 2)["status"], "rejected");
    assert_eq!(poll(&host, "missing", 1)["status"], "rejected");
    let before = host.pending().unwrap().remove(0);
    assert!(before["lastPoll"].is_null() && before["responding"].is_null());
    assert_eq!(poll(&host, &id, 1)["status"], "pending");
    let after = host.pending().unwrap().remove(0);
    assert!(after["lastPoll"].is_i64());
    assert_eq!(after["responding"], true);
    assert_eq!(after["requestedAt"], before["requestedAt"]);
    assert!(after["remainingSecs"].as_i64().unwrap() <= before["remainingSecs"].as_i64().unwrap());
    {
        let book = host.shared.lock().unwrap();
        let d = &book.devices[0];
        let last = d.last_poll.unwrap();
        let at = |ms: u64, wall_ms: i64| Contact {
            tick: last.tick + Duration::from_millis(ms),
            wall: jiff::Timestamp::from_nanosecond(
                last.wall.as_nanosecond() + i128::from(wall_ms) * 1_000_000,
            )
            .unwrap(),
        };
        assert_eq!(d.responding(at(64_999, 64_999)), Some(true));
        assert_eq!(d.responding(at(65_000, 64_999)), Some(false));
        assert_eq!(d.responding(at(1, 65_000)), Some(false));
        assert_eq!(d.responding(at(1, -1)), Some(false));
    }
    // A second enrollment persists the device list while the first request is still active.
    let second = enroll();
    drop(host);
    let host = start();
    let restored = host.pending().unwrap().remove(0);
    assert_eq!(restored["requestedAt"], before["requestedAt"]);
    assert!(restored["lastPoll"].is_null() && restored["responding"].is_null());
    host.shared.lock().unwrap().devices[0].created = now() - PENDING_TTL;
    assert_eq!(poll(&host, &id, 1)["status"], "rejected");
    assert_eq!(host.approve(&id, true).unwrap_err(), "NOT_PENDING");
    host.approve(&second, true).unwrap();
    assert_eq!(poll(&host, &second, 1)["status"], "approved");
    assert!(
        host.shared
            .lock()
            .unwrap()
            .devices
            .iter()
            .all(|d| d.last_poll.is_none())
    );
    assert!(host.pending().unwrap().is_empty());
}

#[test]
fn certificate_expiry_is_confirmed_even_when_tls_fails_before_the_handler() {
    use super::Peer;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let host = Host::start(
        home,
        "127.0.0.1:0",
        Arc::new(|_, _, _| panic!("not authorized")),
    )
    .unwrap();
    let id = Peer::enroll(
        home,
        &host.invite().unwrap(),
        "A",
        &["normal".into()],
        "UTC",
    )
    .unwrap();
    host.approve(&id, true).unwrap();
    let peer = Peer::load(home).unwrap();
    let yesterday = now() - 86_400;
    let cert = {
        let mut book = host.shared.lock().unwrap();
        let d = &mut book.devices[0];
        d.expires = Some(yesterday);
        pki::issue(
            &host.shared.key,
            &b64d(&d.key).unwrap(),
            &id,
            yesterday - 86_400,
            yesterday,
        )
        .unwrap()
    };
    assert!(host.expired_devices().unwrap().contains(&id));
    assert_eq!(
        peer.call("sync", json!({"after":0})).unwrap_err(),
        "EXPIRED"
    );
    let path = file(home, super::PEER_FILE);
    let mut saved: Value = read_json(&path).unwrap().unwrap();
    saved["cert"] = json!(b64e(&cert));
    write_json(&path, &saved).unwrap();
    let expired = Peer::load(home).unwrap();
    assert_eq!(expired.report(json!({})).unwrap_err(), "EXPIRED");
    // Without a matching claim the TLS error alone cannot force re-registration.
    saved["claim"] = json!(b64e(
        &secret::seal(home, "link-enroll-claim", &[42; 32]).unwrap()
    ));
    write_json(&path, &saved).unwrap();
    let unknown = Peer::load(home).unwrap();
    let err = unknown.report(json!({})).unwrap_err();
    assert!(
        matches!(err.as_str(), "TLS_FAILED" | "LINK_CLOSED"),
        "{err}"
    );
}

#[test]
fn link_tickets_admit_exactly_one_device_by_server_state_and_fail_closed() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(
        dir.path(),
        "127.0.0.1:0",
        Arc::new(|_, _, _| unreachable!()),
    )
    .unwrap();
    assert_eq!(host.link().unwrap_err(), "LINK_UNAVAILABLE");
    let calls = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(Mutex::new(true));
    let (c, f) = (calls.clone(), fail.clone());
    host.set_linker(Arc::new(move |id, info, approve| {
        c.fetch_add(1, Ordering::SeqCst);
        assert!(id.len() == 16 && info["link"].is_string());
        if *f.lock().unwrap() {
            return Err("STORAGE_ERROR at /private/path".into());
        }
        approve()
    }));
    let req = |secret: &str, byte: u8| {
        let (_, public) = pki::new_device_key().unwrap();
        EnrollReq {
            invite: secret.into(),
            key: b64e(&public),
            claim: b64e(&[byte; 32]),
            name: "A".into(),
            modes: vec!["normal".into()],
            tz: "UTC".into(),
        }
    };
    let secret_of = |uri: &str| {
        let invite = format!(
            "{}{}",
            super::INVITE_PREFIX,
            &uri["kanseito://invite/".len()..]
        );
        super::decode_invite(&invite).unwrap().s
    };

    // A server-side failure burns the ticket, stores nothing and leaks no internal detail.
    let (_, uri, _) = host.link().unwrap();
    let secret = secret_of(&uri);
    let err = host.shared.enroll(req(&secret, 1)).unwrap_err();
    assert_eq!(
        err,
        (StatusCode::INTERNAL_SERVER_ERROR, "ENROLL_FAILED".into())
    );
    assert!(host.shared.lock().unwrap().devices.is_empty());
    assert_eq!(
        host.shared.enroll(req(&secret, 1)).unwrap_err().1,
        "INVITE_INVALID"
    );
    *fail.lock().unwrap() = false;

    // Manual invites never reach the linker and stay pending.
    let manual = super::decode_invite(&host.invite().unwrap()).unwrap().s;
    let pending = host.shared.enroll(req(&manual, 2)).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(host.pending().unwrap()[0]["id"], pending.as_str());

    // Concurrent claims of one link: exactly one device is admitted.
    let (link, uri, expires) = host.link().unwrap();
    assert_eq!(
        host.links().unwrap(),
        vec![json!({"id": link, "expires": expires})]
    );
    let secret = secret_of(&uri);
    // Input the server would refuse is rejected before the link is spent.
    let mut odd = req(&secret, 9);
    odd.name = "A\u{2028}B".into();
    assert_eq!(host.shared.enroll(odd).unwrap_err().1, "INVALID_REQUEST");
    assert_eq!(host.links().unwrap().len(), 1);
    let results: Vec<_> = std::thread::scope(|s| {
        let tasks: Vec<_> = (0..4u8)
            .map(|i| {
                let r = req(&secret, 10 + i);
                let shared = host.shared.clone();
                s.spawn(move || shared.enroll(r))
            })
            .collect();
        tasks.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let admitted: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
    assert_eq!(admitted.len(), 1);
    assert!(
        results
            .iter()
            .filter_map(|r| r.as_ref().err())
            .all(|e| e.1 == "INVITE_INVALID")
    );
    let id = admitted[0].clone();
    assert_eq!(host.link_ids().unwrap()[&id], link);
    assert!(
        host.pending()
            .unwrap()
            .iter()
            .all(|p| p["id"] != id.as_str())
    );
    let book = host.shared.lock().unwrap();
    let d = book.devices.iter().find(|d| d.id == id).unwrap();
    assert!(d.status == Status::Approved && d.authorization(now()).is_ok());
    drop(book);
    assert!(host.links().unwrap().is_empty());
    assert_eq!(host.cancel_link(&link).unwrap_err(), "LINK_NOT_FOUND");

    // Expired links cannot be listed, cancelled or used.
    let (old, uri, _) = host.link().unwrap();
    host.shared
        .lock()
        .unwrap()
        .invites
        .last_mut()
        .unwrap()
        .expires = now();
    assert!(host.links().unwrap().is_empty());
    assert_eq!(host.cancel_link(&old).unwrap_err(), "LINK_NOT_FOUND");
    assert_eq!(
        host.shared.enroll(req(&secret_of(&uri), 20)).unwrap_err().1,
        "INVITE_INVALID"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
