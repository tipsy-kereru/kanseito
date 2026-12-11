//! Lean `formal/SealTimer/Model.lean`의 1:1 대응. 이름·필드·전이는 `formal/README.md` 대응표를 따른다.
//! 여기 타입에는 conformance로 비교되지 않는 필드가 없다(전이에 쓰이는 정보는 전부 `TimerState`).
//! 스케줄·명령 원문·시각 같은 부가 정보는 `store::Timer`에 있다.

use serde::{Deserialize, Serialize};

/// 승인 대상(명령·cwd·타임아웃)의 SHA-256 16진 문자열(F15, `store::CommandSpec::hash`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Hash(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseReason {
    User,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Pending,
    Active,
    Running,
    /// n번째 재시도 대기(1..=3).
    Retrying(u32),
    Paused(PauseReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExitKind {
    Ok,
    Fail,
    Timeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Notified,
    Success,
    Failed,
    TimedOut,
    SkippedOverlap,
    SkippedRetrying,
    Lost,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Event {
    Approve(Hash),
    EditCommand(Hash),
    Fire,
    Exit(ExitKind),
    Recover,
    RetryDue,
    Pause,
    Resume,
    /// 끝난 단발 타이머의 GUI 재사용(N12, F23). 끝났는지(스케줄)는 모델 밖이라 `Store::reuse`가 먼저 확인한다.
    Reuse,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimerState {
    pub phase: Phase,
    pub command: Option<Hash>,
    pub approved: Option<Hash>,
    pub running: u32,
    pub failures: u32,
    pub retry_wait: u32,
    pub last: Option<Outcome>,
}

pub const MAX_RETRIES: u32 = 3;

/// 결정 5: 30s/60s/120s.
pub fn backoff(n: u32) -> u32 {
    match n {
        1 => 30,
        2 => 60,
        _ => 120,
    }
}

impl ExitKind {
    fn outcome(self) -> Outcome {
        match self {
            ExitKind::Ok => Outcome::Success,
            ExitKind::Fail => Outcome::Failed,
            ExitKind::Timeout => Outcome::TimedOut,
        }
    }
}

impl TimerState {
    /// Lean `State.init`: 명령 타이머는 Pending(F1), 알림 전용은 Active.
    pub fn new(command: Option<Hash>) -> Self {
        TimerState {
            phase: if command.is_some() {
                Phase::Pending
            } else {
                Phase::Active
            },
            command,
            approved: None,
            running: 0,
            failures: 0,
            retry_wait: 0,
            last: None,
        }
    }

    /// Lean `State.finish`.
    fn finish(&self, o: Outcome, ok: bool) -> Self {
        if self.running == 0 {
            return self.clone();
        }
        let s = TimerState {
            running: 0,
            last: Some(o),
            ..self.clone()
        };
        if self.phase != Phase::Running {
            s
        } else if ok {
            TimerState {
                phase: Phase::Active,
                failures: 0,
                ..s
            }
        } else if self.failures < MAX_RETRIES {
            // Lean `failures + 1 ≤ maxRetries`.
            let n = self.failures + 1;
            TimerState {
                phase: Phase::Retrying(n),
                failures: n,
                retry_wait: backoff(n),
                ..s
            }
        } else {
            TimerState {
                phase: Phase::Paused(PauseReason::Failed),
                failures: self.failures.saturating_add(1),
                ..s
            }
        }
    }

    /// Lean `State.valid` (= `Inv`, `valid_iff_inv`).
    pub fn valid(&self) -> bool {
        let s = self;
        let phase_ok = match s.phase {
            Phase::Pending => s.command.is_some() && s.approved.is_none(),
            Phase::Running => s.running == 1 && s.command.is_some() && s.approved == s.command,
            _ => s.command.is_none() || s.approved == s.command,
        };
        let retry_ok = match s.phase {
            Phase::Retrying(n) => {
                n == s.failures
                    && (1..=MAX_RETRIES).contains(&n)
                    && s.retry_wait == backoff(n)
                    && s.running == 0
            }
            _ => s.retry_wait == 0,
        };
        let exhausted_ok = match s.phase {
            Phase::Paused(PauseReason::Failed) => s.failures == MAX_RETRIES + 1,
            _ => s.failures != MAX_RETRIES + 1,
        };
        s.running <= 1
            && s.failures <= MAX_RETRIES + 1
            && (s.command.is_some() || s.approved.is_none())
            && phase_ok
            && retry_ok
            && exhausted_ok
    }

    /// Lean `State.normalize`: 유효하면 그대로, 아니면 `demote`.
    pub fn normalize(&self) -> Self {
        if self.valid() {
            return self.clone();
        }
        TimerState {
            phase: if self.command.is_some() {
                Phase::Pending
            } else {
                Phase::Active
            },
            command: self.command.clone(),
            approved: None,
            running: 0,
            failures: 0,
            retry_wait: 0,
            last: self.last,
        }
    }
}

/// Lean `step s .fire`가 `last`에 남기는 결과(F2). `None`이면 기록 없이 spawn하거나(Active, 승인 해시 =
/// 명령 해시) 그대로다(Pending·Paused·변조 상태). 러너는 상태 diff가 아닌 이 값으로 `fire` 결과를 정한다:
/// 같은 결과가 연속되면 상태가 바뀌지 않기 때문이다.
pub fn fire_record(s: &TimerState) -> Option<Outcome> {
    match s.phase {
        Phase::Pending | Phase::Paused(_) => None,
        Phase::Retrying(_) => Some(Outcome::SkippedRetrying),
        Phase::Active | Phase::Running if s.running != 0 => Some(Outcome::SkippedOverlap),
        Phase::Active | Phase::Running if s.command.is_none() => Some(Outcome::Notified),
        Phase::Active | Phase::Running => None,
    }
}

/// Lean `step`. 허용되지 않은 이벤트는 상태를 바꾸지 않는다.
pub fn transition(s: &TimerState, e: &Event) -> TimerState {
    match e {
        Event::Approve(h) => {
            if s.phase == Phase::Pending && s.command.as_ref() == Some(h) {
                TimerState {
                    approved: Some(h.clone()),
                    phase: Phase::Active,
                    ..s.clone()
                }
            } else {
                s.clone()
            }
        }
        Event::EditCommand(h) => TimerState {
            command: Some(h.clone()),
            approved: None,
            phase: Phase::Pending,
            failures: 0,
            retry_wait: 0,
            ..s.clone()
        },
        Event::Fire => match fire_record(s) {
            Some(o) => TimerState {
                last: Some(o),
                ..s.clone()
            },
            // 여기서 Active면 running = 0이고 명령 타이머다(`fire_record`).
            None if s.phase == Phase::Active && s.approved == s.command => TimerState {
                phase: Phase::Running,
                // Lean Nat. 정규화된 상태에서 running ≤ 1이라 포화는 일어나지 않는다.
                running: s.running.saturating_add(1),
                ..s.clone()
            },
            None => s.clone(),
        },
        Event::Exit(k) => s.finish(k.outcome(), *k == ExitKind::Ok),
        Event::Recover => s.finish(Outcome::Lost, false),
        Event::RetryDue => match s.phase {
            Phase::Retrying(_) => TimerState {
                phase: Phase::Active,
                retry_wait: 0,
                ..s.clone()
            },
            _ => s.clone(),
        },
        Event::Pause => match s.phase {
            Phase::Active | Phase::Running | Phase::Retrying(_) => TimerState {
                phase: Phase::Paused(PauseReason::User),
                retry_wait: 0,
                ..s.clone()
            },
            _ => s.clone(),
        },
        Event::Resume => match s.phase {
            Phase::Paused(_) => TimerState {
                phase: Phase::Active,
                failures: 0,
                ..s.clone()
            },
            _ => s.clone(),
        },
        // 같은 명령으로 다시 만든 것과 같다(`TimerState::new`): 명령 타이머는 승인을 잃고 Pending,
        // 실행 중인 프로세스 수는 그대로 센다(I2).
        Event::Reuse => match s.phase {
            Phase::Active => TimerState {
                phase: if s.command.is_some() {
                    Phase::Pending
                } else {
                    Phase::Active
                },
                approved: None,
                failures: 0,
                retry_wait: 0,
                last: None,
                ..s.clone()
            },
            _ => s.clone(),
        },
    }
}
