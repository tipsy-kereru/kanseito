# seal-timer

개인 로컬 데스크톱 타이머/알람. 발화 시 알림, 선택적으로 임의 명령 실행. CLI와 MCP(stdio)로 조작한다.
배포·원격 없음. 데이터 폴더는 `%USERPROFILE%\.seal-timer\`(`SEAL_TIMER_HOME`으로 변경).

## CLI

```
seal-timer add --title "물 마시기" --every 30m                 # 알림 전용: 바로 활성
seal-timer add --title "빌드" --in 10m --cmd "cargo build"      # 명령 포함: 승인 대기(pending)
seal-timer add --title "출근" --at 09:00 --days mon,tue,wed,thu,fri
seal-timer list [--json]
seal-timer show t1 [--json]
seal-timer pause t1 | resume t1 | rm t1
seal-timer fire t1            # 지금 실행(명령은 타임아웃, 최대 600초까지 기다림)
seal-timer runs t1 [--limit 20] [--json]
```

exit code: 0 성공 · 1 입력 오류 · 2 상태 때문에 거부 · 3 내부 오류.
쓰기 명령 뒤 앱이 안 떠 있으면 `--hidden`으로 자동 실행한다(`SEAL_TIMER_NO_LAUNCH=1`로 끔).

## 승인은 GUI에서만

**명령이 있는 타이머는 사용자가 GUI에서 명령 전문을 확인하고 승인해야 실행된다.**
CLI·MCP로 만든 명령 타이머는 `pending`이며, 승인 도구·명령 편집 도구는 일부러 없다(명령을 바꾸면 재승인).
`fire`·`timer_fire_now`도 승인 전에는 거부된다(상태 오류).

범위: 이 통제는 공식 CLI/MCP 경로를 보호한다. 같은 사용자 권한의 다른 프로세스가 저장 파일
(`timers.json`)을 직접 고치는 것은 OS 권한 경계 밖이라 막지 못한다(F16). GUI가 승인된 모든 명령의
전문·cwd·타임아웃·승인 시각을 항상 보여 주어 변조를 드러낸다.

## MCP 서버

`seal-timer mcp`는 stdio MCP 서버다(저장소를 CLI처럼 직접 사용, 앱 IPC 없음). 도구:

| 도구 | 인자 | 설명 |
|---|---|---|
| `timer_add` | `title`, `in`/`every`/`at`(하나), `days`, `cmd`, `cwd`, `timeout` | 추가. `cmd`가 있으면 pending |
| `timer_list` | - | 목록(`list --json`과 같은 스키마) |
| `timer_show` | `id` | 상세(`show --json`) |
| `timer_remove` | `id` | 삭제 |
| `timer_pause` / `timer_resume` | `id` | 일시정지 / 재개 |
| `timer_fire_now` | `id` | 지금 실행. 명령은 끝날 때까지(최대 600초) 기다림 |
| `timer_runs` | `id`, `limit` | 이력(`runs --json`) |

오류는 `isError` 결과의 `{"error":{"kind":"input|state|internal","message":...}}`이고 kind는 CLI exit code 1·2·3에 대응한다.

### 하네스 등록 예시 (실행하지 않았음 — 전역 설정이 바뀌므로 직접 실행)

먼저 `cargo build --release`로 `target\release\seal-timer.exe`를 만든다.

```
claude mcp add seal-timer -- D:\path\to\seal-timer.exe mcp
codex mcp add seal-timer -- D:\path\to\seal-timer.exe mcp
```

일회성(등록 없이 한 세션만): `claude -p --strict-mcp-config --mcp-config seal.json ...`
(`seal.json` = `{"mcpServers":{"seal":{"command":"D:/path/to/seal-timer.exe","args":["mcp"]}}}`).

## 개발

```
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

테스트는 항상 임시 `SEAL_TIMER_HOME`과 `SEAL_TIMER_NO_LAUNCH=1`을 쓴다. 상태 머신 변경은 `formal/`(Lean)을 먼저 본다.

## 로그인 자동 시작 (Windows / macOS)

```
seal-timer autostart on      # 현재 실행 파일을 로그인 시 --hidden으로 실행하도록 등록
seal-timer autostart status [--json]
seal-timer autostart off    # 등록 제거(없으면 변경 없음)
```

- Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`의 `seal-timer` 값. macOS: `~/Library/LaunchAgents/com.seal-timer.plist`(코드만, 실기 검증 BLOCKED).
- 등록 명령에는 `SEAL_TIMER_HOME`이 들어가지 않는다. 로그인 시 실행은 기본 데이터 폴더를 쓴다.
- 앱 실행 파일을 옮기면 `status`가 "다름"을 알리므로 `on`을 다시 실행한다.
