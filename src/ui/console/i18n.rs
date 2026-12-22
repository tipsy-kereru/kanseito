//! 네 언어 문구. 활성 언어는 앱 HUD와 같은 GPUI 스레드 값이다. 기기·예약 데이터는 번역하지 않는다.

use super::data::{
    Ack, Actor, BindError, DraftError, Kind, Link, ProfileError, Repeat, SchedState, State,
    TextError,
};
use Lang::*;
pub use kanseito::settings::UiLang as Lang;
use std::fmt::Display;

pub const LANGS: [(Lang, &str); 4] = [(Ko, "한국어"), (Ja, "日本語"), (Zh, "中文"), (En, "EN")];

/// 앱 전체의 활성 언어는 하나다(`hud::i18n`). 설정에서 바꾸면 관제창도 따라가고, 관제창에서 바꿔도 앱이 따라간다.
pub fn lang() -> Lang {
    crate::ui::hud::i18n::lang()
}

pub fn activate(l: Lang) {
    crate::ui::hud::i18n::activate(l);
}

fn pick(v: [&str; 4]) -> String {
    v[lang() as usize].to_string()
}

macro_rules! catalog {
    ($( $key:ident $(($($arg:ident),+))? : [$ko:literal, $ja:literal, $zh:literal, $en:literal]; )*) => {
        $( catalog!(@key $key $(($($arg),+))? : $ko, $ja, $zh, $en); )*
        #[cfg(test)]
        pub const MESSAGES: &[[&str; 4]] = &[$([$ko, $ja, $zh, $en]),*];
    };
    (@key $key:ident : $ko:literal, $ja:literal, $zh:literal, $en:literal) => {
        pub fn $key() -> String { pick([$ko, $ja, $zh, $en]) }
    };
    (@key $key:ident ($($arg:ident),+) : $ko:literal, $ja:literal, $zh:literal, $en:literal) => {
        pub fn $key($($arg: impl Display),+) -> String {
            match lang() { Ko => format!($ko), Ja => format!($ja), Zh => format!($zh), En => format!($en) }
        }
    };
}

catalog! {
    window_error(e): ["관제 창을 열지 못함: {e}", "管制ウィンドウを開けません: {e}", "无法打开监控窗口：{e}", "Cannot open the console window: {e}"];
    bad_snapshot(e): ["서버 응답을 읽지 못함: {e}", "サーバー応答を読めません: {e}", "无法读取服务器响应：{e}", "Cannot read server response: {e}"];
    refused(m): ["요청 거부 · {m}", "要求拒否 · {m}", "请求被拒绝 · {m}", "Refused · {m}"];
    bad_response: ["서버 응답 형식이 맞지 않습니다.", "サーバー応答の形式が違います。", "服务器响应格式不符。", "Unexpected server response."];
    server_down: ["서버 응답 없음", "サーバー応答なし", "服务器无响应", "Server not responding"];
    server_down_detail(e): ["관제 서비스에 연결하지 못했습니다. 마지막으로 받은 상태를 표시합니다. ({e})", "管理サービスに接続できません。最後に受信した状態を表示中です。（{e}）", "无法连接管理服务。显示最后收到的状态。（{e}）", "Cannot reach the console service. Showing the last known state. ({e})"];
    connecting: ["서버 상태를 읽는 중", "サーバー状態を読込中", "正在读取服务器状态", "Reading server state"];
    running: ["운영 중", "稼働中", "运行中", "RUNNING"];
    automation_paused: ["자동화 일시정지", "自動化一時停止", "自动化已暂停", "AUTOMATION PAUSED"];
    no_bind: ["접속 주소 미설정", "接続アドレス未設定", "未设置监听地址", "No bind address"];
    privacy: ["개인 타이머 비공개 · 알림 전용", "個人タイマー非公開 · 通知専用", "个人计时器不公开 · 仅通知", "Personal timers private · alerts only"];
    console_title: ["서버 관제", "サーバー管制", "服务器监控", "Server console"];
    editor_title: ["알람 예약", "アラーム予約", "闹钟预约", "Schedule alarm"];
    agent_title: ["자동화 관제", "自動化管制", "自动化监控", "Automation"];
    pairing: ["기기 연결", "機器接続", "设备连接", "Pairing"];
    editing: ["예약 편집", "予約編集", "编辑预约", "EDIT"];
    new_schedule: ["새 예약", "新規予約", "新预约", "NEW"];
    applied: ["적용됨", "適用済み", "已应用", "Applied"];
    back: ["← 관제로", "← 管制へ", "← 返回监控", "← Console"];
    add_schedule: ["예약 추가", "予約追加", "添加预约", "Add schedule"];
    automation: ["자동화", "自動化", "自动化", "Automation"];
    link_devices: ["기기 연결", "機器接続", "设备连接", "Link device"];
    link_pending(n): ["기기 연결 · 요청 {n}", "機器接続 · 要求 {n}", "设备连接 · 请求 {n}", "Link · {n} requests"];
    clients: ["관리 기기", "管理機器", "受管设备", "Clients"];
    recent: ["최근 기록", "最近の記録", "最近记录", "Event log"];
    no_records: ["기록 없음", "記録なし", "暂无记录", "No records"];
    agent_log: ["자동화 기록 보기 →", "自動化記録を見る →", "查看自动化记录 →", "Automation log →"];
    no_devices: ["등록된 기기 없음", "登録機器なし", "暂无已登记设备", "No devices"];
    no_devices_hint: ["등록된 기기가 없습니다. 기기 연결에서 일회용 초대를 만드세요.", "登録された機器がありません。機器接続でワンタイム招待を作成してください。", "暂无已登记设备。请在设备连接中创建一次性邀请。", "No devices yet. Create a one-time invite under Link device."];
    never_connected: ["최초 접속 전", "未接続", "从未连接", "Never connected"];
    online: ["온라인", "オンライン", "在线", "ONLINE"];
    offline: ["오프라인", "オフライン", "离线", "OFFLINE"];
    sync_ok: ["최근 동기화 성공", "直近の同期成功", "近期同步成功", "Recent sync succeeded"];
    no_sync: ["최근 동기화 없음", "直近の同期なし", "近期未同步", "No recent sync"];
    sync_required: ["동기화 필요", "同期が必要", "需要同步", "Sync required"];
    versions(a, v): ["적용 {a} / 서버 {v}", "適用 {a} / サーバー {v}", "已应用 {a} / 服务器 {v}", "Applied {a} / server {v}"];
    apply_wait: ["적용 대기", "適用待ち", "等待应用", "Pending"];
    status_unknown: ["상태 확인 불가", "状態不明", "状态未知", "Status unknown"];
    remind_blocked(reason): ["재알림 불가 · {reason}", "再通知不可 · {reason}", "无法再次提醒 · {reason}", "Cannot remind · {reason}"];
    suspended: ["배정 중지", "割当停止", "已停止分配", "SUSPENDED"];
    delivering: ["전달 대기", "配信待ち", "等待送达", "Delivering"];
    skew_short(s): ["시각 오차 {s}초", "時刻ずれ {s}秒", "时钟偏差 {s} 秒", "Clock skew {s}s"];
    skew_detail(s): ["기기 시각이 서버와 {s}초 다릅니다. 기기의 OS 시각은 바꾸지 않습니다.", "機器の時刻がサーバーと {s}秒ずれています。機器のOS時刻は変更しません。", "设备时钟与服务器相差 {s} 秒。不会修改设备的系统时间。", "Device clock differs from the server by {s}s. The device OS clock is not changed."];
    offline_detail: ["기기에 이미 저장된 예약은 계속 울립니다.", "機器に保存済みの予約は引き続き鳴ります。", "设备上已保存的预约仍会响起。", "Schedules already stored on the device keep firing."];
    certificate_expired: ["기기 인증서 만료 · 미결 건을 확인하고 새 초대로 다시 등록하세요.", "機器証明書の期限切れ · 未処理分を確認し、新しい招待で再登録してください。", "设备证书已过期。请核对待处理项，再用新邀请重新注册。", "Device certificate expired. Review outstanding alerts and pair again with a new invite."];
    suspended_detail: ["새 배정 중지. 이미 열린 알림 창은 닫지 않습니다.", "新規割当停止中。既に開いた通知は閉じません。", "已停止新分配。已打开的通知不会关闭。", "New assignments stopped. Open alerts are not closed."];
    report_rejected: ["보고 거절 이력", "報告拒否の履歴", "报告拒绝记录", "Report rejection"];
    last_rejection(at, code): ["최근 보고 거절 · {at} · {code}", "直近の報告拒否 · {at} · {code}", "最近一次报告被拒 · {at} · {code}", "Last report rejected · {at} · {code}"];
    last_contact(t): ["마지막 접촉 {t}", "最終接触 {t}", "最后联系 {t}", "Last contact {t}"];
    cached_until(t): ["기기 저장분 {t}까지", "機器保存分 {t}まで", "设备已存至 {t}", "Stored on device until {t}"];
    rename: ["이름 변경", "名前変更", "重命名", "Rename"];
    suspend_assign: ["배정 중지", "割当停止", "停止分配", "Suspend"];
    suspended_assign: ["새 배정을 중지했습니다. 열린 창은 그대로입니다.", "新規割当を停止しました。開いた通知はそのままです。", "已停止新分配。已打开的通知保持不变。", "New assignments stopped. Open alerts stay open."];
    resume_assign: ["배정 재개", "割当再開", "恢复分配", "Resume"];
    resumed_assign: ["배정을 재개했습니다.", "割当を再開しました。", "已恢复分配。", "Assignments resumed."];
    revoke: ["연결 폐기", "接続破棄", "撤销连接", "Revoke"];
    alert_history: ["알림 이력 · 예약 시각순", "通知履歴 · 予定時刻順", "提醒记录 · 按预定时间", "Alert history · by scheduled time"];
    current_occurrence: ["진행 중인 알림", "進行中の通知", "进行中的提醒", "Active alert"];
    upcoming: ["예정된 알림", "予定された通知", "即将到来的提醒", "Upcoming alert"];
    archived: ["삭제된 예약", "削除済みの予定", "已删除的计划", "Deleted schedule"];
    dismiss_notice: ["닫기", "閉じる", "关闭", "Dismiss"];
    next_pending: ["다음 미결", "次の未確認", "下一待办", "Next pending"];
    message_label: ["MESSAGE / 알림 문구", "MESSAGE / 通知文", "MESSAGE / 提醒文字", "MESSAGE"];
    scheduled_label: ["예약 시각 / SCHEDULED", "予約時刻 / SCHEDULED", "预约时间 / SCHEDULED", "SCHEDULED"];
    occ_version(v): ["회차 버전 v{v}", "回バージョン v{v}", "场次版本 v{v}", "Occurrence v{v}"];
    step_saved: ["서버 저장", "サーバー保存", "服务器保存", "Server saved"];
    step_applied: ["기기 적용", "機器適用", "设备应用", "Device applied"];
    step_shown: ["화면 표시", "画面表示", "屏幕显示", "Displayed"];
    done_mark: ["완료", "完了", "完成", "Done"];
    display_failed: ["표시 실패", "表示失敗", "显示失败", "Display failed"];
    undelivered: ["미전달", "未配信", "未送达", "Undelivered"];
    skipped: ["건너뜀", "スキップ", "已跳过", "Skipped"];
    show_pin: ["PIN 보기", "PIN表示", "查看 PIN", "Show PIN"];
    reissue_pin: ["PIN 재발급", "PIN再発行", "重新签发 PIN", "Reissue PIN"];
    pin_visible: ["PIN 표시 중", "PIN表示中", "PIN 显示中", "PIN visible"];
    pin_hidden: ["PIN 가림", "PIN非表示", "PIN 已隐藏", "PIN hidden"];
    pin_hides(s): ["{s}초 후 숨김 · 구두 등 별도 경로로 전달", "{s}秒後に非表示 · 口頭など別経路で伝達", "{s} 秒后隐藏 · 请通过口头等其他途径告知", "Hides in {s}s · pass it on another channel"];
    pin_scope: ["서버에서만 표시 · 이번 회차 전용", "サーバーのみ表示 · この回専用", "仅在服务器显示 · 仅限本场次", "Server only · this occurrence only"];
    release_this: ["이 회차 해제", "この回を解除", "解除本场次", "Release this one"];
    remind: ["재알림", "再通知", "再次提醒", "Remind"];
    reminded: ["재알림 완료", "再通知済み", "已再次提醒", "Reminded"];
    remind_saved: ["재알림을 저장했습니다. 기기 반영은 상태로 확인하세요.", "再通知を保存しました。機器への反映は状態で確認してください。", "已保存再次提醒。请通过状态确认设备是否生效。", "Reminder saved. Check the status for device delivery."];
    reschedule: ["이번만 변경", "今回のみ変更", "仅本次改时", "Move this one"];
    skip: ["건너뛰기", "スキップ", "跳过", "Skip"];
    schedules: ["관리 예약", "管理予約", "受管预约", "Schedules"];
    no_schedules: ["이 기기의 관리 예약이 없습니다.", "この機器の管理予約はありません。", "该设备暂无受管预约。", "No managed schedules on this device."];
    col_time: ["시각", "時刻", "时间", "Time"];
    col_title: ["제목", "タイトル", "标题", "Title"];
    col_repeat: ["반복", "繰り返し", "重复", "Repeat"];
    col_ack: ["확인 방식", "確認方式", "确认方式", "Dismissal"];
    col_state: ["상태", "状態", "状态", "State"];
    by_agent(name): ["자동화 · {name}", "自動化 · {name}", "自动化 · {name}", "Automation · {name}"];
    resume: ["재개", "再開", "恢复", "Resume"];
    pause_repeat: ["반복 일시정지", "繰り返し一時停止", "暂停重复", "Pause repeat"];
    paused_note: ["반복을 일시정지했습니다. 이미 열린 창은 닫지 않습니다.", "繰り返しを一時停止しました。開いた通知は閉じません。", "已暂停重复。已打开的通知不会关闭。", "Repeat paused. Open alerts are not closed."];
    delete: ["삭제", "削除", "删除", "Delete"];
    edit: ["예약 편집 →", "予約編集 →", "编辑预约 →", "Edit →"];
    saved: ["저장했습니다.", "保存しました。", "已保存。", "Saved."];
    schedule_saved: ["서버에 예약을 저장했습니다.", "サーバーに予定を保存しました。", "计划已保存到服务器。", "Schedule saved on the server."];
    targets: ["대상", "対象", "对象", "Targets"];
    title: ["제목", "タイトル", "标题", "Title"];
    message: ["메시지", "メッセージ", "消息", "Message"];
    schedule_kind: ["일정", "日程", "日程", "Schedule"];
    when: ["시각", "時刻", "时间", "When"];
    time: ["시각 (HH:MM)", "時刻 (HH:MM)", "时间 (HH:MM)", "Time (HH:MM)"];
    timezone: ["시간대", "タイムゾーン", "时区", "Time zone"];
    duration: ["간격 (30m · 1h30m)", "間隔 (30m · 1h30m)", "间隔 (30m · 1h30m)", "Duration (30m · 1h30m)"];
    once_hint: ["서버가 확정한 시작 시각부터 한 번 울립니다. 숫자만 쓰면 분입니다.", "サーバー確定の開始時刻から1回鳴ります。数字のみは分です。", "从服务器确定的开始时间起响一次。仅数字表示分钟。", "Fires once from the server-confirmed start. A bare number means minutes."];
    every_hint: ["최소 1분. 숫자만 쓰면 분입니다.", "最短1分。数字のみは分です。", "最短 1 分钟。仅数字表示分钟。", "At least 1 minute. A bare number means minutes."];
    daily: ["매일", "毎日", "每天", "Daily"];
    weekdays: ["평일", "平日", "工作日", "Weekdays"];
    weekend: ["주말", "週末", "周末", "Weekends"];
    once_day: ["1회", "1回", "一次", "Once"];
    dismissal: ["확인 방식", "確認方式", "确认方式", "Dismissal"];
    not_allowed_by(names): ["{names} 미허용", "{names} 未許可", "{names} 不允许", "Not allowed by {names}"];
    ack_note_normal: ["수신자가 확인을 누르면 종료합니다. 오프라인에서도 확인 기록은 기기에 남습니다.", "受信者が確認を押すと終了します。オフラインでも確認記録は機器に残ります。", "接收者点击确认即结束。离线时确认记录也会保存在设备上。", "Ends when the recipient confirms. The record stays on the device even offline."];
    ack_note_pin: ["회차마다 새 PIN을 발급합니다. 정답은 서버에서만 볼 수 있고 입력하려면 연결이 필요합니다.", "回ごとに新しいPINを発行します。正解はサーバーでのみ見られ、入力には接続が必要です。", "每场次签发新 PIN。答案仅在服务器可见，输入需要连接。", "A new PIN per occurrence. Only the server can see it, and entering it needs a connection."];
    ack_note_server: ["기기에는 확인·PIN·닫기 버튼이 없습니다. 서버가 이 회차를 해제해야 닫힙니다.", "機器には確認・PIN・閉じるボタンがありません。サーバーがこの回を解除すると閉じます。", "设备上没有确认、PIN 或关闭按钮。需由服务器解除本场次才会关闭。", "No confirm, PIN or close on the device. It closes only when the server releases this occurrence."];
    next_two: ["다음 두 회차", "次の2回", "接下来两次", "Next two"];
    device_vs_server: ["기기 시각 / 서버 시각", "機器時刻 / サーバー時刻", "设备时间 / 服务器时间", "Device / server time"];
    preview_wait: ["계산 중…", "計算中…", "计算中…", "Calculating…"];
    preview_none: ["예정된 회차가 없습니다.", "予定された回がありません。", "没有预定场次。", "No upcoming occurrences."];
    no_command: ["이 예약은 명령을 실행하지 않습니다.", "この予約はコマンドを実行しません。", "此预约不会执行命令。", "This schedule runs no command."];
    save: ["저장", "保存", "保存", "Save"];
    save_changes: ["변경 저장", "変更を保存", "保存更改", "Save changes"];
    rx_preview: ["수신 화면 미리보기", "受信画面プレビュー", "接收画面预览", "Recipient preview"];
    server_alert: ["서버 알림", "サーバー通知", "服务器提醒", "SERVER ALERT"];
    managed_source: ["서버 · 관리 예약", "サーバー · 管理予約", "服务器 · 受管预约", "Server · managed schedule"];
    rx_normal: ["수신자가 확인을 누릅니다.", "受信者が確認を押します。", "接收者点击确认。", "The recipient presses Confirm."];
    rx_pin: ["서버 운영자에게 받은 PIN을 입력하세요.", "サーバー運用者から受け取ったPINを入力してください。", "请输入从服务器管理员处获得的 PIN。", "Enter the PIN from the server operator."];
    rx_server: ["서버가 해제할 때까지 창이 남습니다.", "サーバーが解除するまで画面が残ります。", "在服务器解除前窗口保持显示。", "Stays open until the server releases it."];
    rx_silent: ["미리보기에서는 소리가 나지 않습니다.", "プレビューでは音が鳴りません。", "预览不会发出声音。", "The preview makes no sound."];
    ack_blocked: ["받는 기기의 서버 연결 창에서 허용하면 고를 수 있습니다.", "受信機器の「サーバー接続」で許可すると選べます。", "在接收设备的“连接服务器”窗口中允许后即可选择。", "Allow it in the recipient's Server link window to use it."];
    strength: ["알림 강도", "通知の強さ", "提醒强度", "Strength"];
    by_device: ["기기 설정 따름", "機器の設定", "按设备设置", "Device settings"];
    ding: ["띵", "短いベル", "短铃", "Ding"];
    standard_tone: ["기본음", "標準音", "标准音", "Default"];
    siren: ["사이렌", "サイレン", "警笛", "Siren"];
    screen_label: ["화면", "画面", "画面", "Screen"];
    screen_auto: ["자동", "自動", "自动", "Auto"];
    popup_only: ["팝업만", "通知窓のみ", "仅弹窗", "Popup only"];
    red_alert: ["적색 경보", "赤色警報", "红色警报", "Red alert"];
    volume_label: ["음량", "音量", "音量", "Volume"];
    volume_low: ["작게", "小", "低", "Low"];
    volume_normal: ["보통", "中", "中", "Normal"];
    volume_high: ["크게", "大", "高", "High"];
    strength_blocked(names): ["{names}: 앱을 업데이트해야 강도를 정할 수 있습니다.", "{names}: アプリの更新後に強さを指定できます。", "{names}：更新应用后才能指定强度。", "{names}: update the app to set the strength."];
    rx_server_set: ["알림 강도는 서버가 정합니다. 기기가 무음이면 소리는 나지 않습니다.", "強さはサーバーが決めます。機器が消音なら音は鳴りません。", "强度由服务器指定。设备静音时不会发声。", "The server sets the strength. A muted device stays silent."];
    rx_settings: ["알림 강도와 무음은 수신 기기 설정을 따릅니다.", "通知の強さと消音は受信機器の設定に従います。", "提醒强度与静音遵循接收设备的设置。", "Alert strength and mute follow the device's settings."];
    server: ["서버", "サーバー", "服务器", "Server"];
    bind_now: ["현재 접속 주소", "現在の接続アドレス", "当前监听地址", "Current bind"];
    bind_label: ["접속 주소 (사설 LAN · Tailscale)", "接続アドレス (プライベートLAN · Tailscale)", "监听地址（私有局域网 · Tailscale）", "Bind address (private LAN · Tailscale)"];
    bind_hint: ["사설 IP:포트를 쉼표로 구분하세요. 방화벽과 라우터는 바꾸지 않습니다.", "プライベートIP:ポートをカンマで区切ります。ファイアウォールとルーターは変更しません。", "请用英文逗号分隔私有 IP:端口。不会修改防火墙和路由器。", "Separate private IP:port pairs with commas. Firewall and router are not changed."];
    apply: ["적용", "適用", "应用", "Apply"];
    bind_saved: ["접속 주소를 저장했습니다.", "接続アドレスを保存しました。", "已保存监听地址。", "Bind address saved."];
    mdns_off: ["LAN 검색 꺼짐", "LAN 検索 オフ", "局域网发现已关闭", "LAN discovery OFF"];
    mdns_on: ["LAN 검색 켜짐", "LAN 検索 オン", "局域网发现已开启", "LAN discovery ON"];
    mdns_hint: ["이번 실행에만 사설 IPv4 주소와 포트를 알립니다.", "今回のみプライベート IPv4 とポートを公開します。", "仅本次运行公布私有 IPv4 地址和端口。", "Share private IPv4 and port for this session only."];
    mdns_requires_lan: ["사설 LAN IPv4 주소로 수신해야 합니다.", "プライベート LAN の IPv4 で待ち受けてください。", "请先监听局域网私有 IPv4 地址。", "Bind a private LAN IPv4 address first."];
    one_time_invite: ["기기 초대", "端末を招待", "邀请设备", "Invite device"];
    invite_hint: ["링크당 기기 1대 · 5분 이내에 처음 동의한 기기가 바로 연결됩니다. 받는 사람에게만 공유하세요.", "1リンクにつき1台。5分以内に最初に同意した端末が接続されます。相手にだけ共有してください。", "每个链接限一台设备。5 分钟内首台同意的设备会自动连接。请仅分享给接收人。", "One device per link. The first to accept within 5 minutes connects automatically. Share privately."];
    new_invite: ["새 초대 링크", "リンクを作成", "新建邀请链接", "New invite link"];
    waiting: ["초대 대기", "招待中", "等待接受", "Unclaimed"];
    invite_none: ["링크가 없습니다. 왼쪽에서 새 초대 링크를 만드세요.", "左側で招待リンクを作成してください。", "请在左侧新建邀请链接。", "Create an invite link on the left to get started."];
    cancel_link: ["초대를 취소할까요?", "招待を取り消しますか？", "撤销邀请？", "Cancel invitation?"];
    link_deleted: ["초대 링크를 삭제했습니다.", "招待リンクを削除しました。", "邀请链接已删除。", "Invite link deleted."];
    copy: ["링크 복사", "リンクをコピー", "复制链接", "Copy link"];
    copied: ["초대 링크를 복사했습니다.", "招待リンクをコピーしました。", "已复制邀请链接。", "Invite link copied."];
    copy_origin: ["링크를 만든 창에서만 복사할 수 있습니다.", "作成したウィンドウでのみコピーできます。", "只能在创建链接的窗口中复制。", "Copy this link in the window that created it."];
    scope_label: ["등록 대상", "登録対象", "登记范围", "Scope"];
    scope_value: ["알림 전용", "通知専用", "仅通知", "Alerts only"];
    private_label: ["개인 일정 · 명령 조회", "個人予定 · コマンド参照", "个人日程 · 命令查看", "Personal timers · commands"];
    not_allowed: ["허용 안 함", "許可しない", "不允许", "Not allowed"];
    requests: ["초대 링크 관리", "招待リンク管理", "邀请链接管理", "Invite links"];
    compare_both: ["양쪽에서 같은 요청인지 확인하세요. 일치하지 않으면 거절하세요.", "双方で同じ要求か確認してください。一致しなければ拒否してください。", "请在双方确认是同一请求。不一致请拒绝。", "Confirm both sides show the same request. Decline if they differ."];
    linked_devices: ["연결된 기기", "登録済みの機器", "已关联的设备", "Linked devices"];
    approval_requests: ["승인 대기", "承認待ち", "等待批准", "Awaiting approval"];
    links_hint: ["초대 삭제는 미사용 링크를 취소합니다. 연결 폐기는 해당 기기의 재접속도 차단합니다.", "招待の削除は未使用リンクを無効にします。接続を破棄すると再接続もできません。", "删除邀请将取消未使用的链接。撤销连接也会阻止设备重新连接。", "Delete cancels an unused invite. Revoke also blocks the device from reconnecting."];
    request_of(name): ["{name}의 등록 요청", "{name} の登録要求", "{name} 的登记请求", "Request from {name}"];
    request_id: ["요청 식별값", "要求識別値", "请求标识", "Request ID"];
    responding: ["응답 중", "応答あり", "正在响应", "Responding"];
    poll_stale: ["응답 지연", "応答遅延", "响应超时", "Stale"];
    poll_times(start, last): ["요청 {start}  ·  마지막 조회 {last}", "要求 {start}  ·  最終照会 {last}", "请求 {start}  ·  上次查询 {last}", "Requested {start}  ·  Last poll {last}"];
    expires_in(left): ["만료까지 {left}", "期限まで {left}", "剩余 {left}", "Expires in {left}"];
    requesting_device: ["요청 기기", "要求機器", "请求设备", "Device"];
    allowed_modes: ["허용 확인 방식", "許可する確認方式", "允许的确认方式", "Allowed dismissal"];
    fingerprint: ["기기 키 지문", "機器鍵フィンガープリント", "设备密钥指纹", "Device key fingerprint"];
    approve: ["동의", "承認", "同意", "Approve"];
    approved: ["등록을 승인했습니다. 기기 인증서가 발급됩니다.", "登録を承認しました。機器証明書が発行されます。", "已批准登记。将签发设备证书。", "Approved. A device certificate is issued."];
    decline: ["거절", "拒否", "拒绝", "Decline"];
    declined: ["등록 요청을 거절했습니다.", "登録要求を拒否しました。", "已拒绝登记请求。", "Request declined."];
    profiles: ["프로필", "プロファイル", "配置", "Profiles"];
    add_profile: ["프로필 추가", "プロファイル追加", "添加配置", "Add profile"];
    no_profiles: ["자동화 프로필이 없습니다. 기본은 권한 없음입니다.", "自動化プロファイルがありません。既定は権限なしです。", "暂无自动化配置。默认无权限。", "No automation profiles. Default is no access."];
    offline_no_remind: ["판단은 하네스가, 허용 여부와 상태 변경은 서버가 맡습니다. 재알림에는 온라인 상태와 최근 동기화 성공이 필요합니다.", "判断はハーネス、許可と状態変更はサーバーが担います。再通知にはオンライン状態と直近の同期成功が必要です。", "判断由调用方负责，许可与状态变更由服务器负责。再次提醒需要设备在线且近期同步成功。", "The harness decides; the server checks rights and changes state. Reminders require an online device and a recent successful sync."];
    profile_active: ["실행 중", "実行中", "运行中", "ACTIVE"];
    profile_expired: ["만료", "期限切れ", "已过期", "EXPIRED"];
    withdraw: ["철회", "取消", "撤销", "Revoke"];
    hours: ["허용 시간", "許可時間", "允许时段", "Hours"];
    hours_hint: ["서버 시각 · 시작은 끝보다 빨라야 합니다", "サーバー時刻 · 開始は終了より前", "服务器时间 · 开始必须早于结束", "Server time · start must precede end"];
    start_hour: ["시작 시", "開始時", "开始时", "Start hour"];
    end_hour: ["끝 시", "終了時", "结束时", "End hour"];
    rights: ["권한", "権限", "权限", "Rights"];
    modes: ["확인 방식", "確認方式", "确认方式", "Dismissal modes"];
    release_right: ["서버 강제 해제", "サーバー強制解除", "服务器强制解除", "Server release"];
    pin_right: ["PIN 열람", "PIN閲覧", "查看 PIN", "PIN access"];
    granted: ["허용", "許可", "允许", "Granted"];
    no_right: ["권한 없음", "権限なし", "无权限", "None"];
    limit: ["빈도 상한", "頻度上限", "频率上限", "Rate limit"];
    limit_hint: ["시간당 쓰기 1–3600", "1時間あたり書込 1–3600", "每小时写入 1–3600", "writes per hour 1–3600"];
    per_hour(n): ["시간당 {n}회", "1時間 {n}回", "每小时 {n} 次", "{n} per hour"];
    expires: ["만료", "期限", "到期", "Expires"];
    days_hint: ["일 후 만료 (1–365)", "日後に期限 (1–365)", "天后到期（1–365）", "days from now (1–365)"];
    own_only: ["자기 예약만", "自分の予約のみ", "仅限自己的预约", "Own schedules only"];
    scope: ["범위", "範囲", "范围", "Scope"];
    yes: ["예", "はい", "是", "Yes"];
    no: ["아니요", "いいえ", "否", "No"];
    profile_name: ["프로필 이름", "プロファイル名", "配置名称", "Profile name"];
    release_default_off: ["운영자 해제 권한(서버 해제형 회차 해제)은 기본 꺼짐입니다. 필요한 기기에만 켜세요. PIN 열람은 위임할 수 없습니다.", "運用者解除権限（サーバー解除型の回の解除）は既定でオフです。必要な機器にのみ付与してください。PIN閲覧は委任できません。", "运营者解除权限（解除服务器解除型场次）默认关闭。仅为需要的设备开启。PIN 查看无法委托。", "Release rights are off by default; grant them only where needed. PIN access cannot be delegated."];
    filter_by(name): ["{name} 기록만 보기", "{name} の記録のみ表示", "仅显示 {name} 的记录", "Show only {name}"];
    audit: ["판단과 실행 기록", "判断と実行の記録", "判断与执行记录", "Audit log"];
    audit_of(name): ["{name} 실행 기록", "{name} の実行記録", "{name} 的执行记录", "Audit · {name}"];
    audit_legend: ["녹색 = 사용자 확인 · 주황 = 운영자 · 노랑 = 자동화. 서버 해제는 사용자 확인이 아닙니다.", "緑 = 利用者確認 · 橙 = 運用者 · 黄 = 自動化。サーバー解除は利用者確認ではありません。", "绿色 = 用户确认 · 橙色 = 运营者 · 黄色 = 自动化。服务器解除不等于用户确认。", "Green = user confirmed · orange = operator · yellow = automation. A server release is not a user confirmation."];
    issue: ["발급", "発行", "签发", "Issue"];
    cancel: ["취소", "キャンセル", "取消", "Cancel"];
    pause_automation: ["자동화 일시정지", "自動化一時停止", "暂停自动化", "Pause automation"];
    resume_automation: ["자동화 재개", "自動化再開", "恢复自动化", "Resume automation"];
    automation_paused_note: ["모든 자동화를 멈췄습니다. 이미 기기에 적용된 예약은 그대로입니다.", "すべての自動化を停止しました。機器に適用済みの予約はそのままです。", "已暂停全部自动化。已应用到设备的预约保持不变。", "All automation paused. Schedules already on devices stay."];
    automation_resumed: ["자동화를 재개했습니다.", "自動化を再開しました。", "已恢复自动化。", "Automation resumed."];
    profile_issued: ["프로필을 발급했습니다. 자격 정보는 서버 보호 저장소에만 있습니다.", "プロファイルを発行しました。資格情報はサーバーの保護ストアにのみあります。", "已签发配置。凭据仅保存在服务器受保护存储中。", "Profile issued. Credentials stay in the server's protected store."];
    profile_revoked: ["프로필을 철회했습니다. 확정된 결정은 되돌리지 않습니다.", "プロファイルを取消しました。確定済みの決定は戻しません。", "已撤销配置。已确定的决定不会回滚。", "Profile revoked. Settled decisions are not undone."];
    release_q: ["이 회차만 해제할까요?", "この回だけ解除しますか？", "仅解除本场次？", "Release only this occurrence?"];
    alert_text(m): ["알림: {m}", "通知: {m}", "提醒：{m}", "Alert: {m}"];
    release_warn: ["사용자가 확인한 것으로 기록되지 않습니다. 다음 예약은 유지합니다.", "利用者が確認したとは記録されません。次の予約は維持されます。", "不会记录为用户已确认。后续预约保持不变。", "This is not recorded as a user confirmation. Later schedules stay."];
    reason: ["사유 (필수)", "理由（必須）", "原因（必填）", "Reason (required)"];
    release_go: ["서버에서 해제", "サーバーで解除", "在服务器解除", "Release on server"];
    release_saved: ["해제 결정을 저장했습니다. 기기가 적용을 회신해야 닫힙니다.", "解除決定を保存しました。機器が適用を返すと閉じます。", "已保存解除决定。设备回报应用后才会关闭。", "Release saved. It closes once the device reports applying it."];
    reschedule_q: ["이 회차만 시각을 바꿀까요?", "この回だけ時刻を変えますか？", "仅修改本场次时间？", "Move only this occurrence?"];
    reschedule_tz(tz): ["기기 시간대 {tz} 기준 YYYY-MM-DD HH:MM", "機器タイムゾーン {tz} 基準 YYYY-MM-DD HH:MM", "按设备时区 {tz}：YYYY-MM-DD HH:MM", "In the device time zone {tz}: YYYY-MM-DD HH:MM"];
    reschedule_warn: ["반복 규칙은 바뀌지 않습니다. 이미 표시됐거나 다른 버전이면 서버가 거부합니다.", "繰り返し規則は変わりません。既に表示済みか別バージョンならサーバーが拒否します。", "重复规则不变。若已显示或版本不同，服务器会拒绝。", "The repeat rule is unchanged. The server refuses if it was already shown or the version differs."];
    new_time: ["새 시각", "新しい時刻", "新时间", "New time"];
    reschedule_saved: ["이번 알림의 변경 시각을 서버에 저장했습니다.", "変更した通知時刻をサーバーに保存しました。", "已将本次提醒的新时间保存到服务器。", "New alert time saved on the server."];
    when_error: ["시각을 YYYY-MM-DD HH:MM 형식으로 입력하세요.", "時刻を YYYY-MM-DD HH:MM 形式で入力してください。", "请按 YYYY-MM-DD HH:MM 格式输入时间。", "Enter the time as YYYY-MM-DD HH:MM."];
    skip_q: ["이 회차를 건너뛸까요?", "この回をスキップしますか？", "跳过本场次？", "Skip this occurrence?"];
    skip_warn: ["이 회차만 건너뜁니다. 다음 회차는 그대로 울립니다.", "この回のみスキップします。次の回はそのまま鳴ります。", "仅跳过本场次。下一场次照常响起。", "Only this one is skipped. The next one still fires."];
    skip_saved: ["건너뛰기를 저장했습니다.", "スキップを保存しました。", "已保存跳过。", "Skip saved."];
    reissue_q: ["이 회차의 PIN을 새로 발급할까요?", "この回のPINを再発行しますか？", "重新签发本场次的 PIN？", "Reissue the PIN for this occurrence?"];
    reissue_warn: ["이전 PIN은 바로 무효가 됩니다. 새 PIN을 수신자에게 다시 알려야 합니다.", "以前のPINは直ちに無効になります。新しいPINを受信者に改めて伝えてください。", "旧 PIN 立即失效。需要重新告知接收者新 PIN。", "The old PIN stops working at once. Tell the recipient the new one."];
    rename_q: ["기기 이름 변경", "機器名の変更", "修改设备名称", "Rename device"];
    device_name: ["기기 이름", "機器名", "设备名称", "Device name"];
    revoke_q: ["이 기기의 연결을 폐기할까요?", "この機器の接続を破棄しますか？", "撤销此设备的连接？", "Revoke this device?"];
    revoke_warn: ["인증서를 폐기하고 기존 연결도 차단합니다. 오프라인 기기에 이미 전달한 예약은 남을 수 있습니다. 평상시에는 배정 중지 → 미결 정리 후 폐기하세요.", "証明書を破棄し既存の接続も遮断します。オフライン機器に配信済みの予約は残る場合があります。通常は割当停止 → 未決整理の後に破棄してください。", "将撤销证书并断开现有连接。已送达离线设备的预约可能仍会保留。平时请先停止分配 → 处理未决后再撤销。", "Revokes the certificate and cuts existing links. Schedules already on an offline device may remain. Normally suspend and settle open alerts first."];
    revoked: ["연결을 폐기했습니다.", "接続を破棄しました。", "已撤销连接。", "Device revoked."];
    delete_q: ["이 예약을 삭제할까요?", "この予約を削除しますか？", "删除此预约？", "Delete this schedule?"];
    delete_warn: ["앞으로의 회차를 취소합니다. 이미 열린 미결 알림은 지우지 않습니다.", "今後の回を取り消します。既に開いた未決の通知は消しません。", "将取消之后的场次。已打开的未决提醒不会删除。", "Future occurrences are cancelled. Open alerts are kept."];
    deleted: ["삭제를 저장했습니다. 기기 반영은 상태로 확인하세요.", "削除を保存しました。機器への反映は状態で確認してください。", "已保存删除。请通过状态确认设备是否生效。", "Delete saved. Check the status for device delivery."];
    approve_q: ["이 기기 등록을 승인할까요?", "この機器の登録を承認しますか？", "批准此设备登记？", "Approve this device?"];
    approve_warn: ["수신 기기 화면의 요청 식별값과 지문이 같을 때만 승인하세요. 알림 전용 관리이며 개인 일정·명령은 볼 수 없습니다.", "受信機器の画面の要求識別値と指紋が同じ場合のみ承認してください。通知専用管理で、個人予定・コマンドは見られません。", "仅当接收设备上的请求标识与指纹一致时才批准。仅管理提醒，无法查看个人日程或命令。", "Approve only if the request ID and fingerprint match the device screen. Alerts only; personal timers and commands stay private."];
    decline_q: ["이 등록 요청을 거절할까요?", "この登録要求を拒否しますか？", "拒绝此登记请求？", "Decline this request?"];
    issue_q: ["이 권한으로 프로필을 발급할까요?", "この権限でプロファイルを発行しますか？", "按此权限签发配置？", "Issue a profile with these rights?"];
    issue_warn: ["서버가 매 요청마다 이 범위를 다시 검사합니다. 봇은 자기 권한을 넓힐 수 없습니다.", "サーバーが毎回この範囲を再検査します。ボットは自分の権限を広げられません。", "服务器会在每次请求时重新检查此范围。机器人无法扩大自身权限。", "The server rechecks this scope on every request. A bot cannot widen its own rights."];
    withdraw_q: ["이 프로필을 철회할까요?", "このプロファイルを取消しますか？", "撤销此配置？", "Revoke this profile?"];
    withdraw_warn: ["열린 구독을 끊고 새 요청을 거부합니다. 이미 적용된 예약과 확정된 해제는 되돌리지 않습니다.", "開いている購読を切り、新しい要求を拒否します。適用済みの予約と確定した解除は戻しません。", "将断开订阅并拒绝新请求。已应用的预约与已确定的解除不会回滚。", "Open subscriptions end and new requests are refused. Applied schedules and settled releases are not undone."];
    stop_q: ["서버를 중지할까요?", "サーバーを停止しますか？", "停止服务器？", "Stop the server?"];
    stop_warn: ["작동 모드를 '로컬'로 저장합니다. 지금은 서버가 계속 동작하고, 앱을 다시 시작하면 꺼집니다. 꺼진 동안 기기는 새 예약·해제·PIN 확인을 받지 못하며, 기기에 이미 저장된 예약은 계속 울립니다.", "動作モードを「ローカル」に保存します。今はサーバーが動き続け、アプリを再起動すると止まります。止まっている間、機器は新しい予約・解除・PIN確認を受け取れません。機器に保存済みの予約は引き続き鳴ります。", "将把工作模式保存为“本地”。服务器现在继续运行，重新启动应用后才会关闭。关闭期间设备无法接收新预约、解除或 PIN 验证；设备上已保存的预约仍会响起。", "Saves the working mode as Local. The server keeps running now and stops when the app restarts. While it is off, devices get no new schedules, releases or PIN checks; schedules already stored keep firing."];
    stop: ["중지", "停止", "停止", "Stop"];
    stop_server: ["서버 중지…", "サーバー停止…", "停止服务器…", "Stop server…"];
    stop_saved: ["작동 모드를 로컬로 저장했습니다. 앱을 다시 시작하면 서버가 꺼집니다.", "動作モードをローカルに保存しました。アプリを再起動するとサーバーが止まります。", "已将工作模式保存为本地。重新启动应用后服务器将关闭。", "Working mode saved as Local. The server stops when the app restarts."];
    stop_failed(e): ["서버 중지를 저장하지 못했습니다: {e}", "サーバー停止を保存できません: {e}", "无法保存服务器停止：{e}", "Could not save the server stop: {e}"];
    host_down: ["서버가 시작되지 않음", "サーバーが起動していません", "服务器未启动", "Server not started"];
    host_down_detail(e): ["서버를 시작하지 못했습니다. 기기가 연결할 수 없습니다. ({e})", "サーバーを起動できません。機器は接続できません。（{e}）", "无法启动服务器，设备无法连接。（{e}）", "The server could not start, so devices cannot connect. ({e})"];
}

pub fn ack(a: Ack) -> String {
    match a {
        Ack::Normal => pick(["일반 확인", "通常確認", "普通确认", "Confirm"]),
        Ack::Pin => pick(["PIN 해제", "PIN解除", "PIN 解除", "PIN code"]),
        Ack::Server => pick(["서버 해제", "サーバー解除", "服务器解除", "Server only"]),
    }
}

pub fn ack_en(a: Ack) -> String {
    match a {
        Ack::Normal => "CONFIRM",
        Ack::Pin => "PIN CODE",
        Ack::Server => "SERVER ONLY",
    }
    .into()
}

pub fn kind(k: Kind) -> String {
    match k {
        Kind::Alarm => pick(["알람", "アラーム", "闹钟", "Alarm"]),
        Kind::Once => pick(["한 번", "1回", "一次", "Once"]),
        Kind::Every => pick(["반복", "繰り返し", "重复", "Every"]),
    }
}

/// ISO 요일 1=월 … 7=일.
pub fn weekday(n: i8) -> String {
    const D: [[&str; 7]; 4] = [
        ["월", "화", "수", "목", "금", "토", "일"],
        ["月", "火", "水", "木", "金", "土", "日"],
        ["一", "二", "三", "四", "五", "六", "日"],
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
    ];
    let i = usize::try_from(n.clamp(1, 7) - 1).unwrap_or(0);
    D[lang() as usize][i].to_string()
}

pub fn repeat(r: &Repeat) -> String {
    match r {
        Repeat::Daily => daily(),
        Repeat::Weekdays => weekdays(),
        Repeat::Weekend => weekend(),
        Repeat::OnceAt => once_day(),
        Repeat::Days(d) => d
            .iter()
            .map(|n| weekday(*n as i8))
            .collect::<Vec<_>>()
            .join(""),
        Repeat::In(s) => pick(["1회 · {}", "1回 · {}", "一次 · {}", "Once · {}"])
            .replace("{}", &super::data::dur_text(*s)),
        Repeat::Every(s) => {
            pick(["매 {}", "毎 {}", "每 {}", "Every {}"]).replace("{}", &super::data::dur_text(*s))
        }
    }
}

pub fn link_text(l: Link) -> String {
    match l {
        Link::Never => never_connected(),
        Link::Online => online(),
        Link::Offline => offline(),
        Link::Suspended => suspended(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shade {
    Done,
    Wait,
    Bad,
    Quiet,
}

/// 회차 상태 글자. 색만으로 구분하지 않는다.
pub fn occ_status(s: State, a: Option<Ack>, by: Option<&str>) -> (String, Shade) {
    match s {
        State::Queued => (pick(["예정", "予定", "已预定", "Scheduled"]), Shade::Quiet),
        State::Displayed if a == Some(Ack::Server) => (
            pick([
                "서버 해제 대기",
                "サーバー解除待ち",
                "等待服务器解除",
                "Awaiting release",
            ]),
            Shade::Wait,
        ),
        State::Displayed => (
            pick(["확인 대기", "確認待ち", "等待确认", "Awaiting confirm"]),
            Shade::Wait,
        ),
        State::Decided => (
            pick([
                "해제 전달 중",
                "解除配信中",
                "解除送达中",
                "Release in transit",
            ]),
            Shade::Wait,
        ),
        State::Closed if a == Some(Ack::Pin) => (
            pick(["PIN 확인", "PIN 確認済", "PIN 已确认", "Confirmed by PIN"]),
            Shade::Done,
        ),
        State::Closed => match super::data::actor(by) {
            Actor::User => (
                pick(["사용자 확인", "利用者確認", "用户已确认", "User confirmed"]),
                Shade::Done,
            ),
            Actor::Operator => (
                pick([
                    "운영자 해제",
                    "運用者解除",
                    "运营者已解除",
                    "Released by operator",
                ]),
                Shade::Done,
            ),
            Actor::Agent(n) => (
                pick([
                    "자동화 해제 · {}",
                    "自動化解除 · {}",
                    "自动化已解除 · {}",
                    "Released by {}",
                ])
                .replace("{}", &n),
                Shade::Done,
            ),
            Actor::Unknown => (pick(["종료", "終了", "已结束", "Closed"]), Shade::Done),
        },
        State::Skipped => (skipped(), Shade::Quiet),
        State::Failed => (display_failed(), Shade::Bad),
        State::Missed => (undelivered(), Shade::Wait),
        State::Unknown => (
            pick(["알 수 없음", "不明", "未知", "Unknown"]),
            Shade::Quiet,
        ),
    }
}

pub fn step_decided(a: Option<Ack>) -> String {
    match a {
        Some(Ack::Server) => pick(["서버 해제", "サーバー解除", "服务器解除", "Released"]),
        _ => pick(["사용자 확인", "利用者確認", "用户确认", "Confirmed"]),
    }
}

pub fn sched_state(s: SchedState) -> String {
    match s {
        SchedState::Paused => pick(["일시정지", "一時停止", "已暂停", "Paused"]),
        SchedState::AwaitAck => pick(["확인 대기", "確認待ち", "等待确认", "Awaiting confirm"]),
        SchedState::AwaitRelease => pick([
            "서버 해제 대기",
            "サーバー解除待ち",
            "等待服务器解除",
            "Awaiting release",
        ]),
        SchedState::Releasing => pick([
            "해제 전달 중",
            "解除配信中",
            "解除送达中",
            "Release in transit",
        ]),
        SchedState::Delivering => delivering(),
        SchedState::Applied => applied(),
        SchedState::Ended(state) => occ_status(state, None, None).0,
        SchedState::NoRecord => pick(["기록 없음", "記録なし", "无记录", "No record"]),
    }
}

pub fn actor_name(a: &Actor) -> String {
    match a {
        Actor::Operator => pick(["운영자", "運用者", "运营者", "Operator"]),
        Actor::User => pick(["사용자", "利用者", "用户", "User"]),
        Actor::Agent(n) if n == "system" => pick(["서버", "サーバー", "服务器", "Server"]),
        Actor::Agent(n) => n.clone(),
        Actor::Unknown => "—".into(),
    }
}

pub fn op_name(op: &str) -> String {
    let v = match op {
        "schedule.add" => ["예약 추가", "予約追加", "添加预约", "Schedule added"],
        "schedule.update" => ["예약 변경", "予約変更", "修改预约", "Schedule changed"],
        "schedule.pause" => [
            "반복 일시정지",
            "繰り返し一時停止",
            "暂停重复",
            "Repeat paused",
        ],
        "schedule.resume" => ["반복 재개", "繰り返し再開", "恢复重复", "Repeat resumed"],
        "schedule.rm" => ["예약 삭제", "予約削除", "删除预约", "Schedule deleted"],
        "occurrence.skip" => [
            "회차 건너뜀",
            "回スキップ",
            "跳过场次",
            "Occurrence skipped",
        ],
        "occurrence.reschedule" => [
            "이번만 변경",
            "今回のみ変更",
            "仅本次改时",
            "Occurrence moved",
        ],
        "occurrence.remind" => ["재알림", "再通知", "再次提醒", "Reminder"],
        "occurrence.release" => ["서버 해제", "サーバー解除", "服务器解除", "Server release"],
        "occurrence.displayed" => ["알림 표시", "通知表示", "提醒已显示", "Alert displayed"],
        "occurrence.confirmed" => ["사용자 확인", "利用者確認", "用户确认", "User confirmed"],
        "notify.send" => ["즉시 알림", "即時通知", "即时提醒", "Immediate alert"],
        "device.rename" => [
            "기기 이름 변경",
            "機器名変更",
            "设备重命名",
            "Device renamed",
        ],
        "device.connect" => ["접속", "接続", "已连接", "Connected"],
        "device.disconnect" => ["연결 끊김", "切断", "已断开", "Disconnected"],
        "device.reconnect" => ["재접속", "再接続", "已重连", "Reconnected"],
        "device.suspend" => ["배정 중지", "割当停止", "停止分配", "Device suspended"],
        "device.resume" => ["배정 재개", "割当再開", "恢复分配", "Device resumed"],
        "device.modes" => [
            "확인 방식 허용 변경",
            "確認方式の許可変更",
            "更改允许的确认方式",
            "Allowed dismissal changed",
        ],
        "approve" => ["기기 승인", "機器承認", "批准设备", "Device approved"],
        "decline" => ["등록 거절", "登録拒否", "拒绝登记", "Request declined"],
        "revoke" => ["연결 폐기", "接続破棄", "撤销连接", "Device revoked"],
        "reveal" => ["PIN 열람", "PIN閲覧", "查看 PIN", "PIN viewed"],
        "reissue" => ["PIN 재발급", "PIN再発行", "重新签发 PIN", "PIN reissued"],
        "bind" => [
            "접속 주소 변경",
            "接続アドレス変更",
            "修改监听地址",
            "Bind changed",
        ],
        "invite" | "link.create" => ["초대 생성", "招待作成", "创建邀请", "Invite created"],
        "link.delete" => ["초대 취소", "招待取消", "取消邀请", "Invite cancelled"],
        "link.enroll" => [
            "링크로 연결",
            "リンクで接続",
            "通过链接连接",
            "Paired via link",
        ],
        "profile.issue" => [
            "프로필 발급",
            "プロファイル発行",
            "签发配置",
            "Profile issued",
        ],
        "profile.revoke" => [
            "프로필 철회",
            "プロファイル取消",
            "撤销配置",
            "Profile revoked",
        ],
        "automation.pause" => [
            "자동화 일시정지",
            "自動化一時停止",
            "暂停自动化",
            "Automation paused",
        ],
        "automation.resume" => [
            "자동화 재개",
            "自動化再開",
            "恢复自动化",
            "Automation resumed",
        ],
        other => return other.to_string(),
    };
    pick(v)
}

pub fn right(r: &str) -> String {
    let v = match r {
        "read" => [
            "상태·이벤트 조회",
            "状態・イベント参照",
            "查看状态与事件",
            "Read status",
        ],
        "content.read" => [
            "제목·메시지 조회",
            "タイトル・本文参照",
            "查看标题与消息",
            "Read content",
        ],
        "schedule.write" => [
            "예약 작성·변경",
            "予約作成・変更",
            "创建与修改预约",
            "Write schedules",
        ],
        "schedule.delete" => ["예약 삭제", "予約削除", "删除预约", "Delete schedules"],
        "notify.send" => [
            "즉시·재알림",
            "即時・再通知",
            "即时与再次提醒",
            "Send alerts",
        ],
        "occurrence.release" => ["서버 해제", "サーバー解除", "服务器解除", "Release"],
        "device.manage" => [
            "기기 별칭·배정 중지",
            "機器別名・割当停止",
            "设备别名与停止分配",
            "Manage devices",
        ],
        "audit.read" => [
            "감사 기록 조회",
            "監査記録参照",
            "查看审计记录",
            "Read audit",
        ],
        other => return other.to_string(),
    };
    pick(v)
}

/// 서버 오류 코드를 문장으로. 코드는 함께 보여 준다.
pub fn error_text(code: &str) -> String {
    let v = match code {
        "MDNS_LAN_REQUIRED" => return mdns_requires_lan(),
        "LINK_NOT_FOUND" => [
            "이미 사용했거나 만료된 링크입니다. 목록에서 기기를 확인하세요.",
            "使用済みまたは期限切れです。端末一覧を確認してください。",
            "链接已使用或过期，请检查设备列表。",
            "Link already used or expired. Check the device list.",
        ],
        "TOO_MANY_INVITES" => [
            "사용하지 않은 초대를 먼저 삭제하세요.",
            "未使用の招待を先に削除してください。",
            "请先删除未使用的邀请。",
            "Delete an unused invitation first.",
        ],
        "MDNS_FAILED" => [
            "LAN 검색을 켤 수 없습니다. 초대는 그대로 사용할 수 있습니다.",
            "LAN 検索を開始できません。招待は引き続き使えます。",
            "无法开启局域网发现。仍可使用邀请。",
            "Cannot start LAN discovery. Invitations still work.",
        ],
        "FORBIDDEN" => [
            "권한이 없습니다.",
            "権限がありません。",
            "没有权限。",
            "Not permitted.",
        ],
        "STALE_VERSION" => [
            "다른 변경이 먼저 반영됐습니다. 새 상태를 확인한 뒤 다시 시도하세요.",
            "別の変更が先に反映されました。新しい状態を確認して再試行してください。",
            "其他更改已先生效。请确认新状态后重试。",
            "Another change landed first. Check the new state and retry.",
        ],
        "NOT_PENDING" => [
            "이미 끝났거나 대기 중이 아닌 회차입니다.",
            "既に終了したか待機中でない回です。",
            "该场次已结束或不在等待中。",
            "That occurrence is no longer pending.",
        ],
        "RATE_LIMITED" => [
            "요청이 너무 잦습니다. 잠시 후 다시 시도하세요.",
            "要求が多すぎます。しばらくして再試行してください。",
            "请求过于频繁。请稍后重试。",
            "Too many requests. Try again shortly.",
        ],
        "SERVER_UNAVAILABLE" => [
            "서버를 사용할 수 없습니다.",
            "サーバーを利用できません。",
            "服务器不可用。",
            "Server unavailable.",
        ],
        "NOT_FOUND" => [
            "대상을 찾지 못했습니다.",
            "対象が見つかりません。",
            "未找到对象。",
            "Not found.",
        ],
        "CONFLICT" => [
            "다른 값과 충돌합니다.",
            "他の値と競合します。",
            "与其他值冲突。",
            "Conflicts with another value.",
        ],
        "INVALID" | "BAD_REQUEST" => [
            "입력값이 올바르지 않습니다.",
            "入力値が正しくありません。",
            "输入值不正确。",
            "Invalid input.",
        ],
        other => return other.to_string(),
    };
    format!("{} ({code})", pick(v))
}

pub fn text_error(e: TextError) -> String {
    match e {
        TextError::Empty => pick(["비어 있습니다.", "空です。", "为空。", "is empty."]),
        TextError::TooLong => pick([
            "200자를 넘습니다.",
            "200文字を超えています。",
            "超过 200 个字符。",
            "is over 200 characters.",
        ]),
        TextError::MultiLine => pick([
            "한 줄만 쓸 수 있습니다.",
            "1行のみ使えます。",
            "只能为一行。",
            "must be one line.",
        ]),
        TextError::Control => pick([
            "제어·방향 문자는 쓸 수 없습니다.",
            "制御・方向文字は使えません。",
            "不能包含控制或方向字符。",
            "has control or direction characters.",
        ]),
    }
}

pub fn reason_error(e: TextError) -> String {
    format!("{} {}", reason(), text_error(e))
}

pub fn name_error(e: TextError) -> String {
    format!("{} {}", device_name(), text_error(e))
}

pub fn draft_error(e: DraftError) -> String {
    match e {
        DraftError::NoTarget => pick([
            "대상 기기를 하나 이상 고르세요.",
            "対象機器を1台以上選んでください。",
            "请至少选择一台设备。",
            "Pick at least one device.",
        ]),
        DraftError::Title(t) => format!("{} {}", title(), text_error(t)),
        DraftError::Message(t) => format!("{} {}", message(), text_error(t)),
        DraftError::At => pick([
            "시각을 HH:MM으로 입력하세요.",
            "時刻を HH:MM で入力してください。",
            "请按 HH:MM 输入时间。",
            "Enter the time as HH:MM.",
        ]),
        DraftError::Tz => pick([
            "IANA 시간대를 입력하세요 (예: Asia/Seoul).",
            "IANAタイムゾーンを入力してください（例: Asia/Seoul）。",
            "请输入 IANA 时区（如 Asia/Seoul）。",
            "Enter an IANA time zone (e.g. Asia/Seoul).",
        ]),
        DraftError::Days => pick([
            "요일이 올바르지 않습니다.",
            "曜日が正しくありません。",
            "星期不正确。",
            "Invalid weekdays.",
        ]),
        DraftError::Duration => pick([
            "간격을 30m · 1h30m · 45s 꼴로 입력하세요.",
            "間隔を 30m · 1h30m · 45s の形で入力してください。",
            "请按 30m · 1h30m · 45s 格式输入间隔。",
            "Enter a duration like 30m, 1h30m or 45s.",
        ]),
        DraftError::TooFrequent => pick([
            "관리 반복은 최소 1분입니다.",
            "管理繰り返しは最短1分です。",
            "受管重复最短 1 分钟。",
            "Managed repeats need at least 1 minute.",
        ]),
        DraftError::Ack => pick([
            "대상 기기가 허용하지 않은 확인 방식입니다.",
            "対象機器が許可していない確認方式です。",
            "目标设备不允许此确认方式。",
            "A target device does not allow this dismissal.",
        ]),
        DraftError::Alert => pick([
            "대상 기기의 앱을 업데이트해야 알림 강도를 정할 수 있습니다.",
            "対象機器のアプリを更新すると通知の強さを指定できます。",
            "更新目标设备的应用后才能指定提醒强度。",
            "Update the app on the target device to set the strength.",
        ]),
    }
}

pub fn bind_error(e: BindError) -> String {
    match e {
        BindError::Format => pick([
            "중복 없이 IP:포트를 최대 8개까지 입력하세요. 호스트명은 쓸 수 없습니다.",
            "IP:ポートは重複なしで最大8件です。ホスト名は使えません。",
            "最多输入 8 个不同的 IP:端口。不支持主机名。",
            "Enter up to 8 distinct IP:port pairs. Hostnames are not supported.",
        ]),
        BindError::Port => pick([
            "포트는 1–65535입니다.",
            "ポートは 1–65535 です。",
            "端口为 1–65535。",
            "Port must be 1–65535.",
        ]),
        BindError::AllInterfaces => pick([
            "모든 인터페이스 바인딩은 허용하지 않습니다.",
            "全インターフェースへのバインドは許可しません。",
            "不允许绑定所有接口。",
            "Binding all interfaces is not allowed.",
        ]),
        BindError::Public => pick([
            "사설 LAN 또는 Tailscale 주소만 쓸 수 있습니다.",
            "プライベートLANまたはTailscaleのアドレスのみ使えます。",
            "只能使用私有局域网或 Tailscale 地址。",
            "Use a private LAN or Tailscale address only.",
        ]),
    }
}

pub fn profile_error(e: ProfileError) -> String {
    match e {
        ProfileError::Name => pick([
            "이름은 소문자·숫자·-·_ 1–32자이며 예약어는 쓸 수 없습니다.",
            "名前は小文字・数字・-・_ の1–32文字で、予約語は使えません。",
            "名称为 1–32 位小写字母、数字、- 或 _，不能使用保留字。",
            "Name: 1–32 lowercase letters, digits, - or _. No reserved names.",
        ]),
        ProfileError::Taken => pick([
            "같은 이름의 프로필이 있습니다.",
            "同名のプロファイルがあります。",
            "已有同名配置。",
            "A profile with that name exists.",
        ]),
        ProfileError::NoDevice => pick([
            "기기를 하나 이상 고르세요.",
            "機器を1台以上選んでください。",
            "请至少选择一台设备。",
            "Pick at least one device.",
        ]),
        ProfileError::NoRight => pick([
            "권한을 하나 이상 고르세요.",
            "権限を1つ以上選んでください。",
            "请至少选择一项权限。",
            "Pick at least one right.",
        ]),
        ProfileError::NoMode => pick([
            "확인 방식을 하나 이상 고르세요.",
            "確認方式を1つ以上選んでください。",
            "请至少选择一种确认方式。",
            "Pick at least one dismissal mode.",
        ]),
        ProfileError::Hours => pick([
            "시작(0–23)은 끝(1–24)보다 빨라야 합니다.",
            "開始(0–23)は終了(1–24)より前にしてください。",
            "开始（0–23）必须早于结束（1–24）。",
            "Start (0–23) must precede end (1–24).",
        ]),
        ProfileError::Limit => pick([
            "빈도 상한은 1–3600입니다.",
            "頻度上限は 1–3600 です。",
            "频率上限为 1–3600。",
            "Rate limit must be 1–3600.",
        ]),
        ProfileError::Expiry => pick([
            "만료는 1–365일입니다.",
            "期限は 1–365 日です。",
            "到期为 1–365 天。",
            "Expiry must be 1–365 days.",
        ]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holes(s: &str) -> Vec<&str> {
        let mut v: Vec<&str> = s
            .split('{')
            .skip(1)
            .filter_map(|x| x.split_once('}').map(|p| p.0))
            .collect();
        v.sort_unstable();
        v
    }

    #[test]
    fn catalog_is_complete_and_placeholders_match() {
        for row in MESSAGES {
            assert!(row.iter().all(|s| !s.trim().is_empty()), "{row:?}");
            assert!(row.iter().all(|s| holes(s) == holes(row[0])), "{row:?}");
        }
    }

    #[test]
    fn language_switch_changes_text_and_weekdays() {
        activate(Ja);
        assert_eq!(running(), "稼働中");
        assert_eq!(weekday(7), "日");
        activate(En);
        assert_eq!(weekday(1), "Mon");
        assert_eq!(link_pending(2), "Link · 2 requests");
        assert_eq!(repeat(&Repeat::Every(90)), "Every 1m30s");
        assert_eq!(
            error_text("STALE_VERSION"),
            "Another change landed first. Check the new state and retry. (STALE_VERSION)"
        );
        assert_eq!(error_text("WEIRD"), "WEIRD");
        activate(Ko);
        assert_eq!(repeat(&Repeat::Days(vec![1, 3])), "월수");
        assert_eq!(
            occ_status(State::Closed, Some(Ack::Server), Some("dinner")).0,
            "자동화 해제 · dinner"
        );
        assert_eq!(
            occ_status(State::Displayed, Some(Ack::Server), None).0,
            "서버 해제 대기"
        );
        assert_eq!(op_name("custom.op"), "custom.op");
    }
}
