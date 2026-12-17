---
name: verify-kanseito-formal
description: "kanseito 타이머 상태 머신의 형식 검증(Lean 증명 I1~I4 + Lean이 생성한 fixture로 Rust transition() 대조)을 다시 돌리고 결과를 해석한다. formal/**, src/model.rs, 또는 Timer::apply·store 로드 검증·runner의 fire/recover 락 순서를 바꾸는 변경 전후에, 그리고 conformance 테스트가 실패했을 때 사용한다."
---

# verify-kanseito-formal

## 지키는 약속

명령이 달린 타이머는 사람이 GUI에서 승인한 바로 그 명령만, 한 번에 하나씩, 정해진 횟수까지만 실행된다. 깨지면 에이전트가 CLI/MCP로 넣은 명령이 승인 없이 돌거나(백도어), 같은 명령이 겹쳐 돌거나, 실패한 명령이 끝없이 재시도된다.

| 불변식 | 한 문장 | Lean 정리(`formal/Kanseito/Theorems.lean`) | Rust 가드 |
|---|---|---|---|
| I1 | 프로세스는 승인 해시 = 명령 해시일 때만 시작 | `i1_spawn_needs_approval`, `i1_armed_approved`, `i1_running_approved`, `i1_pending_never_starts` | `model::transition`의 `Event::Fire`·`Event::Approve` 분기, `store::Locked::load`의 명령 해시 재계산 |
| I2 | 타이머당 실행 중 프로세스 ≤ 1, 실행 중 fire는 `skippedOverlap` | `i2_*` | `model::fire_record`의 `s.running != 0` 분기, `runner::fire`의 run 락 `try_lock` |
| I3 | 연속 실패는 30/60/120초 재시도 3번 뒤 `paused(failed)` | `i3_*` | `TimerState::finish`의 `failures < MAX_RETRIES` |
| I4 | 명령·cwd·타임아웃 변경은 항상 Pending + 승인 해제 | `i4_*` | `transition`의 `Event::EditCommand` |
| 로드 검증·복구 | 손상 상태는 강등, 러너가 죽은 실행은 lost(실패)로 셈 | `valid_iff_inv`, `load_normalizes`, `recover_*` | `TimerState::valid`/`normalize`, `runner::recover_all`·`fire`의 `recover_one` |

## 무엇을 어떻게 확인하나

- 도구: Lean 4 `leanprover/lean4:v4.36.0`(`formal/lean-toolchain` 고정, 외부 패키지 없음) + cargo. 설치가 없으면 Lean 단계는 BLOCKED이고 conformance만 `cargo test --test conformance`로 돌릴 수 있다.
- Lean이 증명하는 것: 모든 이벤트 열에서 I1~I4(도달 가능 상태 전체, 크기 제한 없음).
- Rust와의 연결(계획 결정 13, 방식 A): `lake exe gen-traces`가 도달 가능한 상태 254개 × 이벤트 12개 = trace 3,048개, 이름 있는 시나리오 15개, 로드 검사 16개를 `formal/fixtures/traces.json`에 쓴다. `tests/conformance.rs`가 이를 재생해 Rust `transition`/`valid`/`normalize`가 매 단계 Lean과 같은지 본다. `step`이 상태만의 함수이므로 Rust `transition`이 상태만의 순수 함수인 한, 이 알파벳 위 모든 길이의 이벤트 열에서 일치한다.
- 전제: `TimerState`에 비교되지 않는 숨은 필드가 없다. 스케줄·명령 원문·시각은 `store::Timer`에 두고 `transition` 입력에 넣지 않는다. 이 전제를 깨면 conformance의 덮음 논증도 깨진다.

## 실행

저장소 루트에서 한 명령(약 1분, 빌드 캐시가 있으면 수십 초):

```powershell
pwsh -NoProfile -File .claude/skills/verify-kanseito-formal/check.ps1
```

순서와 통과 기준(어느 하나라도 실패하면 `FAIL: <단계>`, exit 1):

1. `formal/`에서 `lake build` exit 0, 출력에 `sorry` 없음.
2. `formal/Kanseito/*.lean`의 모든 `theorem`에 `#print axioms` → `propext`, `Quot.sound`, `Classical.choice`만.
3. `lake exe gen-traces` 두 번 → SHA-256 동일, 그리고 `git diff --quiet -- formal/fixtures/traces.json`(커밋본과 같음).
4. `cargo test --test conformance -- --nocapture` exit 0. 출력 `conformance: inits 2 · loadChecks 16 · scenarios 15 · traces 3048 · steps 24339`로 전부 재생했음을 확인한다(모델을 바꾸면 숫자가 바뀌며, 바뀐 숫자는 새 fixture와 같아야 한다).

형식 검증 밖의 코어 동작(락 순서, 프로세스, 스케줄, 파일 IO)은 `cargo test --test core`·`--test schedule`이 다룬다. 프로젝트 DoD는 여전히 `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` 전체다.

## 이 변경이 대상인가

`git diff <sync commit>..HEAD --stat -- formal src/model.rs src/store.rs src/runner.rs tests/conformance.rs`에 무엇이든 나오면 대상이다. 특히:

- `formal/**`: 무엇이든.
- `src/model.rs`: 무엇이든.
- `src/store.rs`: `Timer::apply`, `Locked::load`(해시 재계산·`normalize`), `CommandSpec::hash`.
- `src/runner.rs`: `fire`, `recover_one`, `recover_all`, `try_run_lock` — 락 획득·해제 순서는 `formal/README.md` "2단계 락"과 같아야 한다(증명 대상이 아닌 산문 규약, 리뷰로 확인).

## 실패를 읽는 법: 실제 버그인가 모델링 오류인가

conformance 실패 메시지는 `<trace 이름> 단계 <i> 이벤트 <Event>: Rust와 Lean이 다름`과 left(Rust)/right(Lean 기대) 상태다. 해시 `h1`, `h2`는 fixture의 라벨 1, 2다.

1. **Rust만 바꿨다** → Rust 버그로 본다. 이벤트와 직전 상태를 `formal/Kanseito/Model.lean`의 `step` 해당 분기와 나란히 놓고 Rust 분기를 Lean에 맞춘다. 테스트나 fixture를 고쳐 통과시키지 않는다.
2. **의도한 동작 변경이다**(예: 재시도 횟수 정책) → Rust보다 Lean을 먼저 바꾼다: `Model.lean`의 `step`, 깨지는 정리·`example`, 계획 문장에 없던 해석은 `formal/FINDINGS.md`에 F-번호로 기록하고 사용자 결정을 받는다. 그다음 `lake exe gen-traces`로 fixture를 다시 만들고 Rust를 맞춘다. `traces.json`을 손으로 고치지 않는다.
3. **Lean 증명이 깨졌다**(`lake build` 실패) → 모델 변경이 불변식을 어긴 것이다. 정리를 약하게 고치지 말고 그 반례(Lean 오류 메시지의 목표 상태)를 "어떤 상태에서 어떤 이벤트가 오면 무엇이 깨지는가"로 옮겨 사용자에게 보고한다.
4. **fixture가 커밋본과 다름**(3단계) → `formal/`이 바뀌었는데 fixture를 다시 커밋하지 않았거나 생성이 비결정적이다. 두 SHA가 다르면 비결정성 버그, 같으면 새 fixture를 커밋한다.
5. **역직렬화 실패**(`fixture가 Rust 타입과 맞지 않음`) → 이름·JSON 표현 대응(`formal/README.md` "모델 ↔ Rust 대응표")이 어긋났다. serde `rename_all = "camelCase"` 외부 태그를 유지한다.
6. `runner::fire`의 결과(`FireResult`)와 `fire` 이력은 상태 diff가 아니라 `model::fire_record`(= `transition`의 `Event::Fire` 분기)로 정한다. 같은 결과가 연속되면 상태가 바뀌지 않으므로 conformance로는 이 부분을 잡을 수 없다 — `cargo test --test core r1_`이 담당한다.
7. 시나리오 `i1-tampered-store-fire-refused`는 일부러 `valid`가 아닌 init에서 시작한다. 그 기대 상태가 `valid`가 아닌 것은 정상이다(검증 대상은 trace의 기대 상태뿐).

I1은 이중 가드라 가드 하나만 깨뜨리면 일부 테스트만 실패한다: `Fire`의 해시 비교를 지우면 `cargo test --test core`는 통과하고(로드 검증이 변조 상태를 먼저 강등) conformance 시나리오 `i1-tampered-store-fire-refused`가 잡는다. 반대로 로드의 해시 재계산을 지우면 conformance는 통과하고 `core::i1_tampered_command_text_demoted_not_run`이 잡는다. 둘 다 돌려야 한다.

## 동기화 기록

- sync commit: `17b5f99` (seal/n2-core, 리뷰 r1 반영; 이전 `63d3d47`). 이 커밋에서 위 표의 Lean 정리 30개, `formal/fixtures/traces.json`(SHA-256 `EB5CF0BE5F2D614779A962509D68D8CC66474B64E927E056353AF6B12AB83927`), `src/model.rs`, `src/store.rs`의 `Timer::apply`·`Locked::load`·`CommandSpec::hash`, `src/model.rs`의 `fire_record`, `src/runner.rs`의 `fire`·`recover_one`·`recover_all`·`due`가 서로를 설명함을 `check.ps1` PASS와 mutant 12개(`reports\N2\r1fix-mutants\`: I1~I4 6개 + r1 수정 6개)로 확인했다.
- 대상 파일이 바뀐 커밋에서 `check.ps1`을 PASS하고, 실패 해석 1~6에 걸리는 의미 변화가 없음을 확인한 뒤에만 sync commit을 그 커밋으로 옮긴다. 확인하지 않은 변경 뒤에 맞추려면 `/maintain-formal-verification-skill`을 쓴다.

## 다루지 않는 것

- 2단계 락 규약 자체(산문, 증명 아님), 여러 타이머 사이의 상호작용, 파일 원자성, 프로세스 kill, 시각 계산(`schedule::next_due`) — 테스트와 리뷰의 몫.
- 해시 충돌과 SHA-256 자체.
- 같은 사용자 권한 프로세스의 저장 파일 직접 변조(F16, 범위 밖). 명령 원문을 바꾸고 `approved`를 그 원문의 해시로 맞춘 변조는 유효한 상태라 막지 못한다(GUI 상시 표시로 드러낸다, 결정 14).
