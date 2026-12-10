# seal-timer 형식 명세 (N1a)

타이머 하나의 상태 머신을 Lean 4(코어만, 외부 패키지 없음)로 모델링하고 불변식 I1~I4를 증명한다. 같은 모델이 Rust conformance 테스트의 정답지 `fixtures/traces.json`을 생성한다(계획 결정 13, 방식 A). 근거: `docs/2026-12-10-seal-timer-discovery-and-plan.md`의 결정 3·5·13과 노드 N1a. 계획 문장에 없어 해석한 결정은 [FINDINGS.md](FINDINGS.md)에 있다.

| 파일 | 내용 |
|---|---|
| `SealTimer/Model.lean` | 상태·이벤트, `step`, 도달 가능성 `Reachable`, 귀납 불변식 `Inv` |
| `SealTimer/Theorems.lean` | 정리 I1~I4, 비공허성 `example` |
| `SealTimer/Traces.lean` | 시나리오 생성과 JSON 직렬화 |
| `Main.lean` | `gen-traces` 실행 파일 |
| `fixtures/traces.json` | 생성된 정답지(직접 수정 금지, 다시 생성) |

## 빌드와 생성

툴체인은 `lean-toolchain`이 `leanprover/lean4:v4.36.0`으로 고정한다(설치된 툴체인 사용, 다운로드 없음).

```powershell
cd formal
lake build             # 모든 증명 검사 + gen-traces 빌드. 출력에 sorry 경고가 없어야 한다
lake exe gen-traces    # fixtures/traces.json 재생성(결정적: 두 번 실행해도 SHA-256 동일)
```

`formal/` 또는 Rust `transition()`을 바꾸면 fixture를 다시 생성하고 conformance 테스트를 다시 돌린다. 저장소 루트 `.gitattributes`(`* text=auto eol=lf`)가 Windows autocrlf로 fixture 바이트가 바뀌는 것을 막는다.

## 모델 ↔ Rust 대응표

N2의 `transition()`은 Lean `step`과 1:1이다. 이름은 아래 표를 따르고, serde 기본 표현(외부 태그, `rename_all = "camelCase"`)이 fixture JSON과 그대로 맞도록 정했다.

### 상태 `State` → `TimerState`

| Lean 필드 | JSON 키 | Rust 제안 | 의미 |
|---|---|---|---|
| `phase` | `phase` | `phase: Phase` | 아래 Phase |
| `command` | `command` | `command: Option<Hash>` | 현재 명령의 해시. `null` = 알림 전용 |
| `approved` | `approved` | `approved: Option<Hash>` | GUI에서 승인한 해시 |
| `running` | `running` | `running: u32` | 이 타이머의 실행 중 프로세스 수(정리상 0 또는 1) |
| `failures` | `failures` | `failures: u32` | 연속 실패(실패·타임아웃) 횟수 |
| `retryWait` | `retryWait` | `retry_wait: u32` (초) | 다음 재시도까지 대기 30/60/120, 재시도 대기 아니면 0 |
| `last` | `last` | `last: Option<Outcome>` | 마지막 이벤트가 남긴 결과(이력용) |

### `Phase`

| Lean | JSON | Rust |
|---|---|---|
| `pending` | `"pending"` | `Phase::Pending` |
| `active` | `"active"` | `Phase::Active` |
| `running` | `"running"` | `Phase::Running` |
| `retrying n` | `{"retrying": n}` | `Phase::Retrying(u32)` (n = 1..3번째 재시도) |
| `paused .user` / `paused .failed` | `{"paused": "user"}` / `{"paused": "failed"}` | `Phase::Paused(PauseReason::User / Failed)` |

### 이벤트 `Event`

| Lean | JSON | Rust | 발생 지점 |
|---|---|---|---|
| `approve h` | `{"approve": h}` | `Event::Approve(Hash)` | GUI 승인 대화상자(표시한 명령의 해시) |
| `editCommand h` | `{"editCommand": h}` | `Event::EditCommand(Hash)` | 명령 설정·변경(CLI/MCP/GUI) |
| `due` | `"due"` | `Event::Due` | 스케줄러가 회차 도달을 감지 |
| `start` | `"start"` | `Event::Start` | 러너가 락을 잡고 명령을 spawn(`fire <id>`, 지금 실행) |
| `exit k` | `{"exit": "ok" \| "fail" \| "timeout"}` | `Event::Exit(ExitKind)` | 프로세스 종료(exit 0 / 비0 / 타임아웃 kill) |
| `retryDue` | `"retryDue"` | `Event::RetryDue` | 백오프 대기 종료 |
| `pause` / `resume` | `"pause"` / `"resume"` | `Event::Pause` / `Event::Resume` | 사용자 일시정지·재개 |

`Outcome`(`last`): `notified`, `success`, `failed`, `timedOut`, `skippedOverlap`, `skippedRetrying`. Rust `Outcome::{Notified, Success, Failed, TimedOut, SkippedOverlap, SkippedRetrying}`.

해시: 모델의 해시는 자연수 라벨이고 같음 비교만 쓴다. Rust의 해시가 문자열(SHA-256)이면 conformance 테스트가 fixture의 숫자 n을 고정된 단사 함수(예: `format!("h{n}")`)로 바꿔 쓴다. 해시에 무엇을 넣을지(명령·cwd·타임아웃)는 F15.

## 정리

모든 정리는 `sorry` 없이 증명되며 `#print axioms` 결과는 `propext`, `Quot.sound`뿐이다. "도달 가능"은 `State.init`(알림 전용 또는 명령 타이머)에서 임의의 이벤트 열로 도달한 상태다.

| 불변식 | 정리 |
|---|---|
| I1 `start`는 `approved = command`일 때만 | `i1_spawn_needs_approval`(임의의 상태에서 프로세스 수가 늘면 그 이벤트는 `start`이고 활성 상태이며 승인 해시 = 명령 해시), `i1_running_approved`(도달 가능한 Running은 승인된 명령), `i1_pending_never_starts` |
| I2 타이머당 Running 최대 1, due 시 실행 중이면 skipped | `i2_at_most_one_running`, `i2_no_overlapping_start`, `i2_due_while_running_skipped`, `i2_due_only_records`(due는 `last`만 바꾼다: 회차를 쌓는 큐가 없고 spawn·phase 이동도 없다) |
| I3 연속 실패 재시도 ≤ 3 후 Paused | `i3_failures_bounded`(failures ≤ 4, `paused(failed)` ⇔ failures = 4), `i3_no_start_after_exhaustion`, `i3_failure_backs_off`(30/60/120초), `i3_exhaustion_pauses`, `i3_retry_bounded` |
| I4 `editCommand`는 항상 Pending | `i4_edit_pending`, `i4_command_change_needs_reapproval`, `i4_approval_only_by_approve` |

비공허성: `Theorems.lean`의 `example`이 성공 경로, 30/60/120초 재시도 후 `paused(failed)`, 알림 전용 발화, 실행 중 편집 후 재승인, 이전 해시 승인 무시를 `decide`로 보인다. 불변식마다 가드 하나를 깨뜨린 mutant 5개(I4는 2개)가 증명을 실패시켰다. 기록: `D:\agent-workspace\workspaces\seal-timer\reports\N1a\mutants.md`.

I1은 이중 가드다. `approve`가 현재 해시만 받고 `editCommand`가 승인을 지우므로 도달 가능한 상태에서는 `start`의 해시 비교 없이도 I1이 성립한다. `start`의 해시 비교를 지운 mutant는 전이 수준 정리 `i1_spawn_needs_approval`로 잡힌다. 도달 가능 상태만 재생하는 trace로는 이 mutant를 못 잡으므로, 변조된 저장 파일을 가정한 시나리오 `i1-tampered-store-start-refused`(Active인데 승인 해시 ≠ 명령 해시)를 추가했다.

## fixture 스키마 (`fixtures/traces.json`, schema 1)

```text
{
  "schema": 1,
  "alphabet": [Event, ...],                       // 생성에 쓴 이벤트 12개
  "inits": [{"command": Hash | null, "state": State}, ...],
                                                   // TimerState::new(command) == state 이어야 한다
  "scenarios": [{"name": String, "init": State, "steps": [Step, ...]}, ...],
  "traces":    [{"init": State, "steps": [Step, ...]}, ...]
}
Step  = {"event": Event, "expect": State}          // 이 이벤트 직후 기대 상태
State = {"phase", "command", "approved", "running", "failures", "retryWait", "last"}
```

재생: 각 trace에서 `s = init`, 각 step마다 `s = transition(&s, &step.event)` 후 `s == step.expect`. 객체 키 순서는 의미 없다(생성기는 키 사전순으로 쓴다). 파일은 trace 하나가 한 줄이다.

### 생성 범위와 크기 근거

- 알파벳 12개: `approve 1`, `approve 2`, `editCommand 1`, `editCommand 2`, `due`, `start`, `exit ok|fail|timeout`, `retryDue`, `pause`, `resume`. 해시 두 개면 현재 명령과 이전 명령을 구별할 수 있다. 초기 상태 2개: 알림 전용(`command = null`), 명령 1 타이머.
- 깊이 k 이하 모든 이벤트 열을 그대로 쓰면 깊이 6에서 2 × 12⁶ ≈ 600만 trace로 5MB를 크게 넘는다. 대신 상태로 몫을 취한 전수 탐색을 쓴다. 초기 상태에서 너비 우선 탐색을 하되 처음 도달한 상태만 확장하고, 도달 가능한 상태마다 최단 경로 + 이벤트 하나로 trace 하나를 만든다. 결과: 도달 가능 상태 208개 전부(탐색이 닫히는 깊이 = 최단 경로 최대 14), trace 208 × 12 = 2,496개, 이름 있는 시나리오 12개, 파일 2,928,034바이트(≤ 5MB).
- 근거: `step`은 관찰 가능한 상태만의 함수다. Rust `transition()`이 같은 상태만의 순수 함수이고 모든 도달 가능 (상태, 이벤트) 쌍에서 일치하면, 이 알파벳 위의 어떤 길이의 이벤트 열에서도 모델과 일치한다. 따라서 깊이 제한(기본 6)보다 강한 덮음이다. 전제: Rust 상태에 비교되지 않는 숨은 필드가 전이에 영향을 주면 이 논증은 깨진다.
- 이름 있는 시나리오: `success-path`, `notify-only`, `i1-start-before-approval`, `i1-stale-approval-after-edit`, `i1-tampered-store-start-refused`, `i2-due-while-running-skipped`, `i2-edit-during-run-blocks-restart`, `i2-due-during-backoff-dropped`, `i3-backoff-then-paused`, `i3-success-resets-failures`, `i4-edit-from-every-phase`, `pause-during-run`.

## 한계

- 시간, 스케줄 계산(`next_due`, 요일, 놓친 회차 계산), 프로세스 실행·kill, 파일락, 파일 IO, IPC/MCP는 모델 밖이다. 모델은 그 결과를 이벤트(`due`, `exit`, `retryDue`)로만 받는다. 실제 시각이 30/60/120초 뒤에 `retryDue`를 내는지는 N2 테스트(가짜 시계)의 몫이다.
- 타이머 하나만 모델링한다. 타이머 사이의 상호작용, 저장 파일의 원자적 쓰기, 앱 재시작 후 복원은 다루지 않는다. 모델의 한 단계가 Rust에서 한 잠금 구간 안의 원자적 동작이어야 한다는 전제는 N1b 검토 대상이다.
- 해시는 라벨 두 개(1, 2)로만 생성한다. 해시 충돌·해시 함수 자체는 모델 밖이다.
- 저장 파일이 `step` 밖에서 바뀌지 않는다고 가정한다. 같은 사용자 권한의 프로세스는 저장 JSON의 `approved`를 직접 고칠 수 있다(F16).
- 단발 타이머(countdown, 요일 없는 alarm)의 "완료" 상태는 없다(F14).
- 증명은 규칙이 서로 모순 없이 불변식을 강제함을 보일 뿐, Rust 구현이 이를 따르는지는 conformance 테스트와 리뷰가 확인한다.
