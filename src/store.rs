//! JSON 저장소. 데이터 폴더 구성:
//! - `timers.json`: 타이머 전체(임시 파일 → rename 원자적 쓰기)
//! - `store.lock`: store 락. 데이터 파일이 아닌 별도 파일이라 rename과 충돌하지 않는다(N1b 참고 1)
//! - `run/<id>.lock`: 타이머별 run 락(`runner.rs`)
//! - `history.jsonl`: 실행 이력(한 줄 한 레코드, 추가만)
//! - `next_id`: 다음 타이머 번호. 지운 id를 다시 쓰지 않아 run 락·이력이 섞이지 않는다
//! - `local_pin.json`: 로컬 PIN 장부(`local_pin.rs`). 같은 store 락 안에서만 읽고 쓴다
//!
//! 모든 `load → transition → save`는 `Store::lock`이 돌려준 `Locked` 하나 안에서 한다
//! (Lean `step` 1회 = store 락 1구간, `formal/README.md`).

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use jiff::{SignedDuration, Timestamp, Zoned};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::{Event, Hash, Outcome, Phase, TimerState, transition};
use crate::schedule::{Schedule, finished, rearm};
use crate::settings::NotifyOverride;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

/// 결정 5: 타임아웃 최대 10분.
pub const MAX_TIMEOUT_SECS: u32 = 600;

/// GUI 승인 대상. 셋 다 승인 해시에 들어간다(F15).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandSpec {
    pub command: String,
    /// `None`이면 데이터 폴더에서 실행한다.
    pub cwd: Option<String>,
    pub timeout_secs: u32,
}

impl CommandSpec {
    pub fn validate(&self) -> Result<()> {
        if self.command.trim().is_empty() {
            return Err("명령이 비어 있음".into());
        }
        if !(1..=MAX_TIMEOUT_SECS).contains(&self.timeout_secs) {
            return Err(format!("타임아웃은 1..={MAX_TIMEOUT_SECS}초").into());
        }
        Ok(())
    }

    /// 정규 직렬화의 SHA-256(F15). 필드마다 태그 1바이트 + 길이(u64 LE) + 바이트라 구분자 충돌이 없다.
    pub fn hash(&self) -> Hash {
        let mut h = Sha256::new();
        // 이전 제품명(seal-timer)의 도메인 라벨을 유지한다: 바꾸면 저장된 명령 승인 해시가 모두 무효가 된다.
        h.update(b"seal-timer/command/v1");
        let mut field = |tag: u8, bytes: &[u8]| {
            h.update([tag]);
            h.update((bytes.len() as u64).to_le_bytes());
            h.update(bytes);
        };
        field(b'c', self.command.as_bytes());
        match &self.cwd {
            Some(cwd) => field(b'd', cwd.as_bytes()),
            None => field(b'n', b""),
        }
        field(b't', &self.timeout_secs.to_le_bytes());
        Hash(format!("{:x}", h.finalize()))
    }
}

/// 저장 레코드. `state`만 모델이고 나머지는 모델 밖 부가 정보다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timer {
    pub title: String,
    pub schedule: Schedule,
    pub command: Option<CommandSpec>,
    pub state: TimerState,
    pub created_at: Timestamp,
    /// 마지막으로 소비한 스케줄 회차(`schedule::next_due`).
    pub last_due: Option<Timestamp>,
    /// 재시도 대기 종료 시각. 단계가 `Retrying`일 때만 있다.
    pub retry_at: Option<Timestamp>,
    /// 현재 명령을 승인한 시각(결정 14: GUI가 항상 표시).
    pub approved_at: Option<Timestamp>,
    /// 조회 전용. 회차 계산·저장은 PIN 장부 원본을 사용한다.
    #[serde(skip)]
    pub pin_left: Option<usize>,
    /// 타이머별 알림 오버라이드(N12 요구 6). 없으면 종류 기본값(`settings.json`)을 따른다. 승인 해시에
    /// 들어가지 않고(F15는 명령·cwd·타임아웃만) 비어 있으면 저장하지 않는다(이전 파일 호환).
    #[serde(default, skip_serializing_if = "NotifyOverride::is_empty")]
    pub notify: NotifyOverride,
}

impl Timer {
    pub fn pin_held(&self) -> bool {
        self.pin_left == Some(0) && !self.schedule.one_shot()
    }
    /// 모델 전이 하나와 그에 딸린 부가 정보 갱신. 모든 상태 변경은 여기를 지난다.
    pub fn apply(&mut self, event: &Event, now: Timestamp) {
        let before = self.state.approved.clone();
        self.state = transition(&self.state, event);
        if self.state.approved != before {
            self.approved_at = self.state.approved.as_ref().map(|_| now);
        }
        self.retry_at = match self.state.phase {
            Phase::Retrying(_) => self.retry_at.or_else(|| {
                now.checked_add(SignedDuration::from_secs(self.state.retry_wait.into()))
                    .ok()
            }),
            _ => None,
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// 명령 프로세스 한 번(F17: `commandHash`가 실행된 명령).
    Run,
    /// `fire`가 프로세스 없이 끝남(알림·overlap·재시도 대기 중).
    Fire,
    /// run 락이 빈 `running > 0` 복구(F18).
    Recover,
    /// 로드 검증 실패로 강등(`normalize`) 또는 무효 스케줄로 일시정지.
    Demote,
    /// Pending·Paused 동안 단발 타이머의 회차가 지나 실행 없이 완료(F22).
    Missed,
    /// 끝난 단발 타이머를 GUI에서 재사용(N12, F23). `note`에 이전 기준점·회차·승인.
    Reuse,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub at: Timestamp,
    pub timer: String,
    pub kind: Kind,
    pub outcome: Option<Outcome>,
    pub command_hash: Option<Hash>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
    pub stdout: String,
    pub stderr: String,
    pub note: Option<String>,
}

impl HistoryEntry {
    pub fn new(timer: &str, kind: Kind, now: Timestamp) -> Self {
        HistoryEntry {
            at: now,
            timer: timer.into(),
            kind,
            outcome: None,
            command_hash: None,
            exit_code: None,
            duration_ms: None,
            stdout: String::new(),
            stderr: String::new(),
            note: None,
        }
    }
}

pub type Timers = BTreeMap<String, Timer>;

#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
}

/// store 락을 쥔 동안만 존재한다. drop하면 락이 풀린다.
pub struct Locked<'a> {
    store: &'a Store,
    _lock: File,
}

impl Store {
    pub fn open(dir: impl Into<PathBuf>) -> Result<Store> {
        let dir = dir.into();
        fs::create_dir_all(dir.join("run"))?;
        Ok(Store { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// store 락(블로킹). 짧은 구간만 쥔다.
    pub fn lock(&self) -> Result<Locked<'_>> {
        let f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("store.lock"))?;
        f.lock()?;
        Ok(Locked {
            store: self,
            _lock: f,
        })
    }

    /// 타이머 `id`의 run 락 파일. id는 파일 이름으로만 쓰므로 영숫자·`-`·`_`만 허용한다.
    pub fn run_lock_path(&self, id: &str) -> Result<PathBuf> {
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(format!("잘못된 타이머 id: {id:?}").into());
        }
        Ok(self.dir.join("run").join(format!("{id}.lock")))
    }

    /// 이력 전체. append가 store 락 안에서만 일어나므로 같은 락을 쥐고 읽어 쓰는 중인 줄을 보지 않는다.
    pub fn history(&self) -> Result<Vec<HistoryEntry>> {
        let _l = self.lock()?;
        let f = match File::open(self.dir.join("history.jsonl")) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        BufReader::new(f)
            .lines()
            .map(|l| Ok(serde_json::from_str(&l?)?))
            .collect()
    }

    // 아래는 store 락 한 구간 = 전이 한 번인 코어 API. approve는 GUI만 부른다(결정 3, CLI/MCP 노출 금지).

    /// 새 타이머. 명령이 있으면 Pending(F1).
    pub fn add(
        &self,
        title: &str,
        schedule: Schedule,
        command: Option<CommandSpec>,
        now: Timestamp,
    ) -> Result<String> {
        self.add_with_notify(title, schedule, command, NotifyOverride::default(), now)
    }

    /// 첫 발화가 알림 설정 저장보다 앞서지 않도록 같은 락으로 등록한다.
    pub fn add_with_notify(
        &self,
        title: &str,
        schedule: Schedule,
        command: Option<CommandSpec>,
        notify: NotifyOverride,
        now: Timestamp,
    ) -> Result<String> {
        schedule.validate()?;
        if let Some(c) = &command {
            c.validate()?;
        }
        let l = self.lock()?;
        let mut timers = l.load(now)?;
        let id = Self::insert(&l, &mut timers, title, schedule, command, notify, now)?;
        l.save(&timers)?;
        Ok(id)
    }

    /// store 락 안에서 새 id를 받아 `timers`에 넣는다(저장은 호출자). `local_pin::add_timer`가 PIN 장부와
    /// 같은 락 구간에 등록하려고 쓴다.
    pub(crate) fn insert(
        l: &Locked,
        timers: &mut Timers,
        title: &str,
        schedule: Schedule,
        command: Option<CommandSpec>,
        notify: NotifyOverride,
        now: Timestamp,
    ) -> Result<String> {
        let counter = l.store.dir.join("next_id");
        let stored = fs::read_to_string(&counter)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(1);
        let n = timers
            .keys()
            .filter_map(|k| k.strip_prefix('t')?.parse::<u64>().ok())
            .max()
            .map_or(stored, |m| stored.max(m + 1));
        let id = format!("t{n}");
        // store 락을 쥐고 쓴다(`l`).
        write_atomic(&counter, (n + 1).to_string().as_bytes())?;
        let state = TimerState::new(command.as_ref().map(CommandSpec::hash));
        timers.insert(
            id.clone(),
            Timer {
                title: title.into(),
                schedule,
                command,
                state,
                created_at: now,
                last_due: None,
                retry_at: None,
                approved_at: None,
                pin_left: None,
                notify,
            },
        );
        Ok(id)
    }

    /// 명령·cwd·타임아웃 변경 = `editCommand`(I4: 항상 Pending, 재승인 필요).
    /// 로컬 PIN 타이머에는 명령을 붙이지 않는다(PIN은 알림 전용, 계획 §1).
    pub fn set_command(&self, id: &str, spec: CommandSpec, now: Timestamp) -> Result<Timer> {
        spec.validate()?;
        let hash = spec.hash();
        let l = self.lock()?;
        if crate::local_pin::guarded_in(&l, id)? {
            return Err(crate::local_pin::ERR_COMMAND.into());
        }
        Self::update_in(&l, id, now, |t| {
            t.command = Some(spec);
            t.apply(&Event::EditCommand(hash), now);
        })
    }

    /// GUI 승인. `shown`은 대화상자가 보여 준 내용의 해시. 현재 명령과 다르면 변화 없음(F12).
    /// `now`는 로컬 시각(단발 알람의 지난 회차 판단, `schedule::rearm`).
    pub fn approve(&self, id: &str, shown: &Hash, now: &Zoned) -> Result<Timer> {
        self.release(id, Event::Approve(shown.clone()), now)
    }

    pub fn pause(&self, id: &str, now: Timestamp) -> Result<Timer> {
        self.update(id, now, |t| t.apply(&Event::Pause, now))
    }

    /// 재개(F7: 즉시 실행 없음).
    pub fn resume(&self, id: &str, now: &Zoned) -> Result<Timer> {
        self.release(id, Event::Resume, now)
    }

    /// 승인·재개: Pending·Paused에서 Active가 되면 스케줄을 다시 잡는다(`schedule::rearm`, F7·F22).
    fn release(&self, id: &str, event: Event, now: &Zoned) -> Result<Timer> {
        let ts = now.timestamp();
        let l = self.lock()?;
        let mut timers = l.load(ts)?;
        let t = timers
            .get_mut(id)
            .ok_or_else(|| format!("타이머 없음: {id}"))?;
        let held = matches!(t.state.phase, Phase::Pending | Phase::Paused(_));
        t.apply(&event, ts);
        if held
            && t.state.phase == Phase::Active
            && let Some(slot) = rearm(t, now)
        {
            let mut e = HistoryEntry::new(id, Kind::Missed, ts);
            e.note = Some(format!("대기 중 지나간 회차 {slot}: 실행 없이 완료"));
            l.append(&e)?;
        }
        t.pin_left = crate::local_pin::Book::load(&l)?.remaining(id, ts);
        let t = t.clone();
        l.save(&timers)?;
        Ok(t)
    }

    /// 끝난 단발 타이머 재사용(N12, F23). **GUI만 부른다**: CLI/MCP에 노출하지 않는다(계획 결정 22).
    /// 끝남(`schedule::finished`: F14 완료 또는 F22 missed)이 아니면 오류다. 같은 설정으로 지금 다시
    /// 만든 것과 같다: 모델 `reuse`(명령 타이머는 Pending·승인 해제, 알림 전용은 Active), 스케줄 기준점
    /// `created_at`을 `now`로, `last_due` 없음. 이력(`history.jsonl`)은 그대로 두고 `reuse` 레코드를 덧붙인다.
    /// 로컬 PIN 타이머는 새 PIN이 필요하므로 `local_pin::reuse`로만 다시 시작한다.
    pub fn reuse(&self, id: &str, now: &Zoned) -> Result<Timer> {
        let l = self.lock()?;
        if crate::local_pin::guarded_in(&l, id)? {
            return Err(crate::local_pin::ERR_REUSE.into());
        }
        let mut timers = l.load(now.timestamp())?;
        let e = Self::reuse_in(&mut timers, id, now)?;
        let t = timers[id].clone();
        l.save(&timers)?;
        l.append(&e)?;
        Ok(t)
    }

    /// store 락 안의 재사용 전이. 저장과 이력 추가는 호출자가 한다.
    pub(crate) fn reuse_in(timers: &mut Timers, id: &str, now: &Zoned) -> Result<HistoryEntry> {
        let ts = now.timestamp();
        let t = timers
            .get_mut(id)
            .ok_or_else(|| format!("타이머 없음: {id}"))?;
        if !finished(t, now) {
            return Err(format!("끝나지 않은 타이머는 재사용할 수 없음: {id}").into());
        }
        let mut e = HistoryEntry::new(id, Kind::Reuse, ts);
        e.command_hash = t.state.command.clone();
        e.note = Some(format!(
            "재사용: 이전 기준점 {}, 마지막 회차 {}, 이전 승인 {}",
            t.created_at,
            t.last_due.map_or("없음".into(), |d| d.to_string()),
            match (&t.state.approved, t.approved_at) {
                (Some(_), Some(at)) => format!("{at}(무효화)"),
                (Some(_), None) => "시각 없음(무효화)".into(),
                (None, _) => "없음".into(),
            }
        ));
        t.apply(&Event::Reuse, ts);
        t.approved_at = None;
        t.created_at = ts;
        t.last_due = None;
        Ok(e)
    }

    /// 타이머별 알림 오버라이드 설정(GUI). 상태 전이가 아니고 승인·명령 해시에 영향이 없다.
    pub fn set_notify(&self, id: &str, notify: NotifyOverride, now: Timestamp) -> Result<Timer> {
        self.update(id, now, |t| t.notify = notify)
    }

    /// 삭제(F11·F20). 실행 중 프로세스는 계속 돌고 그 결과는 이력에만 남는다. 로컬 PIN은 남은 회차만
    /// 지우고 열린 확인은 그대로 둔다. 타이머를 먼저 지워 보호 없이 남는 순간이 없게 한다.
    pub fn remove(&self, id: &str, now: Timestamp) -> Result<bool> {
        let l = self.lock()?;
        let mut timers = l.load(now)?;
        let found = timers.remove(id).is_some();
        l.save(&timers)?;
        crate::local_pin::forget(&l, id)?;
        Ok(found)
    }

    /// 타이머 전체(읽기 보조, GUI 목록). `get`과 같은 로드 검증을 거친다.
    pub fn list(&self, now: Timestamp) -> Result<Timers> {
        let l = self.lock()?;
        let mut timers = l.load(now)?;
        let book = crate::local_pin::Book::load(&l)?;
        for (id, t) in &mut timers {
            t.pin_left = book.remaining(id, now);
        }
        Ok(timers)
    }

    pub fn get(&self, id: &str, now: Timestamp) -> Result<Option<Timer>> {
        Ok(self.list(now)?.remove(id))
    }

    fn update(&self, id: &str, now: Timestamp, f: impl FnOnce(&mut Timer)) -> Result<Timer> {
        Self::update_in(&self.lock()?, id, now, f)
    }

    fn update_in(
        l: &Locked,
        id: &str,
        now: Timestamp,
        f: impl FnOnce(&mut Timer),
    ) -> Result<Timer> {
        let mut timers = l.load(now)?;
        let t = timers
            .get_mut(id)
            .ok_or_else(|| format!("타이머 없음: {id}"))?;
        f(t);
        t.pin_left = crate::local_pin::Book::load(l)?.remaining(id, now);
        let t = t.clone();
        l.save(&timers)?;
        Ok(t)
    }
}

impl Locked<'_> {
    fn data(&self) -> PathBuf {
        self.store.dir.join("timers.json")
    }

    /// 로드 검증: 명령 해시를 저장된 명령 원문에서 다시 계산하고, `valid`가 아니면 `normalize`로
    /// 강등한다. 강등이 있으면 이력에 남기고 바로 저장해 다음 로드에서 반복되지 않게 한다.
    /// 파싱할 수 없는 파일은 덮어쓰지 않고 오류다.
    pub fn load(&self, now: Timestamp) -> Result<Timers> {
        let mut timers: Timers = match fs::read(self.data()) {
            Ok(b) => serde_json::from_slice(&b)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Timers::new()),
            Err(e) => return Err(e.into()),
        };
        let mut demoted = Vec::new();
        for (id, t) in timers.iter_mut() {
            let mut s = t.state.clone();
            // 실행되는 것은 `t.command` 원문이므로 승인 비교 대상 해시를 원문에서 얻는다(I1, F16).
            s.command = t.command.as_ref().map(CommandSpec::hash);
            let s = s.normalize();
            if s != t.state {
                let mut e = HistoryEntry::new(id, Kind::Demote, now);
                e.note = Some(format!(
                    "로드 검증 실패: {}",
                    serde_json::to_string(&t.state)?
                ));
                demoted.push(e);
                if s.approved.is_none() {
                    t.approved_at = None;
                }
                if !matches!(s.phase, Phase::Retrying(_)) {
                    t.retry_at = None;
                }
                t.state = s;
            }
            // 손상된 스케줄은 회차를 계산할 수 없다. 돌고 있던 타이머는 일시정지로 드러낸다.
            let live = matches!(
                t.state.phase,
                Phase::Active | Phase::Running | Phase::Retrying(_)
            );
            if live && let Err(why) = t.schedule.validate() {
                t.apply(&Event::Pause, now);
                let mut e = HistoryEntry::new(id, Kind::Demote, now);
                e.note = Some(format!("무효 스케줄로 일시정지: {why}"));
                demoted.push(e);
            }
        }
        if !demoted.is_empty() {
            self.save(&timers)?;
            for e in &demoted {
                self.append(e)?;
            }
        }
        Ok(timers)
    }

    pub fn save(&self, timers: &Timers) -> Result<()> {
        write_atomic(&self.data(), &serde_json::to_vec_pretty(timers)?)
    }

    pub fn append(&self, e: &HistoryEntry) -> Result<()> {
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.store.dir.join("history.jsonl"))?;
        let mut line = serde_json::to_vec(e)?;
        line.push(b'\n');
        f.write_all(&line)?;
        Ok(())
    }

    pub fn store(&self) -> &Store {
        self.store
    }
}

/// 임시 파일에 쓰고 fsync 후 rename(원자적 교체). `timers.json`·`next_id`·`settings.json`이 같이 쓴다.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut f = File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)?;
    Ok(())
}
