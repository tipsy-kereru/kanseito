# kanseito: Discovery brief + 실행 계획

Date: 2026-12-10 · Mode: build · Status: DONE (2026-12-10 사용자 승인)
Chaldea: 0.11.1 (portable, `%USERPROFILE%\.claude\skills`) · 근거: `chal-discover`, `chal-plan`

## context_start

- 작업: kanseito discovery → plan. task/dispatch/run/round: 없음. caller: Claude Code(Opus 5.5) 코디네이터.
- 관찰: `kanseito` 원본 저장소 없음(신규), 작업 컨테이너 비어 있었음. ai-memory MCP 미연결 → 과거 결정 조회 불가, 사용자 답변·현재 도구 상태만 근거.
- 읽은 근거: 워크스페이스 루트 `AGENTS.md`, 컨테이너 `AGENTS.md`(Chaldea 블록 + harness 정책), `chal-plan`/`chal-discover`/`chal-context`/`chal-harness` SKILL.md, `orca --help`(automations 존재), `agy models`, `orca agent installed --json`.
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
3. 명령 달린 타이머는 CLI/MCP로 만들면 `pending`, **GUI에서만** 명령 전문 확인 후 승인. 명령 변경 시 재승인. CLI/MCP엔 approve 없음. 알림 전용은 즉시 활성. 이유: 에이전트도 같은 CLI를 쓰므로 생성 경로로 사람/에이전트 구분 불가; 프롬프트 인젝션 시 영구 백도어 방지. 보호 범위(결정 14, F16): 공식 CLI/MCP 경로로는 GUI 승인 없이 명령이 활성화되지 않는다. 같은 사용자 권한 프로세스의 저장 파일 직접 변조는 OS 권한 경계 밖이며(DPAPI+HMAC도 같은 사용자 프로세스는 못 막음), GUI가 승인된 모든 명령의 전문·cwd·타임아웃·승인 시각을 항상 보여 변조를 드러낸다.
4. 타입: countdown, interval(N분), alarm(시각 + 선택 요일).
5. 실패/타임아웃(기본 = 주기, 최대 10분) → 지수 백오프 30s/60s/120s 최대 3회 → 모두 실패 시 타이머 `paused(failed)` + 알림. 놓친 회차 건너뜀. 중첩 금지(진행 중이면 이번 회차 `skipped(overlap)`).
6. GIF: `~/.kanseito/theme/{idle,running,fired,success,failed,pending}.gif` 로컬 폴더에서 읽음. 없으면 플레이스홀더. 저장소에 GIF 미포함(보물이 저작권).
7. Rust 단일 바이너리: GUI(gpui + gpui-component) + 스케줄러 + 로컬 IPC. CLI 서브커맨드, `kanseito mcp`(stdio). 앱 미실행 시 CLI가 자동 실행. 저장 JSON 원자적 쓰기.
8. 러너는 상태 없는 진입점 `kanseito fire <id>` + 타이머별 파일락(store 락과의 2단계 락 규약은 N2). 앱 스케줄러도 이걸 호출. 이유: "지금 실행" 겸용, 나중에 launchd/작업 스케줄러에 `fire <id>`만 등록하면 durable 확장 가능(명령 원문을 OS에 두면 승인 게이트 우회).
9. 알림: OS 토스트 + GIF 창, 알람 소리 = 시스템 알림음.
10. Windows 먼저 검증. macOS는 코드 분기만, 실기 검증 전까지 BLOCKED.
11. 상태 머신은 D022에 따라 구현 전 Lean 4 모델로 불변식 증명.
12. 역할: 워커 Claude(chal-harness 정책), 리뷰어 agy `gemini-4-neon-high`. AGENTS.md에 저장됨.
13. (2026-12-10 추가) Lean → Rust 연결은 방식 A: Lean 증명 + Lean이 생성한 시나리오 파일을 Rust conformance 테스트가 재생. 이유: 새 도구 없이 Windows에서 동작, Lean 없이도 `cargo test` 실행, Rust가 명세에서 벗어나면 테스트 실패. 기각: Aeneas/hax 직접 증명(지원 Rust 부분집합·설치·Windows 불확실, 1인 타이머엔 과함), Lean↔Rust FFI(Lean은 windows-gnu, Rust는 MSVC). 선택 확장: 무작위 비교 테스트는 DoD 밖 선택 검사.
14. (2026-12-10 추가, N1b 사용자 결정) `formal/FINDINGS.md` F1~F15·F17은 모델 해석대로 확정. F16은 한계 문서화 + GUI 노출: 보호 범위는 공식 CLI/MCP 경로, 저장 파일 직접 변조는 범위 밖, GUI가 승인된 모든 명령의 전문·cwd·타임아웃·승인 시각을 항상 표시(N5 DoD), `fire`의 해시 재확인 유지. 근거: `reports\N1a\user-decisions.md`. F18~F21(N1b r1에서 추가)과 F2 재확인도 모델 해석대로 확정(2026-12-10, 같은 파일 "추가 결정"; F21은 리뷰가 결함을 입증하면 재논의). 이로써 F1~F21 전부 사용자 확정.
15. (2026-12-10 추가, N4 구조 결정, 사용자 확정) 결정 7 수정: CLI(이후 MCP)는 앱 IPC 서버를 거치지 않고 저장소를 직접(store 락) 읽고 쓴다. 앱은 1초 주기로 저장소를 읽어 스케줄한다. 앱 미실행 시 CLI가 앱을 숨김(`--hidden`) 상태로 자동 실행하는 것은 유지. 명령을 받는 IPC 서버는 만들지 않으며 N3 단일 인스턴스 소켓은 "창 보이기" 신호 하나만 받는다(소켓 이름 = 데이터 폴더 경로 해시, 연결 수·줄 길이·읽기 시간 제한). 근거: `reports\N1a\user-decisions.md` "N4 구조 결정". F22는 "missed 완료"로 사용자 확정(`formal/FINDINGS.md`).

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
| 원본 | `<저장소 루트>\kanseito` (신규 `git init`, 기본 브랜치 `main`, remote 없음) |
| worktree | `<작업 컨테이너>\worktrees\<node>` (브랜치 `seal/<node>`) |
| 보고·증거 | `<작업 컨테이너>\reports\<node>\` |
| 사용자 데이터 | `%USERPROFILE%\.kanseito\` (테스트는 `KANSEITO_HOME` 환경변수로 임시 폴더) |
| commit | 각 worktree에서 DoD 통과 후 허용 |
| 로컬 merge | 독립 리뷰 PASS + 같은 revision 검증 후 원본 `main`에 (워크스페이스 기본 절차) |
| remote 생성·push·PR | 없음 (사용자: 로컬 전용) |
| 설치 | 크레이트 의존성 추가만. MCP를 하네스 설정에 등록·자동시작 레지스트리 쓰기는 사용자 별도 승인 |

공통 DoD(모든 Rust 노드, cwd = 해당 worktree): `cargo fmt --check` 0, `cargo clippy --all-targets -- -D warnings` 0, `cargo test` 0.
리뷰: 노드마다 agy `gemini-4-neon-high` 읽기 전용, 최대 3라운드. N2·N4·N6은 `chal-security-review` 포함(명령 실행·IPC·MCP 신뢰 경계).

## 3. 노드

### N0 부트스트랩 — coordinator, worker light
- 작업: 원본 저장소에서 `git init`, 단일 crate(`kanseito` bin), `.gitignore`(`target/`), 프로젝트 `AGENTS.md`(워크스페이스 루트 `AGENTS.md` 필독 명시 + 위 경로·DoD·권한, Chaldea/harness 블록 이관), 이 문서를 `docs/`에 커밋. Orca repo 등록 + `orca repo set --repo id:<repoId> --external-worktree-visibility show --json`.
- DoD: `cargo build` 0; 원본에서 `git log --oneline` 1커밋; `git worktree list --porcelain`와 `worktrees\` 폴더 대조 일치; Orca 목록에 repo 확인.
- Lean: not applicable — 스캐폴딩.

### N1a Lean 명세 + 시나리오 생성 — worker hard (선행: N0)
- 경로: `formal/` (lake 프로젝트), `.gitattributes`(`* text=auto eol=lf`, Windows autocrlf로 fixture 바이트가 바뀌는 것 방지).
- 모델: 상태 `Pending | Active | Running | Retrying n | Paused`, 이벤트 `approve h | editCommand h | fire | exit ok/fail/timeout | recover | retryDue | pause | resume`(N1b r1에서 `due`·`start`를 `fire <id>`와 1:1인 `fire`로 통합, 크래시 복구 `recover` 추가). `step : State → Event → State`는 실행 가능한 total 함수. 허용되지 않은 이벤트는 상태를 바꾸지 않는다.
- 증명할 불변식: I1 실행(`fire`)은 `approved_hash = command_hash`일 때만; I2 타이머당 Running 최대 1(중첩 금지, fire 시 실행 중이면 skipped); I3 연속 실패 재시도 ≤ 3 후 Paused; I4 `editCommand`는 항상 Pending으로.
- 시나리오: `lake exe gen-traces`가 `formal/fixtures/traces.json`을 결정적으로 생성(각 단계 이벤트와 기대 상태). Rust 쪽 conformance 테스트의 정답지. 깊이 k 전수 열거(깊이 6이면 약 600만 trace, 5MB 초과) 대신 상태로 몫을 취한 BFS로 모든 도달 가능 (상태, 이벤트) 쌍을 덮는다: N1b r1 수정 기준 도달 가능 상태 254개 × 이벤트 12개 = trace 3,048개(최단 경로 최대 14), 이름 있는 시나리오 15개, 로드 검사 16개, 약 3.6MB. 근거는 `formal/README.md`.
- 형식화 중 문장 명세에 없던 결정이 필요하면 임의로 정하지 말고 `formal/FINDINGS.md`에 F-번호로 기록(모델이 택한 해석 + 대안).
- DoD: `lake build` 0, `sorry` 경고 0; `#print axioms`가 표준 공리(`propext`, `Quot.sound`, `Classical.choice`)만; 비공허성 = 성공 경로 `example` + 불변식마다 가드를 하나 깨뜨린 mutant가 증명 실패(로그 `reports\N1a\`); `gen-traces` 두 번 실행 결과 바이트 동일.

### N1b 명세 검수 + 사용자 결정 — reviewer, 사용자 (선행: N1a)
- 검수 관점: 정리(theorem) 문장이 I1~I4 문장 의도와 일치하는지, 모델 이벤트가 코드 동작(시간, kill, 재시작)을 빠짐없이 덮는지, 모델의 한 단계가 Rust에서 한 잠금 구간 안의 원자적 동작으로 구현 가능한지, mutant가 실제로 의미 있는지. N0 계약 문서(`AGENTS.md`, 이 계획)도 함께 검토.
- `FINDINGS.md`의 각 항목은 사용자가 결정. 결정 전 N2 착수 금지.
- 통과: 리뷰 최종 PASS + 사용자 결정 기록 → 원본 `main` 로컬 merge.

### N2 코어 — worker hard (선행: N1a·N1b)
- 파일: `src/model.rs`, `src/store.rs`(임시파일 쓰기 → rename), `src/schedule.rs`(`next_due(timer, now)` 순수 함수, 놓친 회차 건너뜀, 로컬 시각·요일), `src/runner.rs`(`fire(id)`, 아래 2단계 락 규약, `cmd /C`(Windows) / `sh -c`(mac), 타임아웃 kill). 전이는 Lean 모델과 1:1인 `transition()` 하나. 로드할 때마다 `Inv` 검사(`valid`), 위반이면 Pending(명령)/Active(알림 전용)로 강등하고 `running := 0`, 이력에 기록(`formal/README.md`).
- 2단계 락(N1b r1, `formal/README.md`·FINDINGS F21): 짧은 store 락이 모든 `load → transition → atomic save`를 직렬화한다(Lean `step` 1회 = store 락 1구간). `fire` 순서: `lock(store)` → 로드·정규화 → 타이머별 run 락 `try_lock` 1회(실패하면 실행하지 않음) → `running > 0`이면 같은 락으로 `recover` → `transition(fire)`(승인 해시 검증) → `(cmd, cwd, timeout)` 스냅샷 → 저장 → `unlock(store)` → 스냅샷으로 spawn(재로드 금지; spawn 실패는 `exit fail`) → 종료·타임아웃 후 `lock(store)` → 재로드 → `transition(exit)` → 저장 → run 락 명시적 해제 → `unlock(store)`. run 락 획득·해제는 store 락 구간 안에 둔다(F21, 사용자 확정).
- 의존성 후보: `serde`/`serde_json`, `jiff`(로컬 시각·요일). 그 외 추가는 근거 기록.
- DoD: 공통 DoD + 테스트 필수 목록: interval/alarm 요일/countdown의 next_due(가짜 시계), 놓친 회차 건너뜀, pending 명령 `fire` 거부, 명령 변경 후 재승인 필요, 동시 `fire` 두 번 → 하나 skipped(overlap), run 락이 빈 `running > 0` → `recover`(lost, 실패로 셈), 손상된 저장 상태 로드 → 강등, `exit 1` 명령 → 30/60/120s 백오프 3회 후 paused(시간 주입), 타임아웃 kill, 출력 4KB 절단.
- Lean: N1a 불변식의 구현 대응을 테스트 이름에 I1~I4로 표기. `transition()`의 상태·이벤트 이름은 Lean `step`과 1:1.
- Conformance: `tests/conformance.rs`가 `formal/fixtures/traces.json`을 재생해 모든 단계 상태가 Lean 기대값과 같아야 통과(Lean 없이 `cargo test`로 실행). Rust 가드 하나(I1~I4 중)를 일부러 깨뜨리면 conformance가 실패함을 보인 로그를 `reports\N2\`에 보존.
- 구현 규약(N2에서 정함, 모델 밖): 데이터 폴더 = `timers.json`(임시 파일 → rename) + 별도 store 락 `store.lock` + run 락 `run/<id>.lock` + 이력 `history.jsonl`. 로드는 명령 해시를 저장된 명령 원문에서 다시 계산한 뒤 `valid`/`normalize`(원문만 바뀐 변조도 강등). 놓친 회차: 지난 회차가 여럿이면 가장 최근 하나만 한 번 늦게 발화하고 나머지는 버린다(`Timer.last_due`). countdown·요일 없는 alarm은 한 번 발화 후 `next_due == None`(F14). alarm은 로컬 시각, DST 틈은 뒤로·겹침은 앞쪽(jiff compatible), interval은 절대 초. 타임아웃 1..=600초 검증, 타임아웃 kill은 프로세스 트리(Windows `taskkill /T /F`). `cwd` 없음 = 데이터 폴더. `approve`는 코어 API `Store::approve`뿐(결정 3). (리뷰 r1) `fire` 결과는 상태 diff가 아니라 전이 분기(`model::fire_record`)로 정하고 같은 결과가 연속돼도 매번 이력에 남긴다. 스케줄러는 Pending·Paused를 발화하지 않고 회차도 소비하지 않으며, 승인·재개 때 다시 잡는다(F22, 사용자 결정 대기: 권장 해석으로 구현). 무효 스케줄은 패닉 없이 회차 없음, 로드 시 돌던 타이머는 일시정지 + 이력. 타이머 id는 `next_id` 카운터로 재사용하지 않는다.
- 완료 후: `create-formal-verification-skill` 방식으로 프로젝트 로컬 스킬 `verify-kanseito-formal`(대상 파일, 실행 명령, sync commit) 생성. `formal/` 또는 `transition()` 변경 시 fixture 재생성·재검사 필수.

### N3 GPUI 스파이크 — worker standard (선행: N0, N1a·N1b·N2와 병렬)
- 목표: GO/NO-GO 판정. `gpui-component 0.13` + 해당 gpui 버전으로 Windows에서 (a) 테마 폴더 GIF를 `img().id()`로 재생, (b) 창 닫기 후 프로세스 상주·재호출 시 창 복귀, (c) OS 토스트(notify-rust Windows 확인, 불가 시 대체).
- DoD: `cargo build --release` 0; 실제 실행 증거: GIF 재생 스크린샷/녹화, 창 닫은 뒤 `Get-Process kanseito` 존재, 토스트 스크린샷 → `reports\N3\`. 어느 하나 실패면 NO-GO 사유와 대안을 보고하고 N5 착수 전 사용자 결정.
- Lean: not applicable — UI 가능성 확인.

### N4 CLI + 앱 스케줄러 — worker standard (선행: N2) · 결정 15로 IPC 서버 없음
- `clap` 서브커맨드(같은 바이너리, 인자 없으면 앱): `add`(--title, --in/--every/--at [--days], --cmd [--cwd --timeout], --json), `list`, `show`, `rm`, `pause`, `resume`, `fire`, `runs`(--json, --limit). `approve`·명령 편집 없음(rm + add). CLI는 저장소를 직접(store 락) 다루고 `fire`는 앱 없이도 러너를 직접 실행. exit code: 0 성공 · 1 입력 오류 · 2 상태 때문에 거부(Pending·Paused `fire` 등) · 3 내부 오류. 입력 검증: 기간 1초..365일, `--cwd`는 존재하는 디렉터리의 절대 경로로 정규화, `--timeout` 기본 = 주기(최대 10분), 제목 200자·명령 8000자.
- 앱: 시작 시 `runner::recover_all`, 1초마다 `runner::due` → id마다 별도 스레드 `runner::fire`. Notified·paused(failed)·missed(다른 프로세스가 남긴 이력을 오프셋으로 추적)는 토스트 1회. `--hidden`은 창 없이 상주. 쓰기 명령(add/rm/pause/resume) 뒤 앱이 안 떠 있으면(소켓 연결 probe) `--hidden`으로 분리 실행(`KANSEITO_NO_LAUNCH`로 끔).
- N3 이월 반영: 단일 인스턴스 소켓 이름 = `KANSEITO_HOME` 정규화 경로의 SHA-256 앞 8바이트, 동시 연결 8개·줄 16바이트·읽기 500ms 제한. N2 이월: `Store::history`는 store 락을 쥐고 읽는다.
- DoD: 공통 DoD + 통합 테스트(임시 `KANSEITO_HOME`, `KANSEITO_NO_LAUNCH=1`): 명령 타이머 `add` → pending, pending `fire` → exit 2와 "GUI에서 승인 필요", 알림 전용 `add` → active, `list --json` 스키마 고정, 잘못된 기간·cwd → exit 1, 코어 API로 승인한 뒤 CLI `fire` → `runs --json`에 exit·출력, `rm` 후 `show` → 없음, `pause`/`resume`. Windows release E2E(`reports\N4\`).

### N5 GUI — worker hard (선행: N3 GO, N4)
- 타이머 목록(제목·남은 시간·상태 GIF), 추가/편집 폼, 승인 대화상자(명령·cwd·타임아웃 전문 + 승인/거부; 거부 동작은 FINDINGS F20), 승인된 모든 명령의 전문·cwd·타임아웃·승인 시각 상시 표시(결정 14), 실행 이력, 발화 팝업(GIF + 닫기). 창 닫기 = 숨김, 상주.
- DoD: 공통 DoD + Windows 실제 시나리오(증거 `reports\N5\`):
  1. `kanseito add --title "PP A팀" --every 1m --cmd "echo hi"` → GUI에 pending + pending GIF → GUI 승인 → 1분 내 실행, 이력 exit 0, success GIF.
  2. `--cmd "exit 1"` → 백오프 3회 → paused + 토스트 + failed GIF.
  3. `--in 10s` 알림 전용 → 토스트 + fired GIF.
  4. `--at <지금+1분>` 알람 → 발화.
  5. 창 닫은 상태에서 시나리오 3 → 토스트 발생.
  6. 승인된 명령 타이머마다 명령 전문·cwd·타임아웃·승인 시각이 목록 또는 상세 화면에 항상 보임(결정 14, F16).
- 구현 규약(N5에서 정함): 창은 저장소를 0.5초마다 백그라운드에서 다시 읽는다(결정 15, IPC 없음). 데이터·테마 폴더는 시작 시 한 번 정하고 GIF 존재는 박자마다 확인, 없으면 상태 이름 플레이스홀더. 상태 GIF는 `phase` 우선(F17): pending→pending, running→running, retrying·paused(failed)→failed, paused(user)→idle, active는 `last`(success→success, notified→fired, failed·timedOut·lost→failed, 그 외 idle). 단발 완료(F14)는 "완료", 회차가 소비됐는데 `last`가 없으면 "완료(missed)"(F22, 이력 조회 없는 근사). 명령 전문·cwd·타임아웃·승인 시각은 목록 행에 줄임 없이 항상 표시(결정 14). 승인 대화상자는 연 시점의 명령에서 해시를 만들어 `Store::approve`에 넘기고, 그 뒤 바뀌었으면 승인 실패 안내(F12). 거부 = 확인 후 삭제(F20). 편집은 명령·cwd·타임아웃만(`Store::set_command` = editCommand, 같은 내용이어도 재승인 F9, 일시정지 해제 안내 F10, 빈 명령 불가 F11); 제목·일정 변경은 저장소 API가 없어 삭제 후 재추가. 알림: 토스트(창 숨김 중에도) + 알림 전용 발화·실패 일시정지는 GIF 팝업 창(닫기). 시작 복구(`recover_all`)로 paused(failed)가 되면 토스트·팝업(N4-R1 이월). 창 닫기 = 숨김, "종료" 버튼 = 프로세스 종료. 토스트 발신자는 notify-rust 기본(Windows PowerShell): kanseito AUMID는 시작 메뉴 바로가기·HKCU 등록이 필요해 사용자 승인 대상(N7과 함께). `image`는 숨은 CLI `gen-gif`(`src/cli.rs`, N6 소유)가 쓰고 gpui의 기존 의존성이라 일반 의존성으로 유지.

### N6 MCP — worker standard (선행: N4)
- `kanseito mcp` stdio(`rmcp`): `timer_add`, `timer_list`, `timer_show`, `timer_remove`, `timer_pause`, `timer_resume`, `timer_fire_now`, `timer_runs`. approve 도구 없음. 내부는 N4처럼 저장소를 직접 사용(결정 15, IPC 없음).
- DoD: 공통 DoD + 통합 테스트: 프로세스 spawn → `initialize` → `tools/list`에 approve 부재 확인 → `tools/call timer_add`(명령 포함) → pending.
- 하네스 등록(`claude mcp add` 등)은 사용자 별도 승인 후 수동 단계로 안내만.
- 구현(N6): `rmcp 3.13.0`(crates.io 최신 안정판, `server`+`transport-io`, stdio 서버·`#[tool]` 매크로 제공). 도구는 `cli::svc_*` 공용 동작만 호출해 입력 검증·상태 거부·`--json` 스키마를 CLI와 공유한다. 오류는 `isError` 결과 `{"error":{"kind":"input|state|internal"}}`(CLI exit 1·2·3). approve·명령 편집 도구 없음. N4 minor 5건(days=[0] underflow, rm 존재확인·삭제 한 락 구간, pause/resume 결과로 판정, 완료 라벨, 숨김 앱 cwd=데이터 폴더, 카운트다운 기본 타임아웃=최대치 — 결정 5의 "기본 = 주기"는 반복 타입에만 해당하는 것으로 해석)을 함께 수정.

### N7 자동시작 — worker light (선행: N5)
- `kanseito autostart on|off|status`: Windows `HKCU\...\Run` 값, macOS LaunchAgent plist(코드만). 사용자가 명령을 실행할 때만 기록.
- DoD: 공통 DoD + Windows에서 on → 레지스트리 값 확인 → off → 제거 확인(`reg query`).

### N8 macOS 검증 — BLOCKED
- 맥 접근 수단 없음. 맥 확보 시 `cargo build`, N5 시나리오 재실행.

### N9 durable OS 등록 — 범위 밖(후속 선택)
- launchd / Windows 작업 스케줄러에 `kanseito fire <id>`만 등록. 필요해질 때 별도 승인.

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
- Risk: 최대 신뢰 경계는 명령 실행(N2)과 IPC/MCP 진입(N4/N6). 로컬 소켓은 같은 사용자의 모든 프로세스가 접근 가능하므로 실제 통제는 GUI 승인 게이트 + 승인 해시. 이 통제의 보호 범위는 공식 CLI/MCP 경로다. 같은 사용자 권한 프로세스는 저장 JSON을 직접 고쳐 승인을 위조할 수 있고 이는 OS 권한 경계 밖으로 수용한다(결정 14, F16). 완화는 GUI의 승인 내용 상시 표시와 로드 시 `Inv` 검증. 승인 해시 우회 테스트는 security review 필수 항목. 사용자 승인 필요: 로컬 merge 외 외부 반영 없음, MCP 하네스 등록, 자동시작 on.
- How to revert: 원본 `main`에서 해당 노드 merge 커밋 `git revert -m 1 <sha>`(코디네이터, 리뷰 FAIL·회귀 발견 시), `cargo test` 재실행으로 확인. 사용자 데이터 `~/.kanseito`는 revert 영향 없음. 자동시작은 `kanseito autostart off`.
- Performance: not applicable — 성능 요구 없음. GIF 리페인트 CPU는 N5에서 관찰만.

## context_end
- 결과: discovery 결정 13개, 노드 N0~N9(N1→N1a·N1b 분할), harness 정책 저장(`AGENTS.md`).
- 미해결: N3 GO/NO-GO, macOS 수단.
- 다음 행동: N0 완료(a085ffc). N1a·N3 병렬 dispatch.

## N10 HUD 재디자인 (2026-12-11 추가)

결정(사용자 승인 범위: `reports\design\screens-plan.md` S3 절, 2026-12-11 사용자 결정).

16. 디자인 기준 = `<작업 컨테이너>\design\screens\index.html` sha256 `d523e8c71b8772e3556525fcfc3e07baa6e6fef114074df35cb429989a4eda17`(S1/S1b/S1c 최종 PASS, `reports\design\system-review-r2-verdict.md`). 값·글자·부품 상태·GPUI 대응은 Spec 아트보드 4장(spec-tokens, spec-type, spec-states, spec-gpui)과 Motion 보드가 기준이고, 코드는 `src/ui/hud/`의 `HudTheme`(normal/hot)·`HudType` 17종만 쓴다(리터럴 금지). 기준 파일이 바뀌면 해시를 다시 적고 영향 노드를 재검증한다.
17. 폰트: 4종을 바이너리에 번들(`include_bytes!` + `add_fonts`). 한글 2종(Noto Serif KR 700·900, IBM Plex Sans KR 400·500)은 정적 인스턴스 → KS X 1001 한글 2,350자 + ASCII + UI 기호(`·×–—…←→↑↓≤°`) 서브셋, 영문 2종(Archivo Narrow 400·500 = 가변 원본의 정적 인스턴스, 글리프 전부 / JetBrains Mono 400·500 = 릴리스 v2.304 TTF 그대로)은 원본. 서브셋 밖 글자는 OS 폴백. 출처는 google/fonts `0971bed9ebd93c249db44ee5a31ec097da47fe24`와 JetBrains Mono 릴리스 v2.304만, 재현 스크립트 `tools/fonts/build_fonts.py`(원본 sha256 고정, 두 번 실행 결과 동일), 출처·sha256·글리프 수는 `assets/fonts/MANIFEST.txt`, 각 OFL 파일을 함께 둔다. IBM Plex는 OFL Reserved Font Name "Plex"가 있어 서브셋(수정본)은 패밀리 이름을 `Kanseito Sans KR`로 바꾼다(OFL §3). 고정폭은 합자(`calt`) 끔. 서브셋 도구 fontTools는 저장소 밖 venv에서만 쓴다(PEP 668로 `--user` 설치가 막혀 같은 패키지를 격리 설치).
18. 노드 분할: **N10a** 기반(폰트 번들, 토큰·글자, 부품 프리미티브, 표시 규칙 순수 함수, `KANSEITO_GALLERY=1` 확인용 갤러리 창; 기존 창 동작 무변경) → **N10b** 메인 창(헤더·목록 행·상세 HUD·이력·완료 보드·접힘 레이아웃·UC-14/15 모션) → **N10c** 대화상자·팝업(추가/편집 폼, 승인·삭제 확인, 승인 결과 안내, 발화·실패 팝업). 세 노드 모두 Lean: not applicable(표시만, 상태 머신·저장소 API 무변경), 공통 DoD + Windows 실제 실행 증거, 승인 경로를 건드리는 N10c는 `chal-security-review` 대상.
19. (2026-12-11 추가, N10b 구현 규약) 메인 창은 `Main`(헤더·레이아웃·이력)·`RowView`(행별 Entity)·`DetailView`(상세 HUD Entity)·`FinishedView`(완료 보드 Entity)로 분리해 1초 카운트다운과 500ms 막대 깜빡임이 목록 전체나 `Main`을 다시 그리지 않게 한다. 창이 숨김·최소화(`IsIconic`)·비활성(`is_window_active`)이면 0.5초 저장소 재읽기와 모든 모션 타이머를 즉시 해제하고, 다시 보이면 최신 스냅샷을 바로 그린다(지난 애니메이션 재생 없음). 폭 1060px 미만(최소 480×560)에서는 상세를 선택 행 안으로 접고 이력·완료 보드는 목록 자리를 대신 쓰며 "뒤로"/Esc로 돌아온다. 기존 N5 접근성 ID(`add`, `quit`, `approve-{id}`, `edit-{id}`, `history-{id}`, `pause-{id}`, `rm-{id}`)를 상세 버튼에 유지하고 행에 `row-{id}`를 부여한다(gpui AccessKit 노드 생성을 위해 `Role` 지정). N10c 전까지 기존 N5 대화상자·팝업은 `ThemeMode::Dark` 기반 `apply_component_theme`로 가독성만 맞추고 구조·동작은 변경하지 않는다. `KANSEITO_DEBUG_NOTIFY=<파일>` 환경 변수가 있을 때만 활성·숨김 전환 시점의 누적 notify/poll 카운터를 기록한다(미설정 시 I/O 없음).
20. (2026-12-11 추가, N10c 구현 규약) gpui-component의 Dialog·AlertDialog·Notification 크롬 대신 `HudDialogFrame`(뒤 막 `--hud-scrim`·국문 28/32 + 영문 부제·선택 경고 사선·하단 버튼 열)과 `HudNotice`(오른쪽 위 380px, 즉시 표시·닫기, 성공 민트/놓침 앰버/오류 빨강 사선 바)를 `Main` 모달·알림 스택으로 직접 그린다(`Root`는 창 호스트로 유지). 승인 대화상자(폭 640)는 연 시점 명령에서 `ApproveSnapshot`을 한 번만 만들어 화면 SHA-256 64자 전문과 `approve_now` 전달 해시를 단일 원천으로 묶고(F12), 숨은 문자는 `visible_with_hidden_ranges` + `StyledText` 빨강 하이라이트 + 상시 스크롤바(N5-R1-01)로 표시한다. GPUI 0.3의 `on_click` 키보드 합성을 `Interact`에서 필터링해 모든 HUD 버튼에서 `Enter` 실행을 차단하고(N5-R1-04), 승인(`approve-ok`)·거부(`approve-reject`)·삭제(`delete-ok`) 버튼은 `click_only`로 `Enter`·`Space` 모두 차단해 포인터 클릭만 허용한다(N5-R1-03). 승인창 첫 포커스 `approve-close`, 삭제 확인 첫 포커스 `delete-cancel`, 모달 `Tab`/`Shift-Tab`/`Esc`는 `"HudModal"` 키 컨텍스트 액션으로 모달 내부에만 가둔다. 발화·실패·결과 유실 팝업(380×420, GIF 160, 양옆 6단 쉐브론 1회 100ms 점등, `reduce_motion` 즉시 최종, 첫 포커스 중립 `popup-close`)은 `scheduler.rs` 무변경 조건에 따라 `notice.body == scheduler::LOST_BODY`로 `PAUSED · LOST` 부제를 분기한다. N10b 리뷰 비차단 2건도 함께 반영했다: 와이드 최소 높이(1060×560)에서 `DetailView` 본문 세로 스크롤 + 하단 동작 버튼 고정(N10b-R2-1), 축소 창·비HUD 서브뷰에서 언마운트된 `DetailView`의 `live` 정지 및 `sync_timer` 조기 반환(N10b-R2-2).

## N11 GitHub Actions 앱 빌드 + macOS 호환 감사 (2026-12-11 추가)

21. (2026-12-11 사용자 지시, run `run_5dbf461cdb19` 메시지 `msg_af2a632b81c9`) Non-goal "배포/서명, 원격 저장소" 중 **CI 빌드 정의만** 추가한다. `.github/workflows/build.yml`: 트리거 `main` push·`v*` 태그·`main` 대상 PR·`workflow_dispatch`; 최상위 `permissions: contents: read`, 시크릿 없음, 릴리스 자산 업로드 없음(아티팩트만); 서드파티 액션은 `actions/checkout`·`actions/upload-artifact`·`Swatinem/rust-cache`만, 커밋 SHA 고정(태그→SHA는 인증 없는 `git ls-remote --tags`로 확인, 코디네이터 허용); Rust는 러너 기본 rustup으로 `RUST_TOOLCHAIN`(로컬 DoD와 같은 1.100.0) 고정; `persist-credentials: false`·`timeout-minutes`·같은 ref `concurrency` 취소. Windows 잡(`windows-latest`)은 fmt·clippy·test·release 빌드 → `kanseito-windows-x86_64.zip`(exe·README·OFL·MANIFEST) + SHA-256, macOS 잡(`macos-15`, arm64 — 2026-12-12 N11-fix-1: 첫 실행에서 `macos-14` 러너 퇴역으로 취소되어 교체)은 clippy·test·release 빌드 → `Kanseito.app`(Info.plist, `LSMinimumSystemVersion` 12.0 = gpui Metal 최소) ad-hoc 서명 → `ditto` zip + SHA-256. 테스트는 러너 임시 `KANSEITO_HOME`. remote 생성·push·릴리스는 여전히 사용자 결정 전 금지이므로 워크플로는 remote가 생길 때까지 실행되지 않는다. macOS 코드 수정은 컴파일·테스트 호환(cfg)만이고 Windows 동작은 무변경, 상태 머신·보안 경계·`formal/` 무변경(Lean: not applicable). macOS 실기 동작은 여전히 N8 BLOCKED이며 CI 첫 실행이 macOS 컴파일의 첫 실증이다. 근거·감사표: `reports\N11\report.md`.

## N12 트레이·설정·재사용·종류별 알림 (2026-12-12 추가)

계획: `reports\N12\plan.md`(run `run_5dbf461cdb19`, 사용자 승인 "지시대로 진행"). 아래는 코어 노드 N12a-core의 결정이다. UI는 N12b·N12c.

22. (N12a-core) **끝난 단발 타이머 재사용**(요구 4, `formal/FINDINGS.md` F23 — 세부 해석 (a)~(e)는 사용자 결정 대기, 모델 해석으로 구현). Lean 이벤트 `reuse`(D022: 구현 전 모델·증명): Active에서만, 결과 = `State.init command`와 같되 `running` 유지(명령 타이머 Pending·승인 해제, 알림 전용 Active, `failures`·`retryWait`·`last` 초기화). 끝남(F14 완료·F22 missed) 판정은 스케줄이라 모델 밖이며 `schedule::finished`(GUI `done`과 같은 판정)를 `Store::reuse`가 store 락 한 구간 안에서 먼저 확인한다. Rust는 `created_at`(스케줄 기준점)을 재사용 시각으로 옮기고 `last_due`·`approved_at`을 지우며, 이력은 그대로 두고 `kind = reuse` 감사 레코드(이전 기준점·마지막 회차·무효화한 승인 시각·명령 해시)를 덧붙인다. **CLI·MCP에는 노출하지 않는다(GUI 전용)**. 이유: (1) 요구가 완료 보드의 GUI 버튼이다. (2) 에이전트는 이미 `add`로 같은 설정의 새 타이머를 만들 수 있어 노출해도 능력은 늘지 않고 공격면만 는다. (3) 승인 상태를 바꾸는 진입점(`approve`, `reuse`)을 GUI에만 두어 결정 3의 CLI/MCP 보안 검토 범위를 그대로 유지한다. (4) 재사용이 명령을 다시 활성화하지 않음(Pending)은 정리 `reuse_command_pending`·`reuse_needs_new_approval`과 conformance fixture가 보장하지만, CLI/MCP 경로가 없으면 그 경로의 오용 시나리오 자체가 없다. 설정 `reuseFinished`는 GUI 버튼 표시용이고 코어는 검사하지 않는다(보안 게이트가 아님).
23. (N12a-core) **`settings.json` 스키마**(요구 2·4·6): `KANSEITO_HOME\settings.json`, 모듈 `src/settings.rs`. 필드(camelCase): `closeAction` = `"tray"`(기본) | `"quit"`, `reuseFinished`(기본 true), `notify.{countdown,interval,alarm}` = `{sound: bool, methods: ["banner"|"edge_glow"|"os_toast"|"app_popup", ...]}`(interval = 반복). 기본값은 N12 이전 동작과 같다: 모든 종류 `sound = true`(OS 토스트의 시스템 알림음, 결정 9), `methods = [os_toast, app_popup]`(앱 팝업은 지금처럼 알림 전용 발화·실패에 뜸 — 어느 알림에 어느 방식을 쓰는지는 N12c). 파일이 없거나 필드가 빠지면 serde 기본값. 알 수 없는 최상위 필드는 보존(`extra`, 다시 저장해도 유지), `notify.<종류>` 안의 알 수 없는 필드는 무시. 잘못된 값·손상 파일은 기본값 + 오류 문자열을 돌려주고 파일은 건드리지 않으며, 그 상태에서 저장하면 원본을 `settings.json.bad-<unix ms>`로 옮긴 뒤 쓴다(데이터 손실 없음). 저장은 `timers.json`과 같은 임시 파일 → fsync → rename(`store::write_atomic`). 쓰는 쪽은 단일 인스턴스 GUI뿐이라 store 락은 쓰지 않는다. CLI/MCP 노출 없음.
24. (N12a-core) **타이머별 알림 오버라이드**(요구 6): `Timer.notify = {sound?: bool, methods?: [...]}`, `#[serde(default)]`, 비어 있으면 저장하지 않아 기존 `timers.json`을 그대로 읽고 다시 써도 형식이 같다(이전 파일 읽기 테스트). 빠진 항목은 종류 기본값을 따른다(`Settings::notify_for`). 오버라이드는 **명령 승인 해시(F15)에 들어가지 않고** 상태 전이도 아니다(`Store::set_notify`, GUI 전용): 승인은 "무엇을 실행하는가"(명령·cwd·타임아웃)에 대한 동의이고 알림 방식은 실행 내용을 바꾸지 않으므로, 소리·알림만 바꿨다고 재승인을 요구하면 승인 대화상자의 의미가 흐려진다. 로드 검증은 명령 원문에서만 해시를 다시 계산하므로 오버라이드 변경은 강등을 일으키지 않는다(테스트).

## N13 EVA HUD 재디자인 · 고정 1100×720 · 접기 미니 바 (2026-12-12 추가)

근거: `reports\N13\COORDINATOR-HANDOFF-N13.md`(run `run_5dbf461cdb19`, Item 150), `reports\N13\taste-analysis.md`, `reports\N13\ux-spec.md`, `taste\eva-hud\index.html`(r4, sha256 `d8ca17e16d484695c27085594b29b9b99c8923255d2f07932d485c1994188770`), `design\screens\index.html`(r9, 36개 아트보드, sha256 `25fc4d15b0c5afa4c64166758e99720a2591f682600c0f9610d3134aaeee650a`). Lean: not applicable(표시·창 제어·미니 바 UI 변경만; `src/cli.rs`, `src/mcp.rs`, `formal/`, 상태 머신·저장소 불변식 무변경).

25. (N13a-design) **디자인 기준·토큰·폰트 갱신**: N13 구현(`N13b-impl`)의 디자인 단일 원천은 `design\screens\index.html` r9(sha256 `25fc4d15b0c5afa4c64166758e99720a2591f682600c0f9610d3134aaeee650a`) 및 `reports\N13\ux-spec.md`다.
    - 토큰 갱신(`src/ui/hud/theme.rs`): `--taste-done` `#35ffb0 → #58fd9b`(15.28:1), `--taste-amber` `#f2b134 → #f6bb2c`(11.57:1), `--hud-done-off` `rgba(88,253,155,.12)`, `--hud-done-glow` `rgba(88,253,155,.5)`, 추가 치수·불투명도(`--hud-radius-slab: 3px`, `--hud-radius-verdict: 6px`, `--hud-bw-verdict: 3px`, `--hud-o-spine: .55`, `--hud-o-blink: .2`).
    - 폰트 추가(`src/ui/hud/fonts.rs`, `assets/fonts/`): 경보 판정어·스탬프·해저드 중앙 판용 `Archivo Narrow 700`(`ArchivoNarrow-Bold.ttf`)을 번들 추가하고 `HudType`에 `Verdict`(40/44), `VerdictSm`(18/20), `Stamp`(16/20), `Slot`(22/24), `Slab`(15/17), `EnBold`(12/18), `EnMed`(12/15)를 추가한다.

26. (N13a-design) **요구 1 — 왼쪽 타이머 목록 계기판 덱 (`uc01-main`, `uc08-states`, `uc08b-actions`, `uc15-hot`, `uc02-empty`)**:
    - 사용자가 커스텀 GIF/미디어를 설정하지 않은 경우 빈 `"GIF FIRED"` / `"GIF idle"` 와이어프레임 상자를 모든 화면(목록 행·빈 화면·경보창·배너·재사용)에서 전면 제거한다.
    - 미디어가 실제 첨부된 항목에만 제목 옆 소형 `[||| GIF]` 배지(`18px`)를 표시한다.
    - `388px` 목록 열을 `2px` 연속 척추선 + `12×12` 상태 램프 + 슬롯 ID(`T1..Tn`) + 제목/메타 + 소형 12필 분절 미터(좁은 폭 폴백 시 ≤12필 또는 숨김) + 7세그먼트 잔여 시간 + 9상태 슬랩(`ACTIVE`/`RUNNING`, `HOT <1m` 빨강 솔리드+500ms 램프 점멸, `RETRY` 잉크+민트 재시도 칸, `FAILED` 빨강 외곽+12px 해저드 띠, `PAUSED` 보조 잉크 중공, `AWAITING` 앰버, `SUSPECT` 앰버+빨강 바, `DONE` 민트 솔리드, `MISSED` 앰버+빨강 해저드)으로 재구성한다.
    - 명령 타이머의 결정 14/F16 불변식(경고 띠·명령 전문·`\u{XXXX}` 강조·상시 스크롤바·cwd·타임아웃·승인 시각/변조 의심)은 그대로 유지한다.
    - `DetailView`(`src/ui/hud/views.rs`)의 고정 문구 `"발화 시 OS 토스트와 GIF 팝업으로 알립니다"`를 `Settings::notify_for(kind, &timer.notify)` 기반 동적 채널 요약 문구로 교체한다(테마 GIF가 있고 `app_popup`이 켜진 경우에만 `· 테마 GIF 첨부됨` 부기).

27. (N13a-design) **요구 2 — 오른쪽 끝난/놓친 타이머 트리아지 보드 (`uc12-finished`, `uc12b-compact`, `uc17-reuse`)**:
    - 50/50 분할과 떠 있는 장식 민트 날개 바를 전면 제거한다.
    - **`missed > 0`:** 상단에 모따기 주의 카드(`2px #f6bb2c`, 좌상단 `12px` 45° 모따기, `12px` 주의 해저드 띠, 빨강 `MISSED` 스탬프, 예약 시각·원인·경과 시간, 1클릭 `다시 실행 RERUN` / `확인 DISMISS`)를 우선 배치한다. 명령 타이머의 `RERUN`은 `Store::reuse`를 호출해 반드시 `Pending`(재승인 필요, `UC-17`)으로 진입한다.
    - **`missed == 0` 접힘 규칙:** 반쪽 빈 화면을 절대 만들지 않는다. 헤더 `놓침 0 · ALL CLEAR` 이중 테두리 민트 칩 + `28px` 1줄 확인 띠로 접고 패널 전체 높이를 `DONE` 로그에 할당한다.
    - **`DONE` 로그:** `2px` 척추선 오른쪽에 부착형 3단 민트 쉐브론 램프(진입 시 100ms 아래→위 1회 점등), 슬롯 ID, 제목(+ 첨부 시만 `[||| GIF]`), 일정, 7세그 완료 시각(`#58fd9b`), 결과 칩(`알림 NOTIFY` / `종료 EXIT 0`), `완료 비우기 CLEAR DONE` 보조 동작, 하단 선택 요약 + `다시 시작 REUSE` / `이력 HISTORY` / `편집 EDIT` / `삭제 DELETE`. 완료·놓침 **명령** 타이머가 선택된 경우 하단 동작 바로 위에 빨강 해저드 `UC-17` 재승인 경고 띠(`재사용하면 기존 승인이 풀려 승인 대기로 돌아갑니다`)를 반드시 표시한다.
    - **단일 민트 바·`reuse_finished`·`완료 비우기` 안전 규약:**
      - `settings.reuse_finished == false`이면 모든 `Store::reuse` UI 진입점 — 하단 `다시 시작 REUSE`와 `MISSED` 카드 `다시 실행 RERUN` **둘 다** 숨긴다.
      - 단일 민트 바(`한 화면에 민트 바는 하나`): `missed > 0`(`uc12-finished` State A, `uc12b-compact`)일 때는 주 민트 바를 `MISSED` 트리아지 `다시 실행 RERUN`에만 두고 하단 `다시 시작 REUSE`는 중립 테두리를 사용한다(`missed == 0` State B에서만 하단 `다시 시작 REUSE`에 단일 민트 바).
      - `완료 비우기 CLEAR DONE`은 항상 `HudDialogFrame` 포인터 전용 확인 대화상자(`N5-R1-03`, `Enter`/`Space` 차단)를 거쳐 삭제될 완료 단발 타이머 개수(명령 타이머 vs 알림 전용 구분 표시)를 확인한 뒤에만 삭제하며, 완료된 명령 타이머를 확인 없이 단클릭으로 삭제하지 않는다.

28. (N13a-design) **요구 3 — 프레임리스 EVA 경보 팝업 & 상단 배너 조화 (`uc10-fired`, `uc11-failed`, `uc11b-lost`, `uc19-banner`)**:
    - 경보 팝업(`356×396`, `WindowDecorations::Client`, `canvas()` + `PathBuilder` 모따기 이중 테두리 `2px` 외곽 `14px` 모따기 + `1px` 내곽 `3px` 안쪽 `9px` 모따기, `18px` 대칭 45° 정적 해저드 띠 + 중앙 등급 판, `2px` 등급 바, 제목+슬롯, `3px` 잉크 선, 부제, `Archivo Narrow 700 40/44` 박스 판정어, 3행 텔레메트리, `Esc` 안내 + 단일 안전 `닫기 CLOSE` 버튼).
    - 3등급 구분: `FIRED`(잉크 프레임 · `경보 ALERT` · 민트 `TIME UP` · `SCHED/FIRED/KIND`, 사용자 미디어 첨부 시에만 `TIME UP` 옆 `92×56` 썸네일 표시), `FAILED`(빨강 프레임 · 500ms 점멸 `경고 WARNING` 판 · 빨강 `EXEC FAILED` · `TRIES/EXIT/CMD`), `LOST`(주의 `#f6bb2c` 프레임 · `주의 CAUTION` · 주의 박스 안 빨강 `MISSED EVENT` · `SCHED/SEEN/HINT`).
    - WCAG 2.3.1 안전: 영상의 5Hz 점멸 금지. 판정어는 열릴 때 `0 → 0.28 → 1`(100ms) 1회 점등 후 유지; 500ms(1Hz) 점멸은 `FAILED` 중앙 판 텍스트에만 허용(감속 모션 시 즉시 정적). 빈 곳 드래그 + `닫기` `.occlude()`, `F9`/`UC-17` 단일 닫기 안전 유지.
    - 상단 배너(`uc19-banner`, `560×104`): 경보창과 동일한 대칭 `14px` 해저드 띠·중앙 등급 판·`2px` 바·소형 판정 칩(`TIME UP` / `EXEC FAILED` / `MISSED EVENT`) 공유, 빈 GIF 상자 제거, 8칸 1초 TTL(호버·포커스 일시정지).

29. (N13a-design) **요구 4 — 고정 `1100×720` 메인 창, 2개 창 제어(`접기` · `닫기`), 항상 위 접기 미니 바 (`uc23-minibar`, `layout`, `motion`, `spec-gpui`)**:
    - **고정 크기:** `WindowOptions { is_resizable: false, window_min_size: None, .. }`, 고정 `1100×720`. Windows는 `WS_THICKFRAME`·`WS_MAXIMIZEBOX` 제거 및 리사이즈 히트/더블클릭 최대화 제거; macOS는 `NSWindowStyleMaskResizable` 해제 및 줌 버튼 비활성.
    - **창 제어 2개만(`접기` · `닫기`):** 최소화(`win-min`)·최대화(`win-max`) 전면 제거. 양 OS 메인 헤더에 `접기`와 `닫기`만 배치(`.occlude()` 필수).
      - `닫기`: `settings.close_action` 준수(`CloseAction::Tray` = 미니 바 없이 트레이로 숨김; `CloseAction::Quit` = 미니 바·오버레이 포함 앱 전체 종료). HUD `닫기`, `Alt+F4`, macOS 닫기 모두 단일 경로로 통합.
      - `접기`: 메인 창을 숨기고 상단 중앙에 항상 위 수평 미니 바(`480×48`, `WindowKind::PopUp`, `is_resizable: false`, Windows `HWND_TOPMOST` + `WS_EX_TOOLWINDOW`, macOS `NSFloatingWindowLevel` + `setHidesOnDeactivate(false)` + `setCanHide(false)`)를 연다. 몸통 드래그 + `펼치기` `.occlude()`. `펼치기` 클릭·트레이 `"열기"`·두 번째 인스턴스 깨움 시 고정 `1100×720` 메인 창을 복원하고 미니 바를 닫는다.
    - **우선순위 선택기 & 좌→우 슬라이드(`src/ui/hud/logic.rs`):** 순수 함수 `select_minibar_target(timers, now)`가 활성·실행·재시도 중 가장 빨리 끝나는 항목(최소 `next_fire_at`, 동률 시 `id` 오름차순 결정적 타이브레이크)을 선택하고 없으면 `STANDBY`를 반환한다. 현재 표시 항목이 완료·정지·삭제로 교체되면 `overflow_hidden()` 뷰포트 안에서 좌→우 슬라이드(`outgoing 0 → +W`, `incoming -W → 0`, 약 `300ms`)를 실행한다. `cx.reduce_motion()`이면 `0ms` 즉시 교체. 애니메이션 프레임 루프는 **미니 바가 보이고 전환 중일 때만** 실행하고 완료·숨김 즉시 종료해 유휴 CPU를 0으로 유지한다.

### N13b-impl 구현·검증 테스트 케이스(필수 DoD)
- **단위 테스트(`src/ui/**`):** 9상태 매핑, 동적 알림 전용 문구(GIF 미첨부/첨부/채널 조합), `missed == 0` 접힘 판정, `select_minibar_target`(최소 남은 시간·ID 타이브레이크·`STANDBY` 폴백), `MiniBarSlide` 진행률(`0→1`·`reduce_motion` 즉시 완료·완료 후 유휴 종료), `CloseAction::Tray`/`Quit` 분기, `HudTheme` r4 토큰(`#58fd9b`/`#f6bb2c`) 검증.
- **실행·시각 E2E(`reports\N13\b\verify-n13.ps1` + 회귀 `e2e.ps1`, 원자적 `heavy.lock`):**
  1. 고정 `1100×720` 비리사이즈 검증(`WS_THICKFRAME`·`WS_MAXIMIZEBOX` 부재) + 헤더 2버튼(`접기`·`닫기`) + 왼쪽 9상태 계기판 덱(빈 `GIF FIRED` 상자 0건).
  2. 오른쪽 끝난 타이머 보드 `missed == 0`(`ALL CLEAR` 접힘) 및 `missed > 0`(상단 트리아지 카드 + `RERUN`/`DISMISS`) + `UC-17` 명령 재승인 경고 확인.
  3. 프레임리스 경보 팝업(`FIRED`·`FAILED`·`LOST`) + 드래그 + `.occlude()` `닫기` 클릭 + `Esc` + 상단 배너(`uc19-banner`) 조화 캡처.
  4. `접기` → 메인 창 숨김 & 상단 중앙 `HWND_TOPMOST` 미니 바 표시 → 타이머 완료 시 좌→우 슬라이드 전환 확인 → `펼치기`(및 트레이 복원)로 `1100×720` 복귀 & 미니 바 종료.
  5. `닫기` 동작(`CloseAction::Tray` 트레이 숨김·미니 바 미개방 vs `CloseAction::Quit` 프로세스 완전 종료).
  6. 보호 경로(`AGENTS.md`, `src/cli.rs`, `src/mcp.rs`, `formal/`) 0 diff 및 macOS `#[cfg(target_os = "macos")]` 컴파일 호환 유지.

## N14 외부 CLI·MCP 명령 타이머 자동 독립 승인 팝업 — Option A (2026-12-12 추가)

근거: `reports\N14\COORDINATOR-HANDOFF-N14.md`(run `run_5dbf461cdb19`, Item 151), `reports\N14\ux-spec.md`, `design\screens\index.html`(r10, 37개 아트보드, sha256 `684ea212e0f1842f17adeffb00a7056c7addd9c9fa03fe4cc6df87fef7d16a59`), 슈퍼바이저 `settings.json` 키 확정(`msg_e93fe79d2d88` / `msg_a5306331e492`). Lean: not applicable(표시·설정·GUI 팝업 오케스트레이션 변경만; 상태 머신·저장소 불변식·`formal/` 무변경).

30. (N14a-design) **설정 스키마 및 `UC-16` 설정 토글 (`src/settings.rs`, `SettingsDialogView`)**:
    - `Settings`에 `pub auto_approval_popup: bool` 필드를 추가한다(기본값 `true`, `#[serde(default = "default_true", alias = "auto_approval_popup")]`).
    - `Settings` 구조체의 `rename_all = "camelCase"` 규약(`closeAction`, `reuseFinished`)과 일관되게 `settings.json` 직렬화 정식 키는 **`autoApprovalPopup`**(camelCase)이며, 역직렬화 시 `alias = "auto_approval_popup"`(snake_case)도 수용하고 알 수 없는 최상위 필드(`extra`)를 보존한다. 원자적 저장(`settings::save`)과 손상 파일 `.bad-<ms>` 백업을 유지하며 CLI·MCP에 노출하지 않는다.
    - `UC-16` 설정 대화상자(`끝난 타이머`와 `종류별 발화 알림` 사이)에 `외부 명령 승인` (`AUTO APPROVAL POPUP`) 섹션과 토글 `"외부 CLI·MCP 명령 등록 시 승인 팝업 자동 열기"`(기본 ON, `accessibility_id("settings-auto-approval-popup")`)를 추가하고, 꺼도 메인 창 목록에서 수동 승인이 계속 가능함을 안내한다(`Enter`로 저장 불가 유지).

31. (N14a-design) **외부 승인 대기 감지·15초 콜드 스타트 신선도·유휴 폴링 0 불변식 (`src/ui/hud/logic.rs`, `src/ui/window.rs`)**:
    - 순수·단위 테스트 가능한 큐/중복 제거 상태 머신(`PendingPopupTracker`): `(timer_id, approval_hash)` 키 집합 `seen_pending: HashSet<(String, String)>`과 결정적 `(created_at, id)` 오름차순 FIFO 큐 `pending_queue: VecDeque<(String, String)>`를 관리한다.
    - **GUI 내부 억제:** 메인 창 내부 추가(`HudFormView`)·편집(`Store::set_command`)·재사용(`Store::reuse`)·수동 승인 대화상자 열기는 즉시 `(id, approval_hash)`를 `seen_pending`에 등록해 중복 독립 팝업을 차단한다.
    - **유휴 폴링 0 불변식:** 메인 창이 트레이 숨김 또는 미니 바 접힘(`live == false`) 상태일 때는 기존 2초 `timers_file_sig` 메타데이터 `stat` 루프(`background_spawn`)를 그대로 재사용하며 파일 시그니처가 변하지 않으면 **`cx.notify()`를 0회** 유지한다. 변경 감지 시에만 `timers.json`을 읽어 트레이·미니 바·승인 큐를 갱신한다. `live == true`에서는 `Main` 스냅샷 리로드·설정 변경·시작 시점에 동일하게 동기화한다.
    - **해시 변경 재트리거 & 정리:** `Phase::Pending`이 아니게 되거나 해시가 바뀐 항목은 `seen_pending`·`pending_queue`에서 정리한다. 보류(닫기)된 타이머라도 외부에서 `cmd`/`cwd`/`timeout`이 변경되면 새 `approval_hash`가 미확인 상태가 되어 재진입한다(`Timer.notify` 변경은 F15에 따라 해시 무변경).
    - **15초 콜드 스타트 신선도 창(`startup_now`):** 앱 시작 시(CLI `add --cmd` / MCP `timer_add`가 `--hidden` 자동 실행한 경우 포함) `startup_now - created_at > 15s`인 기존 `Pending` 타이머는 팝업 없이 `seen_pending`에 무음 시드해 부팅/재시작 스팸을 방지하고, `startup_now - created_at <= 15s`(작은 음수 시계 오차 보수적 허용)인 신선한 `Pending` 타이머는 `auto_approval_popup == true`일 때 즉시 큐에 넣어 팝업을 연다.

32. (N14a-design) **독립 프레임리스 비활성화 승인 팝업 (`UC-24`, `ApprovalPopupView`)**:
    - **크기·배치·미니 바 공존:** 고정 `640×640` 논리 px(`WindowKind::PopUp`, `WindowDecorations::Client`, `is_resizable: false`, `focus: false`). 주 모니터 작업 영역 수평 중앙·`y = 76`(상단 미니 바 `480×48` `y = 12..60` 아래 `16px` 간격)에 배치해 `Main`(`1100×720`)을 강제로 열지 않고 미니 바와 나란히 공존한다.
    - **비활성화 최상위 플랫폼 계약:** Windows는 `WS_THICKFRAME | WS_MAXIMIZEBOX` 제거 + `HWND_TOPMOST | SWP_NOACTIVATE` + `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`(포커스 탈취 0, `GetForegroundWindow()` 유지); macOS는 `NSFloatingWindowLevel` + `NSWindowCollectionBehaviorCanJoinAllSpaces` + `setHidesOnDeactivate(false)` + `setCanHide(false)` + `orderFrontRegardless()`(`focus: false`).
    - **신뢰·클릭재킹 방지 계약:** `ApproveState`(`UC-05`) 전문 검사 계약을 100% 유지한다(스크롤 가능한 명령 전문 `164px` + 숨은/bidi 문자 `\u{XXXX}` 빨강 강조 및 경고 띠 + `cwd` + `timeout` + 단일 스냅샷 64자 `SHA-256` + F10/F12 경고 문구 + 총 대기 건수 > 1일 때 `"대기 중 1 / N"` 앰버 칩). **`승인 APPROVE`·`거부(삭제)… REJECT`·2단계 `삭제 DELETE`는 반드시 `.click_only()`(포인터 클릭 전용, `Enter`/`Space` 원천 차단)**이며, 드래그 영역(`WindowControlArea::Drag`) 위의 모든 버튼·스크롤 영역은 `.occlude()`를 적용한다.
    - **단일 창 큐·동작·교차 동기화:**
      - 동시에 열리는 독립 `ApprovalPopupView`는 **항상 1개**다. 추가 외부 명령이 도착하면 큐 뒤에 붙이고 `"대기 중 1 / N"`만 갱신한다.
      - `승인 APPROVE`(포인터 클릭): `Store::approve(id, snapshot.hash, &now)` 호출. 디스크 해시 불일치(F12) 시 승인하지 않고 팝업 내 빨강 `COMMAND CHANGED` 오류를 표시한다. 성공 시 트레이·`Main`·미니 바를 즉시 갱신하고 다음 유효 `Pending` 항목으로 진행하거나 창을 닫는다.
      - `거부(삭제)… REJECT`(포인터 클릭): 단클릭 삭제 금지. 동일 팝업 내부를 `UC-07` 2단계 `거부·삭제` 확인 화면(`취소 CANCEL` + 포인터 전용 `.click_only()` `삭제 DELETE`)으로 전환해 확인 후에만 `Store::remove`를 실행하고 큐를 진행한다.
      - `닫기 CLOSE` / `Esc`(포커스 시): `Phase::Pending` 유지(보류), `(id, hash)`를 세션 `seen_pending`에 유지해 해시 변경 전까지 재표시하지 않으며 다음 큐 항목으로 진행하거나 닫는다.
      - **교차 뷰 동기화 & 앱 종료:** 팝업 표시 중 `Main`에서 동일 타이머를 승인·편집·삭제하면 팝업 컨트롤러가 즉시 동기화해 다음 항목으로 넘기거나 창을 닫는다. `CloseAction::Quit`·헤더/트레이 `종료` 시 열린 `ApprovalPopupView`를 함께 정리한다.

33. (N14a-design) **보호 경로 0 diff 계약**:
    - 기존 CLI/MCP 쓰기 경로가 이미 `Phase::Pending` 저장과 `--hidden` 자동 실행을 수행하므로 **`AGENTS.md`, `src/cli.rs`, `src/mcp.rs`, `src/instance.rs`, `formal/`**은 N14 전체에서 **0바이트 diff**를 유지한다.

### N14b-impl 구현·검증 테스트 매트릭스(필수 DoD)
- **단위 테스트(`src/settings.rs`, `tests/settings.rs`, `src/ui/hud/logic.rs`, `src/ui/hud/dialogs.rs`):**
  1. `Settings::auto_approval_popup`: 누락 시 기본값 `true`, camelCase `"autoApprovalPopup"` 직렬화, snake_case `"auto_approval_popup"` 별칭 역직렬화, 원자적 저장 왕복, 미지 최상위 필드(`extra`) 보존.
  2. `PendingPopupTracker` 콜드 스타트 15초 경계: `age <= 15s`(및 소폭 음수 시계 오차) 큐 적재 vs `age > 15s` 무음 시드.
  3. GUI 내부 억제(`mark_seen`): GUI 추가·편집·재사용·수동 승인 시 중복 독립 팝업 미생성.
  4. 해시 변경 재트리거 & 정리: `cmd`/`cwd`/`timeout` 변경 시 구 `(id, old_hash)` 제거 + 신 `(id, new_hash)` 재적재, 비-`Pending` 항목 정리.
  5. 결정적 `(created_at, id)` FIFO 순서, 승인·거부·닫기(보류) 시 큐 진행 및 세션 재표시 방지, `auto_approval_popup = false` 억제, `Main` 교차 동기화.
- **실행·시각 Windows GPUI E2E(`reports\N14\verify-n14.ps1` + 회귀 `e2e.ps1`, 격리 `%TEMP%` `KANSEITO_HOME`, 원자적 `heavy.lock`, live `PID 24528` 무접촉):**
  1. **숨김/트레이 + 외부 등록 비활성화 팝업:** 트레이 상주 상태에서 외부 `kanseito add --cmd` → 포그라운드 테스트 창의 `GetForegroundWindow()` 불변 상태에서 독립 승인 팝업 표시 → `n14-01-auto-approve-hidden.png`.
  2. **키보드 차단 + 포인터 승인:** `Enter`·`Space` 전송 시 `Phase::Pending` 유지 검증 → 실제 Win32 포인터 클릭으로 `승인 APPROVE` 실행 → `Phase::Active` 전환(`list --json`) 및 트레이 갱신 확인.
  3. **2건 연속 큐 & 보류 진행:** 외부 `add --cmd` 2건 연속 등록 → 단일 팝업 `"대기 중 1 / 2"` 표시(`n14-02-approve-queue.png`) → `닫기 CLOSE` 시 1번 `Pending` 유지·재팝업 없음 + 즉시 2번 표시 확인.
  4. **미니 바 + 독립 팝업 공존:** `접기`로 미니 바 표시 중 외부 `add --cmd` → `Main` 강제 열림 없이 미니 바 아래(`y = 76`)에 독립 팝업 공존 → `n14-03-minibar-plus-approve.png`.
  5. **콜드 스타트 자동 실행 E2E:** 앱 미실행·격리 `KANSEITO_HOME`(`KANSEITO_NO_LAUNCH` 미설정)에서 외부 `kanseito add --cmd` → `--hidden` 자동 실행 후 15초 신선도 창으로 독립 승인 팝업 자동 표시 확인 후 격리 테스트 프로세스만 종료.
  6. **설정 토글 OFF 억제:** `UC-16` 설정 모달의 `auto_approval_popup` 토글 확인(`n14-04-settings-toggle.png`) → OFF 저장 후 추가 외부 `add --cmd` 시 자동 팝업 미표시 검증.
  7. **정적/컴파일 게이트:** `cargo fmt --check`(0), `cargo clippy --locked --all-targets -- -D warnings`(0), `cargo test --locked`(0), `cargo build --release --locked`(0), macOS `#[cfg(target_os = "macos")]` 컴파일 호환, 보호 경로(`AGENTS.md`, `src/cli.rs`, `src/mcp.rs`, `src/instance.rs`, `formal/`) 0 diff.

## N15 알림음 합성 및 설정 미리 듣기 (2026-12-12 추가)

34. (N15a-audio) **알림음 5종**: 외부 음원·샘플·난수·새 의존성 없이 순수 Rust로 44.1 kHz, 16비트 모노 PCM WAV를 합성한다. 주파수 이동을 적분한 위상에 배음과 짧은 금속성 변조음, 대역을 제한한 클릭을 더한다. DC 차단 후 `tanh`로 피크를 제한하고 각 음의 시작 3 ms와 끝 24 ms를 부드럽게 처리한다. 원본 참고 자료·시청용 파일은 저장소에 넣지 않는다.

    | 상황 | `SoundCue` / `kind` | `profile` | 길이(허용 범위) | 구별 기준 |
    |---|---|---|---|---|
    | 한 번 | `Countdown` / `countdown` | `eva_countdown_lock` | 460 ms (380–520) | 짧은 첫 음 뒤 높은 확정음 |
    | 반복 | `Interval` / `interval` | `eva_interval_telemetry` | 320 ms (260–380) | 130 ms 간격의 높은 두 음 |
    | 알람 | `Alarm` / `alarm` | `eva_alarm_klaxon` | 820 ms (650–950) | 260 ms 간격의 세 음, 마지막 음 상승 |
    | 명령 실패·결과 유실 | `Failed` / `failed` | `eva_command_fault` | 560 ms (420–620) | 두 번 낮아지는 경고음 |
    | 외부 명령 승인 요청 | `Approval` / `approval` | `eva_approval_ping` | 290 ms (220–360) | 작고 짧은 단음 |

35. **재생 조건**: 일반 발화는 타이머 종류에 따라 한 번만 재생한다. `Outcome::Failed`·`Lost`는 일반음 대신 실패음, 새 외부 명령이 독립 승인 팝업에 실제로 표시될 때는 요청음을 한 번만 낸다. 대기열 등록·재그리기·수동 승인에는 요청음을 내지 않는다. 세 경우 모두 타이머별 `sound` 우선, 없으면 종류별 기본값을 따른다. 꺼져 있으면 시각 경고가 필수여도 재생하지 않는다. 전용 스레드와 길이 8의 비차단 큐, 종류별 `OnceLock` 캐시를 쓴다. Windows는 `PlaySoundW`, macOS는 임시 파일과 `afplay`, 그 외 플랫폼은 무음이다.

36. **`UC-16` 설정**: 한 번·반복·알람 행 오른쪽과 그 아래 명령 실패·승인 요청 그룹에 각각 `미리 듣기 TEST`를 둔다. 저장 전·소리 끔 상태에서도 사용자가 누른 음만 미리 듣는다. 설정이나 타이머 상태를 바꾸거나 승인·실행하지 않는다. `KANSEITO_SOUND_LOG`를 지정한 경우 `ts_ms=… kind=… profile=… sound=… played=…` 순서를 유지하고 `source=event` 또는 `source=preview`를 덧붙인다. `played`는 재생 큐 접수 여부이며 실제 출력 장치의 성공을 의미하지 않는다.

### N15b-impl 구현·검증 테스트 매트릭스

| 대상 | 검증 기준 |
|---|---|
| 합성 | RIFF/WAVE 헤더·길이·형식·위 표의 시간 범위, 반복 합성 동일, 서로 다른 10쌍의 파형 구별. 절댓값 피크 2,000–22,000 및 31,000 미만, 평균 절댓값이 아닌 **부호 있는 평균의 절댓값** 150 미만, 양 끝 표본 0 및 처음·마지막 16표본 절댓값 500 미만. |
| 라우팅·로그 | 종류 3종, 실패·유실, 승인 대기열 첫 표시·다음 항목·중복 억제, 기본값과 개별 재정의 양방향. 음소거 시 큐 호출 0회와 `sound=false played=false`, 큐 포화 시 UI 대기 없이 `played=false`. |
| 설정·회귀 | 격리된 Windows GUI에서 저장 전 다섯 버튼의 `source=preview`와 실제 이벤트 로그를 구분한다. 취소 후 설정 불변, 키보드 포커스·스크롤·저장 버튼 접근, 기존 승인 팝업 및 미니 바 동작을 확인한다. |
| 플랫폼·위생 | Windows 버퍼 정렬·수명, macOS 전 분기와 임시 파일 정리, 타 플랫폼 무음, 포맷·린트·테스트·릴리스 빌드, 저장소 내 미디어·개인 경로·새 의존성 없음. |

## N16 다국어 HUD와 한·일·중 글꼴 (2026-12-12 추가)

37. **표시 언어**: `UC-16`에 한국어 · 日本語 · 中文 · EN 선택기를 둔다. `settings.json`의 `language`는 `ko`(기본)·`ja`·`zh`(간체)·`en` 중 하나다. 저장 성공 시 열린 창과 트레이에 즉시 적용하고 다음 실행에도 유지한다. 취소·저장 실패는 기존 언어를 유지한다. 제목·명령·경로·실행 결과 원문과 CLI·MCP 규격은 바꾸지 않는다. 한글 문구는 유지하고 일·중문은 굵은 명조 제목과 짧은 상태어를 쓴다. 영문은 같은 뜻의 부제를 생략한다.
38. **글꼴**: 기존 8개에 Noto Serif JP·SC(700/900), Noto Sans JP·SC(400/500) 정적 서브셋 8개를 더한다. 일본어는 JIS X 0208 제1수준 2,965자와 그 밖의 상용한자 34자·가나, 중국어는 GB2312 제1수준 3,755자와 추가 표기, 양쪽 모두 문장부호·전각 기호·언어 이름·화면 문자를 포함한다. 언어에 맞는 자형을 먼저 쓰고 다른 번들 글꼴, 시스템 글꼴 순으로 대체한다. 한국어 자칭은 KR 글꼴로 표시한다.
39. **재현·배포**: 결정 17과 같은 google/fonts 커밋을 사용한다. `uvx --with fonttools==4.69.1 python tools/fonts/build_fonts.py`로 재현하고 검수 시 `--catalog <검수표.md>`로 네 언어의 문자도 확인한다. 원본과 OFL의 SHA-256을 확인하고 산출물 크기·해시·글리프 수를 `assets/fonts/MANIFEST.txt`에 기록한다. OFL §3에 따라 IBM의 예약명 `Plex` 대신 `Kanseito Sans KR`를 유지한다. JP·SC Sans의 예약명은 `Source`이며 배포 패밀리명에 쓰지 않는다. JP·SC Serif에는 예약명이 없다. 원본 캐시는 배포하지 않는다.

### N16b-impl 구현·검증 테스트 매트릭스

| 대상 | 검증 기준 |
|---|---|
| 설정 | 기존 파일에서 언어 생략 시 한국어, 네 값의 원자적 저장·재시작, 알 수 없는 필드 보존, 손상 파일 백업, 취소·저장 실패 시 기존 상태 보존. |
| 표시 | 네 언어의 레이블·접근성 이름·오류·요일·기간·상대 시각·종류별 알림, 5분·60초 경계, 영문 부제 중복 없음. 같은 개수에서도 트레이 메뉴와 도움말 갱신. |
| 글꼴 | 번들 16개 등록. 각 굵기의 실제 cmap(4·12)에서 고정 문구와 네 자칭, 혼합 제목을 검사한다. 누락·글리프 0은 실패. 지역별 한자 자형과 줄 잘림은 실창으로 검수한다. |
| 보안 | 창 내부·독립 승인 모두 명령 전문, 제어·방향 문자 경고, SHA-256 전문, 변경 시 승인 거부, 포인터 전용 승인·삭제, 언어만 바꿀 때 기존 승인 유지. |
| 실동작·회귀 | 격리한 Windows 환경에서 ko → ja → zh → en → ko 저장, 메인·완료·이력·설정·경보·미니 바·승인·트레이·OS 알림 확인. 네 언어 HUD와 선택기 캡처, N14·N15 회귀, fmt·clippy·test·release 빌드. macOS는 실제 검증 여부를 따로 기록한다. |

## N17 관제 화면과 알림음 개선 (2026-12-15, 로컬 v0.2.1)

40. **등록과 표시** — 첫 화면에서 한 번·반복·알람을 선택하면 종류별 입력 예시와 알림 기본값을 적용한 기존 등록 창이 열린다. 저장 전에는 등록하지 않는다. 헤더 추가의 기본값과 승인 절차를 유지한다. 진행 막대는 민트·황색·주황·빨강 순으로 표시하고, 선택 행에 색면을 둔다. 읽기 전용 상태 표시와 조작 가능한 탭을 구분한다. 선택한 활성 타이머의 경과율은 잔여 밀리초와 주기를 기준으로 내림해 발화 전에는 100%가 되지 않는다.
41. **동작** — 대기 계기판은 진입 시 720ms, 선택한 타이머의 진행 막대는 420ms 동안 한 번만 훑는다. 마지막 1분의 사선은 기존 밀리초 표시 주기로 1.6초에 한 칸 이동한다. 창을 열기 전 Windows와 macOS의 동작 줄이기 설정을 한 번 읽어 감속 설정에서는 정적 표시한다. 새 상시 틱이나 매초 소리는 추가하지 않는다.
42. **음향** — N15의 큐·설정·재생 조건·길이는 유지한다. 합성음에 저역 공명을 더하고 알람과 실패음은 홀수 배음과 서로 다른 진폭 변조를 쓴다. 미리 듣기와 알림창의 표시선은 해당 음의 길이를 따른다. 이 표시는 출력 장치의 재생 성공을 보장하지 않는다. 외부 음원이나 작품의 로고·영상을 사용하지 않는다.

검증은 기존 Rust 검사와 Windows 릴리스 빌드, 격리된 실제 창에서 세 종류 등록 진입, 선택·임박·일시정지·미니 바·완료, 설정의 소리 5종 미리 듣기 및 취소, 발화와 무음 확인을 포함한다. macOS 실기 검증은 BLOCKED.

## N18 알림 강도 편집 (2026-12-15, 로컬 v0.2.2)

43. **강도 선택** — 설정에서 종류별 기본값을, 추가·편집에서 개별 타이머 값을 바꾼다. 자동 화면은 짧은 띵을 팝업 하나에, 기본음을 기존 알림 방식에, 사이렌을 적색 경보에 연결한다. 팝업만·적색 경보·직접 선택으로 화면만 따로 바꿀 수 있다. 설정의 축소 화면은 실제 경보를 띄우지 않는다. 기존 기본값은 그대로 읽고 별도 방식을 지정한 이전 타이머는 새 기본 경보에 덮어쓰지 않는다.
44. **소리** — 앱에서 합성한 종소리 260ms와 두 번 오르내리는 사이렌 1900ms를 추가한다. 작게·보통·크게는 기본 진폭의 35%·100%·140%다. 앱의 기존 무음 설정을 우선하고 미리 듣기는 한 번만 재생한다. 소리를 켠 적색 경보의 사이렌만 반복한다. 실패·승인 알림과 시스템 음량은 바꾸지 않는다.
45. **팝업 수명** — 연결된 화면에 클릭을 통과시키는 반투명 적색 면과 테두리를 표시한다. 평소 2초 주기로 밝기를 조절하고 동작 줄이기에서는 고정한다. 같은 타이머의 열린 적색 경보는 한 개로 합친다. 동시에 열린 경보는 배경과 가장 큰 사이렌 음량을 공유한다. 마지막 사이렌 창을 닫으면 소리가, 마지막 적색 경보 창을 닫으면 배경이 사라진다. 스케줄러는 알림에 기존 타이머 ID만 추가한다. 발화 조건, 승인 및 실행, 상태 머신, CLI·IPC·MCP는 유지한다.

검증은 Rust 필수 검사, Windows 릴리스 빌드, 격리된 실제 창에서 네 언어 표시, 저장·취소·재시작·개별 편집, 무음·미리 듣기·단발·반복 경보, 중첩·클릭 통과·배경 복구 및 버튼·Esc·창 닫기 종료를 포함한다. macOS 실기 검증은 BLOCKED.

## N19 데스크톱 비상 경보 (2026-12-15, 로컬 v0.2.3)

46. **최대 102** — 기존 세 가지 알림음 옆에 네 번째 선택지를 둔다. 종류별 기본값과 타이머별 설정에 같은 편집기를 쓴다. 누르면 화면을 자동으로 맞추고, 이후 팝업만·적색 경보·직접 선택을 따로 고를 수 있다. 기존 타이머, 무음 여부, 음량은 유지한다.
47. **개인용 음원** — 사용자가 지정한 사용자가 지정한 영상에서 44.1kHz 16비트 스테레오로 디코딩한 `theme/code102.wav`를 개인 데이터 폴더에 둔다. 앱은 크기를 제한하고 SHA-256으로 설치본을 확인한다. 누락·불일치 시 N18 사이렌을 사용한다. 보통 음량에서는 원음 전체 465,920프레임을 그대로 반복하고 미리 듣기·단발은 두 박자 1.32초에 마지막 20ms만 감쇠한다. 미디어는 Git에서 제외한다.
48. **화면과 종료** — 앱에서 화면마다 반투명 붉은 면과 테두리, 마주 보는 사선, 반대 방향으로 움직이는 상하 경고 띠를 그린다. 음원 강세에 맞춰 띠의 밝기만 부드럽게 조절한다. 동작 줄이기에서는 정지한다. 바탕은 클릭을 통과시키고 중앙 창에서 제목을 확인하고 경보 끄기·Esc로 닫는다. 여러 건이면 최대 단계 화면과 소리를 각각 우선하며 닫은 뒤에는 남은 경보에 맞춘다. 상태 머신, 명령 승인과 실행, CLI·IPC·MCP는 유지한다.

검증 범위는 N19 음원과 알림 선택, 격리한 Windows 데스크톱의 경고 띠·팝업·종료, 빌드와 정적 검사다. 사용자 요청으로 전체 회귀 검증은 중지 상태다. macOS 실기 검증은 BLOCKED.

## N20 Windows 시작 방식과 외부 알림 편집 (2026-12-15, 로컬 v0.2.4)

49. **Windows 실행** — 단일 실행 파일을 GUI 서브시스템으로 빌드한다. 일반 실행과 숨김 실행에는 콘솔을 할당하지 않는다. 서브커맨드와 입력 오류·도움말 출력 시에는 부모 콘솔에 연결을 시도한다. MCP 표준 입출력과 CLI JSON 파이프를 검증한다. PowerShell에서 동기 실행과 종료 코드가 필요할 때 파이프 사용법을 문서화한다.
50. **알림 인터페이스** — `add`와 `timer_add`에서 알림음·음량·화면·무음·개별 채널을 함께 받는다. `notify`와 `timer_notify`는 알림만 부분 수정하며, `reset`은 메시지를 남겨 두고 종류 기본값을 복원한다. GUI와 CLI·MCP가 같은 저장 잠금으로 알림을 포함해 등록한다. 조회값에 실제 표시 채널과 적용 화면을 제공한다. 전역 설정 쓰기, 명령 승인·실행·편집 권한, IPC, 하네스 등록, 자동 시작 설정은 변경하지 않는다.

## N21 선택 메시지 (2026-12-15, 로컬 v0.2.4)

51. **입력과 저장** — 제목과 별도로 입력한 한 줄을 양끝 공백 제거 후 최대 200자로 저장한다. 비워 두면 기존 알림 본문을 사용한다. `NotifyOverride.message`는 GUI·CLI·MCP가 공통으로 읽고 쓰며, 메시지 유무는 개별 강도 설정 여부나 승인 해시에 영향을 주지 않는다. 기존 타이머의 메시지만 바꿀 때 일정·명령과 승인 상태를 유지한다.
52. **화면** — 예약된 알림 전용 발화에서 일반 팝업은 녹색 표시선, 적색 경보는 더 큰 본문과 화면 상단 표지, 최대 102는 위쪽 사선 띠 사이와 중앙 팝업을 쓴다. 배너와 OS 알림은 본문에 표시하고 테두리 단독 표시는 상단 표지를 더한다. 긴 글은 띠에서 줄이고 스크롤 가능한 창에 전문을 둔다. 중첩 시 최고 단계 중 가장 최근의 활성 메시지를 우선한다. 놓침·실패·결과 유실은 기존 진단이 우선한다.

전체 회귀 검사는 사용자 요청으로 중지 상태다. 새 기능에 한정한 검증과 별도 Windows 데스크톱의 무음 실행 결과를 quiet024 보고서에 기록한다. macOS 실기는 BLOCKED.

## N22 macOS 글자 표시와 새 타이머 초기값 (2026-12-15, 로컬 v0.2.5)

53. **macOS 글자 표시** — `gpui-pre-platform`의 `font-kit`을 활성화해 메인 창과 갤러리에서 Core Text를 사용한다. macOS 빌드는 `gpui-pre-macos`의 일반 의존성에 이 기능이 없으면 중단한다. 번들 글꼴과 Windows 렌더러는 유지한다.
54. **시간 초기값** — 새 한 번·반복 타이머의 빈 입력칸은 0분으로 표시하고 시간 선택기는 `00:00:00`에서 시작한다. 직접 입력과 빠른 선택은 유지한다. 1초 이상만 적용·저장할 수 있다. 기존 일정, 알람 시각, 명령 타임아웃은 바꾸지 않는다.

## N23 알림음 세 가지와 영상 사이렌 (2026-12-15, 로컬 v0.2.6)

55. **알림음 통합** — 띵·기본음·사이렌(최대 102)만 제공한다. 별도 합성 사이렌을 제거하고 이전 설정, 타이머, CLI와 MCP의 `siren` 입력은 모두 `code102`로 읽는다. 개별 음량, 무음, 명시적 화면 선택과 메시지는 유지한다. 자동 화면에서는 닫을 때까지 영상 사이렌을 반복하고 미리 듣기와 팝업만 모드에서는 앞 두 박자를 재생한다.
56. **개인 설치본** — Windows와 M5 Kereru용 로컬 빌드에서는 `KANSEITO_CODE102_WAV`로 지정한 원음의 SHA-256을 검증하고 실행 파일에 포함한다. 미디어와 개인 실행 파일은 커밋·공개하지 않는다. 음원을 포함하지 않은 빌드는 외부 테마를 읽고 원음이 없으면 기본음을 쓴다. 원음을 읽지 못한 결과는 캐시하지 않는다.
57. **macOS 재시작** — 설치 중 정상 종료 뒤에도 로컬 소켓이 남아 다음 실행이 거절되는 문제를 M5 Kereru에서 재현했다. macOS에서만 홈 폴더를 잠가 같은 데이터의 동시 실행을 조정한다. 본인 홈과 소유자가 같고 단일 링크인 소켓이 연결을 거부하고 파일 식별자가 유지될 때만 남은 소켓을 정리한다. 활성 리스너, 일반 파일, 심볼릭 링크는 보존한다. 기존 창 표시 신호만 허용한다.

## NET-01 네트워크 관제 (2026-12-16, 설계 승인)

58. **관리 범위** — LAN·Tailscale에서 양쪽이 승인한 서버 하나가 배정한 알림 전용 일정만 동기화한다. 개인 타이머·명령·승인·실행 이력은 서버와 공유하지 않는다. 연결하지 않아도 개인 타이머는 독립적으로 동작한다.
59. **확인** — 일반 확인, 매 회차 다른 네 자리 PIN, 서버 해제를 구분한다. 관리 PIN은 서버에서만 판정·열람한다. 로컬은 사전 입력한 N개로 N회만 예약하며, 다음 PIN을 보충하기 전에는 반복하지 않는다. 창 닫기·음소거·재실행은 확인이 아니다.
60. **복구** — 새 배정·기기 적용·실제 표시·확인·해제 결정을 각각 기록한다. 서버를 영구 분실했을 때 기기 소유자가 관리 관계를 파기해도 미결 건은 미확인으로 분류한다.
61. **자동화** — 서버 CLI는 별도 신원과 기기별 최소 권한을 쓴다. 예약 관리가 해제 권한을 포함하지 않는다. 서버 해제는 별도 위임한 단일 회차에만 허용하고 PIN·명령 실행·권한 부여는 봇에 제공하지 않는다.

## NET-02 단일 앱 통합: 로컬 / 클라이언트 / 서버 (2026-12-17, 로컬 v0.3.0 개발 빌드)

사용자 요청: 앱 하나에서 설정으로 로컬·클라이언트·서버를 고른다. 아래는 승인된 결정(D1~D10)을 실제로 구현한 결과다. NET-01의 네트워크·보안 설계는 바꾸지 않는다.

62. **D1 모드 저장** — `settings.json`의 `mode`(`local`/`client`/`server`, 기본 `local`). 값이 없으면 `managed.sqlite`는 `client`, `server/server.sqlite`는 `server`로 읽고, 둘 다 있으면 `local`과 경고(자동으로 파일을 쓰지 않는다). 알 수 없는 값은 `local`과 `Loaded::error`이며 파일은 그대로 둔다. 판정은 `settings::effective_mode` 한 곳이고 옛 `extra` 보존 규약은 그대로다. 모드를 바꿔도 데이터 파일은 삭제·이동하지 않는다(D8).
63. **D2·D3 역할과 전환 규칙** — 한 PC는 역할 하나만 켠다(`Mode::runs`). 규칙의 원천은 Lean 모델 `formal/Kanseito/Mode.lean`(`modeStep`, 불변식 I1~I5와 가드를 뺀 변형 두 개로 공허하지 않음을 보임, `formal/fixtures/mode.json` 84전이)이고 Rust `mode::apply`가 1:1로 구현하며 `tests/conformance.rs`가 fixture 전체를 대조한다. 규칙: 로컬은 어디로든 허용, 클라이언트 이탈은 미결 관리 의무가 0일 때만, 서버 이탈은 오프라인 영향 확인 뒤에만, 같은 모드는 완전한 no-op, 거부된 전환은 상태·파일을 바꾸지 않는다. 우회는 기존 `관리 연결 폐기…`(`Client::forget`) 하나뿐이며 미확인으로 기록한다. 미결 의무는 새 저장소 없이 `managed.sqlite`에서 읽는다: 표시 전·후의 관리 알림과 서버에 전달하지 못한 확인·결정 이벤트(`client::mode_state`, 읽기 전용).
64. **시작 시 재조정** — 저장 모드가 클라이언트가 아니어도 미결 의무가 있으면 이번 실행은 `client`로 동작하고 이유를 화면에 띄운다(설정은 바꾸지 않음). 폐기한 의무는 세지 않는다. 의무를 읽지 못하면 저장 모드로 시작하고 오류만 알린다(같은 DB를 `Client::open`도 열지 못한다). D1이 모호하면 `local`로 시작하고 설정에서 고르게 안내한다.
65. **D4 관제창** — 서버 관제창은 같은 프로세스의 창(`src/ui/console/`)이다. 헤더 `SERVER` 버튼과 트레이 `서버 관제…`로 열고 이미 열려 있으면 앞으로 가져온다. 서버 모드를 창이 보이게 시작하면 관제창도 자동으로 열린다(결정: 옛 서버 앱이 곧 관제창이었다). `--hidden`이면 창 없이 서버만 돈다. 관제창의 X는 창만 닫고 서버는 계속 동작한다. 서버 중지는 관제창 `서버 중지…` → 확인 모달 → `mode::switch(home, Local, 확인)`으로 `local`을 저장하는 것이며 실제로는 다음 시작에 꺼진다. 독립 서버 프로세스와 `mode::apply`를 우회하는 정지 경로는 없다.
66. **편차: 적용은 다음 시작** — 모드 변경은 저장하고 앱을 다시 시작해 적용한다. 서버·클라이언트 런타임에 정지 경로가 없어 실행 중에 끌 수 없고, 켜는 쪽만 즉시 반영하면 두 역할이 동시에 돌지 않는다는 보장을 복잡하게 만든다. 대신 설정 화면은 켜진 모드(`Runtime.active`)와 저장된 모드를 항상 함께 보여 주고 다르면 재시작을 안내한다. `지금 재시작` 버튼은 두지 않았다: 단일 인스턴스 리스너가 현재 프로세스에 묶여 새 인스턴스를 띄우기 전에 안전하게 해제하는 경로(Windows·macOS 공통, 고아 프로세스 방지)를 견고하게 만들 수 없어 반쯤 동작하는 기능을 내지 않았다.
67. **편차: 서버 이탈 확인은 설정 대화상자 안의 패널** — 별도 모달 대신 대화상자 안에서 오프라인 영향을 설명하고 `취소` / `확인하고 적용`(포인터 클릭 전용)을 받는다. 기존 모달 계층·포커스 순서·aria·Enter 차단 규약을 그대로 쓰기 위해서다. 별도 모달은 필요할 때 후속으로 바꾼다.
68. **서버 모드 앱 종료 확인** — NET-02 U3a가 앱 종료(헤더 `QUIT`, 트레이 `종료`, 닫기 동작이 `앱 종료`일 때의 창 닫기)에서 옛 서버 앱의 종료 경고를 잃었다. 켜진 모드(`Runtime.active`, 저장값이 아님)가 `server`이면 이 세 경로 모두 먼저 확인 대화상자(`hud::dialogs::render_quit_dialog`)를 띄운다: 종료하면 서버도 꺼져 앱을 다시 실행할 때까지 기기가 오프라인이 되고, 이미 기기에 저장된 예약은 계속 울린다. 취소하면 앱·서버·창이 그대로다. 로컬·클라이언트에는 확인이 없고 숨김·자동 시작에도 추가 동작은 없다. 판정은 순수 함수 `hud::logic::needs_quit_confirm`이며, 확인 대화상자는 기존 삭제·완료 비우기 확인과 같이 취소가 첫 포커스이고 Esc가 취소이며 확정은 포인터 클릭만 받는다. 한계: 로그오프·시스템 종료·프로세스 강제 종료 등 OS가 끝내는 경우는 가로챌 수 없어 확인 없이 서버가 꺼진다.
69. **D5 서버 관리 CLI** — `kanseito server <명령>`(`kanseito-server` 인자·JSON·종료 코드 0/1/2/3·이벤트 계약 그대로). 앱이 서버 모드로 실행 중이 아니면 구조화된 `SERVER_UNAVAILABLE`(종료 코드 3)이며 DB 직접 편집과 몰래 서버 기동은 없다. 도움말·입력 오류 검사는 모드와 무관하게 먼저 수행한다. `kanseito mcp`에는 관리 권한이 없다. 편차(알려진 한계): 게이트는 **저장된** 모드를 따른다. 저장은 `server`인데 미결 의무 때문에 이번 시작이 `client`가 되면 CLI는 게이트를 통과해 자격·연결 단계에서 거부되므로, 거부는 유지되지만 오류 메시지가 "서버 모드가 아님"이 아닐 수 있다.
70. **D6 단일 바이너리** — `src/bin/` 전체와 `default-run`을 제거했다. 관제 GUI는 `src/ui/console/`로 옮겼고 글꼴·테마·언어는 앱의 하나뿐인 설정을 공유한다. 옛 이름의 shim·alias는 없다. `tests/network.rs`의 도움말에 옛 이름이 없음을 확인하는 부정 단언은 의도한 것이다. `.github/workflows/build.yml`은 처음부터 `kanseito` 하나만 패키지하므로 바꾸지 않았다.
71. **D7~D10** — 설정 화면 `작동 모드`(카드 3개, 켜짐/저장됨 표시, 거부 사유, `적용(다시 시작 후)`; ko/ja/zh/en)와 첫 실행은 `local`이며 질문 팝업이 없다(D7). 데이터 배치 불변(D8). 단일 인스턴스와 `server.lock` 불변이라 같은 폴더에서 서버를 두 번 열 수 없다(D9). 버전은 0.3.0 유지, mTLS·초대 5분·GUI 전용 승인과 PIN 열람·봇 권한 분리는 약화하지 않았다(D10). 서버·클라이언트 본체(`src/network/**`) 비테스트 코드는 바뀌지 않았다.

DoD(워크트리, 임시 `KANSEITO_HOME`·`KANSEITO_NO_LAUNCH=1`, `--offline --locked`): `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo build --bins`(실행 파일은 `kanseito` 하나), 아래 대상 테스트, `check.ps1`(`lake build`, `sorry` 없음, 표준 공리만, `gen-traces` 결정성과 기존 fixture 불변, `mode.json` 대조), 은닉 GUI 스모크(모드별로 서버·클라이언트 런타임·관리 채널이 정확히 하나만 켜짐).

전체 `cargo test`는 N23의 전체 회귀 중지 지시가 유지되어 실행하지 않았다(BLOCKED, 통과로 쓰지 않는다). 대신 `--test network --test local_pin --test conformance --test core --test schedule --test app_scheduler --test reuse --test cli --test mcp --test settings`, `--lib`, `--bin kanseito`를 돌렸다. `--test autostart`는 실제 레지스트리를 쓰므로 실행하지 않았다.

열린 항목: 서로 다른 두 PC의 LAN·Tailscale 실기, macOS 빌드·실기, Windows Hello 실제 인증은 BLOCKED(장비 없음)이다. 모드 설정 화면·서버 종료 확인·`서버 중지…` 모달의 실제 화면과 키보드·스크린리더 동작은 격리 실행으로 확인해야 한다. 독립 `chal-review`·`chal-security-review`는 아직 하지 않았고, 그 전에는 커밋·통합·설치를 보류한다.


## 원격 저장소 (2026-12-18, 결정 72)

72. **원격** — 위 결정과 비용 표의 "remote 없음"·"로컬 전용"은 2026-12-18에 바뀌었다. GitHub `tipsy-kereru/kanseito`를 `origin`으로 두고 `main`과 태그 `v0.1.0`·`v0.2.0`을 올렸다(사용자 요청의 이름 변경 작업). push·PR은 사용자가 요청할 때만 하고, 새 원격 저장소 생성은 작업공간 계약 6절대로 사전 승인을 받는다. 옛 이름의 GitHub 저장소 `tipsy-kereru/seal-timer`는 `main`·`seal/quiet024`가 모두 현재 `main`의 조상이라 가져올 것이 없고 건드리지 않는다. CI(`build.yml`)는 아티팩트 업로드만 하며 릴리스·서명은 하지 않는다.

73. **기기당 초대 링크 하나** — 서버가 관제창에서 발급한 새 링크는 5분 안에 처음 등록하는 기기 하나만 허용한다. 링크 열기는 동의 화면만 열며, 수신자가 동의하면 서버의 별도 승인 없이 연결한다. 기존 기기와 수동 승인 대기 요청은 보존한다. 서버 목록에서 링크를 삭제하면 미사용 초대는 취소하고 사용한 링크는 해당 기기의 연결까지 폐기한다. 확인하지 않은 알림은 확인으로 집계하지 않는다. 개인 타이머와 서버 배정 목록은 분리한다.

74. **현재 상태와 과거 기록의 구분** — 서버 관제의 큰 알림 카드는 진행 중이거나 예정된 알림에만 사용한다. 종료한 알림은 예약 목록과 분리한 이력에서 확인하며, 예약을 삭제해도 이력을 지우지 않는다. 초대 대기와 연결된 기기를 구분하고 사용한 링크의 해지 동작은 확인 창과 같은 ‘연결 폐기’로 부른다. 클라이언트에서는 연결 상태와 배정 유무를 구분한다. 설정의 모드 변경은 일반 설정 저장과 별도로 적용하며 적용되지 않은 선택을 저장 성공으로 표시하지 않는다.

75. **첫 사용 가이드** — 로컬·서버·클라이언트마다 한 번씩 실제 버튼을 강조해 따라 하게 한다. 단계는 화면 상태에서 정하고 클릭을 막지 않는다. 등록·승인·저장은 사용자가 직접 한다. 끝내거나 건너뛴 모드는 `settings.json`의 `guideSeen`에 남기고 설정에서 다시 볼 수 있다. 이미 연결된 기기에 재등록을 요구하지 않으며, 알림 창이 떠 있는 동안에는 가이드를 숨긴다.

76. **첫 설치 언어** — 결정 37의 기본 한국어를 바꾼다. `settings.json`이 없으면 시스템 표시 언어 목록에서 처음 지원하는 언어(ko·ja·zh·en)를 쓰고, 없으면 영어로 시작한다. 처음 저장할 때 그 값을 기록한다. `language`가 없는 예전 설정 파일은 계속 한국어로 읽는다.

77. **알람의 출처 표시** — 결정 73의 "개인 타이머와 서버 배정 목록은 분리한다"를 바꾼다. 클라이언트 메인 창은 서버에서 받은 알람과 직접 만든 타이머를 한 목록에 보이고 항목마다 출처(`서버`/`직접 만듦`)를 적는다. 서버 알람은 맨 위에 제목·내용·시각·미확인 여부를 보이며 읽기 전용이다. 목록은 직접 만든 타이머가 없어도 왼쪽에 두고 오른쪽에 추가 안내를 보인다. 저장소와 공유 범위는 그대로 나뉘어 있어 서버는 개인 타이머를 볼 수 없다.

78. **알림창은 항상 위** — 서버 알림창, 타이머 팝업, PIN 확인창은 닫힐 때까지 다른 창 위에 둔다. 보통 창으로 열면 메인 창을 누를 때 뒤로 완전히 가려져 울린 알림을 확인하지 못한다. 포커스는 가져오지 않고, 창은 위쪽 띠를 끌어 옮길 수 있다. macOS에서는 다른 앱의 전체 화면 위에도 보이도록 비활성 패널로 연다(보통 창은 항상 위 설정을 해도 전체 화면에 나오지 않는다).

79. **CLI·MCP의 서버와 클라이언트 기능** — 결정 69의 "`kanseito mcp`에는 관리 권한이 없다"를 바꾼다. MCP `server_read`·`server_write`는 `kanseito server`와 같은 허용 목록, 서버 모드 조건, 관리 채널, 프로필 자격을 쓴다. 새 권한 경로는 없으며 조회와 변경은 도구를 나눈다. `status`·`managed`(MCP `app_status`·`managed_list`)는 앱이 저장한 상태를 읽기만 한다. 명령 승인, 서버 알람 확인, 기기 연결, 설정 변경, 끝난 타이머 재사용(결정 22)은 계속 앱에서만 한다. 서버 알람의 글은 신뢰하지 않는 입력으로 안내한다.

80. **보조 기술의 누르기** — GPUI는 보조 기술의 누르기를 요소 가운데 좌표의 마우스 클릭으로 바꾸므로, 스크롤에 가려진 버튼을 누르면 그 자리에 보이는 다른 버튼이, 버튼을 품은 행을 누르면 가운데에 있는 안쪽 버튼이 눌린다. 누를 수 있는 요소는 `ui::press::Press::on_press`만 쓴다. 요소가 보이거나 스크롤에 가려졌을 뿐이면 그 요소의 동작만 직접 부르고, 대화상자가 막고 있으면 무시한다. 승인·거부·삭제 확정 버튼은 화면에 보일 때만 눌린다.

81. **서버가 정하는 알림 강도** — 관리 예약과 즉시 알림에 알림음·화면·음량을 정할 수 있다. 기본은 받는 기기의 설정을 따른다. 기기가 소리를 꺼 두었으면 서버가 정해도 소리는 나지 않는다(사용자 결정). 화면의 `직접 선택`은 기기의 알림 방식이라 서버에서 고르지 않는다. 별도 권한은 두지 않고 예약·즉시 알림 권한에 포함한다. 이전 앱은 모르는 항목이 든 동기화 전체를 거부하므로, 기기가 연결할 때 지원을 알린 경우에만 저장을 받는다.

82. **허용 확인 방식의 변경** — PIN·서버 해제 허용은 연결한 뒤에도 받는 기기의 서버 연결 창에서만 바꾼다(사용자 결정). 서버·CLI·MCP는 바꿀 수 없다. 그 방식을 쓰는 회차가 남아 있거나 반복 예약이 켜져 있으면 서버가 끄기를 거부한다. 기기는 켤 때 먼저, 끌 때 서버가 받아들인 뒤에 적용하고, 통신이 끊겼다 이어질 때마다 현재 값을 서버에 알려 응답을 잃은 경우와 서버 업데이트를 맞춘다. 변경은 감사 기록에 남긴다.
