# seal-timer: Discovery brief + 실행 계획

Date: 2026-12-10 · Mode: build · Status: DONE (2026-12-10 사용자 승인)
Chaldea: 0.11.1 (portable, `C:\Users\tiny-kereru\.claude\skills`) · 근거: `chal-discover`, `chal-plan`

## context_start

- 작업: seal-timer discovery → plan. task/dispatch/run/round: 없음. caller: Claude Code(Opus 5.5) 코디네이터.
- 관찰: `D:\development\seal-timer` 없음(신규), 작업 컨테이너 비어 있었음. ai-memory MCP 미연결 → 과거 결정 조회 불가, 사용자 답변·현재 도구 상태만 근거.
- 읽은 근거: `D:\agent-workspace\AGENTS.md`, 컨테이너 `AGENTS.md`(Chaldea 블록 + harness 정책), `chal-plan`/`chal-discover`/`chal-context`/`chal-harness` SKILL.md, `orca --help`(automations 존재), `agy models`, `orca agent installed --json`.
- 도구: Rust 1.100 / cargo 1.100, Node 24, Lean 4.36.0 + elan/lake, crates.io: gpui-component 0.13.0, rmcp 3.13.0, interprocess 2.4.11, notify-rust 4.19.0.
- 권한: 이 문서 단계는 계획만. 구현·git init·커밋은 승인 후.

## 1. Discovery brief

### Problem
에이전트 반복 작업 스케줄러가 하네스마다 따로 있고(Orca automations, Claude Code cron/loop, Hermes) 눈에 보이지 않는다. 하네스와 무관하게 "보이는 크론잡" + 데스크톱 타이머/알람이 필요하다.

### First user and narrowest version
- 사용자: 본인 1인, 로컬 전용. 배포·원격 저장소 없음.
- 첫 시나리오: 에이전트가 CLI/MCP로 "매 10분 PP A팀 확인" 반복 타이머를 만들고, 발화 시 임의 명령(예: orca 세션에 프롬프트 전송)을 실행, 데스크톱에 상태 GIF와 실행 이력 표시. 단순 알림 타이머/알람은 그 부분집합.

### Goal and non-goals
- Goal: 여러 개의 제목 있는 타이머(countdown / interval / alarm), 발화 시 알림 + 선택적 명령 실행, CLI·MCP 조작, 상태별 GIF 표시.
- Non-goals: Claude Code/Codex 자체 hook 연동, 하네스 출력 파싱, cron 표현식, 커스텀 사운드, 배포/서명, 원격 저장소, OS 스케줄러 주 백엔드, 트레이(후속).

### Decisions (모두 사용자 승인)
1. MVP = 에이전트 주기 훅 시나리오. 이유: 기존 스케줄러 대비 차별점이 여기에 있음.
2. 훅 = 실행 가능한 임의 명령/스크립트 옵션. exit code·소요시간·stdout/stderr 끝 4KB를 이력에 기록. 이유: 하네스 무관.
3. 명령 달린 타이머는 CLI/MCP로 만들면 `pending`, **GUI에서만** 명령 전문 확인 후 승인. 명령 변경 시 재승인. CLI/MCP엔 approve 없음. 알림 전용은 즉시 활성. 이유: 에이전트도 같은 CLI를 쓰므로 생성 경로로 사람/에이전트 구분 불가; 프롬프트 인젝션 시 영구 백도어 방지.
4. 타입: countdown, interval(N분), alarm(시각 + 선택 요일).
5. 실패/타임아웃(기본 = 주기, 최대 10분) → 지수 백오프 30s/60s/120s 최대 3회 → 모두 실패 시 타이머 `paused(failed)` + 알림. 놓친 회차 건너뜀. 중첩 금지(진행 중이면 이번 회차 `skipped(overlap)`).
6. GIF: `~/.seal-timer/theme/{idle,running,fired,success,failed,pending}.gif` 로컬 폴더에서 읽음. 없으면 플레이스홀더. 저장소에 GIF 미포함(보물이 저작권).
7. Rust 단일 바이너리: GUI(gpui + gpui-component) + 스케줄러 + 로컬 IPC. CLI 서브커맨드, `seal-timer mcp`(stdio). 앱 미실행 시 CLI가 자동 실행. 저장 JSON 원자적 쓰기.
8. 러너는 상태 없는 진입점 `seal-timer fire <id>` + 타이머별 파일락. 앱 스케줄러도 이걸 호출. 이유: "지금 실행" 겸용, 나중에 launchd/작업 스케줄러에 `fire <id>`만 등록하면 durable 확장 가능(명령 원문을 OS에 두면 승인 게이트 우회).
9. 알림: OS 토스트 + GIF 창, 알람 소리 = 시스템 알림음.
10. Windows 먼저 검증. macOS는 코드 분기만, 실기 검증 전까지 BLOCKED.
11. 상태 머신은 D022에 따라 구현 전 Lean 4 모델로 불변식 증명.
12. 역할: 워커 Claude(chal-harness 정책), 리뷰어 agy `gemini-4-neon-high`. AGENTS.md에 저장됨.
13. (2026-12-10 추가) Lean → Rust 연결은 방식 A: Lean 증명 + Lean이 생성한 시나리오 파일을 Rust conformance 테스트가 재생. 이유: 새 도구 없이 Windows에서 동작, Lean 없이도 `cargo test` 실행, Rust가 명세에서 벗어나면 테스트 실패. 기각: Aeneas/hax 직접 증명(지원 Rust 부분집합·설치·Windows 불확실, 1인 타이머엔 과함), Lean↔Rust FFI(Lean은 windows-gnu, Rust는 MSVC). 선택 확장: 무작위 비교 테스트는 DoD 밖 선택 검사.

### Rejected approaches
- 데몬 + GUI 분리: 1인 로컬엔 바이너리·자동시작 등록 증가 대비 이득 작음.
- OS 스케줄러 주 백엔드: 대상이 launchd + Windows 작업 스케줄러(systemd는 리눅스, 대상 아님)로 백엔드 2종, 작업 스케줄러 1분 최소·콘솔 깜빡임, 카운트다운/표시는 앱 필요.
- B 수직 슬라이스: 상태 머신이 UI 뒤에 붙어 Lean 모델과 어긋날 위험.
- allowlist / 무승인: 허용 도구 인자로도 위험, 무승인은 백도어 수용.

### Risks
- GPUI Windows에서 GIF 재생, 창 닫힘 후 상주, 토스트 동작 미확인 → N3 스파이크로 조기 확인.
- 트레이: gpui-component에 없음, `tray-icon`은 macOS 메인 스레드 이벤트 루프 요구 → GPUI와 충돌 가능. 후속.
- notify-rust 설명은 linux/bsd/mac만 명시 → Windows 토스트 지원 N3에서 확인, 안 되면 대체 크레이트.
- 앱 강제 종료 시 타이머 정지 → 로그인 자동시작(N7), durable OS 등록(후속 N9).
- GIF 상시 애니메이션은 창이 보일 때 지속 리페인트(유휴 CPU). 성능 요구는 없음, N5에서 관찰만.

## 2. 경로·권한

| 항목 | 값 |
|---|---|
| 원본 | `D:\development\seal-timer` (신규 `git init`, 기본 브랜치 `main`, remote 없음) |
| worktree | `D:\agent-workspace\workspaces\seal-timer\worktrees\<node>` (브랜치 `seal/<node>`) |
| 보고·증거 | `D:\agent-workspace\workspaces\seal-timer\reports\<node>\` |
| 사용자 데이터 | `%USERPROFILE%\.seal-timer\` (테스트는 `SEAL_TIMER_HOME` 환경변수로 임시 폴더) |
| commit | 각 worktree에서 DoD 통과 후 허용 |
| 로컬 merge | 독립 리뷰 PASS + 같은 revision 검증 후 원본 `main`에 (워크스페이스 기본 절차) |
| remote 생성·push·PR | 없음 (사용자: 로컬 전용) |
| 설치 | 크레이트 의존성 추가만. MCP를 하네스 설정에 등록·자동시작 레지스트리 쓰기는 사용자 별도 승인 |

공통 DoD(모든 Rust 노드, cwd = 해당 worktree): `cargo fmt --check` 0, `cargo clippy --all-targets -- -D warnings` 0, `cargo test` 0.
리뷰: 노드마다 agy `gemini-4-neon-high` 읽기 전용, 최대 3라운드. N2·N4·N6은 `chal-security-review` 포함(명령 실행·IPC·MCP 신뢰 경계).

## 3. 노드

### N0 부트스트랩 — coordinator, worker light
- 작업: `D:\development\seal-timer` git init, 단일 crate(`seal-timer` bin), `.gitignore`(`target/`), 프로젝트 `AGENTS.md`(공통 계약 `D:\agent-workspace\AGENTS.md` 필독 명시 + 위 경로·DoD·권한, Chaldea/harness 블록 이관), 이 문서를 `docs/`에 커밋. Orca repo 등록 + `orca repo set --repo id:<repoId> --external-worktree-visibility show --json`.
- DoD: `cargo build` 0; `git -C D:\development\seal-timer log --oneline` 1커밋; `git worktree list --porcelain`와 `worktrees\` 폴더 대조 일치; Orca 목록에 repo 확인.
- Lean: not applicable — 스캐폴딩.

### N1a Lean 명세 + 시나리오 생성 — worker hard (선행: N0)
- 경로: `formal/` (lake 프로젝트), `.gitattributes`(`* text=auto eol=lf`, Windows autocrlf로 fixture 바이트가 바뀌는 것 방지).
- 모델: 상태 `Pending | Active | Running | Retrying n | Paused`, 이벤트 `approve h | editCommand h | due | start | exit ok/fail/timeout | retryDue | pause | resume`. `step : State → Event → State`는 실행 가능한 total 함수. 허용되지 않은 이벤트는 상태를 바꾸지 않는다.
- 증명할 불변식: I1 `start`는 `approved_hash = command_hash`일 때만; I2 타이머당 Running 최대 1(중첩 금지, due 시 Running이면 skipped); I3 연속 실패 재시도 ≤ 3 후 Paused; I4 `editCommand`는 항상 Pending으로.
- 시나리오: `lake exe gen-traces`가 깊이 k(기본 6)까지 모든 이벤트 열을 `formal/fixtures/traces.json`으로 결정적으로 생성(각 단계 이벤트와 기대 상태). Rust 쪽 conformance 테스트의 정답지.
- 형식화 중 문장 명세에 없던 결정이 필요하면 임의로 정하지 말고 `formal/FINDINGS.md`에 F-번호로 기록(모델이 택한 해석 + 대안).
- DoD: `lake build` 0, `sorry` 경고 0; `#print axioms`가 표준 공리(`propext`, `Quot.sound`, `Classical.choice`)만; 비공허성 = 성공 경로 `example` + 불변식마다 가드를 하나 깨뜨린 mutant가 증명 실패(로그 `reports\N1a\`); `gen-traces` 두 번 실행 결과 바이트 동일.

### N1b 명세 검수 + 사용자 결정 — reviewer, 사용자 (선행: N1a)
- 검수 관점: 정리(theorem) 문장이 I1~I4 문장 의도와 일치하는지, 모델 이벤트가 코드 동작(시간, kill, 재시작)을 빠짐없이 덮는지, 모델의 한 단계가 Rust에서 한 잠금 구간 안의 원자적 동작으로 구현 가능한지, mutant가 실제로 의미 있는지. N0 계약 문서(`AGENTS.md`, 이 계획)도 함께 검토.
- `FINDINGS.md`의 각 항목은 사용자가 결정. 결정 전 N2 착수 금지.
- 통과: 리뷰 최종 PASS + 사용자 결정 기록 → 원본 `main` 로컬 merge.

### N2 코어 — worker hard (선행: N1)
- 파일: `src/model.rs`, `src/store.rs`(임시파일 쓰기 → rename), `src/schedule.rs`(`next_due(timer, now)` 순수 함수, 놓친 회차 건너뜀, 로컬 시각·요일), `src/runner.rs`(`fire(id)`: 로드 → 승인 해시 확인 → `std::fs::File::try_lock` 타이머별 락 → `cmd /C`(Windows) / `sh -c`(mac) → 타임아웃 kill → 기록 → 백오프/일시정지). 전이는 Lean 모델과 1:1인 `transition()` 하나.
- 의존성 후보: `serde`/`serde_json`, `jiff`(로컬 시각·요일). 그 외 추가는 근거 기록.
- DoD: 공통 DoD + 테스트 필수 목록: interval/alarm 요일/countdown의 next_due(가짜 시계), 놓친 회차 건너뜀, pending 명령 `fire` 거부, 명령 변경 후 재승인 필요, 동시 `fire` 두 번 → 하나 skipped(overlap), `exit 1` 명령 → 30/60/120s 백오프 3회 후 paused(시간 주입), 타임아웃 kill, 출력 4KB 절단.
- Lean: N1a 불변식의 구현 대응을 테스트 이름에 I1~I4로 표기. `transition()`의 상태·이벤트 이름은 Lean `step`과 1:1.
- Conformance: `tests/conformance.rs`가 `formal/fixtures/traces.json`을 재생해 모든 단계 상태가 Lean 기대값과 같아야 통과(Lean 없이 `cargo test`로 실행). Rust 가드 하나(I1~I4 중)를 일부러 깨뜨리면 conformance가 실패함을 보인 로그를 `reports\N2\`에 보존.
- 완료 후: `create-formal-verification-skill` 방식으로 프로젝트 로컬 스킬 `verify-seal-formal`(대상 파일, 실행 명령, sync commit) 생성. `formal/` 또는 `transition()` 변경 시 fixture 재생성·재검사 필수.

### N3 GPUI 스파이크 — worker standard (선행: N0, N1·N2와 병렬)
- 목표: GO/NO-GO 판정. `gpui-component 0.13` + 해당 gpui 버전으로 Windows에서 (a) 테마 폴더 GIF를 `img().id()`로 재생, (b) 창 닫기 후 프로세스 상주·재호출 시 창 복귀, (c) OS 토스트(notify-rust Windows 확인, 불가 시 대체).
- DoD: `cargo build --release` 0; 실제 실행 증거: GIF 재생 스크린샷/녹화, 창 닫은 뒤 `Get-Process seal-timer` 존재, 토스트 스크린샷 → `reports\N3\`. 어느 하나 실패면 NO-GO 사유와 대안을 보고하고 N5 착수 전 사용자 결정.
- Lean: not applicable — UI 가능성 확인.

### N4 IPC + CLI — worker standard (선행: N2)
- `interprocess` 로컬 소켓(이름에 사용자명 포함) + JSON 라인 프로토콜. `clap` 서브커맨드: `add`(--title, --in/--every/--at [--days], --cmd, --cwd, --timeout), `list`, `show`, `rm`, `pause`, `resume`, `fire`, `runs`. `approve` 없음. `fire`는 앱 없이도 러너 직접 실행. 소켓 없으면 GUI 프로세스 분리 실행 후 재시도.
- DoD: 공통 DoD + 통합 테스트(임시 소켓 이름·`SEAL_TIMER_HOME`): 명령 타이머 `add` → pending 응답, pending `fire` → 비0 exit와 명확한 메시지, 알림 전용 `add` → active, `list --json` 스키마 고정.

### N5 GUI — worker hard (선행: N3 GO, N4)
- 타이머 목록(제목·남은 시간·상태 GIF), 추가/편집 폼, 승인 대화상자(명령·cwd·타임아웃 전문 + 승인/거부), 실행 이력, 발화 팝업(GIF + 닫기). 창 닫기 = 숨김, 상주.
- DoD: 공통 DoD + Windows 실제 시나리오(증거 `reports\N5\`):
  1. `seal-timer add --title "PP A팀" --every 1m --cmd "echo hi"` → GUI에 pending + pending GIF → GUI 승인 → 1분 내 실행, 이력 exit 0, success GIF.
  2. `--cmd "exit 1"` → 백오프 3회 → paused + 토스트 + failed GIF.
  3. `--in 10s` 알림 전용 → 토스트 + fired GIF.
  4. `--at <지금+1분>` 알람 → 발화.
  5. 창 닫은 상태에서 시나리오 3 → 토스트 발생.

### N6 MCP — worker standard (선행: N4)
- `seal-timer mcp` stdio(`rmcp`): `timer_add`, `timer_list`, `timer_show`, `timer_remove`, `timer_pause`, `timer_resume`, `timer_fire_now`, `timer_runs`. approve 도구 없음. 내부는 N4 IPC 재사용.
- DoD: 공통 DoD + 통합 테스트: 프로세스 spawn → `initialize` → `tools/list`에 approve 부재 확인 → `tools/call timer_add`(명령 포함) → pending.
- 하네스 등록(`claude mcp add` 등)은 사용자 별도 승인 후 수동 단계로 안내만.

### N7 자동시작 — worker light (선행: N5)
- `seal-timer autostart on|off|status`: Windows `HKCU\...\Run` 값, macOS LaunchAgent plist(코드만). 사용자가 명령을 실행할 때만 기록.
- DoD: 공통 DoD + Windows에서 on → 레지스트리 값 확인 → off → 제거 확인(`reg query`).

### N8 macOS 검증 — BLOCKED
- 맥 접근 수단 없음. 맥 확보 시 `cargo build`, N5 시나리오 재실행.

### N9 durable OS 등록 — 범위 밖(후속 선택)
- launchd / Windows 작업 스케줄러에 `seal-timer fire <id>`만 등록. 필요해질 때 별도 승인.

### 의존성
```
N0 ─┬─ N1a ── N1b ── N2 ── N4 ─┬─ N5 ── N7
    │                          └─ N6
    └─ N3 ─────────────────────────┘(N5 선행)
N8 BLOCKED · N9 out of scope
```
병렬: N3는 N1a·N1b·N2와 동시 진행 가능(N3는 `src/ui/`, `Cargo.toml` UI 의존성만). 통합 소유자: 코디네이터(`Cargo.toml`, `src/main.rs` 충돌 직렬화).

## 4. Testing / Risk / How to revert

- Testing: 노드별 DoD 명령을 해당 worktree head에서 실행, exit code·출력은 `reports\<node>\`. 미검증 범위: macOS 전체(N8), 트레이, 장시간(수일) 상주 안정성.
- Risk: 최대 신뢰 경계는 명령 실행(N2)과 IPC/MCP 진입(N4/N6). 로컬 소켓은 같은 사용자의 모든 프로세스가 접근 가능하므로 실제 통제는 GUI 승인 게이트 + 승인 해시. 승인 해시 우회 테스트는 security review 필수 항목. 사용자 승인 필요: 로컬 merge 외 외부 반영 없음, MCP 하네스 등록, 자동시작 on.
- How to revert: 원본 `main`에서 해당 노드 merge 커밋 `git revert -m 1 <sha>`(코디네이터, 리뷰 FAIL·회귀 발견 시), `cargo test` 재실행으로 확인. 사용자 데이터 `~/.seal-timer`는 revert 영향 없음. 자동시작은 `seal-timer autostart off`.
- Performance: not applicable — 성능 요구 없음. GIF 리페인트 CPU는 N5에서 관찰만.

## context_end
- 결과: discovery 결정 13개, 노드 N0~N9(N1→N1a·N1b 분할), harness 정책 저장(`AGENTS.md`).
- 미해결: N3 GO/NO-GO, macOS 수단.
- 다음 행동: N0 완료(a085ffc). N1a·N3 병렬 dispatch.
