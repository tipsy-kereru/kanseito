//! The GPUI foreground thread owns the active locale. Background tasks return raw data;
//! format it here on delivery, never translate timer data or command text.
use UiLang::*;
use jiff::{Timestamp, Zoned};
use seal_timer::schedule::Schedule;
use seal_timer::scheduler::{self, Notice, NoticeKind};
pub use seal_timer::settings::UiLang;
use std::cell::Cell;
use std::fmt::{Display, Write};

pub const LANGUAGES: [(UiLang, &str, &str); 4] = [
    (Ko, "ko", "한국어"),
    (Ja, "ja", "日本語"),
    (Zh, "zh", "中文"),
    (En, "en", "EN"),
];
thread_local! { static LANGUAGE: Cell<UiLang> = const { Cell::new(Ko) }; }
pub fn lang() -> UiLang {
    LANGUAGE.get()
}
pub fn activate(language: UiLang) {
    LANGUAGE.set(language);
}
pub fn secondary<T>(caption: impl FnOnce() -> T) -> Option<T> {
    (lang() != En).then(caption)
}

macro_rules! catalog {
    ($( $(#[$attr:meta])* $key:ident $(($($arg:ident),+))? : [$ko:literal, $ja:literal, $zh:literal, $en:literal]; )*) => {
        $( $(#[$attr])* catalog!(@key $key $(($($arg),+))? : $ko, $ja, $zh, $en); )*
        #[cfg(test)]
        pub const MESSAGES: &[[&str;4]] = &[$([$ko,$ja,$zh,$en]),*, ["명령이 있을 때만","命令指定時のみ","仅限含命令时","Commands only"],["한국어 · 日本語 · 中文 · EN","한국어 · 日本語 · 中文 · EN","한국어 · 日本語 · 中文 · EN","한국어 · 日本語 · 中文 · EN"],["통신 확인","通信確認","通信检查","Link check"],["기록 보존","記録保存","保存记录","Save log"],["대기 중","待機中","待机","STANDBY"],["승인 대기열","承認待ち行列","审批队列","Approval queue"],["명령 알림음 미리 듣기","命令通知音の試聴","试听命令提示音","Preview command sounds"],["{kind} 재생 중","{kind}再生中","正在播放{kind}","Playing {kind}"],["미리 듣기 파일을 재생할 수 없습니다.","試聴ファイルを再生できません。","无法播放试听文件。","Cannot play preview."]];
    };
    (@key $key:ident : $ko:literal, $ja:literal, $zh:literal, $en:literal) => {
        pub fn $key() -> &'static str { [$ko,$ja,$zh,$en][lang() as usize] }
    };
    (@key $key:ident ($($arg:ident),+) : $ko:literal, $ja:literal, $zh:literal, $en:literal) => {
        pub fn $key($($arg: impl Display),+) -> String {
            match lang() { Ko=>format!($ko), Ja=>format!($ja), Zh=>format!($zh), En=>format!($en) }
        }
    };
}
catalog! {

    add: ["추가…", "追加…", "新增…", "ADD"];
    settings_menu: ["설정…", "設定…", "设定…", "SETTINGS"];
    quit: ["종료", "終了", "退出", "QUIT"];
    fold: ["접기", "格納", "折叠", "FOLD"];
    close: ["닫기", "閉鎖", "关闭", "CLOSE"];
    quit_app: ["종료(앱 끄기)", "終了（アプリ終了）", "退出应用", "Quit application"];
    close_tray: ["닫기(트레이로 보내기)", "閉鎖（トレイへ格納）", "关闭并隐藏至托盘", "Close to tray"];
    close_quit: ["닫기(앱 종료)", "閉鎖（アプリ終了）", "关闭并退出应用", "Close and quit"];
    fold_aria: ["접기 — 상단 미니 바", "格納 — 上部ミニバーへ", "折叠至顶部迷你栏", "Fold to top mini bar"];
    standby_count: ["타이머 0개 · 대기 중", "計時器 0件 · 待機中", "计时器 0 个 · 待机", "0 TIMERS · STANDBY"];
    pending_count(total,pending): ["타이머 {total}개 · 승인 대기 {pending}개", "計時器 {total}件 · 承認待ち {pending}件", "计时器 {total} 个 · 待批 {pending} 个", "TIMERS {total} · PENDING {pending}"];
    count(total): ["타이머 {total}개", "計時器 {total}件", "计时器 {total} 个", "TIMERS {total}"];
    short_pending(total,pending): ["{total}개 · 승인 대기 {pending}", "{total}件 · 承認待ち {pending}", "{total} 个 · 待批 {pending}", "{total} · PENDING {pending}"];
    short_count(total): ["{total}개", "{total}件", "{total} 个", "{total}"];
    empty: ["타이머 없음", "登録なし", "暂无计时器", "NO TIMERS"];
    example_cli: ["seal-timer add --title \"물 마시기\" --every 20m", "seal-timer add --title \"水分補給\" --every 20m", "seal-timer add --title \"喝水\" --every 20m", "seal-timer add --title \"Drink water\" --every 20m"];
    read_failed: ["저장소를 읽지 못함", "読込失敗", "读取失败", "STORE READ FAILED"];
    retry_read: ["목록은 마지막으로 읽은 상태입니다. 0.5초마다 다시 읽습니다.", "最終読込時の一覧です。0.5秒ごとに再試行します。", "显示上次读取的列表。每 0.5 秒重试。", "Showing the last known list. Retrying every 0.5 s."];
    #[cfg(any(windows, target_os = "macos", test))]
    open: ["열기", "開く", "打开", "Open"];
    tray_failed(failed): ["seal-timer · 실패 정지 {failed}", "seal-timer · 異常停止 {failed}", "seal-timer · 异常 {failed}", "seal-timer · FAILED {failed}"];
    tray_pending(pending): ["seal-timer · 승인 대기 {pending}", "seal-timer · 承認待ち {pending}", "seal-timer · 待批 {pending}", "seal-timer · PENDING {pending}"];
    tray_active(active): ["seal-timer · 활성 {active}", "seal-timer · 作動中 {active}", "seal-timer · 运行中 {active}", "seal-timer · ACTIVE {active}"];

    review: ["승인…", "承認…", "批准…", "REVIEW"];
    edit_menu: ["편집…", "編集…", "编辑…", "EDIT"];
    history: ["이력", "履歴", "履历", "HISTORY"];
    resume: ["재개", "再開", "恢复", "RESUME"];
    pause: ["일시정지", "停止", "暂停", "PAUSE"];
    delete_menu: ["삭제…", "削除…", "删除…", "DELETE"];
    reuse_button: ["다시 시작", "再始動", "重启", "REUSE"];
    progress: ["진행률", "進捗", "进度", "PROGRESS"];
    remain: ["잔여", "残余時間", "剩余时间", "REMAIN"];
    next_fire: ["다음 발화", "次回発動", "下次触发", "NEXT FIRE"];
    tries: ["시도", "試行", "尝试", "TRIES"];
    pending: ["대기", "待機", "待批", "PENDING"];
    active: ["활성", "作動中", "运行中", "ACTIVE"];
    active_slab: ["실행", "作動中", "运行中", "ACTIVE"];
    running: ["구동", "実行中", "执行中", "RUNNING"];
    hot: ["임박", "切迫", "临近", "HOT"];
    retry_slab(n,max): ["재시도", "再試行", "重试", "RETRY {n}/{max}"];
    failed_slab(max): ["실패", "異常停止", "异常", "FAILED {max}/{max}"];
    paused: ["정지", "停止", "暂停", "PAUSED"];
    awaiting: ["승인대기", "承認待ち", "待批", "AWAITING"];
    suspect: ["변조의심", "改変疑い", "疑似篡改", "SUSPECT"];
    done: ["완료", "完了", "完成", "DONE"];
    missed: ["놓침", "未実行", "错失", "MISSED"];
    pending_phase: ["승인 대기", "承認待ち", "待批", "PENDING"];
    running_phase: ["실행 중", "実行中", "执行中", "RUNNING"];
    retry_phase(n): ["재시도 대기({n}/3)", "再試行待ち({n}/3)", "等待重试({n}/3)", "RETRY PENDING ({n}/3)"];
    failed_phase: ["일시정지(실패)", "異常停止", "异常暂停", "PAUSED (FAILED)"];
    done_missed: ["완료(missed)", "完了（未実行）", "完成（错失）", "DONE (MISSED)"];
    missed_explain: ["완료(missed: 실행 없이 지나감)", "完了（未実行のまま経過）", "完成（错失，未执行）", "DONE (MISSED · NOT RUN)"];
    blocked: ["승인 전에는 실행되지 않음", "承認まで実行不可", "批准前不执行", "Blocked until approved"];
    paused_hint: ["일시정지 중", "停止中", "已暂停", "Paused"];
    exhausted_hint: ["재시도 소진 · 일시정지", "再試行上限 · 停止", "重试用尽 · 暂停", "Retries exhausted · Paused"];
    retry_left(left,max): ["재시도 대기 · 여유 {left}/{max}", "再試行待ち · 残り {left}/{max}", "等待重试 · 剩余 {left}/{max}", "Retry pending · {left}/{max} left"];
    no_approval_time: ["승인 시각 없음 · 변조 의심", "承認時刻なし · 改変疑い", "无批准时间 · 疑似篡改", "No approval time · Suspect change"];
    approved_running: ["승인된 명령 · 실행 중", "承認済命令 · 実行中", "已批命令 · 执行中", "Approved command · Running"];
    approved_command: ["승인된 명령", "承認済命令", "已批命令", "Approved command"];
    under_minute: ["1분 미만 · 알림 전용", "1分未満 · 通知専用", "不足 1 分钟 · 仅通知", "Under 1 min · Notify only"];
    done_gif: ["완료 · 알림 + GIF 첨부", "完了 · 通知 + GIF", "完成 · 通知 + GIF", "Done · Notify + GIF"];
    done_only: ["완료 · 알림 전용", "完了 · 通知専用", "完成 · 仅通知", "Done · Notify only"];
    missed_reason(reason): ["놓침 · {reason}", "未実行 · {reason}", "错失 · {reason}", "Missed · {reason}"];
    notify_gif: ["알림 전용 · GIF 첨부", "通知専用 · GIF付", "仅通知 · 附 GIF", "Notify only · GIF"];
    notify_running: ["알림 전용 · 실행 중", "通知専用 · 実行中", "仅通知 · 执行中", "Notify only · Running"];
    notify_off: ["알림 전용(명령 없음) · 알림 꺼짐 (무음)", "通知専用（命令なし） · 通知オフ（消音）", "仅通知（无命令） · 通知关闭（静音）", "Notify only (no command) · Notifications off (muted)"];
    notify_methods(methods,sound): ["알림 전용(명령 없음) · 발화 시 {methods} ({sound})으로 알립니다.", "通知専用（命令なし） · 発動時：{methods}（{sound}）。", "仅通知（无命令） · 触发时：{methods}（{sound}）。", "Notify only (no command) · On trigger: {methods} ({sound})."];
    theme_gif: ["테마 GIF 첨부됨", "テーマGIF付", "附主题 GIF", "Theme GIF attached"];
    reuse_aria: ["명령이 달린 타이머를 다시 시작하면 승인 대기로 돌아갑니다", "命令付き計時器の再始動には再承認が必要です", "重启含命令的计时器后需重新审批", "Command timers need fresh approval after reuse"];
    reuse_warning: ["재사용하면 기존 승인이 풀려 승인 대기로 돌아갑니다. 이 창에서 다시 승인하기 전에는 명령이 실행되지 않습니다.", "再始動すると承認は解除されます。この画面で再承認するまで実行されません。", "重启将撤销原批准。请在本窗口重新批准，否则不会执行命令。", "Reuse revokes approval. The command cannot run until you approve it again here."];
    security: ["보안 경계: 재사용과 승인은 GUI 전용(CLI·MCP에 승인·재사용 수단 없음). 이전 실행 이력은 그대로 남습니다.", "再始動と承認はGUI専用です（CLI・MCP不可）。実行履歴は残ります。", "仅 GUI 可重启和批准，CLI、MCP 均不可操作。保留执行履历。", "Reuse and approval require the GUI, not CLI or MCP. Run history is retained."];

    countdown: ["한 번", "単発", "单次", "COUNTDOWN"];
    interval: ["반복", "反復", "重复", "INTERVAL"];
    alarm: ["알람", "時刻警報", "闹钟", "ALARM"];
    period(n,unit): ["주기", "周期", "周期", "EVERY {n} {unit}"];
    duration(n,unit): ["기간", "期間", "时长", "{n} {unit}"];
    alarm_time: ["시각", "時刻", "时刻", "ALARM"];
    ms: ["분 · 초", "分 · 秒", "分 · 秒", "MIN · SEC"];
    hm: ["시간 · 분", "時 · 分", "时 · 分", "HR · MIN"];
    elapsed: ["경과", "経過", "已过", "ELAPSED"];
    day: ["일", "日", "天", "d"];
    hour: ["시간", "時間", "小时", "h"];
    minute: ["분", "分", "分", "m"];
    second: ["초", "秒", "秒", "s"];
    days: ["월 화 수 목 금 토 일", "月 火 水 木 金 土 日", "一 二 三 四 五 六 日", "Mo Tu We Th Fr Sa Su"];
    once_in(dur): ["{dur} 후 1회", "{dur}後に1回", "{dur}后一次", "Once in {dur}"];
    in_duration(dur): ["{dur} 후", "{dur}後", "{dur}后", "In {dur}"];
    every(dur): ["매 {dur}", "{dur}ごと", "每{dur}", "Every {dur}"];
    alarm_once(time): ["{time} 알람 1회", "{time} 単発警報", "{time} 单次闹钟", "{time} alarm once"];
    alarm_days(time,days): ["{time} 알람 ({days})", "{time} 時刻警報（{days}）", "{time} 闹钟（周{days}）", "{time} alarm ({days})"];
    next(dur,date): ["다음 발화까지 {dur} ({date})", "次回発動まで{dur}（{date}）", "距下次触发{dur}（{date}）", "Next in {dur} ({date})"];
    no_next: ["다음 회차 없음", "次回なし", "无下次计划", "No next run"];
    retry_in(dur): ["재시도까지 {dur}", "再試行まで{dur}", "距重试{dur}", "Retry in {dur}"];
    soon: ["곧", "まもなく", "即将", "soon"];
    running_for(elapsed): ["실행 중 · {elapsed}초째", "実行中 · {elapsed}秒経過", "执行中 · 已过{elapsed}秒", "Running · {elapsed}s elapsed"];
    just_missed: ["방금 놓침", "直前に未実行", "刚刚错失", "Just missed"];
    missed_hm(h,m): ["{h}시간 {m}분 전에 놓침", "{h}時間{m}分前に未実行", "{h}小时{m}分钟前错失", "Missed {h}h {m}m ago"];
    missed_h(h): ["{h}시간 전에 놓침", "{h}時間前に未実行", "{h}小时前错失", "Missed {h}h ago"];
    missed_m(m): ["{m}분 전에 놓침", "{m}分前に未実行", "{m}分钟前错失", "Missed {m}m ago"];
    once: ["1회", "単発", "单次", "ONCE"];

    back: ["뒤로", "戻る", "返回", "BACK"];
    finished: ["끝난 타이머", "終了済計時器", "已结束计时器", "FINISHED · ONE-SHOT"];
    board_hint: ["끝난 단발 타이머·1회 알람 보드.", "単発計時器・単発警報の終了記録。", "已结束的单次计时器和闹钟。", "Finished one-shot timers and alarms."];
    missed_count(n): ["놓침 {n}", "未実行 {n}", "错失 {n}", "MISSED {n}"];
    clear_chip: ["놓침 0", "未実行 0 · 全件正常", "错失 0 · 全数正常", "0 MISSED · ALL CLEAR"];
    done_count(n): ["완료 {n}", "完了 {n}", "完成 {n}", "DONE {n}"];
    no_missed: ["놓친 타이머가 없습니다 — 전체 높이를 완료 기록에 사용합니다", "未実行なし — 全域に完了記録を表示", "无错失计时器 — 全区显示完成记录", "No missed timers — showing the full completion log"];
    newest: ["DONE · 최근 순", "DONE · 新着順", "DONE · 最新在前", "NEWEST FIRST"];
    no_completed: ["완료된 단발 타이머가 없습니다.", "完了した単発計時器はありません。", "没有已完成的单次计时器。", "No completed one-shots."];
    scheduled(time,reason): ["예약 {time} · {reason}", "設定 {time} · {reason}", "预定 {time} · {reason}", "Scheduled {time} · {reason}"];
    approval_late: ["승인 중 회차 지남 APPROVAL LATE", "承認時刻超過 APPROVAL LATE", "审批逾时 APPROVAL LATE", "APPROVAL LATE"];
    app_closed: ["앱 꺼짐 APP CLOSED", "アプリ終了中 APP CLOSED", "应用已关闭 APP CLOSED", "APP CLOSED"];
    rerun: ["다시 실행", "再実行", "重新执行", "RERUN"];
    dismiss: ["확인", "確認", "确认", "DISMISS"];
    edit: ["편집", "編集", "编辑", "EDIT"];
    delete: ["삭제", "削除", "删除", "DELETE"];
    exit_zero: ["종료", "正常終了", "正常退出", "EXIT 0"];
    failed: ["실패", "失敗", "失败", "FAILED"];
    timeout_short: ["초과", "時間超過", "超时", "TIMEOUT"];
    lost: ["유실", "結果喪失", "结果丢失", "LOST"];
    cmd: ["명령", "命令", "命令", "CMD"];
    history_title(id): ["실행 이력", "実行履歴", "执行履历", "HISTORY · {id}"];
    history_close: ["이력 닫기", "履歴を閉じる", "关闭履历", "CLOSE HISTORY"];
    no_history: ["이력 없음. 첫 발화 뒤에 여기에 쌓입니다.", "履歴なし。初回発動後に記録されます。", "暂无履历。首次触发后在此记录。", "No history. Entries appear after the first trigger."];
    note: ["메모", "注記", "备注", "NOTE"];
    success: ["성공", "成功", "成功", "SUCCESS"];
    fired: ["발화", "発動", "触发", "FIRED"];
    timeout: ["타임아웃", "時間切れ", "超时", "TIMEOUT"];
    skip_overlap: ["건너뜀(실행 중)", "省略（実行中）", "跳过（执行中）", "SKIPPED (RUNNING)"];
    skip_retry: ["건너뜀(재시도)", "省略（再試行）", "跳过（重试）", "SKIPPED (RETRY)"];
    demoted: ["검증 강등", "検証失敗・降格", "校验降级", "DEMOTED"];
    recover: ["복구", "復旧", "恢复", "RECOVERY"];
    run: ["실행", "実行", "执行", "RUN"];
    reuse: ["재사용", "再利用", "复用", "REUSE"];
    delete_timer(id): ["타이머 삭제", "計時器削除", "删除计时器", "DELETE TIMER · {id}"];
    delete_hint: ["타이머를 삭제합니다. 실행 중인 명령은 끝까지 돌고 결과는 이력에 남습니다.", "計時器を削除します。実行中の命令は最後まで続行し、結果は履歴に残ります。", "将删除计时器。正在执行的命令会运行至结束，结果保留在履历中。", "Delete this timer. Running commands finish and their results stay in history."];
    clear_done: ["완료 비우기", "完了分消去", "清空已完成", "CLEAR DONE"];
    clear_confirm: ["완료 비우기 확인", "完了分消去の確認", "确认清空已完成", "CLEAR COMPLETED ONE-SHOTS"];
    clear_counts(n,cmd,notify): ["총 {n}건 삭제 대상: 완료된 명령 타이머 {cmd}건 · 알림 전용 타이머 {notify}건", "削除対象 {n}件：完了済命令 {cmd}件 · 通知専用 {notify}件", "共删除 {n} 项：已完成命令 {cmd} 项 · 仅通知 {notify} 项", "Delete {n} completed timers: {cmd} command · {notify} notify only"];
    clear_hint: ["완료된 단발 타이머만 삭제합니다. 실행 중·승인 대기·일시정지·놓침(MISSED) 타이머는 건드리지 않으며 실행 이력 기록은 남습니다.", "完了済の単発分のみ削除。実行中・承認待ち・停止・未実行と実行履歴は残ります。", "仅删除已完成的单次计时器。执行中、待批、暂停、错失项及执行履历均保留。", "Only completed one-shots are deleted. Running, pending, paused and missed timers and all history stay intact."];
    pointer_hint: ["안전 확인: Enter·Space 키로는 실행되지 않으며, 마우스 클릭으로만 확정됩니다.", "安全確認：クリックのみ有効。Enter・Spaceは無効です。", "安全确认：仅限鼠标点击，Enter 和 Space 无效。", "Click to confirm. Enter and Space are disabled."];

    add_timer: ["타이머 추가", "計時器追加", "新增计时器", "ADD TIMER"];
    edit_timer(mode,id): ["타이머 편집", "計時器編集", "编辑计时器", "EDIT {mode} · {id}"];
    add_header: ["추가", "追加", "新增", "ADD TIMER"];
    timer: ["타이머", "計時器", "计时器", "TIMER"];
    locked_fields(id): ["· {id} · 제목·일정은 바꿀 수 없습니다(삭제 후 다시 추가)", "· {id} · 件名と日程の変更は削除後に再登録してください", "· {id} · 标题和计划不可更改，请删除后重新添加", "· {id} · To change title or schedule, delete and add again"];
    title: ["제목", "件名", "标题", "TITLE"];
    alert_message: ["메시지", "メッセージ", "消息", "Message"];
    message_hint: ["선택 · 경보가 울릴 때 표시할 내용 (최대 200자)", "任意・通知時に表示する内容（200文字まで）", "选填 · 提醒时显示的内容（最多 200 字）", "Optional · Show this when the alert fires (up to 200 characters)"];
    message_invalid: ["메시지는 한 줄로 200자까지 입력하세요.", "メッセージは1行200文字までです。", "消息须为一行，最多 200 字。", "Use a single line of up to 200 characters."];
    title_hint: ["예: 물 마시기", "例：水分補給", "例如：喝水", "Example: Drink water"];
    duration_label: ["시간", "時間", "时长", "DURATION"];
    interval_label: ["간격", "間隔", "间隔", "INTERVAL"];
    time: ["시각", "時刻", "时刻", "TIME"];
    duration_example: ["예: 10m", "例：10m", "例如：10m", "e.g. 10m"];
    duration_hint: ["1h30m = 1시간 30분 · 30s = 30초", "1h30m = 1時間30分 · 30s = 30秒", "1h30m = 1小时30分 · 30s = 30秒", "1h30m = 1 hour 30 min · 30s = 30 sec"];
    alarm_hint: ["예: 09:30", "例：09:30", "例如：09:30", "Example: 09:30"];
    time_hint: ["24시간 기준 (HH:MM)", "24時間制 (HH:MM)", "24小时制 (HH:MM)", "24-hour time (HH:MM)"];
    weekdays: ["요일", "曜日", "星期", "DAYS"];
    days_hint: ["비우면 다음 그 시각에 한 번", "未選択なら次の指定時刻に1回", "留空则在下个指定时刻触发一次", "Leave blank to fire once at the next occurrence"];
    command: ["명령", "命令", "命令", "COMMAND"];
    cwd: ["위치", "作業先", "目录", "CWD"];
    limit: ["제한", "制限", "时限", "TIMEOUT"];
    command_required: ["명령(비울 수 없음). 예: notepad.exe 오늘할일.txt", "命令（必須）。例：notepad.exe 予定.txt", "命令（必填）。例如：notepad.exe 待办.txt", "Required. e.g. notepad.exe tasks.txt"];
    keep_notify: ["비우면 알림 전용 유지. 명령을 넣으면 승인 대기로 전환", "空欄なら通知専用。入力すると承認待ち", "留空保持仅通知。输入命令后转为待批", "Blank for notify only. Commands need approval."];
    command_hint: ["비우면 알림 전용. 예: notepad.exe 오늘할일.txt", "空欄なら通知専用。例：notepad.exe 予定.txt", "留空则仅通知。例如：notepad.exe 待办.txt", "Blank for notify only. e.g. notepad.exe"];
    cwd_hint: ["비우면 데이터 폴더", "空欄ならデータフォルダー", "留空使用数据目录", "Blank for data folder"];
    limit_hint: ["비우면 주기(최대 10m)", "空欄なら周期（最大10m）", "留空使用周期（最长 10m）", "Blank for period (max 10m)"];

    data_folder(path): ["(데이터 폴더) {path}", "（データフォルダー）{path}", "（数据目录）{path}", "(Data folder) {path}"];
    timeout_desc(dur): ["타임아웃: {dur}", "制限時間：{dur}", "超时：{dur}", "Timeout: {dur}"];
    timeout_value(dur,n): ["{dur} ({n}초)", "{dur}（{n}秒）", "{dur}（{n}秒）", "{dur} ({n}s)"];
    pending_hint: ["명령을 넣으면 승인 대기로 저장되고, 이 창에서 승인한 뒤에만 실행됩니다.", "命令を入力すると承認待ちで保存され、この画面で承認後にのみ実行されます。", "输入命令后将保存为待批，仅在本窗口批准后执行。", "Commands are saved as pending and run only after approval here."];
    command_edit_hint: ["명령·위치·제한을 바꿔 저장하면 승인 대기로 돌아갑니다(명령 편집 저장은 내용이 같아도 재승인 필요, 명령은 비울 수 없음). 알림 설정만 바꿀 때는 승인이 유지됩니다.", "命令・作業先・制限の変更は承認待ちに戻ります。命令は必須で同内容でも再承認が必要です。通知のみなら承認維持。", "更改命令、目录或时限后转为待批。命令不能为空，即使内容相同也需重新审批。仅改通知则保留批准。", "Command, folder or timeout edits require fresh approval, even if unchanged. Command cannot be empty. Notification-only changes keep approval."];
    notify_edit_hint: ["알림 설정만 바꿔 저장하면 바로 적용됩니다. 알림 전용 타이머에 명령을 붙이면 승인 대기로 바뀌고 GUI 승인 후 실행됩니다.", "通知のみの変更は即時反映。命令を追加すると承認待ちになり、GUI承認後に実行されます。", "仅改通知立即生效。添加命令后转为待批，须经 GUI 批准才会执行。", "Notification changes apply immediately. Adding a command requires GUI approval before it can run."];
    activate_paused: ["일시정지 중이던 타이머도 승인하면 바로 활성이 됩니다.", "停止中でも承認すると直ちに作動します。", "暂停中的计时器获批后立即恢复运行。", "Approval also activates paused timers immediately."];
    notify: ["알림", "通知", "通知", "NOTIFY"];
    current(summary): ["현재 {summary}", "現在 {summary}", "当前 {summary}", "Current {summary}"];
    inherit: ["종류 기본값 따름", "種別の初期値を使用", "使用类型默认值", "Use type defaults"];
    override_notify: ["이 타이머만 따로 설정", "この計時器のみ設定", "仅设定此计时器", "Override for this timer"];
    keep_hash: ["알림 설정만 바꿔 저장하면 명령 승인 해시(SHA-256)는 그대로라 재승인 없이 승인이 유지됩니다.", "通知だけの変更は命令ハッシュ（SHA-256）に影響せず、再承認不要です。", "仅改通知不影响命令批准哈希（SHA-256），无需重新审批。", "Notification-only changes keep the command hash (SHA-256) and approval."];
    pick_duration: ["시간 고르기", "時間選択", "选择时长", "PICK DURATION"];
    pick_time: ["시각 고르기", "時刻選択", "选择时刻", "Pick time"];
    pick_alarm: ["알람 시각 고르기", "警報時刻選択", "选择闹钟时刻", "PICK ALARM TIME"];
    wheel(label): ["{label} 휠", "{label}ホイール", "{label}滚轮", "{label} wheel"];
    increase(label): ["{label} 1 올리기", "{label}を1増やす", "{label}加一", "Increase {label} by 1"];
    decrease(label): ["{label} 1 내리기", "{label}を1減らす", "{label}减一", "Decrease {label} by 1"];
    ampm: ["오전·오후", "午前・午後", "上午・下午", "AM/PM"];
    clock24: ["24시간", "24時間", "24小时", "24 HOUR"];
    am: ["오전", "午前", "上午", "AM"];
    pm: ["오후", "午後", "下午", "PM"];
    hour_short: ["시", "時", "时", "HR"];
    choose_seconds: ["1초 이상 선택", "1秒以上を選択", "请至少选择 1 秒", "Select at least 1 second"];
    alarm_help: ["휠·↑↓·▲▼·오전/오후 미리보기 · 적용/Enter 24시간 HH:MM 확정 · 취소/Esc 복원", "ホイール・↑↓・▲▼・午前/午後で確認 · 適用/Enterで24時間制HH:MMに確定 · 取消/Escで復元", "滚轮・↑↓・▲▼・上下午预览 · 应用/Enter 确认 24 小时 HH:MM · 取消/Esc 还原", "Wheel, ↑↓, ▲▼ or AM/PM to preview · Apply/Enter commits 24h HH:MM · Cancel/Esc restores"];
    duration_help: ["휠·↑↓·▲▼·프리셋 미리보기 · 적용/Enter 확정(폼 저장 아님) · 취소/Esc 복원", "ホイール・↑↓・▲▼・プリセットで確認 · 適用/Enterで確定（保存せず） · 取消/Escで復元", "滚轮・↑↓・▲▼・预设预览 · 应用/Enter 确认（不保存表单） · 取消/Esc 还原", "Wheel, ↑↓, ▲▼ or presets to preview · Apply/Enter sets duration, not Save · Cancel/Esc restores"];
    apply: ["적용", "適用", "应用", "APPLY"];
    cancel: ["취소", "取消", "取消", "CANCEL"];
    save: ["저장", "保存", "保存", "SAVE"];

    settings: ["설정", "設定", "设定", "SETTINGS"];
    language: ["언어", "言語", "语言", "LANGUAGE"];

    on_close: ["창 닫기(×) 동작", "閉鎖（×）時の動作", "关闭窗口（×）时", "ON CLOSE"];
    hide_to_tray: ["트레이로 보내기 (기본)", "トレイに格納（既定）", "隐藏至托盘（默认）", "Hide to tray (default)"];
    exit_app: ["앱 종료", "アプリ終了", "退出应用", "Quit application"];
    close_hint: ["헤더 \"닫기\", Alt+F4, macOS 닫기가 모두 이 설정을 따릅니다(트레이 숨김 시 미니 바는 열리지 않음). 헤더 \"접기\"는 항상 상단 미니 바로 접고, 헤더·트레이 \"종료\"는 늘 앱 전체를 끕니다.", "「閉鎖」、Alt+F4、macOSの閉じる操作に適用。トレイ格納時はミニバーを開きません。「格納」は上部ミニバーへ、「終了」は常にアプリを終了します。", "适用于“关闭”、Alt+F4 和 macOS 关闭操作。隐藏至托盘时不打开迷你栏。“折叠”始终显示顶部迷你栏，标题栏或托盘的“退出”均退出应用。", "Applies to Close, Alt+F4 and macOS close. Hiding to tray skips the mini bar. Fold always shows it. Quit always exits the app."];
    reuse_finished: ["끝난 타이머", "終了済計時器", "已结束计时器", "REUSE FINISHED"];
    reuse_label: ["끝난 단발 타이머·알람에 \"다시 시작\" 버튼 표시 (기본 켜짐)", "終了した単発計時器・警報に「再始動」を表示（既定オン）", "为已结束的单次计时器和闹钟显示“重启”（默认开启）", "Show Reuse on finished one-shots and alarms (on by default)"];
    reuse_hint: ["끄면 완료 보드·끝난 행에서 \"다시 시작\" 버튼을 숨깁니다. 명령이 달린 타이머는 재사용 시 승인 대기로 돌아갑니다.", "オフで完了欄・終了行の「再始動」を非表示。命令付きは再始動時に承認待ちに戻ります。", "关闭后在完成面板和已结束行隐藏“重启”。重启含命令的计时器后转为待批。", "Off hides Reuse on the board and finished rows. Reused commands require fresh approval."];
    approval_popup: ["외부 명령 승인", "外部命令承認", "外部命令审批", "APPROVAL POPUP"];
    popup_label: ["외부 CLI·MCP 명령 등록 시 승인 팝업 자동 열기", "外部CLI・MCPの命令登録時に承認画面を自動表示", "外部 CLI、MCP 登记命令时自动打开审批窗口", "Open approval popup for external CLI/MCP commands"];
    popup_hint: ["꺼도 목록에서 \"승인…\"을 눌러 명령을 검토할 수 있습니다(기본 켜짐).", "オフでも一覧の「承認…」から手動承認できます（既定オン）。", "关闭后仍可通过主窗口列表的“批准…”手动审批（默认开启）。", "Off skips the popup. Review from the main list still works (on by default)."];
    tone_label: ["알림음", "通知音", "提示音", "Tone"];
    ding: ["짧은 띵", "短いベル", "短铃", "Ding"];
    standard_tone: ["기본음", "標準音", "标准音", "Default"];
    max_alert: ["최대 102", "最大 102", "最高 102", "MAX 102"];
    emergency_102: ["비상사태", "非常事態", "紧急状态", "EMERGENCY"];
    code102_hold: ["팝업을 닫을 때까지 전체 화면 경보와 경고음이 계속됩니다.", "通知窓を閉じるまで全画面警報と警報音が続きます。", "关闭弹窗前，全屏警报和警报声会持续。", "Full-screen alert and sound repeat until you close the popup."];
    code102_silent: ["팝업을 닫을 때까지 전체 화면 경보가 계속됩니다. 무음", "通知窓を閉じるまで全画面警報を表示します。消音", "关闭弹窗前，全屏警报会持续。静音", "Silent full-screen alert until you close the popup."];
    code102_once: ["팝업 한 번 · 경고음 두 박자", "通知窓を1回表示・警報音2回", "弹窗一次，警报声两次", "One popup and two short pulses"];
    siren: ["사이렌", "サイレン", "警笛", "Siren"];
    volume_label: ["음량", "音量", "音量", "Volume"];
    volume_low: ["작게", "小", "低", "Low"];
    volume_normal: ["보통", "中", "中", "Normal"];
    volume_high: ["크게", "大", "高", "High"];
    screen_label: ["화면", "画面", "画面", "Screen"];
    screen_auto: ["자동", "自動", "自动", "Auto"];
    popup_only: ["팝업만", "通知窓のみ", "仅弹窗", "Popup only"];
    red_alert: ["적색 경보", "赤色警報", "红色警报", "Red alert"];
    pick_channels: ["직접 선택", "個別選択", "自选", "Custom"];
    alert_until_close: ["팝업을 닫을 때까지 화면이 붉게 표시됩니다.", "通知窓を閉じるまで画面を赤く表示します。", "关闭弹窗前，屏幕保持红色。", "The screen stays red until you close the popup."];
    siren_until_close: ["팝업을 닫을 때까지 붉은 화면과 사이렌이 계속됩니다.", "通知窓を閉じるまで赤い画面とサイレンが続きます。", "关闭弹窗前，屏幕保持红色并循环播放警笛。", "The screen stays red and the siren repeats until you close the popup."];
    siren_once: ["팝업 한 번 · 사이렌 한 번", "通知窓とサイレンを各1回", "弹窗一次，警笛播放一次", "One popup with one siren cycle"];
    popup_once: ["팝업 한 번", "通知窓を1回表示", "弹窗一次", "One popup"];
    alert_stop: ["경보 끄기", "警報停止", "停止警报", "Stop alert"];
    by_kind: ["종류별 발화 알림", "種別発動通知", "按类型触发通知", "NOTIFY BY TYPE"];
    banner: ["상단 배너", "上部バナー", "顶部横幅", "Top banner"];
    edge: ["테두리 빛", "外縁発光", "边缘发光", "Edge glow"];
    os: ["OS 알림", "OS通知", "系统通知", "OS toast"];
    popup: ["앱 팝업", "アプリ通知窓", "应用弹窗", "App popup"];
    no_channels: ["알림 방식 없음", "通知方式なし", "无通知方式", "No channels"];
    sound: ["소리 켜기", "音声有効", "开启声音", "Enable sound"];
    sound_on: ["소리 켬", "音声オン", "声音开启", "Sound on"];
    sound_off: ["소리 끔", "音声オフ", "声音关闭", "Sound off"];
    muted: ["무음", "消音", "静音", "Muted"];
    defaults(kind,sound,methods): ["{kind} 기본값: {sound} · {methods}", "{kind}の既定値：{sound} · {methods}", "{kind}默认值：{sound} · {methods}", "{kind} defaults: {sound} · {methods}"];
    preview: ["미리 듣기", "試聴", "试听", "TEST"];
    preview_sound(kind): ["{kind} 알림음 미리 듣기", "{kind}の通知音を試聴", "试听{kind}提示音", "Preview {kind} sound"];
    failure_sound: ["명령 실패", "命令失敗", "命令失败", "Command failure"];
    approval_sound: ["승인 요청", "承認要請", "审批请求", "Approval request"];
    muted_hint: ["소리를 꺼도 미리 들을 수 있습니다.", "消音中でも試聴できます。", "静音时仍可试听。", "Preview works even when muted."];
    notify_hint: ["초기 기본값: 세 종류 모두 소리 켬 · OS 알림 + 앱 팝업. 실패 정지·결과 유실은 늘 앱 팝업, 놓침(missed)은 늘 OS 알림 + 완료 보드(변경 불가). Enter로 저장하지 않음(Esc = 취소).", "初期値は全種別で音声オン・OS通知＋アプリ通知窓。異常停止・結果喪失は常に通知窓、未実行はOS通知＋完了欄（変更不可）。Enterで保存不可（Escで取消）。", "默认三类均开启声音、系统通知和应用弹窗。异常暂停及结果丢失始终弹窗，错失始终显示系统通知和完成面板（不可更改）。Enter 不保存，Esc 取消。", "All three types default to sound, OS toast and app popup. Failure and loss always open a popup; misses always use toast and board. Enter does not save. Esc cancels."];
    corrupt: ["기존 설정 파일을 읽지 못해 기본값을 표시합니다. 저장하면 손상 파일은 .bad-<ms>로 백업됩니다.", "設定を読めないため初期値を表示。保存時に破損ファイルを.bad-<ms>に退避します。", "无法读取原设定，显示默认值。保存时将损坏文件备份为 .bad-<ms>。", "Cannot read settings. Showing defaults. Saving backs up the damaged file as .bad-<ms>."];
    save_error(e): ["설정 저장 실패: {e}", "設定保存失敗：{e}", "保存设定失败：{e}", "Cannot save settings: {e}"];
    saved: ["설정 저장됨", "設定保存済", "设定已保存", "SETTINGS SAVED"];
    applied: ["변경된 설정을 즉시 적용했습니다.", "設定を直ちに反映しました。", "已立即应用新设定。", "Changes applied immediately."];

    approval_required(id): ["승인요청", "承認要請", "审批请求", "APPROVAL REQUIRED · {id}"];
    approval: ["명령 승인", "命令承認", "命令审批", "Command approval"];
    external_approval(id): ["외부 명령 승인 요청", "外部命令承認要請", "外部命令审批请求", "EXTERNAL APPROVAL · {id}"];
    queue(n): ["대기 중 1 / {n}", "待機 1 / {n}", "待批 1 / {n}", "PENDING 1 / {n}"];
    external(schedule): ["· {schedule} · 외부 등록", "· {schedule} · 外部登録", "· {schedule} · 外部登记", "· {schedule} · EXTERNAL"];
    click_only: ["포인터 클릭 전용 · Enter/Space 차단", "クリック専用 · Enter/Space無効", "仅限点击 · 禁用 Enter/Space", "Click only · Enter/Space blocked"];
    delete_only: ["삭제: 포인터 전용 · Enter/Space 차단", "削除：クリック専用 · Enter/Space無効", "删除：仅限点击 · 禁用 Enter/Space", "Delete: click only · Enter/Space blocked"];
    command_intro(chars,lines): ["아래 명령을 이 내용 그대로 실행합니다. 총 {chars}자 · {lines}줄 — 스크롤해서 끝까지 확인하세요.", "以下の命令をそのまま実行します。全{chars}文字・{lines}行 — 末尾までスクロールして確認してください。", "将原样执行以下命令。共 {chars} 字符、{lines} 行 — 请滚动至末尾检查。", "The command runs exactly as supplied. {chars} characters · {lines} lines — scroll to the end to verify."];
    hash: ["해시", "ハッシュ", "哈希", "SHA-256"];
    invisible(n): ["보이지 않거나 표시 순서를 바꾸는 문자 {n}개(\\u{{…}}로 표시)", "不可視・表示順変更文字{n}個（\\u{{…}}で表示）", "含 {n} 个不可见或改变显示顺序的字符（显示为 \\u{{…}}）", "{n} invisible or reordering characters (shown as \\u{{…}})"];
    multiline(lines): ["여러 줄 명령({lines}줄) — 끝까지 스크롤해 확인", "複数行命令（{lines}行） — 末尾まで確認", "多行命令（{lines} 行） — 请滚动至末尾检查", "Multiline command ({lines} lines) — scroll to the end"];
    warning(warnings): ["주의: {warnings}", "注意：{warnings}", "注意：{warnings}", "Caution: {warnings}"];
    approved_at(date): ["승인: {date}", "承認：{date}", "批准：{date}", "Approved: {date}"];
    tampered: ["승인됨(승인 시각 없음 — 저장 파일 변조 의심)", "承認済（承認時刻なし — 保存ファイル改変の疑い）", "已批准（无批准时间 — 疑似存储文件被篡改）", "Approved (timestamp missing — possible file tampering)"];
    unapproved: ["승인: 아직 안 됨 — GUI에서 승인하기 전에는 실행되지 않음", "未承認 — GUIで承認するまで実行不可", "尚未批准 — GUI 批准前不执行", "Pending — cannot run before GUI approval"];
    approve: ["승인", "承認", "批准", "APPROVE"];
    reject: ["거부(삭제)…", "拒否（削除）…", "拒绝（删除）…", "REJECT…"];
    reject_delete(id): ["거부·삭제", "拒否・削除", "拒绝并删除", "REJECT AND DELETE · {id}"];
    reject_label: ["거부하고 삭제", "拒否して削除", "拒绝并删除", "Reject and delete"];
    reject_hint: ["이 명령을 승인하지 않고 타이머를 삭제합니다. 되돌릴 수 없습니다.", "承認せず計時器を削除します。取り消せません。", "不批准此命令并删除计时器。此操作不可撤销。", "Delete the timer without approving this command. This cannot be undone."];
    approved: ["승인됨", "承認済", "已批准", "APPROVED"];
    approved_hint: ["승인됨: 지금부터 활성, 다음 회차에 실행됩니다", "承認済：直ちに作動、次回に実行します", "已批准：立即启用，下次执行", "Approved: active now, runs at the next slot"];
    approved_missed: ["승인됨 · 지난 회차", "承認済 · 期限経過", "已批准 · 已过期", "APPROVED · MISSED"];
    approved_past(missed): ["승인됨. {missed}", "承認済。{missed}", "已批准。{missed}", "Approved. {missed}"];
    missed_message: ["회차가 이미 지나 실행 없이 완료했습니다(missed)", "予定時刻を過ぎたため未実行のまま完了しました", "已错过计划时间，未执行即完成", "The slot passed. Completed without running."];
    past: ["지난 회차", "期限経過", "已过期", "MISSED"];
    approval_failed: ["승인 실패", "承認失敗", "审批失败", "APPROVE FAILED"];
    changed: ["승인 실패 · COMMAND CHANGED (F12)", "承認失敗 · 命令変更 (F12)", "审批失败 · 命令已更改 (F12)", "COMMAND CHANGED (F12)"];
    changed_hint: ["이 창을 연 뒤 디스크의 명령이 바뀌었습니다. 승인하지 않았으며, 새 명령 전문을 확인한 뒤 다시 승인하세요.", "画面を開いた後に保存命令が変わりました。未承認です。新しい命令の全文を確認して再承認してください。", "打开窗口后磁盘上的命令已更改。未批准，请核对新命令全文后重新审批。", "The saved command changed after opening. Not approved. Read the full new command before approving again."];
    approval_error: ["승인 실패: 대화상자에 표시한 뒤 명령이 바뀌었습니다. 목록에서 새 내용을 확인하고 다시 승인하세요", "承認失敗：表示後に命令が変わりました。一覧で新しい内容を確認して再承認してください", "审批失败：显示后命令已更改。请在列表中核对新内容后重新审批", "Approval failed: command changed. Review the new command in the list and approve again."];
    approve_error(e): ["승인 실패: {e}", "承認失敗：{e}", "审批失败：{e}", "Approval failed: {e}"];

    time_up: ["시간이 되었습니다", "発動時刻です", "已到触发时间", "Time is up"];
    failure_body: ["명령이 4번 연속 실패해 일시정지했습니다. 창에서 실행 이력을 확인한 뒤 재개하세요", "命令が4回連続で失敗し停止しました。実行履歴を確認して再開してください", "命令连续失败 4 次，已暂停。请在窗口中查看执行履历后恢复", "Paused after four consecutive command failures. Check run history before resuming."];
    lost_body: ["앱이 꺼진 사이 실행 결과가 유실되어 재시도를 다 썼습니다. 일시정지했습니다", "アプリ終了中に実行結果を喪失。再試行上限に達し停止しました", "应用关闭期间结果丢失，重试已用尽。已暂停", "Run result lost while the app was closed. Retries exhausted. Paused."];
    missed_body: ["승인·재개 전에 시각이 지나 실행 없이 완료했습니다", "承認・再開前に期限を過ぎ、未実行で完了しました", "批准或恢复前已过期，未执行即完成", "The slot passed before approval or resume. Completed without running."];
    alert: ["경보", "警報", "警报", "ALERT"];
    warning_plate: ["경고", "警告", "警告", "WARNING"];
    caution: ["주의", "注意", "注意", "CAUTION"];
    reached: ["예약 시각 도달 SCHEDULE REACHED", "設定時刻到達 SCHEDULE REACHED", "已到预定时间 SCHEDULE REACHED", "SCHEDULE REACHED"];
    exhausted: ["재시도 모두 소진 RETRY EXHAUSTED", "再試行上限 RETRY EXHAUSTED", "重试用尽 RETRY EXHAUSTED", "RETRIES EXHAUSTED"];
    while_closed: ["앱이 꺼져 있던 동안 WHILE APP CLOSED", "アプリ終了中 WHILE APP CLOSED", "应用关闭期间 WHILE APP CLOSED", "WHILE APP CLOSED"];
    before_approval: ["승인·재개 전 회차 지남 MISSED SCHEDULE", "承認・再開前に期限経過 MISSED SCHEDULE", "批准或恢复前已过期 MISSED SCHEDULE", "SCHEDULE PASSED BEFORE APPROVAL OR RESUME"];
    one_shot: ["1회 · 카운트다운", "単発 · 秒読み", "单次 · 倒计时", "ONE-SHOT COUNTDOWN"];
    interval_timer: ["반복 타이머", "反復計時器", "重复计时器", "INTERVAL TIMER"];
    alarm_timer: ["시각 알람", "時刻警報", "定时闹钟", "ALARM"];
    event: ["알림 이벤트", "通知事象", "通知事件", "EVENT"];
    kind: ["종류", "種別", "类型", "TYPE"];
    media: ["미디어", "媒体", "媒体", "MEDIA"];
    detail: ["내용", "内容", "内容", "DETAIL"];
    exhausted_paused: ["3/3 소진 · 일시정지", "3/3 消尽 · 停止", "3/3 用尽 · 暂停", "3/3 exhausted · Paused"];
    seen: ["확인", "確認", "查看", "SEEN"];
    event_type: ["유형", "種別", "类型", "TYPE"];
    result_lost(kind): ["{kind} · 결과 유실", "{kind} · 結果喪失", "{kind} · 结果丢失", "{kind} · RESULT LOST"];
    hint: ["안내", "案内", "提示", "HINT"];
    check_history: ["끝난 타이머·이력에서 확인", "終了済計時器・履歴を確認", "请查看已结束计时器及履历", "Check Finished and History"];
    auto_dismiss: ["자동 사라짐 남은 시간", "自動消去までの残余時間", "自动关闭剩余时间", "Time before auto-dismiss"];
    fired_banner: ["발화 배너", "発動バナー", "触发横幅", "Trigger banner"];
    close_notice: ["알림 닫기", "通知を閉じる", "关闭通知", "Close notification"];
    mini: ["접기 미니 바", "格納ミニバー", "折叠迷你栏", "Folded mini bar"];
    expand: ["펼치기", "展開", "展开", "EXPAND"];
    expand_aria: ["펼치기 — 메인 창 복원", "展開 — メイン画面に復帰", "展开 — 恢复主窗口", "Expand — restore main window"];
    standby: ["대기 중 · 활성 타이머 없음", "待機中 · 作動中の計時器なし", "待机 · 无运行中计时器", "STANDBY · NO ACTIVE TIMERS"];
    toast_check: ["토스트 확인", "通知確認", "测试通知", "Test notification"];

    reapprove: ["승인 대기로 복귀", "承認待ちに復帰", "返回待批", "RE-APPROVAL REQUIRED"];
    reused_pending: ["재사용되었습니다. 명령이 달린 타이머는 이 창에서 다시 승인하기 전에는 실행되지 않습니다.", "再始動しました。命令付きはこの画面で再承認するまで実行されません。", "已重启。含命令的计时器在本窗口重新批准前不会执行。", "Reused. Commands cannot run until approved again here."];
    reused_active: ["다시 시작됨", "再始動済", "已重启", "REUSED · ACTIVE"];
    restarted: ["지금 시각 기준으로 다시 시작했습니다.", "現在時刻を基準に再始動しました。", "已从当前时间重新开始。", "Restarted from now."];
    reuse_failed: ["재사용 실패", "再始動失敗", "重启失败", "REUSE FAILED"];
    dismiss_failed: ["확인 처리 실패", "確認失敗", "确认失败", "DISMISS FAILED"];
    cleared: ["완료 목록 비움", "完了一覧消去済", "已清空完成列表", "DONE CLEARED"];
    cleared_count(n): ["완료된 단발 타이머 {n}건을 정리했습니다.", "完了済の単発計時器を{n}件消去しました。", "已清除 {n} 个已完成的单次计时器。", "Completed one-shots cleared: {n}."];
    operation_failed: ["작업 실패", "処理失敗", "操作失败", "OPERATION FAILED"];
    notify_saved: ["알림 설정 저장됨", "通知設定保存済", "通知设定已保存", "NOTIFY SAVED · APPROVAL KEPT"];
    notify_applied: ["명령 승인 해시가 유지되어 재승인 없이 알림 설정만 반영했습니다.", "命令の承認ハッシュを維持し、再承認なしで通知のみ反映しました。", "命令批准哈希未变，仅应用通知设定，无需重新审批。", "Command hash unchanged. Notification settings applied without reapproval."];
    delete_failed: ["삭제 실패", "削除失敗", "删除失败", "DELETE FAILED"];
    delete_error(e): ["삭제 실패: {e}", "削除失敗：{e}", "删除失败：{e}", "Delete failed: {e}"];
    title_length(max): ["제목은 1..={max}자", "件名は1～{max}文字", "标题长度为 1 至 {max} 个字符", "Title must be 1–{max} characters"];
    title_control: ["제목에 제어 문자를 쓸 수 없음", "件名に制御文字は使用不可", "标题不能含控制字符", "No control characters in title"];
    duration_error(e): ["시간: {e}", "時間：{e}", "时长：{e}", "Duration: {e}"];
    interval_error(e): ["간격: {e}", "間隔：{e}", "间隔：{e}", "Interval: {e}"];
    time_error(e): ["시각: {e}", "時刻：{e}", "时刻：{e}", "Time: {e}"];
    needs_command: ["작업 폴더·타임아웃은 명령이 있을 때만", "作業先・制限時間には命令が必要です", "工作目录和超时仅适用于命令", "Folder and timeout require a command"];
    empty_command: ["명령을 비울 수 없음. 알림 전용으로 바꾸려면 삭제 후 다시 추가하세요(F11)", "命令は必須です。通知専用にするには削除後に再登録してください（F11）", "命令不能为空。要改为仅通知，请删除后重新添加（F11）", "Command required. Delete and add again for notify only (F11)."];
    command_length(max): ["명령은 1..={max}자", "命令は1～{max}文字", "命令长度为 1 至 {max} 个字符", "Command must be 1–{max} characters"];
    invalid_timeout(e): ["타임아웃: {e}", "制限時間：{e}", "超时：{e}", "Timeout: {e}"];
    timeout_length(max): ["타임아웃은 1..={max}초", "制限時間は1～{max}秒", "超时为 1 至 {max} 秒", "Timeout must be 1–{max} seconds"];
    folder_error(e): ["작업 폴더: {e}", "作業先：{e}", "工作目录：{e}", "Working folder: {e}"];
    invalid_duration(s): ["기간 형식 오류: {s} (예: 30s, 5m, 1h30m)", "期間形式エラー：{s}（例：30s, 5m, 1h30m）", "时长格式错误：{s}（例如：30s, 5m, 1h30m）", "Invalid duration: {s} (e.g. 30s, 5m, 1h30m)"];
    missing_unit(s): ["기간 형식 오류: {s} (단위 필요, 예: 30s, 5m, 1h30m)", "期間形式エラー：{s}（単位必須、例：30s, 5m, 1h30m）", "时长格式错误：{s}（须带单位，例如：30s, 5m, 1h30m）", "Missing duration unit: {s} (e.g. 30s, 5m, 1h30m)"];
    too_large: ["기간이 너무 큼", "期間が長すぎます", "时长过大", "Duration too large"];
    positive: ["기간은 0보다 커야 함", "期間は0より大きい値が必要です", "时长须大于 0", "Duration must exceed zero"];
    max_duration: ["기간은 최대 365일", "期間は最大365日", "时长最多 365 天", "Maximum duration: 365 days"];
    invalid_time(s): ["시각 형식 오류: {s} (HH:MM)", "時刻形式エラー：{s} (HH:MM)", "时刻格式错误：{s} (HH:MM)", "Invalid time: {s} (HH:MM)"];
    path_not_found(s,e): ["경로를 찾을 수 없음: {s} ({e})", "パスが見つかりません：{s} ({e})", "找不到路径：{s} ({e})", "Path not found: {s} ({e})"];
    not_directory(s): ["디렉터리가 아님: {s}", "ディレクトリではありません：{s}", "不是目录：{s}", "Not a directory: {s}"];
    not_utf8: ["UTF-8이 아닌 경로", "UTF-8以外のパス", "非 UTF-8 路径", "Non-UTF-8 path"];
    not_found(id): ["타이머 없음: {id}", "計時器なし：{id}", "未找到计时器：{id}", "Timer not found: {id}"];
    not_finished(id): ["끝나지 않은 타이머는 재사용할 수 없음: {id}", "終了前は再始動できません：{id}", "未结束的计时器不可重启：{id}", "Timer not finished: {id}"];
    blank_command: ["명령이 비어 있음", "命令が空です", "命令为空", "Empty command"];
    invalid_id(id): ["잘못된 타이머 id: {id}", "無効な計時器ID：{id}", "计时器 ID 无效：{id}", "Invalid timer ID: {id}"];
    parse_failure(path,e): ["{path} 파싱 실패: {e}", "{path} 解析失敗：{e}", "{path} 解析失败：{e}", "Cannot parse {path}: {e}"];
    read_failure(path,e): ["{path} 읽기 실패: {e}", "{path} 読込失敗：{e}", "{path} 读取失败：{e}", "Cannot read {path}: {e}"];
    store_error(e): ["저장소 열기 실패: {e}", "保存先を開けません：{e}", "打开存储失败：{e}", "Cannot open store: {e}"];
    fonts_error(e): ["번들 폰트 등록 실패: {e}", "同梱書体登録失敗：{e}", "注册内置字体失败：{e}", "Bundled font registration failed: {e}"];
    window_error: ["창 열기 실패", "画面起動失敗", "窗口打开失败", "Cannot open window"];
    toast_error(e): ["toast 실패: {e}", "通知失敗：{e}", "通知失败：{e}", "Toast failed: {e}"];
    tray_error(e): ["시스템 트레이 초기화 실패(트레이 없이 계속): {e}", "トレイ初期化失敗（トレイなしで続行）：{e}", "托盘初始化失败（继续运行）：{e}", "Tray initialization failed (continuing without tray): {e}"];
    #[cfg(any(windows,target_os="macos",test))]
    png_error(e): ["트레이 PNG 디코딩 실패: {e}", "トレイPNG復号失敗：{e}", "托盘 PNG 解码失败：{e}", "Tray PNG decode failed: {e}"];
    #[cfg(any(windows,target_os="macos",test))]
    icon_error(e): ["트레이 아이콘 생성 실패: {e}", "トレイアイコン生成失敗：{e}", "托盘图标创建失败：{e}", "Cannot create tray icon: {e}"];
    #[cfg(any(windows,target_os="macos",test))]
    menu_error(e): ["트레이 메뉴 추가 실패: {e}", "メニュー追加失敗：{e}", "添加托盘菜单失败：{e}", "Cannot add tray item: {e}"];
    #[cfg(any(windows,target_os="macos",test))]
    separator_error(e): ["트레이 구분선 추가 실패: {e}", "区切り線追加失敗：{e}", "添加托盘分隔线失败：{e}", "Cannot add tray separator: {e}"];
    #[cfg(any(windows,target_os="macos",test))]
    tray_build_error(e): ["트레이 아이콘 빌드 실패: {e}", "トレイアイコン構築失敗：{e}", "构建托盘图标失败：{e}", "Cannot build tray icon: {e}"];

    clear_aria: ["놓침 0 ALL CLEAR", "未実行 0 全件正常", "错失 0 全数正常", "0 MISSED · ALL CLEAR"];
    clear_wide: ["놓침 0 · ALL CLEAR", "未実行 0 · 全件正常", "错失 0 · 全数正常", "0 MISSED · ALL CLEAR"];
    missed_aria(title): ["놓침 {title}", "未実行 {title}", "错失 {title}", "Missed {title}"];
    approval_failure: ["승인 실패 · APPROVE FAILED", "承認失敗 · APPROVE FAILED", "审批失败 · APPROVE FAILED", "APPROVE FAILED"];
    delete_failure: ["삭제 실패 · DELETE FAILED", "削除失敗 · DELETE FAILED", "删除失败 · DELETE FAILED", "DELETE FAILED"];
    presets: ["1분 / 5분 / 10분 / 15분 / 30분 / 1시간", "1分 / 5分 / 10分 / 15分 / 30分 / 1時間", "1分 / 5分 / 10分 / 15分 / 30分 / 1小时", "1m / 5m / 10m / 15m / 30m / 1h"];
    example_check: ["정기점검", "定期点検", "定期检查", "Routine check"];

    type_fonts: ["글자", "書体", "字体", "TYPE · FONTS"];
    tokens: ["토큰", "トークン", "令牌", "TOKENS"];
    states: ["부품", "部品", "组件", "STATES"];
    shapes: ["도형", "図形", "图形", "SHAPES · MOTION"];
    detail_hot: ["상세", "詳細", "详情", "DETAIL · HOT"];
    fonts: ["번들 폰트", "同梱書体", "内置字体", "BUNDLED FONTS"];
    evidence: ["폴백 아님 근거", "書体検証", "字体校验", "FONT EVIDENCE"];
    type_styles: ["글자 스타일 24종", "書式24種", "24 种字型", "24 TYPE STYLES"];
    colors: ["색 · 선 · 면", "色 · 線 · 面", "色 · 线 · 面", "COLORS · LINES · FILLS"];
    rail: ["레일", "レール", "导轨", "RAIL"];
    dimensions: ["치수 · 간격", "寸法 · 間隔", "尺寸 · 间距", "DIMENSIONS · SPACING"];
    opacity: ["불투명도", "不透明度", "不透明度", "OPACITY"];
    default_state: ["기본", "既定", "默认", "DEFAULT"];
    pressed: ["active(눌림)", "押下", "按下", "PRESSED"];
    disabled_states: ["비활성·오류·선택", "無効・異常・選択", "禁用・错误・选择", "DISABLED · ERROR · SELECTED"];
    button: ["버튼", "ボタン", "按钮", "BUTTON"];
    primary_danger: ["주·위험 버튼", "主要・危険操作", "主要与危险操作", "PRIMARY · DANGER"];
    small_button: ["소형 버튼", "小型ボタン", "小按钮", "SMALL BUTTON"];
    type_tab: ["탭(종류 120)", "種別タブ 120", "类型标签 120", "TYPE TAB 120"];
    state_tab: ["탭(상태 84)", "状態タブ 84", "状态标签 84", "STATE TAB 84"];
    day_toggle: ["요일 토글", "曜日切替", "星期切换", "DAY TOGGLE"];
    input: ["입력", "入力", "输入", "INPUT"];
    not_applicable: ["해당 없음", "該当なし", "不适用", "N/A"];
    state_chip: ["상태 칩", "状態表示", "状态标记", "STATE CHIP"];
    live: ["실제 동작", "実動作", "实际操作", "LIVE"];
    clicks(n): ["클릭 {n}회", "クリック{n}回", "点击 {n} 次", "Clicks: {n}"];
    component_states: ["부품 상태", "部品状態", "组件状态", "COMPONENT STATES"];
    replay: ["다시", "再生", "重播", "REPLAY"];
    seg7: ["7세그", "7セグ", "七段码", "SEG7"];
    remaining: ["남은 시간 표기", "残余時間表示", "剩余时间显示", "REMAINING TIME"];
    meter: ["진행 막대", "進捗計", "进度条", "METER"];
    chevron: ["쉐브론", "山形", "人字形", "CHEVRON"];
    hazard: ["사선", "斜線", "斜线", "HAZARD"];
    detail_hud: ["상세 HUD", "詳細HUD", "详情 HUD", "DETAIL HUD"];
    hot_flash: ["임박 전환", "切迫移行", "临近切换", "HOT FLASH"];
    normal: ["평소", "通常", "正常", "NORMAL"];
    on: ["켜짐", "点灯", "亮", "ON"];
    off: ["꺼짐", "消灯", "灭", "OFF"];
    hot_test: ["hot 판정", "切迫判定", "临近判定", "HOT TEST"];

    empty_hint: ["종류를 선택해 타이머를 추가하세요. 명령은 승인 후에만 실행됩니다.", "種類を選んで登録します。命令は承認後にのみ実行されます。", "选择类型以新增计时器。命令仅在批准后执行。", "Choose a timer type. Commands only run after approval."];
    approve_hint: ["승인하면 바로 활성이 되어 다음 회차부터 실행됩니다. 일시정지였던 타이머도 풀립니다. 이 창을 연 뒤 명령이 바뀌면 승인은 실패합니다.", "承認すると停止を解除し、次回から実行します。この画面を開いた後に命令が変わると承認は失敗します。", "批准后将恢复运行，从下次开始执行。打开窗口后若命令有变，批准将失败。", "Approval activates the timer, even if paused. It runs at the next slot. A command change after opening blocks approval."];
    approve_all: ["승인은 명령·위치·제한시간 전체에 적용됩니다. 승인하면 바로 활성이 되어 다음 회차부터 실행됩니다(일시정지 해제). 이 창을 연 뒤 명령이 바뀌면 승인은 실패합니다.", "承認の対象は命令・場所・制限時間です。停止を解除し、次回から実行します。この画面を開いた後に命令が変わると承認は失敗します。", "批准涵盖命令、目录和超时。批准后恢复运行，从下次开始执行。打开窗口后若命令有变，批准将失败。", "Approval covers command, folder and timeout. It activates the timer, even if paused, for the next slot. A command change after opening blocks approval."];
    #[cfg(any(windows, target_os = "macos", test))]
    tray_settings: ["설정…", "設定…", "设定…", "Settings…"];
    #[cfg(any(windows, target_os = "macos", test))]
    tray_quit: ["종료", "終了", "退出", "Quit"];
    minute_short: ["분", "分", "分", "MIN"];
    second_short: ["초", "秒", "秒", "SEC"];
}

pub fn fmt_secs(mut secs: u64) -> Option<String> {
    if secs == 0 {
        return None;
    }
    let mut out = String::new();
    for (unit, n) in [
        (day(), 86400),
        (hour(), 3600),
        (minute(), 60),
        (second(), 1),
    ] {
        if secs >= n {
            if !out.is_empty() && matches!(lang(), Ko | En) {
                out.push(' ');
            }
            write!(out, "{}{unit}", secs / n).unwrap();
            secs %= n;
        }
    }
    Some(out)
}

pub fn local(ts: Timestamp, now: &Zoned) -> String {
    ts.to_zoned(now.time_zone().clone())
        .strftime("%m-%d %H:%M:%S")
        .to_string()
}

pub fn day_names() -> [&'static str; 7] {
    let mut it = days().split_ascii_whitespace();
    std::array::from_fn(|_| it.next().unwrap())
}

pub fn describe(s: &Schedule) -> String {
    match s {
        Schedule::Countdown { secs } => once_in(fmt_secs(*secs).unwrap_or_default()),
        Schedule::Interval { secs } => every(fmt_secs(*secs).unwrap_or_default()),
        Schedule::Alarm { time, days } if days.is_empty() => alarm_once(time.strftime("%H:%M")),
        Schedule::Alarm { time, days } => {
            let names = day_names();
            let mut weekdays = String::new();
            for day in days
                .iter()
                .filter_map(|d| names.get(usize::from(*d).wrapping_sub(1)))
            {
                weekdays.push_str(match (lang(), weekdays.is_empty()) {
                    (Zh, false) => "、",
                    (En, false) => " ",
                    _ => "",
                });
                weekdays.push_str(day);
            }
            alarm_days(time.strftime("%H:%M"), weekdays)
        }
    }
}

pub fn notice_body(n: &Notice) -> &str {
    match n.kind {
        NoticeKind::Fired => n.message().unwrap_or_else(|| time_up()),
        NoticeKind::Failed if n.body == scheduler::LOST_BODY => lost_body(),
        NoticeKind::Failed => failure_body(),
        NoticeKind::Missed => missed_body(),
    }
}

// The CLI and store expose text errors. Adapt only their fixed diagnostics at this
// boundary; field selection is done by the caller, not inferred from this text.
pub fn diagnostic(error: impl Display) -> String {
    let raw = error.to_string();
    if lang() == Ko {
        return raw;
    }
    let s = raw.as_str();
    match s {
        "기간이 너무 큼" => too_large().into(),
        "기간은 0보다 커야 함" => positive().into(),
        "기간은 최대 365일" => max_duration().into(),
        "UTF-8이 아닌 경로" => not_utf8().into(),
        "명령이 비어 있음" => blank_command().into(),
        _ => {
            if let Some(x) = s.strip_prefix("기간 형식 오류: ") {
                if let Some(x) = x.strip_suffix(" (단위 필요, 예: 30s, 5m, 1h30m)") {
                    return missing_unit(x);
                }
                if let Some(x) = x.strip_suffix(" (예: 30s, 5m, 1h30m)") {
                    return invalid_duration(x);
                }
            }
            if let Some(x) = s
                .strip_prefix("경로를 찾을 수 없음: ")
                .and_then(|x| x.strip_suffix(')'))
                .and_then(|x| x.rsplit_once("\" ("))
            {
                return path_not_found(format_args!("{}\"", x.0), x.1);
            }
            if let Some(x) = s.strip_prefix("디렉터리가 아님: ") {
                return not_directory(x);
            }
            if let Some(x) = s.strip_prefix("타이머 없음: ") {
                return not_found(x);
            }
            if let Some(x) = s.strip_prefix("끝나지 않은 타이머는 재사용할 수 없음: ")
            {
                return not_finished(x);
            }
            if let Some(x) = s.strip_prefix("잘못된 타이머 id: ") {
                return invalid_id(x);
            }
            if let Some((path, e)) = s.split_once(" 파싱 실패: ") {
                return parse_failure(path, e);
            }
            if let Some((path, e)) = s.split_once(" 읽기 실패: ") {
                return read_failure(path, e);
            }
            raw
        }
    }
}

#[cfg(test)]
pub const CAPTIONS: &[&str] = &[
    "CODE:102",
    "CONDITION:RED",
    "EMERGENCY",
    "RED ALERT",
    "STOP",
    "  ",
    "   ",
    " + ",
    " / ",
    " · ",
    "0 · 5 · 10 · DUE",
    "ACTIVE",
    "ACTIVE · GIF",
    "ADD",
    "ADD TIMER",
    "ALARM",
    "ALARM · COMMAND",
    "ALARM · NOTIFY",
    "ALERT",
    "ALERT · WARNING",
    "ALL CLEAR",
    "APPLY",
    "APPROVAL REQUIRED",
    "APPROVAL REQUIRED · {id}",
    "APPROVAL REQUIRED · {id} · EXTERNAL",
    "APPROVE",
    "APPROVE FAILED",
    "APPROVED",
    "AUTO APPROVAL POPUP",
    "AWAITING",
    "BACK",
    "BUNDLED FONTS · add_fonts",
    "CANCEL",
    "CANCEL / ESC",
    "CAUTION",
    "CHEVRON",
    "CLEAR COMPLETED ONE-SHOTS",
    "CLEAR DONE",
    "CLI",
    "CLOSE",
    "CLOSE ACTION",
    "CMD",
    "COLORS · HudTheme::normal()",
    "COMMAND",
    "COMMAND CHANGED",
    "COMPONENT STATES",
    "COUNTDOWN",
    "COUNTDOWN · COMMAND",
    "COUNTDOWN · NOTIFY",
    "CWD",
    "DAY",
    "DAYS",
    "DELETE",
    "DELETE FAILED",
    "DELETE TIMER · {id}",
    "DETAIL",
    "DETAIL · HOT",
    "DISMISS",
    "DISMISS FAILED",
    "DONE",
    "DONE CLEARED",
    "DRAFT · APPLY TO COMMIT",
    "DUE",
    "DURATION",
    "EDIT",
    "EDIT COMMAND · {id} / EDIT NOTIFY · {id}",
    "ERROR",
    "ESC",
    "EVENT",
    "EVERY DAY",
    "EVERY DAY / HR / MIN / SEC",
    "EVERY HR",
    "EVERY MIN",
    "EVERY SEC",
    "EVIDENCE",
    "EXEC FAILED",
    "EXIT 0",
    "EXPAND",
    "F11",
    "FAILED",
    "FAILED {max}/{max}",
    "FINISHED · ONE-SHOT",
    "FIRED",
    "FOLD",
    "GIF",
    "GIF FIRED",
    "HAZARD",
    "HINT",
    "HISTORY",
    "HISTORY · {id}",
    "HOT",
    "HOT FLASH",
    "HOURS",
    "HOURS / MINUTES / SECONDS",
    "HR",
    "INTERVAL",
    "INTERVAL CHECK",
    "INTERVAL · COMMAND",
    "INTERVAL · NOTIFY",
    "KIND",
    "LANGUAGE",
    "LIVE",
    "LOST",
    "MEDIA",
    "MIN",
    "MINUTES",
    "MISSED",
    "MISSED EVENT",
    "NEXT FIRE",
    "NEXT FIRE · CLOSE",
    "NOTIFY",
    "NOTIFY BY KIND",
    "NOTIFY SAVED · APPROVAL KEPT",
    "ONE-SHOT",
    "OPACITY",
    "PAUSE",
    "PAUSED",
    "PENDING",
    "QUIT",
    "RADIUS · BORDER · S1–S6",
    "RAIL",
    "RE-APPROVAL",
    "REJECT",
    "REJECT AND DELETE · {id}",
    "REMAIN",
    "REMAIN · APPROVAL REQUIRED · NEXT FIRE",
    "REPLAY",
    "RERUN",
    "RESUME",
    "RETRY",
    "RETRY / TRIES",
    "RETRY 0.5S",
    "RETRY {n}/{max}",
    "REUSE",
    "REUSE FAILED",
    "REUSE FINISHED",
    "REUSED · ACTIVE",
    "REVIEW",
    "RIFF",
    "RUNNING",
    "SAVE",
    "ELAPSED",
    "SEAL  /  TIMER",
    "T-MINUS",
    "SEAL-TIMER",
    "SEAL-TIMER 0 · 5 · 10 · DUE",
    "SEC",
    "SECONDS",
    "SEEN",
    "SEG7",
    "SETTINGS",
    "SETTINGS SAVED",
    "SETTINGS · CLOSE · REUSE · APPROVAL · NOTIFY",
    "SHA-256",
    "SHAPES · MOTION",
    "SLOT",
    "STANDBY",
    "STANDBY · 0 SLOTS",
    "STATES",
    "STDERR",
    "STDOUT",
    "STORE READ FAILED",
    "SUSPECT",
    "T1",
    "T1 · 20M",
    "T1·10MIN",
    "TEST",
    "TIME",
    "TIME PICKER · ALARM",
    "TIME PICKER · DURATION",
    "TIME UP",
    "TIMEOUT",
    "TIMER",
    "TITLE",
    "TOKENS",
    "TRIES",
    "TYPE · FONTS",
    "TYPE · HudType",
    "WARNING",
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn localized_grammar_and_single_english_labels() {
        for (language, _, _) in LANGUAGES {
            activate(language);
            let i = language as usize;
            for row in MESSAGES {
                assert!(!row[i].trim().is_empty());
                if language == En
                    && let Some((left, right)) = row[i].split_once(" / ")
                {
                    assert_ne!(left, right);
                }
            }
            for &caption in CAPTIONS {
                assert_eq!(
                    secondary(|| caption),
                    if language == En { None } else { Some(caption) }
                );
            }
            for n in [0, 1, 19] {
                assert!(pending_count(n, n).contains(&n.to_string()));
                assert!(queue(n).contains(&format!("1 / {n}")));
                assert!(invisible(n).contains(r"\u{…}"));
                assert!(missed_count(n).ends_with(&n.to_string()));
            }
            assert_eq!(fmt_secs(0), None);
            assert_eq!(
                fmt_secs(90061).unwrap(),
                [
                    "1일 1시간 1분 1초",
                    "1日1時間1分1秒",
                    "1天1小时1分1秒",
                    "1d 1h 1m 1s"
                ][i]
            );
            assert_eq!(
                presets().split(" / ").collect::<Vec<_>>(),
                super::super::picker::DURATION_PRESETS.map(|n| fmt_secs(n).unwrap())
            );
            let alarm = Schedule::Alarm {
                time: jiff::civil::time(7, 5, 0, 0),
                days: (1..=7).collect(),
            };
            assert_eq!(
                describe(&alarm),
                [
                    "07:05 알람 (월화수목금토일)",
                    "07:05 時刻警報（月火水木金土日）",
                    "07:05 闹钟（周一、二、三、四、五、六、日）",
                    "07:05 alarm (Mo Tu We Th Fr Sa Su)"
                ][i]
            );
            assert_eq!(
                local(
                    Timestamp::UNIX_EPOCH,
                    &"2026-01-01T00:00+09:00[Asia/Tokyo]".parse().unwrap()
                ),
                "01-01 09:00:00"
            );
            if language == En {
                assert_eq!(save(), "SAVE");
                assert_eq!(close(), "CLOSE");
                assert_eq!((done(), newest()), ("DONE", "NEWEST FIRST"));
                assert_eq!(edit_timer("COMMAND", "T1"), "EDIT COMMAND · T1");
            }
        }
        activate(Ko);
    }
}
