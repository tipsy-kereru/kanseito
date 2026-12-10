//! 앱 스케줄러: 시작 시 `recover_all`, 이후 1초마다 `runner::due` → id마다 별도 스레드에서 `runner::fire`.
//! 저장소를 직접 읽으므로 CLI가 만든 타이머도 다음 박자에 잡힌다(결정 7 수정, IPC 없음).
//! 알림(`Notice`)은 호출자가 표시한다(토스트는 `ui`).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use jiff::Zoned;

use crate::model::{PauseReason, Phase};
use crate::runner::{self, FireResult};
use crate::store::{HistoryEntry, Kind, Store};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

pub type Notify = Arc<dyn Fn(Notice) + Send + Sync>;

/// 스케줄러 스레드를 시작한다. 앱 프로세스당 한 번(단일 인스턴스가 보장).
pub fn spawn(store: Store, notify: Notify) {
    thread::spawn(move || {
        // 시작 전의 이력은 다시 알리지 않는다.
        let mut offset = history_len(&store);
        if let Err(e) = runner::recover_all(&store) {
            eprintln!("recover_all 실패: {e}");
        }
        loop {
            tick(&store, &Zoned::now(), &notify);
            poll_missed(&store, &mut offset, &notify);
            thread::sleep(Duration::from_secs(1));
        }
    });
}

/// 한 박자. 회차가 된 타이머마다 `fire` 스레드를 시작해 돌려준다(루프는 기다리지 않는다).
pub fn tick(store: &Store, now: &Zoned, notify: &Notify) -> Vec<JoinHandle<()>> {
    let ids = match runner::due(store, now) {
        Ok(ids) => ids,
        Err(e) => {
            eprintln!("due 실패: {e}");
            return Vec::new();
        }
    };
    ids.into_iter()
        .map(|id| {
            let (store, notify) = (store.clone(), notify.clone());
            thread::spawn(move || fire_and_notify(&store, &id, &notify))
        })
        .collect()
}

fn fire_and_notify(store: &Store, id: &str, notify: &Notify) {
    let result = match runner::fire(store, id) {
        Ok(r) => r,
        Err(e) => return eprintln!("fire {id} 실패: {e}"),
    };
    let timer = store.get(id, jiff::Timestamp::now()).ok().flatten();
    let title = timer.as_ref().map_or(id, |t| t.title.as_str()).to_string();
    let body = match result {
        FireResult::Notified => "시간이 되었습니다",
        // 재시도를 다 쓰고 일시정지된 경우만 알린다(결정 5).
        FireResult::Ran(_)
            if timer.is_some_and(|t| t.state.phase == Phase::Paused(PauseReason::Failed)) =>
        {
            "명령이 계속 실패해 일시정지했습니다"
        }
        _ => return,
    };
    notify(Notice {
        title,
        body: body.into(),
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
            let title = store
                .get(&e.timer, e.at)
                .ok()
                .flatten()
                .map_or(e.timer.clone(), |t| t.title);
            notify(Notice {
                title,
                body: "자리를 비운 사이 지난 회차를 실행 없이 완료했습니다".into(),
            });
        }
    }
}
