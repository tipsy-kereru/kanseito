//! 앱 스케줄러: 알림은 즉시 처리하고 외부 명령만 빈 작업자에게 배정한다.
//! 저장소를 직접 읽으므로 CLI가 만든 타이머도 다음 박자에 잡힌다(결정 7 수정, IPC 없음).
//! 알림(`Notice`)은 호출자가 표시한다(토스트·팝업은 `ui`).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::Duration;

use jiff::Zoned;

use crate::model::{PauseReason, Phase};
use crate::runner::{self, FireResult, Scheduled};
use crate::schedule::ScheduleKind;
use crate::settings::NotifyOverride;
use crate::store::{HistoryEntry, Kind, Store};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub timer_id: String,
    pub title: String,
    pub body: String,
    pub kind: NoticeKind,
    /// 발화한 타이머의 스케줄 종류(종류별 소리·알림 기본값 해석용).
    pub schedule_kind: Option<ScheduleKind>,
    /// 발화한 타이머의 개별 알림 오버라이드(`NoticeKind::Fired`에만 적용).
    pub notify_override: NotifyOverride,
}

impl Notice {
    /// 실패나 놓침 안내를 사용자가 작성한 문구로 덮지 않는다.
    pub fn message(&self) -> Option<&str> {
        match self.kind {
            NoticeKind::Fired => self.notify_override.message.as_deref(),
            _ => None,
        }
    }
}

/// 알림 종류. GUI는 `Fired`·`Failed`에 GIF 팝업을 띄우고 `Missed`는 토스트만 낸다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    /// 알림 전용 타이머 발화.
    Fired,
    /// 재시도를 다 써서(또는 복구 중 유실로) `paused(failed)`.
    Failed,
    /// Pending·Paused 동안 단발 회차가 지나 실행 없이 완료(F22).
    Missed,
}

pub const FIRED_BODY: &str = "시간이 되었습니다";
pub const FAILED_BODY: &str =
    "명령이 4번 연속 실패해 일시정지했습니다. 창에서 실행 이력을 확인한 뒤 재개하세요";
pub const LOST_BODY: &str =
    "앱이 꺼진 사이 실행 결과가 유실되어 재시도를 다 썼습니다. 일시정지했습니다";
pub const MISSED_BODY: &str = "승인·재개 전에 시각이 지나 실행 없이 완료했습니다";

pub type Notify = Arc<dyn Fn(Notice) + Send + Sync>;

/// 스케줄러 스레드를 시작한다. 앱 프로세스당 한 번(단일 인스턴스가 보장).
pub fn spawn(store: Store, notify: Notify) {
    thread::spawn(move || {
        // 시작 전의 이력은 다시 알리지 않는다.
        let mut offset = history_len(&store);
        recover_and_notify(&store, &notify);
        let mut scheduler = Scheduler::new(store.clone(), notify.clone());
        loop {
            scheduler.tick(&Zoned::now());
            poll_missed(&store, &mut offset, &notify);
            thread::sleep(Duration::from_secs(1));
        }
    });
}

/// 시작 시 복구 스캔. 복구로 `paused(failed)`가 된 타이머는 알린다(조용히 멈추지 않게, N4-R1 이월).
pub fn recover_and_notify(store: &Store, notify: &Notify) {
    let ids = match runner::recover_all(store) {
        Ok(ids) => ids,
        Err(e) => return eprintln!("recover_all 실패: {e}"),
    };
    for id in ids {
        if let Ok(Some(t)) = store.get(&id, jiff::Timestamp::now())
            && t.state.phase == Phase::Paused(PauseReason::Failed)
        {
            notify(Notice {
                timer_id: id,
                title: t.title,
                body: LOST_BODY.into(),
                kind: NoticeKind::Failed,
                schedule_kind: Some(t.schedule.kind()),
                notify_override: t.notify,
            });
        }
    }
}

const WORKERS: usize = 4;

pub struct Scheduler {
    store: Store,
    notify: Notify,
    workers: Vec<SyncSender<Scheduled>>,
    idle: Vec<usize>,
    finished: Receiver<usize>,
    after: String,
}

impl Scheduler {
    pub fn new(store: Store, notify: Notify) -> Self {
        let (done, finished) = mpsc::channel();
        let mut workers = Vec::with_capacity(WORKERS);
        for index in 0..WORKERS {
            let (tx, rx) = mpsc::sync_channel(1);
            let (store, notify, done) = (store.clone(), notify.clone(), done.clone());
            thread::spawn(move || {
                for job in rx {
                    fire_and_notify(&store, &job, &notify);
                    if done.send(index).is_err() {
                        break;
                    }
                }
            });
            workers.push(tx);
        }
        Self {
            store,
            notify,
            workers,
            idle: (0..WORKERS).collect(),
            finished,
            after: String::new(),
        }
    }

    pub fn tick(&mut self, now: &Zoned) {
        self.idle.extend(self.finished.try_iter());
        let jobs = match runner::collect_due(
            &self.store,
            now,
            self.idle.len(),
            &self.after,
            Scheduled::new,
        ) {
            Ok(jobs) => jobs,
            Err(e) => return eprintln!("due 실패: {e}"),
        };
        for job in jobs {
            if job.needs_worker() {
                self.after.clone_from(&job.id);
                let index = self.idle.pop().expect("reserved worker");
                self.workers[index]
                    .send(job)
                    .expect("command worker stopped");
            } else {
                fire_and_notify(&self.store, &job, &self.notify);
            }
        }
    }

    /// 현재 배정된 명령이 모두 끝날 때까지 기다린다. 스케줄러 루프에서는 호출하지 않는다.
    pub fn drain(&mut self) {
        while self.idle.len() < self.workers.len() {
            self.idle
                .push(self.finished.recv().expect("command worker stopped"));
        }
    }
}

fn fire_and_notify(store: &Store, job: &Scheduled, notify: &Notify) {
    let id = job.id.as_str();
    let result = match job.fire(store) {
        Ok(r) => r,
        Err(e) => return eprintln!("fire {id} 실패: {e}"),
    };
    let timer = store.get(id, jiff::Timestamp::now()).ok().flatten();
    let title = timer.as_ref().map_or(id, |t| t.title.as_str()).to_string();
    let schedule_kind = timer.as_ref().map(|t| t.schedule.kind());
    let notify_override = timer.as_ref().map(|t| t.notify.clone()).unwrap_or_default();
    let (body, kind) = match result {
        FireResult::Notified => (FIRED_BODY, NoticeKind::Fired),
        // 재시도를 다 쓰고 일시정지된 경우만 알린다(결정 5).
        FireResult::Ran(_)
            if timer.is_some_and(|t| t.state.phase == Phase::Paused(PauseReason::Failed)) =>
        {
            (FAILED_BODY, NoticeKind::Failed)
        }
        _ => return,
    };
    notify(Notice {
        timer_id: id.to_owned(),
        title,
        body: body.into(),
        kind,
        schedule_kind,
        notify_override,
    });
}

fn history_len(store: &Store) -> u64 {
    std::fs::metadata(store.dir().join("history.jsonl")).map_or(0, |m| m.len())
}

/// 다른 프로세스(CLI의 resume 등)가 남긴 `missed` 이력을 알린다. `offset`은 읽은 바이트 수.
/// 완전한 줄(`\n`로 끝남)만 소비한다.
pub fn poll_missed(store: &Store, offset: &mut u64, notify: &Notify) {
    if history_len(store) <= *offset {
        return;
    }
    let mut buf = Vec::new();
    let read = File::open(store.dir().join("history.jsonl")).and_then(|mut f| {
        f.seek(SeekFrom::Start(*offset))?;
        f.read_to_end(&mut buf)
    });
    if read.is_err() {
        return;
    }
    let Some(end) = buf.iter().rposition(|b| *b == b'\n') else {
        return;
    };
    *offset += end as u64 + 1;
    for line in buf[..end].split(|b| *b == b'\n') {
        let Ok(e) = serde_json::from_slice::<HistoryEntry>(line) else {
            continue;
        };
        if e.kind == Kind::Missed {
            let timer = store.get(&e.timer, e.at).ok().flatten();
            let title = timer
                .as_ref()
                .map_or_else(|| e.timer.clone(), |t| t.title.clone());
            let schedule_kind = timer.as_ref().map(|t| t.schedule.kind());
            let notify_override = timer.map(|t| t.notify).unwrap_or_default();
            notify(Notice {
                timer_id: e.timer,
                title,
                body: MISSED_BODY.into(),
                kind: NoticeKind::Missed,
                schedule_kind,
                notify_override,
            });
        }
    }
}
