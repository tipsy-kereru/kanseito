# 형식화 중 해석이 필요했던 결정 (N1a)

계획(`docs/2026-12-10-seal-timer-discovery-and-plan.md`) 문장에 없어서 모델이 하나를 골라야 했던 항목이다. 각 항목은 모델이 택한 해석, 대안, 이유 순서다. N1b에서 사용자가 항목마다 결정한다(`reports\N1a\user-decisions.md`, 계획 결정 14). 결정이 모델과 다르면 모델·정리·fixture를 고친 뒤 N2를 시작한다.

| # | 주제 | 모델이 택한 해석 | 상태 |
|---|---|---|---|
| F1 | 생성 시 상태 | 명령 타이머는 생성 경로와 무관하게 Pending | 사용자 확정(2026-12-10, 모델 해석) |
| F2 | 실행 이벤트 | `fire <id>` 하나가 단일 이벤트 `fire` | 사용자 확정(2026-12-10, 모델 해석; r1에서 `due`·`start`를 `fire`로 통합) |
| F3 | 재시도 흐름 | `retryDue` → Active → `fire` | 사용자 확정(2026-12-10, 모델 해석) |
| F4 | 실패 횟수 세기 | 첫 실행 + 재시도 3회 = 실패 4회 후 `paused(failed)` | 사용자 확정(2026-12-10, 모델 해석) |
| F5 | 실패 횟수 초기화 | 성공·재개·명령 편집에서 0 | 사용자 확정(2026-12-10, 모델 해석) |
| F6 | 실행 중 pause | 프로세스는 계속, 종료 결과는 기록만 | 사용자 확정(2026-12-10, 모델 해석) |
| F7 | 재시도 대기 중 pause, resume | 백오프 취소, 재개 시 실패 0·즉시 실행 없음 | 사용자 확정(2026-12-10, 모델 해석) |
| F8 | 실행 중 editCommand | Pending, 프로세스는 계속, 끝날 때까지 새 실행 불가 | 사용자 확정(2026-12-10, 모델 해석) |
| F9 | 같은 명령으로 편집 | 그래도 재승인 필요 | 사용자 확정(2026-12-10, 모델 해석) |
| F10 | Paused 중 편집 | Pending으로, 일시정지 해제 | 사용자 확정(2026-12-10, 모델 해석) |
| F11 | 명령 제거 | 모델 밖(삭제 후 재생성) | 사용자 확정(2026-12-10, 모델 해석) |
| F12 | 승인 조건 | Pending에서 현재 해시만, 프로세스 실행 중에도 가능 | 사용자 확정(2026-12-10, 모델 해석) |
| F13 | Pending·Paused 중 fire, Pending 중 pause | 기록 없이 버림, pause 무시 | 사용자 확정(2026-12-10, 모델 해석) |
| F14 | 단발 타이머 완료 | 완료 상태 없음 | 사용자 확정(2026-12-10, 모델 해석) |
| F15 | 승인 해시 범위 | 명령·cwd·타임아웃 전체 | 사용자 확정(2026-12-10, 모델 해석) |
| F16 | 저장 파일 변조 | 보호 범위 = 공식 CLI/MCP 경로, 파일 직접 변조는 범위 밖 | 사용자 확정(한계 문서화+GUI 노출) |
| F17 | 늦게 온 exit와 `last` | `running = 0`이면 무시, 고아 프로세스 결과도 `last`에 기록 | 사용자 확정(2026-12-10, 모델 해석) |
| F18 | 크래시·재부팅 복구 | `recover`: `running = 0`, `last = lost`, Running이었다면 실패로 셈 | 사용자 확정(2026-12-10, 모델 해석) |
| F19 | `spawn()` 실패 | `fire` 직후 `exit fail` | 사용자 확정(2026-12-10, 모델 해석) |
| F20 | GUI 승인 대화상자의 "거부" | 그 타이머 삭제(모델 밖) | 사용자 확정(2026-12-10, 모델 해석) |
| F21 | run 락 획득·해제 위치 | store 락 구간 안 | 사용자 확정(2026-12-10, 모델 해석) |
| F22 | Pending·Paused 동안 지나간 회차 | 반복: 승인·재개 시점부터 다시 셈. 단발: 실행 없이 `missed` 기록 후 완료(모델 밖) | 사용자 확정(2026-12-10, missed 완료) |
| F23 | 끝난 단발 타이머 재사용(N12) | 이벤트 `reuse`: Active에서만, `State.init`과 같되 `running` 유지(명령 타이머 Pending·승인 해제). 세부 해석 (a)~(e) | 사용자 확정(2026-12-12) |

## F1. 생성 시 상태

- 모델: 명령이 있으면 `pending`, 없으면(알림 전용) `active`(`State.init`). GUI에서 명령 타이머를 만들 때도 생성 직후 `approve`를 한 번 더 적용하는 것으로 본다.
- 대안: GUI에서 만든 명령 타이머는 처음부터 `active`.
- 이유: 결정 3은 승인을 "GUI에서 명령 전문 확인 후"로 정한다. 생성 경로를 상태에 넣지 않으면 진입점이 하나라 I1 증명이 단순하고, GUI도 같은 승인 화면을 거친다.

## F2. 실행 이벤트 `fire`

- 모델(r1 수정): `seal-timer fire <id>`(결정 8)가 모델의 단일 이벤트 `fire`다. 스케줄 회차, 재시도 실행, "지금 실행"(CLI `fire`, MCP `timer_fire_now`)이 모두 이것이다. 결과: Pending·Paused → 변화 없음(F13), 재시도 대기 → `skippedRetrying`, 실행 중 → `skippedOverlap`, 알림 전용 Active → `notified`, 명령 타이머 Active이고 승인 해시 = 명령 해시 → Running. 프로세스를 시작하는 이벤트는 `fire`뿐이다.
- 대안: r0처럼 `due`(기록)와 `start`(spawn)를 나눔. 이 경우 `fire <id>` 하나가 두 전이가 되어 진입점과 이벤트가 1:1이 아니고, 동시 `fire`의 overlap과 알림 전용 `fire`가 `start`만으로 표현되지 않았다(리뷰 N1B-R1-01).
- 이유: 진입점 하나 = 이벤트 하나 = store 락 한 구간이 되어 Rust 대응이 단순하고, I1 가드가 한 곳에 모인다.

## F3. 재시도 흐름

- 모델: 실패 후 `retrying n`(대기 `backoff n`초). `retryDue`는 Active로 돌리고 `failures`를 유지한다(`i3_retry_due_preserves_failures`). 재시도 실행은 그다음 `fire`다. 재시도 대기 중 `fire`(스케줄 회차나 지금 실행)는 쌓지 않고 버리며 `skippedRetrying`으로 기록한다.
- 대안: (a) `retryDue`가 바로 spawn. (b) 대기 중 `fire`가 오면 재시도를 앞당겨 실행.
- 이유: (a)는 spawn 지점이 둘이 된다. (b)는 결정 5의 백오프 간격을 깨고 "놓친 회차 건너뜀"과 어긋난다. 리뷰 메모: `retryDue`와 `fire` 사이에 앱이 죽으면 재시작 후 다음 스케줄 회차까지 재시도가 늦어질 수 있다(Active, failures 유지).

## F4. 실패 횟수 세기

- 모델: 실패(exit 비0), 타임아웃, 유실(`recover`, F18)을 똑같이 센다. 첫 실행 실패 → 30초, 재시도 1 실패 → 60초, 재시도 2 실패 → 120초, 재시도 3 실패 → `paused(failed)`. 실행은 최대 4번, `paused(failed)`일 때 `failures = 4`.
- 대안: 첫 실행 포함 총 3번 실행 후 일시정지(대기는 30·60초 두 번).
- 이유: 결정 5가 대기를 30s/60s/120s 세 개로 나열하고 "최대 3회"라 해서 재시도 3회로 읽었다.

## F5. 실패 횟수 초기화

- 모델: `exit ok`(Running에서), `resume`, `editCommand`에서 0. `retryDue`와 `pause`는 유지한다.
- 대안: `resume` 후에도 횟수를 유지해 다음 실패에서 바로 다시 일시정지.
- 이유: `paused(failed)`에서 재개하는 것은 사용자가 원인을 고쳤다는 신호로 보고 새로 시작한다.

## F6. 실행 중 pause

- 모델: Running에서 `pause` → `paused(user)`. 프로세스는 죽이지 않는다(`running = 1` 유지). 그 프로세스의 `exit`는 `last`와 `running`만 바꾸고 단계·실패 횟수·백오프에는 영향이 없다.
- 대안: (a) pause가 프로세스를 kill. (b) 실행 중에는 pause 거부.
- 이유: 결정 5는 kill을 타임아웃에만 쓴다. (b)는 사용자가 즉시 멈출 수 없다.

## F7. 재시도 대기 중 pause, 그리고 resume

- 모델: `retrying n`에서 `pause` → `paused(user)`, `retryWait = 0`(백오프 취소), `failures` 유지. `resume`(user·failed 모두) → Active, `failures = 0`, 즉시 실행 없음(다음 `fire`를 기다림).
- 대안: (a) resume이 `retrying n`으로 돌아가 남은 재시도를 이어감. (b) resume 직후 한 번 실행.
- 이유: 놓친 회차를 쌓지 않는 원칙(결정 5)과 같게, 재개는 다음 정규 회차부터다.

## F8. 실행 중 editCommand

- 모델: 어느 단계에서든 `editCommand` → Pending(I4, 문장 그대로 "항상"). 실행 중이던 이전 명령 프로세스는 계속 돌고 `running = 1`이 유지된다. 새 명령을 승인해도 그 프로세스가 끝날 때까지 `fire`는 `skippedOverlap`이다(I2). 이전 프로세스의 `exit`는 기록만 한다.
- 대안: (a) 편집 시 프로세스 kill. (b) 실행 중 편집 거부(I4 "항상"과 충돌).
- 이유: I2를 지키려면 실행 중 프로세스 수를 단계와 별도로 들고 있어야 한다. 그래서 `running`을 따로 둔다.

## F9. 같은 명령으로 편집

- 모델: `editCommand h`에서 `h`가 현재 해시와 같아도 Pending, 승인 해제.
- 대안: 해시가 같으면 승인 유지.
- 이유: I4 "항상"을 문장 그대로 따르고 보수적으로 본다.
- 덧붙임(리뷰 의견): 제목·주기·요일 등 승인 해시에 들어가지 않는 필드(F15)의 편집은 `editCommand`를 내지 않는다.

## F10. Paused 중 편집

- 모델: `paused(user|failed)`에서 `editCommand` → Pending. 승인 후 Active이며 일시정지는 풀린다.
- 대안: 일시정지 플래그를 따로 두고 승인 후에도 Paused 유지.
- 이유: 단계 하나로 표현하려면 둘 중 하나를 버려야 하고, 승인 게이트(I4)를 우선했다.
- 덧붙임(N5 메모): `paused(user)`에서 편집된 타이머의 승인 대화상자는 "승인하면 즉시 활성화됨"을 문구로 알린다.

## F11. 명령 제거

- 모델: 명령을 없애는 이벤트는 없다(`editCommand`는 `some h`만 설정). 알림 전용 타이머에 명령을 붙이면 Pending.
- 대안: `editCommand none` → 알림 전용 Active.
- 이유: 계획 이벤트 목록에 없다. 제거는 "삭제 후 알림 전용으로 재생성"으로 처리한다.
- 덧붙임(N5 메모): 편집 폼에서 기존 명령을 빈 값으로 바꾸는 것을 막는다.

## F12. 승인 조건

- 모델: `approve h`는 Pending이고 `command = h`일 때만 적용(이전 명령 해시의 늦은 승인은 무시). 이전 명령 프로세스가 아직 돌고 있어도 승인할 수 있다(실행은 F8대로 막힘).
- 대안: 실행 중에는 승인 거부.
- 이유: GUI가 보여 준 해시와 현재 해시가 같아야 승인이 유효하다(결정 3의 "명령 전문 확인 후").

## F13. Pending·Paused 중 fire, Pending 중 pause

- 모델: Pending·Paused에서 `fire`는 상태를 바꾸지 않는다(`last`에도 기록 없음). Pending에서 `pause`는 무시.
- 대안: `skippedPaused`·`skippedPending`을 기록. Pending도 일시정지 가능.
- 이유: 일시정지 중 회차마다 이력이 쌓이는 것을 피한다. Pending은 어차피 실행되지 않는다. CLI `fire`의 비0 exit와 메시지(N4)는 상태가 아니라 호출 결과로 낸다.

## F14. 단발 타이머의 완료

- 모델: countdown과 요일 없는 alarm의 "완료" 상태가 없다. 발화 후 스케줄이 더 이상 `fire`를 내지 않을 뿐 단계는 Active로 남는다.
- 대안: `done` 단계 추가.
- 이유: 계획의 상태 목록에 없다. 스케줄은 모델 밖이다.
- 덧붙임(N2/N5 규약): `next_due(timer, now) == None`이면 GUI·CLI가 "완료"로 표시한다.
- 덧붙임(N12): 완료 단계는 여전히 없다. 끝난 타이머의 재사용은 Active에서 받는 이벤트 `reuse`로 모델링한다(F23).

## F15. 승인 해시에 들어가는 것

- 모델: 해시는 라벨이며 같음만 쓴다.
- 대안: 명령 문자열만 해시.
- 이유: N5 승인 대화상자가 명령·cwd·타임아웃 전문을 보여 준다. cwd만 바꿔도 다른 스크립트가 실행될 수 있으므로 셋 다 해시에 넣는다.
- 덧붙임(N2 규약): 구분자 충돌이 없는 정규 직렬화(예: 필드 순서를 고정한 JSON 또는 길이 접두 인코딩) 위의 SHA-256.

## F16. 저장 파일 변조(신뢰 경계)

- 사용자 결정(2026-12-10): 한계 문서화 + GUI 노출.
- 보호 범위: 공식 `seal-timer` CLI/MCP 경로로는 GUI 승인 없이 명령 훅이 활성화되지 않는다(I1~I4). CLI/MCP에는 승인 수단이 없다.
- 범위 밖: `%USERPROFILE%\.seal-timer\`의 저장 JSON은 같은 사용자 권한의 어떤 프로세스든(셸을 가진 에이전트 포함) 직접 고칠 수 있다. `command`와 `approved`를 같은 값으로 써 넣으면 승인된 것처럼 보인다. 이것은 OS 권한 경계 밖의 문제로 문서화한다.
- DPAPI로 보호한 키의 HMAC이나 별도 보호 파일은 이 위협을 막지 못한다. 사용자 범위 DPAPI는 다른 OS 사용자와 오프라인 디스크 탈취만 막고, 같은 사용자 프로세스는 `CryptUnprotectData`(PowerShell `ProtectedData::Unprotect`)로 키를 풀어 HMAC을 위조할 수 있다. 강한 격리가 필요하면 디스크에 저장하지 않는 사용자 비밀(Windows Hello, 패스프레이즈) 서명이나 별도 OS 계정·관리자 ACL 같은 OS 경계 변경이 필요하며, 이는 MVP 범위 밖이다.
- 완화: GUI는 승인된 모든 명령의 전문·cwd·타임아웃·승인 시각을 항상 보여 주어 변조를 눈으로 발견할 수 있게 한다(N5 DoD). `fire`의 해시 재확인(I1)과 로드 검증(아래)은 유지한다. 로드 검증은 일관성 없는 변조만 강등하고, `command`와 `approved`를 맞춘 변조는 막지 못한다.

## F17. 늦게 온 exit와 `last`

- 모델: `running = 0`일 때 `exit`·`recover`는 무시한다. 고아 프로세스(F6·F8)의 결과도 `last`에 기록되므로, 편집 후 `last = success`가 이전 명령의 결과일 수 있다.
- 대안: 고아 결과는 `last`에 남기지 않는다.
- 이유: 실행 이력(결정 2)에는 모든 실행 결과가 남아야 한다. 어느 해시가 실행됐는지는 Rust 이력 레코드에 따로 적는다(모델 밖).
- 덧붙임(N5 메모): 상태 GIF는 `last`보다 `phase`를 우선해 고른다.

## F18. 크래시·재부팅 복구

- 모델: 이벤트 `recover`. Rust는 store 락 안에서 `running > 0`인 타이머의 run 락을 `try_lock`으로 잡을 수 있을 때(러너가 exit 없이 죽어 OS가 파일락을 풀었음) 이 이벤트를 낸다. 결과: `running = 0`, `last = lost`. Running 단계였다면 실패로 세어 I3 규칙 그대로 백오프하거나 `paused(failed)`로 간다. 고아 프로세스(Pending·Paused·Active에서 `running > 0`)였다면 단계는 그대로 둔다. 정리: `recover_clears`, `recover_counts_failure`, `i3_failure_backs_off`, `i3_exhaustion_pauses`.
- 대안: 실패로 세지 않음(`running = 0`, `last = lost`, Running이면 Active로만 되돌림).
- 이유: 명령이 끝까지 돌았는지 알 수 없으므로 성공으로 볼 근거가 없다. 실패로 세면 반복 크래시도 3회 재시도 후 멈춘다. 리뷰 r1(N1B-R1-02)의 `running = 1` 고착을 없앤다.

## F19. `spawn()` 실패

- 모델: 이벤트를 따로 두지 않는다. `Command::spawn()`이 실패하면 러너는 `fire`로 Running이 된 직후 같은 run 락을 쥔 채 `exit fail`을 적용한다(시나리오 `spawn-failure`).
- 대안: `fire` 전에 실행 파일 존재를 검사해 실패 시 상태를 바꾸지 않음.
- 이유: spawn 실패도 실패한 실행으로 이력·백오프에 남아야 같은 규칙(I3)으로 멈춘다. 사전 검사는 검사와 spawn 사이 경쟁이 남는다.

## F20. GUI 승인 대화상자의 "거부"

- 모델: 모델 밖. 권장 해석: 거부 = 그 타이머 삭제(F11과 같은 처리). 상태 머신에는 삭제가 없고, 저장소에서 타이머가 사라진다.
- 대안: Pending 유지(대화상자만 닫음), 또는 명령을 떼어 알림 전용으로 전환.
- 이유: 승인되지 않은 명령을 남겨 두면 나중에 실수로 승인할 수 있다. 알림 전용 전환은 명령 제거 이벤트가 필요하다(F11).

## F21. run 락 획득·해제 위치

- 모델: 모델 밖(README "2단계 락"). run 락 `try_lock`과 해제를 store 락 구간 안에서 한다. 그러면 store 락 경계마다 "run 락이 잡혀 있음 ⇔ `running > 0`"이 성립해, `try_lock` 실패 시 저장 상태가 항상 `running > 0`이고 `transition(Fire)`가 `skippedOverlap`을 기록한다.
- 대안: 리뷰 r1(N1B-R1-03)의 순서 그대로(run 락 `try_lock` → store 락, 종료 시 store 락 해제 → run 락 해제).
- 이유: 그 순서에서는 다른 러너가 run 락을 쥔 채 `fire`를 아직 저장하지 않았거나 `exit`를 이미 저장한 순간이 있어, 두 번째 `fire`가 `try_lock`에 실패하고도 `running = 0`인 상태를 본다. 그때 `transition(Fire)`는 Running을 내므로 overlap을 모델 전이로 기록할 수 없고 Rust가 모델 밖 쓰기를 해야 한다. 코디네이터 지시(리뷰 순서 채택)와 다르므로 결정을 받는다.

## F22. Pending·Paused 동안 지나간 회차 (N2 리뷰 N2-R1-03, 모델 밖)

- 모델: 모델 밖(스케줄). 스케줄러(`runner::due`)는 Pending·Paused 타이머를 발화 대상으로 돌려주지 않고 회차도 소비하지 않는다(F13과 같은 취지). 승인(`approve`)·재개(`resume`)로 Active가 될 때 `schedule::rearm`이 스케줄을 다시 잡는다: 반복 타이머(interval, 요일 있는 alarm)는 기준점을 그 시각으로 옮겨 즉시 실행하지 않고 다음 정규 회차부터(F7). 단발 타이머(countdown, 요일 없는 alarm)의 회차가 이미 지났으면 실행하지 않고 이력에 `missed`를 남긴 뒤 완료(`next_due == None`, F14). 회차 전에 승인·재개하면 원래 시각에 발화한다.
- 대안: 단발 타이머는 승인·재개 즉시 1회 실행.
- 이유: 승인 전 시각을 지나친 명령은 사용자가 의도한 시각이 이미 지난 것이고, 승인 클릭이 곧바로 명령 실행이 되면 승인 대화상자가 "내용 확인"이 아니라 "지금 실행" 버튼이 된다. 놓친 회차를 쌓지 않는 결정 5와도 같다.
- 구현: `src/schedule.rs` `rearm`, `src/store.rs` `Store::release`(이력 `kind = missed`), `src/runner.rs` `due`. 테스트 `r1_03_*`.

## F23. 끝난 단발 타이머 재사용 (N12 요구 4, 사용자 확정 2026-12-12)

- 모델: 이벤트 `reuse`(GUI "다시 시작" 버튼). "끝남"(F14 완료 또는 F22 missed)은 스케줄 사실이라 모델 밖이다: Rust `schedule::finished` = 단발 스케줄 ∧ Active ∧ `next_due == None`(GUI `ui::model::done`과 같은 판정)을 `Store::reuse`가 먼저 확인하고 아니면 오류로 거부한다. 모델은 끝난 타이머가 있을 수 있는 유일한 단계인 Active에서만 `reuse`를 받고, 그 밖(Pending·Running·Retrying·Paused)에서는 변화가 없다. 결과는 같은 명령으로 다시 만든 `State.init s.command`와 같되 `running`을 유지한다: 명령 타이머는 Pending + `approved = none`(기존 승인 해시 무효, GUI 재승인 전 실행 불가), 알림 전용은 Active, `failures = 0`, `retryWait = 0`, `last = none`. Rust는 스케줄 기준점 `created_at`을 재사용 시각으로 옮기고 `last_due`·`approved_at`을 지우며, 실행 이력(`history.jsonl`)은 그대로 두고 `kind = reuse` 레코드(이전 기준점·마지막 회차·무효화한 승인 시각, 명령 해시)를 덧붙인다.
- 정리: `reuse_only_when_active`, `reuse_keeps_command_running`, `reuse_command_pending`, `reuse_notify_active`, `no_spawn_without_approve`, `reuse_needs_new_approval`(명령 타이머를 재사용한 뒤 `approve`가 없는 어떤 이벤트 열도 프로세스를 늘리지 않음). 기존 불변식은 `inv_step`이 새 이벤트까지 덮고 `Reachable`에 포함된다.
- 해석이 필요했던 점(모델이 택한 것 / 대안 / 이유):
  - (a) `last`를 지운다 / 유지 / 재사용은 "새로 만든 것과 같음"이고, 상태 GIF가 이전 결과(success·fired)가 아닌 idle로 돌아가며 GUI의 missed 판정(`last == none`)이 새 타이머와 같게 동작한다. 이전 결과는 이력에 남는다.
  - (b) 이전 명령의 고아 프로세스(F8)가 도는 중에도 재사용을 허용하고 `running`을 유지한다 / `running > 0`이면 거부 / GUI "완료" 표시가 `running`을 보지 않아 버튼이 보이는데 눌러도 안 되는 경우를 만들지 않는다. `running`을 유지하므로 I2와 run 락 동치(F21)가 깨지지 않고, 재승인 후에도 그 프로세스가 끝날 때까지 `fire`는 `skippedOverlap`이다(시나리오 `reuse-keeps-orphan-run`).
  - (c) 스케줄 기준점 `created_at`을 재사용 시각으로 옮긴다(원래 생성 시각은 `reuse` 이력 note에) / 별도 기준점 필드 / "다음 회차는 지금 기준"을 스케줄 코드와 GUI 진행 막대 변경 없이 만족한다. CLI `show`의 "생성" 시각은 재사용 시각이 된다.
  - (d) Active이고 `failures > 0`(`retryDue` 직후 재시도 `fire` 전)이어도 끝남 판정이면 재사용을 받는다 / 거부 / 그 사이에 오는 재시도 `fire`는 Pending이라 버려지고(F13) 알림 전용에는 재시도가 없다. 모델 가드를 GUI 판정과 같게 둔다.
  - (e) 설정 `reuseFinished`(기본 true)는 GUI가 버튼 표시에만 쓴다 / `Store::reuse`가 검사 / 재사용은 승인을 해제할 뿐 보안 게이트가 아니라 코어를 설정 파일과 묶지 않는다.
- CLI/MCP: 노출하지 않는다(계획 결정 22).
- 구현: `formal/SealTimer/Model.lean` `step .reuse`, `src/model.rs` `Event::Reuse`, `src/schedule.rs` `finished`, `src/store.rs` `Store::reuse`. 테스트 `tests/reuse.rs`, fixture 시나리오 `reuse-*`.

## 로드 검증 규약 (리뷰 N1B-R1-05, 코디네이터 triage로 확정)

- `store.rs`는 타이머를 읽을 때마다 `State.valid`(= `Inv`)를 검사한다. 위반 상태는 오류로 거부하지 않고 `State.normalize`대로 강등한다: 명령 타이머는 Pending(승인 해제), 알림 전용은 Active, `running = 0`, `failures = 0`, `retryWait = 0`. 강등은 실행 이력에 기록한다.
- 예: `{phase: running, running: 0}`, `{phase: active, command: 2, approved: 1}`, `{phase: retrying 99}`는 모두 강등된다. fixture `loadChecks`가 Rust 구현을 대조한다.
- 강등으로 `running = 0`이 되었는데 run 락이 실제로 잡혀 있으면(손상 직후에만 생김) F21의 동치가 깨진다. 이때 `fire`는 `try_lock` 실패를 overlap으로 호출자에게 보고하고 저장 상태를 바꾸지 않는다.

## NET-02 모드 전환 모델의 해석 (`SealTimer/Mode.lean`)

- `pending`은 모델에서 상한이 없고 상한 2는 fixture 탐색에만 쓴다(`mode.json`의 `cap`, `beyondCap`). 상한을 규칙에 넣으면 실제 앱이 세 번째 관리 회차를 거부하게 된다.
- `abandon`은 모드를 바꾸지 않는 별도 이벤트다. 미결을 `abandoned` 표시로 옮기고 pending을 0으로 만든 뒤에야 `switch`가 통과한다. 표시는 지워지지 않으며 `confirm`은 pending만 줄이므로 폐기된 의무가 확인으로 집계되지 않는다. 미결이 없을 때의 `abandon`·`confirm`은 `nothingPending`으로 거부한다.
- 같은 모드로의 `switch`는 상태 전체의 no-op이다. 따라서 `serverStopAck`가 켜진 `server`에서 `switch server`를 해도 확인은 남는다. 확인은 다른 모드로의 성공한 전환에서만 지워지고(`i5_switch_resets_ack`) `server` 밖에는 존재하지 않는다(`i5_ack_only_in_server`).
