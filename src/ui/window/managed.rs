use super::*;
use crate::ui::guide::Facts;
use crate::ui::hud::parts::{HudToggle, alert_frame, mirrored_hazard_band};
use gpui_component::input::{Input, InputState};
use kanseito::network::{
    Ack,
    client::{Client, Status},
    link::discovery,
};
use kanseito::schedule::ScheduleKind;
use kanseito::scheduler::NoticeKind;
use std::net::SocketAddrV4;
use std::sync::Arc;

fn text(ko: &'static str, ja: &'static str, zh: &'static str, en: &'static str) -> &'static str {
    [ko, ja, zh, en][tr::lang() as usize]
}
fn label(m: Ack) -> &'static str {
    match m {
        Ack::Normal => text("일반 확인", "確認", "确认", "Confirm"),
        Ack::Pin | Ack::LocalPin => "PIN",
        Ack::Server => text("서버 해제", "サーバー解除", "服务器解除", "Server release"),
    }
}
fn reconnect() -> &'static str {
    text(
        "서버 연결 후 입력",
        "再接続後に入力",
        "重新连接后输入",
        "Reconnect to enter PIN",
    )
}
pub(crate) fn title() -> &'static str {
    text("서버 연결", "サーバー接続", "连接服务器", "Server link")
}
pub(crate) fn agree() -> &'static str {
    text(
        "동의하고 연결",
        "同意して接続",
        "同意并连接",
        "Agree and connect",
    )
}
pub(crate) fn confirm() -> &'static str {
    text("확인", "確認", "确认", "Confirm")
}
pub(crate) fn allow_links() -> &'static str {
    text(
        "이 PC에서 초대 링크 열기 허용",
        "このPCで招待リンクを有効化",
        "允许在此电脑上打开邀请链接",
        "Enable invite links on this PC",
    )
}
/// HUD 서버 배정 칸과 연결 창이 같은 분류를 쓴다. 첫 동기화 전에도 기록된 오류를 그대로 드러낸다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Health {
    Unpaired,
    Connecting,
    Online,
    Offline,
    Pending,
    Rejected,
    Revoked,
    Expired,
    Mismatch,
    Storage,
    Forbidden,
}
pub(super) fn health(s: &Status) -> Health {
    if s.device.is_empty() {
        return Health::Unpaired;
    }
    match s.error.as_deref() {
        Some("EXPIRED") => Health::Expired,
        Some("REVOKED") => Health::Revoked,
        Some("REJECTED") => Health::Rejected,
        Some("SERVER_PIN_MISMATCH") => Health::Mismatch,
        Some("STORAGE_ERROR") => Health::Storage,
        Some("FORBIDDEN") => Health::Forbidden,
        Some("PENDING") => Health::Pending,
        _ if s.online => Health::Online,
        Some("OFFLINE") => Health::Offline,
        _ if s.last.is_none() => Health::Connecting,
        _ => Health::Offline,
    }
}
pub(super) fn describe(h: Health) -> &'static str {
    match h {
        Health::Unpaired => text(
            "미연결 · 받은 초대 링크를 열어 서버에 연결하세요.",
            "未接続 · 届いた招待リンクを開いて接続してください。",
            "未连接 · 请打开收到的邀请链接以连接服务器。",
            "Not paired. Open the invite link you received to connect.",
        ),
        Health::Expired => text(
            "기기 인증서 만료 · 새 초대로 재등록하세요",
            "機器証明書の期限切れ · 新しい招待で再登録してください",
            "设备证书已过期，请用新邀请重新注册",
            "Device certificate expired. Pair again with a new invite.",
        ),
        Health::Revoked => text(
            "서버에서 연결 폐기 · 운영자에게 재등록을 요청하세요",
            "サーバーで接続が無効化されました。管理者に再登録を依頼してください",
            "服务器已撤销连接，请联系管理员重新注册",
            "Access revoked by the server. Ask the operator to pair again.",
        ),
        Health::Rejected => text(
            "등록 거절 또는 대기 만료 · 운영자에게 문의하세요",
            "申請拒否または申請期限切れ · 管理者に確認してください",
            "申请被拒或已超时，请联系管理员",
            "Pairing declined or timed out. Contact the operator.",
        ),
        Health::Mismatch => text(
            "서버 지문 불일치 · 운영자에게 확인하세요",
            "サーバー指紋が一致しません。管理者に確認してください",
            "服务器指纹不符，请联系管理员",
            "Server fingerprint mismatch. Check with the operator.",
        ),
        Health::Storage => text(
            "저장소 오류 · 재시도 중",
            "保存エラー · 再試行中",
            "存储错误，正在重试",
            "Storage error. Retrying.",
        ),
        Health::Forbidden => text(
            "요청 거절 · 재시도 중",
            "要求拒否 · 再試行中",
            "请求被拒，正在重试",
            "Request denied. Retrying.",
        ),
        Health::Pending => text(
            "서버 승인 대기",
            "承認待ち",
            "等待批准",
            "Awaiting approval",
        ),
        Health::Connecting => text("연결 중", "接続中", "正在连接", "Connecting"),
        Health::Online => text("연결됨", "接続済み", "已连接", "Online"),
        Health::Offline => text(
            "서버 연결 끊김 · 자동 재시도 중",
            "サーバー未接続 · 自動再試行中",
            "服务器连接中断，正在自动重试",
            "Server unreachable. Retrying automatically.",
        ),
    }
}
/// 목록이 비었을 때의 안내. 정상 연결일 때만 '배정 없음'이라고 말한다(오류·미연결은 상태 줄이 설명한다).
pub(super) fn empty_note(h: Health) -> Option<&'static str> {
    match h {
        Health::Online => Some(tr::managed_empty()),
        Health::Connecting => Some(tr::managed_waiting()),
        _ => None,
    }
}
fn connection(s: &Status) -> String {
    let state = describe(health(s));
    let mut line = format!("{}   /   {state}", s.name);
    if let Some(
        report @ ("REPORT_REJECTED: FORBIDDEN"
        | "REPORT_REJECTED: STALE_VERSION"
        | "REPORT_REJECTED: NOT_PENDING"
        | "REPORT_REJECTED: INVALID_INPUT"),
    ) = s.error.as_deref()
    {
        line.push_str("   ");
        line.push_str(report);
    }
    line
}
struct Invitation {
    ticket: String,
    identity: String,
}

struct Hub {
    path: PathBuf,
    /// `client` 모드일 때만 켠다. 다른 모드에서는 `Client::open`(= `managed.sqlite` 생성)을 부르지 않는다.
    enabled: bool,
    client: Option<Arc<Client>>,
    summary: Option<Rc<Status>>,
    invitation: Option<Invitation>,
    opening: bool,
    show: bool,
    settings: SharedSettings,
    alerts: Rc<RefCell<RedAlerts>>,
    view: Option<gpui::WeakEntity<Panel>>,
    alarm: Option<gpui::WeakEntity<Panel>>,
}
#[derive(Clone)]
struct Shared(Rc<RefCell<Hub>>);
impl gpui::Global for Shared {}
pub(super) fn init(
    path: PathBuf,
    settings: SharedSettings,
    alerts: Rc<RefCell<RedAlerts>>,
    enabled: bool,
    cx: &mut App,
) {
    cx.set_global(Shared(Rc::new(RefCell::new(Hub {
        path,
        enabled,
        client: None,
        summary: None,
        invitation: None,
        opening: false,
        show: false,
        settings,
        alerts,
        view: None,
        alarm: None,
    }))));
    if enabled {
        start(false, cx);
    }
}
pub(super) fn summary(cx: &App) -> Option<Rc<Status>> {
    cx.try_global::<Shared>()?.0.borrow().summary.clone()
}
/// 메인 창이 읽는 클라이언트 가이드 상태. 등록 여부를 아직 모르면 없다(연결된 기기에 재등록을 권하지 않게).
pub(super) fn guide_facts(cx: &App) -> Option<Facts> {
    let (paired, view) = {
        let hub = cx.try_global::<Shared>()?.0.borrow();
        (
            !hub.summary.as_ref()?.device.is_empty(),
            hub.view.as_ref().and_then(|v| v.upgrade()),
        )
    };
    Some(match view {
        Some(v) => v.read(cx).guide_facts(),
        None => Facts::Client {
            panel: false,
            offer: false,
            allow: false,
            paired,
        },
    })
}

/// Opening a URL only presents the verified target; it never submits an enrollment.
pub(crate) fn open_invite(ticket: String, cx: &mut App) {
    let Ok(identity) = kanseito::network::link::server_identity(&ticket) else {
        return;
    };
    let hub = cx.global::<Shared>().0.clone();
    let mut h = hub.borrow_mut();
    if !h.enabled {
        return;
    }
    h.invitation = Some(Invitation { ticket, identity });
    drop(h);
    start(true, cx);
}

pub(super) fn start(show: bool, cx: &mut App) {
    let hub = cx.global::<Shared>().0.clone();
    let mut h = hub.borrow_mut();
    h.show |= show;
    if !h.enabled || h.opening || h.client.is_some() {
        return;
    }
    h.opening = true;
    let path = h.path.clone();
    drop(h);
    cx.spawn(async move |cx| {
        let result = cx
            .background_spawn(async move { Client::open(&path) })
            .await;
        hub.borrow_mut().opening = false;
        let client = match result {
            Ok(c) => c,
            Err(e) => {
                eprintln!("network: {e}");
                return;
            }
        };
        hub.borrow_mut().client = Some(client.clone());
        loop {
            let c = client.clone();
            match cx.background_spawn(async move { c.tick() }).await {
                Ok(s) => cx.update(|cx| refresh(&hub, s, cx)),
                Err(e) => eprintln!("managed cache: {e}"),
            }
            cx.background_executor().timer(REFRESH).await;
        }
    })
    .detach();
}
fn refresh(hub: &Rc<RefCell<Hub>>, s: Status, cx: &mut App) {
    let mut h = hub.borrow_mut();
    let Some(client) = h.client.clone() else {
        return;
    };
    let show = std::mem::take(&mut h.show);
    let mut invitation = h.invitation.take();
    let changed = h.summary.as_deref() != Some(&s);
    if changed {
        h.summary = Some(Rc::new(s.clone()));
    }
    let alerts = h.alerts.clone();
    drop(h);
    if changed {
        cx.refresh_windows();
    }
    let mut group = alerts.borrow_mut();
    let before = group.active.len();
    group.active.retain(|a| {
        !a.id.starts_with("net:") || s.pending.iter().any(|p| !p.muted && a.id[4..] == p.slot.id)
    });
    if before != group.active.len() {
        group.refresh(cx);
    }
    drop(group);
    for alarm in [false, true] {
        let open = if alarm { !s.pending.is_empty() } else { show };
        let view = {
            let h = hub.borrow();
            (if alarm { &h.alarm } else { &h.view })
                .as_ref()
                .and_then(|v| v.upgrade())
        };
        if let Some(view) = view {
            view.update(cx, |p, cx| {
                if alarm && !open {
                    let _ = p.window.update(cx, |_, w, _| w.remove_window());
                    return;
                }
                if !alarm && show {
                    let _ = p.window.update(cx, |_, w, _| w.activate_window());
                    if let Some(offer) = invitation.take() {
                        p.offer(offer, !s.device.is_empty());
                        cx.notify();
                    }
                }
                if p.status != s {
                    p.status = s.clone();
                    if !s.device.is_empty() {
                        p.invitation = None;
                    }
                    if !s.pending.iter().any(|a| a.slot.id == p.current) {
                        p.current = String::new();
                    }
                    cx.notify();
                }
            });
        } else if open {
            let (w, h) = if alarm {
                (ALERT_W, ALERT_H)
            } else {
                (600., 530.)
            };
            let initial = s.clone();
            let offer = if alarm { None } else { invitation.take() };
            let c = client.clone();
            let handle = hub.clone();
            let future = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(w), px(h)),
                        cx,
                    ))),
                    kind: if alarm {
                        alert_kind()
                    } else {
                        WindowKind::Normal
                    },
                    focus: !alarm,
                    is_resizable: !alarm,
                    is_minimizable: !alarm,
                    window_decorations: alarm.then_some(WindowDecorations::Client),
                    // 로컬 경보와 마찬가지로 macOS의 신호등이 경보 띠를 가리지 않게 한다.
                    titlebar: if alarm && cfg!(target_os = "macos") {
                        None
                    } else {
                        Some(TitlebarOptions {
                            title: Some(if alarm {
                                "kanseito / ALERT".into()
                            } else {
                                "kanseito / LINK".into()
                            }),
                            appears_transparent: alarm,
                            traffic_light_position: None,
                        })
                    },
                    ..Default::default()
                },
                move |window, cx| {
                    if alarm {
                        keep_on_top(window);
                        window.on_window_should_close(cx, |_, _| false);
                    }
                    let view = cx.new(|cx| Panel::new(c, initial, alarm, window, cx));
                    if alarm {
                        guide::yield_to(&view, cx);
                    }
                    if let Some(offer) = offer {
                        view.update(cx, |p, cx| {
                            p.offer(offer, !p.status.device.is_empty());
                            cx.notify();
                        });
                    }
                    let mut target = handle.borrow_mut();
                    if alarm {
                        target.alarm = Some(view.downgrade())
                    } else {
                        target.view = Some(view.downgrade())
                    }
                    cx.new(|cx| Root::new(view, window, cx))
                },
            );
            let missed = if alarm {
                s.pending.first().map(|a| a.slot.id.clone())
            } else {
                None
            };
            let c = client.clone();
            cx.spawn(async move |cx| {
                if let Err(e) = future.await {
                    eprintln!("network window: {e}");
                    if let Some(id) = missed {
                        let _ = cx
                            .background_spawn(async move { c.shown(&id, false) })
                            .await;
                    }
                }
            })
            .detach();
        }
    }
}
/// 서버가 정한 강도는 기기 설정보다 앞서지만 소리를 켜고 끄는 것은 기기 설정이 정한다.
fn notice(slot: Slot) -> Notice {
    Notice {
        timer_id: format!("net:{}", slot.id),
        title: slot.title,
        body: slot.message.clone(),
        kind: NoticeKind::Fired,
        schedule_kind: Some(ScheduleKind::Alarm),
        notify_override: settings::NotifyOverride {
            message: Some(slot.message),
            alert: slot.alert,
            ..Default::default()
        },
    }
}
enum Search {
    Idle,
    Searching,
    Done(Result<Vec<SocketAddrV4>, &'static str>),
}

struct Panel {
    client: Arc<Client>,
    status: Status,
    alarm: bool,
    window: AnyWindowHandle,
    name: Entity<InputState>,
    input: Entity<InputState>,
    handles: [FocusHandle; 5],
    pin: bool,
    server: bool,
    busy: bool,
    error: String,
    #[cfg(windows)]
    links_enabled: bool,
    invitation: Option<Invitation>,
    search: Search,
    confirm_forget: bool,
    current: String,
    painted: Option<(String, bool)>,
}
impl Panel {
    fn new(
        client: Arc<Client>,
        status: Status,
        alarm: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            InputState::new(window, cx).placeholder(text(
                "이 컴퓨터 이름",
                "この端末名",
                "本机名称",
                "Computer name",
            ))
        });
        let input = cx.new(|cx| {
            let input = InputState::new(window, cx).masked(true);
            if alarm {
                input
                    .placeholder("– – – –")
                    .validate(|s, _| s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()))
            } else {
                input
            }
        });
        if !alarm {
            // 창을 닫으면 메인 창의 안내가 앞 단계로 돌아간다.
            cx.on_release(|_, cx| guide::refresh(cx)).detach();
        }
        Self {
            client,
            status,
            alarm,
            window: Window::window_handle(window),
            name,
            input,
            handles: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            pin: false,
            server: false,
            busy: false,
            error: String::new(),
            #[cfg(windows)]
            links_enabled: false,
            invitation: None,
            search: Search::Idle,
            confirm_forget: false,
            current: String::new(),
            painted: None,
        }
    }
    fn offer(&mut self, offer: Invitation, paired: bool) {
        if paired {
            self.error = text(
                "이미 연결된 기기입니다. 기존 연결을 먼저 확인하세요.",
                "接続済みです。現在の接続を確認してください。",
                "设备已连接。请先检查现有连接。",
                "Already paired. Review the current connection first.",
            )
            .into();
        } else if self.invitation.is_some() {
            self.error = text(
                "먼저 열린 초대를 취소한 뒤 새 링크를 열어 주세요.",
                "先に開いた招待をキャンセルしてから新しいリンクを開いてください。",
                "请先取消当前邀请，再打开新链接。",
                "Cancel the current invitation before opening another link.",
            )
            .into();
        } else if !self.busy {
            self.pin = false;
            self.server = false;
            self.error.clear();
            self.invitation = Some(offer);
        }
    }

    /// 초대 링크를 열려면 먼저 이 PC에 등록해야 하는지. 테스트 폴더에서는 등록하지 않는다.
    #[cfg(windows)]
    fn can_allow_links(&self) -> bool {
        self.invitation.is_none() && std::env::var_os("KANSEITO_HOME").is_none()
    }

    fn guide_facts(&self) -> Facts {
        #[cfg(windows)]
        let allow = self.can_allow_links() && !self.links_enabled;
        #[cfg(not(windows))]
        let allow = false;
        Facts::Client {
            panel: true,
            offer: self.invitation.is_some(),
            allow,
            paired: !self.status.device.is_empty(),
        }
    }

    fn button(&self, n: usize, name: &'static str) -> HudButton {
        HudButton::new(("net-act", n), name, "")
            .small()
            .track_focus(&self.handles[n])
            .aria_label(name)
            .tab_stop(true)
            .disabled(self.busy)
    }
    fn perform(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(Arc<Client>) -> Result<(), String> + Send + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error.clear();
        cx.notify();
        let c = self.client.clone();
        let selected = self.current.clone();
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { work(c) }).await;
            let _ = this.update(cx, |p, cx| {
                p.busy = false;
                if selected == p.current
                    && let Err(e) = r
                {
                    p.error = match e.as_str() {
                        "WRONG_PIN" | "INVALID_INPUT" if p.alarm => text(
                            "PIN 네 자리를 확인하세요",
                            "PINを確認してください",
                            "请检查四位 PIN",
                            "Check the four-digit PIN",
                        )
                        .into(),
                        "RATE_LIMITED" => text(
                            "잠시 후 다시 시도하세요",
                            "しばらくお待ちください",
                            "请稍后再试",
                            "Wait before retrying",
                        )
                        .into(),
                        "OFFLINE" | "UNREACHABLE" if !p.alarm => text(
                            "서버에 연결된 뒤 다시 시도하세요",
                            "サーバーに接続してからやり直してください",
                            "请在连接服务器后重试",
                            "Try again once the server is connected",
                        )
                        .into(),
                        "OFFLINE" => reconnect().into(),
                        "MODE_IN_USE" => text(
                            "이 방식을 쓰는 예약이 남아 있습니다. 서버에서 먼저 바꾸거나 삭제하세요",
                            "この方式の予約が残っています。先にサーバーで変更または削除してください",
                            "仍有预约使用此方式，请先在服务器上更改或删除",
                            "Schedules still use this mode. Change or delete them on the server first",
                        )
                        .into(),
                        "HTTP 404" => text(
                            "서버 앱을 먼저 업데이트하세요",
                            "先にサーバーのアプリを更新してください",
                            "请先更新服务器应用",
                            "Update the server app first",
                        )
                        .into(),
                        "AUTHENTICATION_REQUIRED" => text(
                            "소유자 인증 필요",
                            "所有者認証が必要です",
                            "需要所有者验证",
                            "Owner authentication required",
                        )
                        .into(),
                        "INVITE_EXPIRED" | "INVITE_INVALID" => text(
                            "새 초대를 요청하세요",
                            "新しい招待を依頼してください",
                            "请申请新邀请",
                            "Request a new invitation",
                        )
                        .into(),
                        "SERVER_PIN_MISMATCH" => text(
                            "서버 지문 불일치",
                            "サーバー指紋が一致しません",
                            "服务器指纹不符",
                            "Server fingerprint mismatch",
                        )
                        .into(),
                        _ => text(
                            "요청 실패 · 연결과 입력을 확인하세요",
                            "要求に失敗しました。接続と入力を確認してください",
                            "请求失败，请检查连接和输入",
                            "Request failed. Check the connection and input.",
                        )
                        .into(),
                    };
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn search_lan(&mut self, cx: &mut Context<Self>) {
        if self.busy || matches!(self.search, Search::Searching) {
            return;
        }
        self.search = Search::Searching;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async { discovery::browse() }).await;
            let _ = this.update(cx, |p, cx| {
                p.search = Search::Done(result);
                cx.notify();
            });
        })
        .detach();
    }

    fn discovery_row(&self, cx: &mut Context<Self>) -> Div {
        let status = match &self.search {
            Search::Idle if self.invitation.is_some() => String::new(),
            Search::Idle => text(
                "초대와 지문 확인 필요",
                "招待と指紋確認が必要",
                "仍需邀请和指纹确认",
                "Invite and fingerprint check required",
            )
            .into(),
            Search::Searching => text("검색 중…", "検索中…", "正在搜索…", "Searching…").into(),
            Search::Done(Err(_)) => text(
                "검색 불가 · 초대 링크를 여세요",
                "検索不可 · 招待リンクを開いてください",
                "无法搜索，请打开邀请链接",
                "Search unavailable. Open your invite link.",
            )
            .into(),
            Search::Done(Ok(v)) if v.is_empty() => text(
                "찾은 서버 없음",
                "サーバーなし",
                "未发现服务器",
                "No servers found",
            )
            .into(),
            Search::Done(Ok(found)) => {
                let matches = self
                    .invitation
                    .as_ref()
                    .map(|i| discovery::matches_invite(&i.ticket, found))
                    .unwrap_or_default();
                let matched = text("초대와 일치", "招待と一致", "与邀请匹配", "In invite");
                found
                    .iter()
                    .map(|addr| {
                        if matches.contains(addr) {
                            format!("{addr} ({matched})")
                        } else {
                            addr.to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("  ·  ")
            }
        };
        let status = gpui::SharedString::from(status);
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                self.button(
                    3,
                    text("LAN에서 찾기", "LAN で検索", "搜索局域网", "Find on LAN"),
                )
                .accessibility_id("lan-search")
                .disabled(self.busy || matches!(self.search, Search::Searching))
                .on_click(cx.listener(|p, _, _, cx| p.search_lan(cx))),
            )
            .child(
                div()
                    .id("lan-results")
                    .role(gpui::Role::Status)
                    .aria_label(status.clone())
                    .flex_1()
                    .min_w_0()
                    .hud_type(HudType::CodeSm)
                    .child(mixed(status, HudType::CodeSm)),
            )
    }

    fn control(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = HudTheme::normal();
        let mut body = div()
            .size_full()
            .bg(t.ground)
            .text_color(t.ink)
            .hud_type(HudType::Ui)
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .child(mirrored_hazard_band(
                22.,
                6.,
                11.,
                t.ink,
                title(),
                "NETWORK / LINK",
                false,
                &t,
            ));
        if self.status.device.is_empty() {
            let target = self
                .invitation
                .as_ref()
                .map(|i| i.identity.clone())
                .unwrap_or_else(|| {
                    text(
                        "받은 초대 링크를 이 기기에서 열어 주세요.",
                        "この端末で招待リンクを開いてください。",
                        "请在此设备上打开邀请链接。",
                        "Open the invitation link on this device.",
                    )
                    .into()
                });
            body = body
                .child(text(
                    "서버가 보낸 알림만 받습니다. 개인 일정과 명령은 공유하지 않습니다.",
                    "個人タイマーとコマンドは共有されません。",
                    "不共享本地日程和命令。",
                    "Only assigned alerts. Personal timers and commands stay private.",
                ))
                .child(Input::new(&self.name).aria_label(text(
                    "기기 이름",
                    "端末名",
                    "设备名称",
                    "Device name",
                )))
                .child(
                    div()
                        .id("link-target")
                        .role(gpui::Role::Status)
                        .aria_label(target.clone())
                        .relative()
                        .hud_type(HudType::CodeSm)
                        .text_color(t.amber)
                        .child(target)
                        .children(guide::probe(Target::Offer)),
                )
                .child(self.discovery_row(cx))
                .child(text(
                    "일반 확인 외에 허용할 방식",
                    "許可する追加方式",
                    "允许的其他方式",
                    "Additional allowed modes",
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            HudToggle::new("consent-pin", label(Ack::Pin))
                                .checked(self.pin)
                                .track_focus(&self.handles[0])
                                .disabled(self.busy)
                                .on_click(cx.listener(|p, _, _, cx| {
                                    p.pin = !p.pin;
                                    cx.notify()
                                })),
                        )
                        .child(
                            HudToggle::new("consent-server", label(Ack::Server))
                                .checked(self.server)
                                .track_focus(&self.handles[1])
                                .disabled(self.busy)
                                .on_click(cx.listener(|p, _, _, cx| {
                                    p.server = !p.server;
                                    cx.notify()
                                })),
                        ),
                )
                .child(div().text_color(t.amber).child(text(
                    "서버 해제형은 연결이 끊겨도 자동으로 닫히지 않습니다.",
                    "切断時もサーバー解除を待ちます。",
                    "离线时仍需等待服务器解除。",
                    "Server-locked alerts wait for a release, even offline.",
                )));
            #[cfg(windows)]
            if self.can_allow_links() {
                let label = if self.links_enabled {
                    text(
                        "초대 링크를 열 수 있습니다.",
                        "招待リンクが有効です。",
                        "已启用邀请链接。",
                        "Invite links enabled.",
                    )
                } else {
                    allow_links()
                };
                // 줄 전체로 늘어나지 않게 감싸 안내가 들어갈 자리를 남긴다.
                body = body.child(
                    div().flex().child(guide::mark(
                        Target::Allow,
                        self.button(4, label)
                            .disabled(self.busy || self.links_enabled)
                            .on_click(cx.listener(|p, _, _, cx| {
                                match crate::ui::deep_link::register() {
                                    Ok(()) => {
                                        p.links_enabled = true;
                                        p.error.clear();
                                    }
                                    Err(_) => {
                                        p.error = text(
                                        "링크 등록 실패 · 설치 위치를 확인하세요.",
                                        "リンクの登録に失敗しました。",
                                        "链接注册失败。",
                                        "Could not register invite links. Check the installation.",
                                    )
                                    .into();
                                    }
                                }
                                cx.notify();
                            })),
                    )),
                );
            }
            if self.invitation.is_some() {
                body = body.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(guide::mark(
                            Target::Agree,
                            self.button(2, agree())
                                .go()
                                .on_click(cx.listener(|p, _, _, cx| {
                                    let name = p.name.read(cx).value().trim().to_owned();
                                    if name.is_empty() {
                                        p.error = text(
                                            "기기 이름을 입력하세요.",
                                            "端末名を入力してください。",
                                            "请输入设备名称。",
                                            "Enter a device name.",
                                        )
                                        .into();
                                        cx.notify();
                                        return;
                                    }
                                    let Some(invite) =
                                        p.invitation.as_ref().map(|i| i.ticket.clone())
                                    else {
                                        return;
                                    };
                                    let mut modes = vec![Ack::Normal];
                                    if p.pin {
                                        modes.push(Ack::Pin)
                                    }
                                    if p.server {
                                        modes.push(Ack::Server)
                                    }
                                    p.perform(cx, move |c| {
                                        c.enroll(&invite, &name, modes).map(|_| ())
                                    });
                                })),
                        ))
                        .child(
                            self.button(4, text("취소", "キャンセル", "取消", "Cancel"))
                                .on_click(cx.listener(|p, _, _, cx| {
                                    p.invitation = None;
                                    p.error.clear();
                                    cx.notify();
                                })),
                        ),
                );
            }
        } else {
            let status = &self.status;
            let mut list = div().flex_1().min_h_0().flex().flex_col().gap_2();
            for (s, unacked) in managed_rows(status) {
                let tag = if unacked {
                    tr::managed_unacked()
                } else {
                    tr::managed_scheduled()
                };
                list = list.child(
                    div()
                        .border_1()
                        .border_color(t.line)
                        .p_2()
                        .when(unacked, |d| d.text_color(t.amber))
                        .child(format!(
                            "{tag}   /   {}   /   {}   /   {}",
                            tr::local(s.at, &Zoned::now()),
                            s.title,
                            label(s.ack)
                        )),
                );
            }
            if status.pending.is_empty() && status.next.is_empty() {
                list = list.children(empty_note(health(status)));
            }
            body = body
                .child(connection(status))
                .child(
                    div()
                        .hud_type(HudType::CodeSm)
                        .child(format!("ID   {}", status.device)),
                )
                .child(div().hud_type(HudType::CodeSm).child(status.source.clone()))
                .child(format!(
                    "SYNC   {}   /   REV {}",
                    status
                        .last
                        .map(|s| tr::local(s, &Zoned::now()))
                        .unwrap_or_else(|| "—".into()),
                    status.version,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(text(
                            "일반 확인 외에 허용할 방식",
                            "許可する追加方式",
                            "允许的其他方式",
                            "Additional allowed modes",
                        ))
                        .children(
                            [(0, "allow-pin", Ack::Pin), (1, "allow-server", Ack::Server)].map(
                                |(n, id, mode)| {
                                    let on = status.modes.contains(&mode);
                                    HudToggle::new(id, label(mode))
                                        .checked(on)
                                        .track_focus(&self.handles[n])
                                        .disabled(self.busy || !status.online)
                                        .on_click(cx.listener(move |p, _, _, cx| {
                                            let mut modes = p.status.modes.clone();
                                            modes.retain(|m| *m != mode);
                                            if !on {
                                                modes.push(mode);
                                            }
                                            p.perform(cx, move |c| c.allow(modes));
                                        }))
                                },
                            ),
                        ),
                )
                .child(text(
                    "서버 관리 · 미확인 / 다음 알림",
                    "未確認 / 次の通知",
                    "待确认 / 下一次提醒",
                    "Managed · pending / next",
                ))
                .child(list.overflow_y_scrollbar())
                .child(div().text_color(t.amber).child(if self.confirm_forget {
                    text(
                        "미결 건은 미확인으로 남고 이후 알림을 받지 않습니다.",
                        "未確認のまま通知を停止します。",
                        "待处理项仍未确认，停止接收新通知。",
                        "Outstanding alerts stay unacknowledged. Future delivery stops.",
                    )
                } else {
                    ""
                }))
                .child(
                    self.button(
                        3,
                        if self.confirm_forget {
                            text(
                                "관리 관계 파기 확정",
                                "解除を確定",
                                "确认移除",
                                "Confirm decommission",
                            )
                        } else {
                            text(
                                "관리 연결 폐기…",
                                "接続を解除…",
                                "移除管理…",
                                "Decommission…",
                            )
                        },
                    )
                    .danger()
                    .click_only()
                    .on_click(cx.listener(|p, _, w, cx| {
                        if p.confirm_forget {
                            let id = p.status.device.clone();
                            let paired = p.status.last.is_some();
                            #[cfg(windows)]
                            let parent = hwnd_of(w).map(|h| h.0 as isize);
                            #[cfg(not(windows))]
                            let parent = {
                                let _ = w;
                                None
                            };
                            p.perform(cx, move |c| {
                                if paired {
                                    kanseito::local_pin::authenticate_owner(
                                        parent,
                                        "Kanseito / Decommission",
                                    )
                                    .map_err(|_| "AUTHENTICATION_REQUIRED")?;
                                }
                                c.forget(&id)
                            });
                        }
                        p.confirm_forget = !p.confirm_forget;
                        cx.notify();
                    })),
                )
                .children(self.confirm_forget.then(|| {
                    self.button(4, text("취소", "キャンセル", "取消", "Cancel"))
                        .on_click(cx.listener(|p, _, _, cx| {
                            p.confirm_forget = false;
                            cx.notify();
                        }))
                }));
        }
        let body = body.child(div().text_color(t.danger).child(self.error.clone()));
        if self.status.device.is_empty() {
            body.id("link-pairing")
                .overflow_y_scrollbar()
                .into_any_element()
        } else {
            body.into_any_element()
        }
    }
    fn alert(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = HudTheme::normal();
        let n = self.status.pending.len();
        let idx = self
            .status
            .pending
            .iter()
            .position(|p| p.slot.id == self.current)
            .unwrap_or(0);
        let Some(a) = self.status.pending.get(idx) else {
            return div().into_any_element();
        };
        let slot = &a.slot;
        if self.current != slot.id {
            self.input.update(cx, |s, cx| s.set_value("", w, cx));
            self.error.clear();
            self.current = slot.id.clone();
        }
        if self
            .painted
            .as_ref()
            .is_none_or(|(id, r)| id != &slot.id || *r != slot.reminded)
        {
            self.painted = Some((slot.id.clone(), slot.reminded));
            let c = self.client.clone();
            let a = a.clone();
            w.on_next_frame(move |_, cx| {
                let h = cx.global::<Shared>().0.clone();
                let h = h.borrow();
                let id = a.slot.id.clone();
                if !a.muted {
                    let notice = notice(a.slot);
                    let mut dispatch = resolve_notify_dispatch(&notice, &h.settings.borrow());
                    dispatch.app_popup = true;
                    let mut group = h.alerts.borrow_mut();
                    if !group.active.iter().any(|p| p.id == notice.timer_id) {
                        if let Some((cue, true)) = dispatch.sound_event
                            && dispatch.loop_sound().is_none()
                        {
                            sound::handle_event_at(cue, true, dispatch.volume);
                        }
                        if dispatch.red {
                            group.active.push(ActiveAlert {
                                id: notice.timer_id,
                                dispatch,
                                message: Some(notice.body),
                            });
                            group.refresh(cx);
                        }
                    }
                }
                if !a.shown {
                    cx.background_spawn(async move {
                        if let Err(e) = c.shown(&id, true) {
                            eprintln!("display: {e}")
                        }
                    })
                    .detach();
                }
            });
        }
        let mut body = div()
            .size_full()
            .relative()
            .bg(t.ground)
            .text_color(t.ink)
            .hud_type(HudType::Ui)
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_hidden()
            .child(alert_frame(17., 13., 6., t.ink))
            // 드래그 영역을 상단 띠로 한정해 본문 스크롤·PIN 입력·확인과 겹치지 않는다.
            .child(
                mirrored_hazard_band(
                    24.,
                    6.,
                    11.,
                    t.ink,
                    label(slot.ack),
                    "MANAGED ALERT",
                    false,
                    &t,
                )
                .window_control_area(WindowControlArea::Drag),
            )
            .child(
                div()
                    .hud_type(HudType::Caption)
                    .child(connection(&self.status)),
            )
            .child(
                div().hud_type(HudType::CodeSm).child(
                    self.status
                        .source
                        .split("   /")
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().hud_type(HudType::Label).child(slot.title.clone()))
                    .child(div().hud_type(HudType::Title).child(slot.message.clone()))
                    .overflow_y_scrollbar(),
            );
        let needs_pairing = matches!(self.status.error.as_deref(), Some("EXPIRED" | "REVOKED"));
        if needs_pairing && matches!(slot.ack, Ack::Server | Ack::Pin) {
            body = body.child(div().text_color(t.amber).child(text(
                "미확인 알림은 운영자와 확인하세요",
                "未確認の通知は管理者に確認してください",
                "请与管理员核对未确认的提醒",
                "Review outstanding alerts with the operator",
            )));
        } else if slot.ack == Ack::Server {
            body = body.child(div().text_color(t.amber).child(text(
                "서버에서 해제할 때까지 대기",
                "サーバー解除待ち",
                "等待服务器解除",
                "Waiting for server release",
            )));
        } else if slot.ack == Ack::Pin {
            body = body
                .child(if self.status.online {
                    text(
                        "서버에서 받은 PIN 네 자리",
                        "サーバーの4桁 PIN",
                        "服务器提供的四位 PIN",
                        "Four-digit PIN from operator",
                    )
                } else {
                    reconnect()
                })
                .child(
                    Input::new(&self.input)
                        .aria_label("PIN")
                        .disabled(!self.status.online || self.busy),
                );
        }
        let mut controls = div().flex().flex_wrap().gap_2().items_center();
        if n > 1 {
            controls = controls
                .child(
                    self.button(4, text("다음", "次へ", "下一条", "Next"))
                        .on_click(cx.listener(|p, _, w, cx| {
                            let n = p.status.pending.len();
                            if n > 0 {
                                let i = p
                                    .status
                                    .pending
                                    .iter()
                                    .position(|a| a.slot.id == p.current)
                                    .unwrap_or_default();
                                p.current = p.status.pending[(i + 1) % n].slot.id.clone();
                                p.input.update(cx, |s, cx| s.set_value("", w, cx));
                                p.error.clear();
                                cx.notify();
                            }
                        })),
                )
                .child(format!("{}/{}", idx + 1, n));
        }
        controls = controls.child(if a.muted {
            // 이미 음소거한 회차: 버튼이 사라지는 대신 상태를 남긴다(비활성이라 다시 누를 수 없다).
            self.button(0, text("음소거됨", "消音中", "已静音", "Muted"))
                .disabled(true)
        } else {
            self.button(0, text("음소거", "消音", "静音", "Mute"))
                .on_click(cx.listener(|p, _, _, cx| {
                    let id = p.current.clone();
                    p.perform(cx, move |c| c.mute(&id));
                }))
        });
        if slot.ack != Ack::Server {
            controls = controls.child(
                self.button(1, confirm())
                    .go()
                    .disabled(
                        self.busy || !a.shown || (slot.ack == Ack::Pin && !self.status.online),
                    )
                    .on_click(cx.listener(|p, _, w, cx| {
                        let id = p.current.clone();
                        let pin = p.input.read(cx).value().to_string();
                        p.input.update(cx, |s, cx| s.set_value("", w, cx));
                        p.perform(cx, move |c| c.confirm(&id, &pin));
                    })),
            );
        }
        body.child(div().text_color(t.danger).child(self.error.clone()))
            .child(controls)
            .into_any_element()
    }
}
impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.alarm {
            return self.alert(w, cx);
        }
        if guide::active() {
            // 폐기 확인의 경고와 버튼을 가리지 않는다.
            guide::sync(Place::Panel, &self.guide_facts(), self.confirm_forget, cx);
        }
        if guide::orphaned_focus(Place::Panel, w) {
            w.defer(cx, |w, cx| w.blur(cx));
        }
        div()
            .relative()
            .size_full()
            .child(self.control(cx))
            .children(guide::overlay(Place::Panel))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanseito::settings::{AlertStyle, AlertTone, Settings};

    fn paired(error: Option<&str>, last: Option<Timestamp>, online: bool) -> Status {
        Status {
            device: "d".into(),
            error: error.map(Into::into),
            last,
            online,
            ..Default::default()
        }
    }

    #[test]
    fn health_reports_unpaired_and_errors_before_first_sync() {
        assert_eq!(health(&Status::default()), Health::Unpaired);
        assert_eq!(empty_note(Health::Unpaired), None);
        for (code, want) in [
            ("PENDING", Health::Pending),
            ("REJECTED", Health::Rejected),
            ("REVOKED", Health::Revoked),
            ("EXPIRED", Health::Expired),
            ("SERVER_PIN_MISMATCH", Health::Mismatch),
            ("STORAGE_ERROR", Health::Storage),
            ("FORBIDDEN", Health::Forbidden),
            ("OFFLINE", Health::Offline),
        ] {
            assert_eq!(health(&paired(Some(code), None, false)), want, "{code}");
            assert_eq!(
                empty_note(want),
                None,
                "{code} must not read as healthy empty"
            );
        }
        assert_eq!(health(&paired(None, None, false)), Health::Connecting);
        // A rejected report while still online is not a link failure.
        let now = Some(Timestamp::now());
        let report = Some("REPORT_REJECTED: FORBIDDEN");
        assert_eq!(health(&paired(report, now, true)), Health::Online);
        assert_eq!(health(&paired(None, now, false)), Health::Offline);
        assert_eq!(empty_note(Health::Online), Some(tr::managed_empty()));
    }

    #[test]
    fn health_text_is_distinct_in_every_language() {
        use Health::*;
        let all = [
            Unpaired, Connecting, Online, Offline, Pending, Rejected, Revoked, Expired, Mismatch,
            Storage, Forbidden,
        ];
        for (language, _, _) in tr::LANGUAGES {
            tr::activate(language);
            let texts: std::collections::HashSet<_> = all.map(describe).into();
            assert_eq!(texts.len(), all.len(), "{language:?}");
            assert_ne!(label(Ack::Pin), label(Ack::Server));
        }
        tr::activate(tr::UiLang::Ko);
    }

    #[test]
    fn server_strength_sets_the_screen_but_never_unmutes_the_device() {
        let at = jiff::Timestamp::UNIX_EPOCH;
        let slot = |alert| Slot {
            id: "s".into(),
            assignment_id: "a".into(),
            device_id: "d".into(),
            version: 1,
            original: at,
            at,
            title: "T".into(),
            message: "M".into(),
            ack: Ack::Normal,
            immediate: false,
            reminded: false,
            alert,
        };
        let siren = Some(AlertStyle {
            tone: AlertTone::Code102,
            ..Default::default()
        });
        let mut cfg = Settings::default();
        let plays = |alert, cfg: &Settings| {
            let d = resolve_notify_dispatch(&notice(slot(alert)), cfg);
            (d.red, d.loop_sound().is_some())
        };
        assert_eq!(plays(None, &cfg), (false, false));
        assert_eq!(plays(siren, &cfg), (true, true));
        cfg.notify.alarm.sound = false;
        assert_eq!(plays(siren, &cfg), (true, false));
        // 서버가 정하지 않으면 기기에서 고른 강도를 쓴다.
        cfg.notify.alarm.sound = true;
        cfg.notify.alarm.alert.tone = AlertTone::Code102;
        assert_eq!(plays(None, &cfg), (true, true));
    }
}
