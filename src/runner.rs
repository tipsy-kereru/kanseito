//! `kanseito fire <id>` 러너와 스케줄 구동. 락 순서는 `formal/README.md` "2단계 락"(F21) 그대로다.
//!
//! - store 락(`Store::lock`): 모든 `load → transition → save`를 직렬화. run 락의 획득·해제도 이 안에서만.
//! - run 락(`run/<id>.lock`, `File::try_lock`): 명령 프로세스가 사는 동안만 쥔다. 러너가 죽으면 OS가 푼다.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jiff::{Timestamp, Zoned};

use crate::local_pin;
use crate::model::{Event, ExitKind, Outcome, Phase, fire_record};
use crate::schedule::next_due;
use crate::store::{CommandSpec, HistoryEntry, Kind, Locked, Result, Store, Timer};

/// 이력에 남기는 stdout/stderr 끝부분 크기(결정 2).
pub const TAIL_BYTES: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FireResult {
    /// 명령을 실행했다. 이력 레코드에 결과·종료 코드·출력이 있다.
    Ran(HistoryEntry),
    /// 알림 전용 타이머 발화.
    Notified,
    /// 이전 실행이 아직 돌고 있어 건너뜀(I2). `recorded == false`면 저장 상태를 바꾸지 않았다
    /// (강등 직후처럼 저장 상태는 `running = 0`인데 run 락이 잡혀 있는 경우).
    Overlap { recorded: bool },
    /// 재시도 대기 중이라 버림(F3).
    SkippedRetrying,
    /// 상태 변화 없음. Pending이면 GUI 승인 전(I1), Paused면 일시정지(F13).
    NoOp(Phase),
}

struct RunLock(File);

impl Drop for RunLock {
    fn drop(&mut self) {
        // fork·dup으로 같은 파일을 참조하는 동안에는 close만으로 flock이 풀리지 않는다.
        if let Err(e) = self.0.unlock() {
            eprintln!("kanseito: run 락 해제 실패: {e}");
        }
    }
}

fn try_run_lock(store: &Store, id: &str) -> Result<Option<RunLock>> {
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(store.run_lock_path(id)?)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(RunLock(f))),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

/// store 락과 run 락을 함께 쥔 상태에서 exit 없이 사라진 러너를 복구한다(F18).
fn recover_one(l: &Locked, id: &str, t: &mut Timer, now: Timestamp) -> Result<()> {
    t.apply(&Event::Recover, now);
    let mut e = HistoryEntry::new(id, Kind::Recover, now);
    e.outcome = Some(Outcome::Lost);
    l.append(&e)
}

/// 앱·러너 시작 시 복구 스캔. 복구한 타이머 id를 돌려준다.
pub fn recover_all(store: &Store) -> Result<Vec<String>> {
    let now = Timestamp::now();
    let l = store.lock()?;
    let mut timers = l.load(now)?;
    let mut ids = Vec::new();
    for (id, t) in timers.iter_mut() {
        if t.state.running > 0
            && let Some(_run_lock) = try_run_lock(store, id)?
        {
            recover_one(&l, id, t, now)?;
            ids.push(id.clone());
        }
    }
    if !ids.is_empty() {
        l.save(&timers)?;
    }
    Ok(ids)
}

/// 스케줄 한 박자: 백오프가 끝난 타이머에 `retryDue`를 적용하고, 회차가 된 Active·Running·Retrying
/// 타이머의 회차를 소비한다.
/// 돌려준 id마다 호출자가 `fire`를 부른다(실행이 길 수 있어 store 락 밖에서).
/// 로컬 PIN 타이머는 돌려주지 않는다: 같은 락 안에서 그 회차를 미확인으로 열고(`local_pin::fire_due`)
/// 앱이 `local_pin::pending`으로 확인창을 띄운다. PIN이 없는 회차는 울리지 않고 소비만 한다.
pub fn due(store: &Store, now: &Zoned) -> Result<Vec<String>> {
    collect_due(store, now, usize::MAX, "", |id, _| id.to_owned())
}

/// 한 번에 수용 가능한 명령만 소비한다. 나머지 회차와 retry_at은 다음 박자까지 저장소에 남는다.
pub(crate) fn collect_due<T>(
    store: &Store,
    now: &Zoned,
    mut capacity: usize,
    after: &str,
    mut take: impl FnMut(&str, &Timer) -> T,
) -> Result<Vec<T>> {
    let ts = now.timestamp();
    let l = store.lock()?;
    let mut timers = l.load(ts)?;
    let mut book = local_pin::Book::load(&l)?;
    let mut pinned = Vec::new();
    let mut consumed = false;
    let mut ids = Vec::new();
    // 짧은 반복 작업이 항상 앞자리를 차지하지 않도록 마지막 배정 다음부터 순환한다.
    use std::ops::Bound::{Excluded, Included, Unbounded};
    for bounds in [(Excluded(after), Unbounded), (Unbounded, Included(after))] {
        for (id, t) in timers.range_mut::<str, _>(bounds) {
            if matches!(t.state.phase, Phase::Pending | Phase::Paused(_)) {
                continue;
            }
            let retry =
                matches!(t.state.phase, Phase::Retrying(_)) && t.retry_at.is_none_or(|r| r <= ts);
            let slot = next_due(t, now).filter(|s| *s <= ts);
            if !retry && slot.is_none() {
                continue;
            }
            if let Some(slot) = slot
                && book.guards(id)
            {
                t.last_due = Some(slot);
                consumed = true;
                pinned.extend(local_pin::fire_due(&mut book, id, t, slot, ts));
                continue;
            }
            if retry || fire_record(&t.state).is_none() {
                if capacity == 0 {
                    continue;
                }
                capacity -= 1;
            }
            if retry {
                t.apply(&Event::RetryDue, ts);
            }
            if slot.is_some() {
                t.last_due = slot;
            }
            ids.push(take(id, t));
        }
    }
    // 장부(열린 회차)를 먼저 저장한다: 타이머만 저장되고 끊기면 회차가 조용히 사라진다.
    if consumed {
        book.save(&l)?;
    }
    if !ids.is_empty() || consumed {
        l.save(&timers)?;
    }
    for e in &pinned {
        l.append(e)?;
    }
    Ok(ids)
}

/// `kanseito fire <id>`(결정 8). 명령이 있으면 끝날 때까지(최대 타임아웃) 기다린다.
/// 로컬 PIN 타이머는 거부한다(창 없이 회차를 소비하지 않게, 계획 §6).
pub fn fire(store: &Store, id: &str) -> Result<FireResult> {
    fire_inner(store, id, None)
}

pub(crate) struct Scheduled {
    pub id: String,
    created: Timestamp,
    slot: Option<Timestamp>,
    approved: Option<Timestamp>,
    command: Option<crate::model::Hash>,
    record: Option<Outcome>,
}

impl Scheduled {
    pub fn new(id: &str, timer: &Timer) -> Self {
        Self {
            id: id.into(),
            created: timer.created_at,
            slot: timer.last_due,
            approved: timer.approved_at,
            command: timer.state.command.clone(),
            record: fire_record(&timer.state),
        }
    }

    pub fn needs_worker(&self) -> bool {
        self.record.is_none()
    }

    pub fn fire(&self, store: &Store) -> Result<FireResult> {
        fire_inner(store, &self.id, Some(self))
    }
}

fn fire_inner(store: &Store, id: &str, scheduled: Option<&Scheduled>) -> Result<FireResult> {
    let now = Timestamp::now();
    let l = store.lock()?;
    if local_pin::guarded_in(&l, id)? {
        return Err(local_pin::ERR_FIRE.into());
    }
    let mut timers = l.load(now)?;
    let t = timers
        .get_mut(id)
        .ok_or_else(|| format!("타이머 없음: {id}"))?;
    if let Some(job) = scheduled {
        // 락을 놓은 사이 재사용·수정·재승인된 타이머에 이전 회차를 실행하지 않는다.
        if (job.created, job.slot, job.approved) != (t.created_at, t.last_due, t.approved_at)
            || job.command != t.state.command
            || matches!(t.state.phase, Phase::Pending | Phase::Paused(_))
        {
            return Ok(FireResult::NoOp(t.state.phase));
        }
        // 만료 시 이미 실행 중이거나 재시도 대기였다면, 그 뒤 종료됐어도 뒤늦게 실행하지 않는다.
        if let Some(outcome @ (Outcome::SkippedOverlap | Outcome::SkippedRetrying)) = job.record
            && fire_record(&t.state) != job.record
        {
            let mut e = HistoryEntry::new(id, Kind::Fire, now);
            e.outcome = Some(outcome);
            l.append(&e)?;
            return Ok(FireResult::NoOp(t.state.phase));
        }
    }
    // 복구와 발화는 같은 run 락으로 판정한다. 중간에 풀고 다시 잡지 않는다.
    let run_lock = try_run_lock(store, id)?;
    let recovered = run_lock.is_some() && t.state.running > 0;
    if recovered {
        recover_one(&l, id, t, now)?;
    }
    if run_lock.is_none() && t.state.running == 0 {
        // 저장 상태와 run 락이 어긋남(강등 직후). 상태는 그대로 두고 overlap만 알린다(FINDINGS 로드 검증 규약).
        l.save(&timers)?;
        return Ok(FireResult::Overlap { recorded: false });
    }
    let before = t.state.clone();
    let record = fire_record(&before);
    t.apply(&Event::Fire, now);
    let after = t.state.clone();

    if after.running > before.running {
        // 승인 해시 = 명령 해시는 방금 `transition(Fire)`가 store 락 안에서 검사했다(I1). 로드가 명령 해시를
        // 원문에서 다시 계산하므로 이 스냅샷이 승인된 내용이다. 이후 재로드하지 않는다.
        let spec = t.command.clone().ok_or("Running인데 명령 원문 없음")?;
        let hash = after.command.clone();
        let run_lock = run_lock.ok_or("run 락 없이 Running")?;
        l.save(&timers)?;
        drop(l);

        let started = Timestamp::now();
        let out = run_command(&spec, store.dir());

        let now = Timestamp::now();
        let l = store.lock()?;
        let mut timers = l.load(now)?;
        if let Some(t) = timers.get_mut(id) {
            t.apply(&Event::Exit(out.kind), now);
        }
        let mut e = HistoryEntry::new(id, Kind::Run, started);
        e.outcome = Some(match out.kind {
            ExitKind::Ok => Outcome::Success,
            ExitKind::Fail => Outcome::Failed,
            ExitKind::Timeout => Outcome::TimedOut,
        });
        e.command_hash = hash;
        e.exit_code = out.code;
        e.duration_ms = Some(out.elapsed.as_millis() as u64);
        e.stdout = out.stdout;
        e.stderr = out.stderr;
        e.note = out.note;
        l.save(&timers)?;
        l.append(&e)?;
        drop(run_lock);
        drop(l);
        return Ok(FireResult::Ran(e));
    }

    drop(run_lock);
    let result = match record {
        Some(Outcome::Notified) => FireResult::Notified,
        Some(Outcome::SkippedOverlap) => FireResult::Overlap { recorded: true },
        Some(Outcome::SkippedRetrying) => FireResult::SkippedRetrying,
        _ => FireResult::NoOp(after.phase),
    };
    if record.is_some() {
        let mut e = HistoryEntry::new(id, Kind::Fire, now);
        e.outcome = record;
        l.append(&e)?;
    }
    // recover로 바뀐 상태는 이번 fire가 아무것도 하지 않았어도 저장한다(다시 복구·중복 이력 방지).
    if recovered || record.is_some() {
        l.save(&timers)?;
    }
    Ok(result)
}

struct RunOutput {
    kind: ExitKind,
    code: Option<i32>,
    stdout: String,
    stderr: String,
    elapsed: Duration,
    note: Option<String>,
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 명령 문자열을 그대로 셸에 넘긴다. 다른 보간·인용은 하지 않는다.
#[cfg(windows)]
fn shell(command: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new("cmd");
    // raw_arg: Rust의 MSVC식 인용을 거치지 않고 `cmd /C <원문>` 그대로.
    c.arg("/C")
        .raw_arg(command)
        .creation_flags(CREATE_NO_WINDOW);
    c
}

#[cfg(not(windows))]
fn shell(command: &str) -> Command {
    use std::os::unix::process::CommandExt;
    let mut c = Command::new("sh");
    c.arg("-c").arg(command).process_group(0);
    c
}

/// 타임아웃 kill. 셸만 죽이면 자식(예: `ping`)이 남아 파이프를 쥐므로 프로세스 트리를 죽인다.
fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    #[cfg(not(windows))]
    {
        // shortcut: macOS 실기 미검증(결정 10, N8).
        let _ = Command::new("kill")
            .args(["-KILL", &format!("-{}", child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// 끝 `TAIL_BYTES`만 남기며 끝까지 읽는다(파이프가 차서 자식이 막히지 않게).
fn tail(mut r: impl Read + Send + 'static, done: Sender<()>) -> Arc<Mutex<Vec<u8>>> {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let b = buf.clone();
    thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n @ 1..) = r.read(&mut chunk) {
            let mut v = b.lock().unwrap_or_else(|e| e.into_inner());
            v.extend_from_slice(&chunk[..n]);
            if v.len() > TAIL_BYTES {
                let cut = v.len() - TAIL_BYTES;
                v.drain(..cut);
            }
        }
        let _ = done.send(());
    });
    buf
}

fn run_command(spec: &CommandSpec, default_cwd: &Path) -> RunOutput {
    let start = Instant::now();
    let cwd = spec.cwd.as_deref().map(Path::new).unwrap_or(default_cwd);
    let spawned = shell(&spec.command)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        // F19: spawn 실패 = `fire` 직후 `exit fail`.
        Err(e) => {
            return RunOutput {
                kind: ExitKind::Fail,
                code: None,
                stdout: String::new(),
                stderr: String::new(),
                elapsed: start.elapsed(),
                note: Some(format!("spawn 실패: {e}")),
            };
        }
    };
    let (tx, rx) = channel();
    let out = tail(child.stdout.take().expect("piped"), tx.clone());
    let err = tail(child.stderr.take().expect("piped"), tx);

    let deadline = start + Duration::from_secs(spec.timeout_secs.into());
    let (kind, code, note) = loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => break (ExitKind::Ok, st.code(), None),
            Ok(Some(st)) => break (ExitKind::Fail, st.code(), None),
            Ok(None) if Instant::now() >= deadline => {
                kill_tree(&mut child);
                let _ = child.wait();
                break (ExitKind::Timeout, None, None);
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                kill_tree(&mut child);
                let _ = child.wait();
                break (ExitKind::Fail, None, Some(format!("대기 실패: {e}")));
            }
        }
    };
    let elapsed = start.elapsed();
    // 손자 프로세스가 파이프를 계속 쥐고 있을 수 있어 읽기 스레드는 잠깐만 기다린다.
    let wait_until = Instant::now() + Duration::from_secs(2);
    for _ in 0..2 {
        let left = wait_until.saturating_duration_since(Instant::now());
        if rx.recv_timeout(left).is_err() {
            break;
        }
    }
    let text = |b: &Arc<Mutex<Vec<u8>>>| {
        let v = b.lock().unwrap_or_else(|e| e.into_inner());
        // 잘린 앞쪽 UTF-8 이어지는 바이트는 버린다(대체 문자로 4KB를 넘지 않게).
        let skip = v.iter().take(3).take_while(|b| **b & 0xC0 == 0x80).count();
        String::from_utf8_lossy(&v[skip..]).into_owned()
    };
    RunOutput {
        kind,
        code,
        stdout: text(&out),
        stderr: text(&err),
        elapsed,
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::Schedule;
    use jiff::SignedDuration;

    #[test]
    fn duplicate_handle_cannot_keep_a_finished_run_busy() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let id = store
            .add(
                "alarm",
                Schedule::Countdown { secs: 5 },
                None,
                Timestamp::now(),
            )
            .unwrap();
        let lock = {
            let _store_lock = store.lock().unwrap();
            try_run_lock(&store, &id).unwrap().unwrap()
        };
        let duplicate = lock.0.try_clone().unwrap();
        assert_eq!(
            fire(&store, &id).unwrap(),
            FireResult::Overlap { recorded: false }
        );
        {
            let _store_lock = store.lock().unwrap();
            drop(lock);
        }
        assert_eq!(fire(&store, &id).unwrap(), FireResult::Notified);
        drop(duplicate);
    }

    #[test]
    fn busy_scheduler_preserves_one_shots_and_revalidates_dispatched_commands() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let now = Zoned::now();
        let spec = CommandSpec {
            command: "exit 0".into(),
            cwd: None,
            timeout_secs: 5,
        };
        let id = store
            .add(
                "job",
                Schedule::Countdown { secs: 5 },
                Some(spec.clone()),
                now.timestamp(),
            )
            .unwrap();
        store.approve(&id, &spec.hash(), &now).unwrap();
        let at = now.checked_add(SignedDuration::from_secs(6)).unwrap();
        assert!(
            collect_due(&store, &at, 0, "", Scheduled::new)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store.get(&id, at.timestamp()).unwrap().unwrap().last_due,
            None
        );
        let job = collect_due(&store, &at, 1, "", Scheduled::new)
            .unwrap()
            .pop()
            .unwrap();
        store.pause(&id, at.timestamp()).unwrap();
        assert!(matches!(
            job.fire(&store).unwrap(),
            FireResult::NoOp(Phase::Paused(_))
        ));
        let replacement = CommandSpec {
            command: "exit 1".into(),
            ..spec
        };
        store
            .set_command(&id, replacement.clone(), at.timestamp())
            .unwrap();
        store.approve(&id, &replacement.hash(), &at).unwrap();
        assert!(matches!(job.fire(&store).unwrap(), FireResult::NoOp(_)));
        assert!(!store.history().unwrap().iter().any(|e| e.kind == Kind::Run));
    }
}
