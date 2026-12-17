# seal-timer 형식 명세 (N1a)

타이머 하나의 상태 머신을 Lean 4(코어만, 외부 패키지 없음)로 모델링하고 불변식 I1~I4를 증명한다. 같은 모델이 Rust conformance 테스트의 정답지 `fixtures/traces.json`을 생성한다(계획 결정 13, 방식 A). 근거: `docs/2026-12-10-seal-timer-discovery-and-plan.md`의 결정 3·5·8·13·14와 노드 N1a. 계획 문장에 없어 해석한 결정은 [FINDINGS.md](FINDINGS.md)에 있다.

| 파일 | 내용 |
|---|---|
| `SealTimer/Model.lean` | 상태·이벤트, `step`, 불변식 `Inv`와 그 판정 함수 `State.valid`, 로드 정규화 `State.normalize`, 도달 가능성 `Reachable` |
| `SealTimer/Theorems.lean` | 정리 I1~I4, 크래시 복구·로드 검증 정리, 비공허성 `example` |
| `SealTimer/Traces.lean` | 시나리오 생성과 JSON 직렬화 |
| `SealTimer/Mode.lean` | 모드 전환 규칙(NET-02, D3): 모델 `modeStep`, 정리, 비공허성(mutant), `mode.json` 생성 |
| `Main.lean` | `gen-traces` 실행 파일 |
| `fixtures/traces.json` | 생성된 정답지(직접 수정 금지, 다시 생성) |
| `fixtures/mode.json` | 모드 전환 정답지(NET-02). 같은 방식으로 생성 |

## 빌드와 생성

툴체인은 `lean-toolchain`이 `leanprover/lean4:v4.36.0`으로 고정한다(설치된 툴체인 사용, 다운로드 없음).

```powershell
cd formal
lake build             # 모든 증명 검사 + gen-traces 빌드. 출력에 sorry 경고가 없어야 한다
lake exe gen-traces    # fixtures/traces.json 재생성(결정적: 두 번 실행해도 SHA-256 동일)
```

`gen-traces`는 상태 탐색이 상한(`searchBound`) 안에서 포화되지 않으면 파일을 쓰지 않고 exit 1로 끝난다. `formal/` 또는 Rust `transition()`을 바꾸면 fixture를 다시 생성하고 conformance 테스트를 다시 돌린다. 저장소 루트 `.gitattributes`(`* text=auto eol=lf`)가 Windows autocrlf로 fixture 바이트가 바뀌는 것을 막는다.

## 모델 ↔ Rust 대응표

N2의 `transition()`은 Lean `step`과 1:1이다. 이름은 아래 표를 따르고, serde 기본 표현(외부 태그, `rename_all = "camelCase"`)이 fixture JSON과 그대로 맞도록 정했다.

### 상태 `State` → `TimerState`

| Lean 필드 | JSON 키 | Rust 제안 | 의미 |
|---|---|---|---|
| `phase` | `phase` | `phase: Phase` | 아래 Phase |
| `command` | `command` | `command: Option<Hash>` | 현재 명령의 해시. `null` = 알림 전용 |
| `approved` | `approved` | `approved: Option<Hash>` | GUI에서 승인한 해시 |
| `running` | `running` | `running: u32` | 이 타이머의 실행 중 프로세스 수(정리상 0 또는 1) |
| `failures` | `failures` | `failures: u32` | 연속 실패(실패·타임아웃·유실) 횟수 |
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

진입점과 이벤트는 1:1이다.

| Lean | JSON | Rust | 진입점 |
|---|---|---|---|
| `approve h` | `{"approve": h}` | `Event::Approve(Hash)` | GUI 승인 대화상자(표시한 내용의 해시) |
| `editCommand h` | `{"editCommand": h}` | `Event::EditCommand(Hash)` | 명령·cwd·타임아웃 변경(CLI/MCP/GUI). 제목·주기 등 다른 필드 편집은 이 이벤트를 내지 않는다(F9) |
| `fire` | `"fire"` | `Event::Fire` | `seal-timer fire <id>` 하나: 스케줄 회차, 재시도 실행, "지금 실행"(CLI `fire`, MCP `timer_fire_now`) 모두 |
| `exit k` | `{"exit": "ok" \| "fail" \| "timeout"}` | `Event::Exit(ExitKind)` | 프로세스 종료(exit 0 / 비0 / 타임아웃 kill). `spawn()` 실패는 `fire` 직후 `exit fail`(F19) |
| `recover` | `"recover"` | `Event::Recover` | store 락 안에서 `running > 0`인 타이머의 run 락을 잡을 수 있을 때(러너가 exit 없이 사라짐, F18) |
| `retryDue` | `"retryDue"` | `Event::RetryDue` | 백오프 대기 종료(그 뒤 스케줄러가 `fire`) |
| `pause` / `resume` | `"pause"` / `"resume"` | `Event::Pause` / `Event::Resume` | 사용자 일시정지·재개 |
| `reuse` | `"reuse"` | `Event::Reuse` | GUI 완료 보드 "다시 시작"(N12, F23). `Store::reuse`가 끝남(`schedule::finished`)을 먼저 확인. CLI/MCP 없음 |

`reuse`의 결과(F23): Active가 아니면 변화 없음. Active면 `State.init command`와 같되 `running` 유지: 명령 타이머 → Pending·`approved = null`, 알림 전용 → Active, `failures = 0`, `retryWait = 0`, `last = null`.

`fire`의 결과(F2): Pending·Paused → 변화 없음(F13), 재시도 대기 → `last = skippedRetrying`, 실행 중(`running > 0`) → `last = skippedOverlap`, 알림 전용 Active → `last = notified`, 명령 타이머 Active이고 승인 해시 = 명령 해시 → Running(spawn), 그 밖(변조된 저장 상태) → 변화 없음.

`Outcome`(`last`): `notified`, `success`, `failed`, `timedOut`, `skippedOverlap`, `skippedRetrying`, `lost`. Rust `Outcome::{Notified, Success, Failed, TimedOut, SkippedOverlap, SkippedRetrying, Lost}`.

해시: 모델의 해시는 자연수 라벨이고 같음 비교만 쓴다. Rust 해시는 명령·cwd·타임아웃의 정규 직렬화에 대한 SHA-256이다(F15). conformance 테스트는 fixture의 숫자 n을 고정된 단사 함수(예: `format!("h{n}")`)로 바꿔 쓴다.

## Rust 구현 규약 (N2)

### 2단계 락: 모델의 한 단계 = store 락 한 구간

- **store 락**(짧음, 저장소 전체 또는 타이머 하나): 모든 `load → transition → atomic save`를 직렬화한다. Lean `step` 한 번은 store 락 한 구간 안에서 일어난다. 원자적 rename만으로는 동시 read-modify-write의 lost update를 막지 못하므로 이 락이 필요하다.
- **run 락**(김, 타이머별, `try_lock`): 명령 프로세스가 살아 있는 동안만 러너가 쥔다. OS가 프로세스 종료 시 파일락을 풀어 주므로 "run 락이 비었는데 `running > 0`"이면 러너가 exit 없이 사라진 것이다(`recover`).
- 불변식: store 락 구간의 경계마다 "run 락이 잡혀 있음 ⇔ `running > 0`"(크래시 직후 제외, 그때는 `recover`가 맞춘다). 이를 위해 run 락의 획득과 해제를 store 락 구간 안에서 한다(F21).

`fire <id>` 순서:

1. `lock(store)` → 로드 → `normalize`(아래 로드 검증). `running > 0`이면 run 락 `try_lock`을 시도해 성공하면 `transition(Recover)`을 적용하고 run 락을 푼다.
2. run 락 `try_lock`.
   - 실패: 위 불변식상 저장 상태는 `running > 0`이므로 `transition(Fire)`가 `skippedOverlap`을 기록한다. 저장 → `unlock(store)` → 호출자에게 overlap 보고.
   - 성공: `transition(Fire)`(승인 해시 = 명령 해시 검사 포함). 결과가 Running이 아니면 run 락을 풀고 저장 → `unlock(store)`로 끝.
3. 결과가 Running이면 `(command, cwd, timeout)` 스냅샷 → 저장 → `unlock(store)`.
4. 스냅샷으로 spawn(재로드 금지, TOCTOU 방지). `spawn()` 실패는 5번을 `exit fail`로 진행(F19). 종료 대기, 타임아웃이면 kill 후 `timeout`.
5. `lock(store)` → 재로드 → `transition(Exit k)` → 저장 → run 락 해제 → `unlock(store)`.

`pause`, `resume`, `editCommand`, `approve`, `retryDue`는 store 락만 잡고 한 번의 `transition`을 적용한다. 실행 중(최대 10분)에도 store 락은 잡혀 있지 않으므로 F6·F8·F12는 블로킹되지 않는다.

리뷰 r1(N1B-R1-03)의 순서는 run 락 `try_lock`을 store 락보다 먼저, run 락 해제를 store 락 해제 뒤에 둔다. 그 순서에서는 다른 러너가 run 락을 쥔 채 아직 `fire`를 저장하지 않았거나 이미 `exit`를 저장한 순간에 두 번째 `fire`가 `try_lock`에 실패하고 `running = 0`인 저장 상태를 보게 된다. 이때 `transition(Fire)`는 Running을 내므로 overlap을 모델의 전이로 기록할 수 없다. 그래서 run 락 획득·해제를 store 락 구간 안으로 옮겼다(F21).

### 로드 검증 (`store.rs`)

저장 JSON에서 타이머를 읽을 때마다 `State.valid`(= `Inv`, 정리 `valid_iff_inv`)를 검사한다. 위반이면 오류로 거부하지 않고 `State.normalize`대로 강등한다: 명령 타이머는 Pending(승인 해제, 새 GUI 승인 필요), 알림 전용은 Active, `running = 0`, `failures = 0`, `retryWait = 0`. 강등은 실행 이력에 남긴다(모델 밖). 유효한 상태는 그대로 둔다(`load_normalizes`). `Reachable`은 이렇게 정규화된 로드 상태를 포함하므로 I1~I4는 로드 이후에도 성립한다. fixture의 `loadChecks`가 Rust의 `valid()`·`normalize()`를 대조한다.

## 정리

모든 정리는 `sorry` 없이 증명되며 `#print axioms` 결과는 `propext`, `Quot.sound`, `Classical.choice` 안에 있다. "도달 가능"은 `State.init`(알림 전용 또는 명령 타이머) 또는 정규화된 로드 상태에서 임의의 이벤트 열로 도달한 상태다.

| 불변식 | 정리 |
|---|---|
| I1 실행은 `approved = command`일 때만 | `i1_spawn_needs_approval`(임의의 상태에서 프로세스 수가 늘면 그 이벤트는 `fire`이고 Active이며 승인 해시 = 명령 해시), `i1_armed_approved`(도달 가능한 상태에서 Pending이 아닌 명령 타이머는 현재 명령의 승인을 가짐), `i1_running_approved`, `i1_pending_never_starts` |
| I2 타이머당 Running 최대 1, 실행 중 fire는 skipped | `i2_at_most_one_running`, `i2_fire_while_running_skipped`, `i2_no_overlapping_fire`, `i2_fire_starts_or_records`(fire는 실행 하나를 시작하거나 `last`만 기록: 회차를 쌓는 큐가 없음), `i2_fire_during_backoff_dropped` |
| I3 연속 실패 재시도 ≤ 3 후 Paused | `i3_failures_bounded`(failures ≤ 4, `paused(failed)` ⇔ failures = 4), `i3_no_start_after_exhaustion`, `i3_failure_backs_off`(실패·타임아웃·유실 → 30/60/120초), `i3_exhaustion_pauses`, `i3_retry_due_preserves_failures`, `i3_retry_bounded` |
| I4 `editCommand`는 항상 Pending | `i4_edit_pending`, `i4_command_change_needs_reapproval`, `i4_approval_only_by_approve` |
| 크래시 복구(F18) | `recover_clears`, `recover_counts_failure` |
| 로드 검증 | `valid_iff_inv`, `inv_normalize`, `normalize_of_inv`, `load_normalizes`, `demote_needs_approval` |
| 재사용(N12, F23) | `reuse_only_when_active`, `reuse_keeps_command_running`, `reuse_command_pending`, `reuse_notify_active`, `no_spawn_without_approve`, `reuse_needs_new_approval`(명령 타이머 재사용 후 `approve` 없는 어떤 이벤트 열도 프로세스를 늘리지 않음) |

비공허성: `Theorems.lean`의 `example`이 성공 경로, 30/60/120초 재시도(유실 포함) 후 `paused(failed)`, 알림 전용 fire, 동시 fire의 `skippedOverlap`, 실행 중 편집 후 재승인, 이전 해시 승인 무시, 변조 상태의 강등을 `decide`로 보인다. 가드 하나씩을 깨뜨린 mutant 8개가 모두 증명을 실패시켰다. 기록: `reports\N1a\r1fix\mutants.md`. N12 재사용: `example`이 알림 전용 재사용 후 재발화, 명령 타이머 재사용 후 재승인 전 `fire` 무효·재승인 후 실행, 실행·재시도 대기·일시정지 중 거부, 고아 프로세스 유지를 보이고, `reuse`의 가드 하나씩을 깨뜨린 mutant 4개가 모두 증명을 실패시켰다(`reports\N12\a-core\mutants.md`).

I1은 이중 가드다. `approve`가 현재 해시만 받고 `editCommand`가 승인을 지우므로 도달 가능한 상태에서는 `fire`의 해시 비교 없이도 `i1_armed_approved`가 성립한다. `fire`의 해시 비교를 지운 mutant는 전이 수준 정리 `i1_spawn_needs_approval`과 시나리오 `i1-tampered-store-fire-refused`로 잡히고, `approve`의 해시 비교를 지운 mutant는 도달 가능 정리 `i1_armed_approved`(귀납 불변식)로 잡힌다.

## fixture 스키마 (`fixtures/traces.json`, schema 2)

```text
{
  "schema": 2,
  "alphabet": [Event, ...],                       // 생성에 쓴 이벤트 13개(N12부터 reuse 포함)
  "inits": [{"command": Hash | null, "state": State}, ...],
                                                   // TimerState::new(command) == state 이어야 한다
  "loadChecks": [{"state": State, "valid": Bool, "normalized": State}, ...],
                                                   // valid(state) == valid, normalize(state) == normalized
  "scenarios": [{"name": String, "init": State, "steps": [Step, ...]}, ...],
  "traces":    [{"init": State, "steps": [Step, ...]}, ...]
}
Step  = {"event": Event, "expect": State}          // 이 이벤트 직후 기대 상태
State = {"phase", "command", "approved", "running", "failures", "retryWait", "last"}
```

재생: 각 trace에서 `s = init`, 각 step마다 `s = transition(&s, &step.event)` 후 `s == step.expect`. `traces`의 모든 `expect`는 `valid`다(도달 가능 상태). 시나리오 `i1-tampered-store-fire-refused`는 일부러 `valid`가 아닌 init에서 시작하므로 그 기대 상태는 `valid`가 아니다. 객체 키 순서는 의미 없다(생성기는 키 사전순으로 쓴다). 파일은 항목 하나가 한 줄이다.

### 생성 범위와 크기 근거

- 알파벳 13개: `approve 1`, `approve 2`, `editCommand 1`, `editCommand 2`, `fire`, `exit ok|fail|timeout`, `recover`, `retryDue`, `pause`, `resume`, `reuse`(N12). 해시 두 개면 현재 명령과 이전 명령을 구별할 수 있다. 초기 상태 2개: 알림 전용(`command = null`), 명령 1 타이머.
- 깊이 k 이하 모든 이벤트 열을 그대로 쓰면 깊이 6에서 2 × 12⁶ ≈ 600만 trace로 5MB를 크게 넘는다. 대신 상태로 몫을 취한 전수 탐색을 쓴다. 초기 상태에서 너비 우선 탐색을 하되 처음 도달한 상태만 확장하고, 도달 가능한 상태마다 최단 경로 + 이벤트 하나로 trace 하나를 만든다. 결과(N12): 도달 가능 상태 254개 전부(`reuse`의 결과는 모두 이미 도달 가능한 상태라 수 불변, 탐색이 닫히는 깊이 = 최단 경로 최대 14), trace 254 × 13 = 3,302개, 이름 있는 시나리오 19개, 로드 검사 16개, 파일 3,903,825바이트(≤ 5MB).
- 근거: `step`은 관찰 가능한 상태만의 함수다. Rust `transition()`이 같은 상태만의 순수 함수이고 모든 도달 가능 (상태, 이벤트) 쌍에서 일치하면, 이 알파벳 위의 어떤 길이의 이벤트 열에서도 모델과 일치한다. 따라서 깊이 제한보다 강한 덮음이다. 전제: Rust 상태에 비교되지 않는 숨은 필드가 전이에 영향을 주면 이 논증은 깨진다.
- 이름 있는 시나리오: `success-path`, `notify-only`, `i1-fire-before-approval`, `i1-stale-approval-after-edit`, `i1-tampered-store-fire-refused`, `i2-concurrent-fire-skipped`, `i2-edit-during-run-blocks-restart`, `i2-fire-during-backoff-dropped`, `i3-backoff-then-paused`, `i3-success-resets-failures`, `i4-edit-from-every-phase`, `pause-during-run`, `crash-recover-running`, `crash-recover-orphan`, `spawn-failure`, `reuse-notify-only`, `reuse-command-needs-reapproval`, `reuse-refused-unless-active`, `reuse-keeps-orphan-run`.

## 모드 전환 모델과 fixture (`SealTimer/Mode.lean`, `fixtures/mode.json`, schema 1)

NET-02 계획 D3의 모드 전환 규칙이 원천이다. 타이머 상태 머신과는 별개이며 Rust는 `mode` 모듈의 순수 함수 하나로 구현하고 이 fixture와 대조한다.

- 상태: `mode`(`"local"|"client"|"server"`), `pending`(미결 관리 의무 수, 모델에는 상한 없음), `abandoned`(비상 폐기된 의무가 있었다는 표시, 한 번 켜지면 꺼지지 않음, 확인으로 집계하지 않음), `serverStopAck`(서버 중지 확인).
- 이벤트: `{"switch": 모드}`, `"arrive"`(관리 회차 표시, `client`만), `"confirm"`(pending −1, `client`만), `"ackServerStop"`(`server`만), `"abandon"`(`client`만, pending → 0, `abandoned` = true).
- 전이 `step(state, event)` = `ok` + 다음 상태, 또는 `rejected` + 사유. 거부되면 상태는 그대로다. 규칙 순서(위에서부터 처음 맞는 것):
  - `switch t`: `t == mode` → ok, 상태 변화 없음. `mode == client && pending != 0` → `pendingObligations`. `mode == server && !serverStopAck` → `serverStopUnconfirmed`. 그 외 → ok, `mode = t`, `serverStopAck = false`.
  - `arrive`: `mode != client` → `notClient`, 아니면 ok(`pending + 1`). `confirm`: `mode != client` → `notClient`, `pending == 0` → `nothingPending`, 아니면 ok(`pending − 1`). `abandon`: 같은 거부 둘, 아니면 ok(`pending = 0`, `abandoned = true`). `ackServerStop`: `mode != server` → `notServer`, 아니면 ok(`serverStopAck = true`).
- 실행 런타임 `runs(mode)` = (server, client): `server` → (true, false), `client` → (false, true), `local` → (false, false). 동시에 켜지는 조합은 없다.

```text
{
  "schema": 1,
  "cap": 2,                                         // 탐색용 pending 상한(규칙에는 상한 없음)
  "modes": ["local", "client", "server"],
  "runs": [{"mode", "server": Bool, "client": Bool}, ...],
  "alphabet": [Event, ...],                         // 이벤트 7개
  "rejects": [사유 코드, ...],                      // pendingObligations, serverStopUnconfirmed, notClient, notServer, nothingPending
  "init": State,                                    // 첫 실행 상태 local, pending 0
  "states": [State, ...],                           // init에서 pending <= cap 경로로 도달 가능한 12개(너비 우선 순서)
  "transitions": [Transition, ...]                  // states × alphabet 전부(84개), states 순서 × alphabet 순서
}
State      = {"mode", "pending", "abandoned", "serverStopAck"}
Event      = {"switch": 모드} | "arrive" | "confirm" | "ackServerStop" | "abandon"
Transition = {"state", "event", "result": "ok", "next": State, "beyondCap": Bool}
           | {"state", "event", "result": "rejected", "reject": 사유 코드}
```

재생: 각 `transitions` 항목에서 구현의 `apply(state, event)`가 `ok`이면 `next`와 같고, 거부이면 `reject` 코드와 같아야 한다. `beyondCap`은 `arrive`로 `pending`이 `cap`을 넘은 경우(`next.pending == cap + 1`)이며 `next`는 `states`에 없다(정상 전이). 파일은 한 줄이고 객체 키는 사전순이다.

정리(`Mode.lean`, 모두 `sorry` 없음, 표준 공리만): I1 `i1_client_leave_rejected`·`i1_client_leave_iff`(client 이탈은 pending = 0일 때만)·`i1_abandon_unblocks`(abandon만 우회하며 `abandoned` 표시, `i1_abandoned_sticky`), I2 `i2_no_pending_outside_client`(도달 가능한 비-client 상태는 pending = 0), I3 `i3_never_both`·`i3_runs_exact`, I4 `i4_rejected_unchanged`, I5 `i5_server_leave_rejected`·`i5_server_leave_iff`·`i5_switch_resets_ack`·`i5_ack_only_in_server`, 그리고 같은 모드 no-op(`mode_same_noop`), local 이탈 항상 허용(`mode_local_always_allowed`), 모드는 `switch`로만 바뀜(`mode_changes_only_by_switch`). 비공허성: 세 모드가 모두 활성화되는 `example`과, 가드를 뺀 mutant 둘(`mutant_leaky_breaks_i2`, `mutant_noack_breaks_i5`).

## 한계

- 시간, 스케줄 계산(`next_due`, 요일, 놓친 회차 계산), 프로세스 실행·kill, 락, 파일 IO, IPC/MCP는 모델 밖이다. 모델은 그 결과를 이벤트(`fire`, `exit`, `recover`, `retryDue`)로만 받는다. 실제 시각이 30/60/120초 뒤에 `retryDue`를 내는지는 N2 테스트(가짜 시계)의 몫이다. 위 락 규약은 산문이며 증명 대상이 아니다.
- 타이머 하나만 모델링한다. 타이머 사이의 상호작용과 저장 파일의 원자적 쓰기는 다루지 않는다.
- 해시는 라벨 두 개(1, 2)로만 생성한다. 해시 충돌·해시 함수 자체는 모델 밖이다.
- 같은 사용자 권한의 프로세스는 저장 JSON을 직접 고칠 수 있다. GUI 승인 게이트의 보호 범위는 공식 CLI/MCP 경로이며 파일 직접 변조는 범위 밖이다(F16). 로드 검증은 일관성 없는 변조만 강등한다. `command`와 `approved`를 같은 값으로 맞춘 변조는 유효한 상태라 막지 못한다.
- 단발 타이머(countdown, 요일 없는 alarm)의 "완료" 상태는 없다(F14). "끝남" 판정은 스케줄(모델 밖)이고, 모델은 `reuse`를 Active에서만 받는다(F23).
- 증명은 규칙이 서로 모순 없이 불변식을 강제함을 보일 뿐, Rust 구현이 이를 따르는지는 conformance 테스트와 리뷰가 확인한다.
