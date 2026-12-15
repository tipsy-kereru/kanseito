# seal-timer

Windows와 macOS에서 쓰는 개인용 타이머·알람입니다. 실행 파일 하나로 데스크톱 앱, CLI, AI 에이전트용 stdio MCP 서버를 사용합니다. 현재 로컬 버전은 **v0.2.4**입니다([Cargo.toml](Cargo.toml)).

> 알림만 등록하면 바로 활성화됩니다. 명령을 넣으면 **승인 대기(`pending`)** 상태가 됩니다. 승인 창은 자동으로 열릴 수 있지만, 명령은 사용자가 GUI에서 직접 승인해야 실행됩니다.

## 데스크톱 앱

- **첫 타이머 만들기** — 빈 화면에서 `한 번`, `반복`, `알람` 중 하나를 선택하세요. 제목과 시간을 입력하고 `저장`을 누르면 등록됩니다. 헤더의 `추가…`는 기존처럼 반복으로 열립니다.
- **메시지** — 타이머나 알람을 만들거나 편집할 때 경보에 표시할 한 줄을 최대 200자로 입력할 수 있습니다. 비워 두면 기존 안내를 표시합니다. 메시지는 일반 텍스트로 저장되며 명령으로 실행되지 않습니다.
- **관제 화면** — 왼쪽 목록에서 타이머를 선택하면 오른쪽에 남은 시간, 경과율(`ELAPSED`), 다음 발화 시각이 표시됩니다. 마지막 1분에는 붉은 경고선이 움직입니다. 시스템에서 동작 줄이기를 켜고 앱을 다시 시작하면 계기판과 경고선은 정지하고 밀리초를 숨깁니다. 기본 창은 `1100×720`입니다.
- **접기 / 펼치기:** `접기`를 누르면 화면 상단에 항상 위로 표시되는 가로형 미니 바(`480×48`)가 열립니다. 다음 타이머의 남은 시간을 보다가 `펼치기`로 돌아오세요. `닫기`는 기본적으로 트레이로 숨기며, 설정에서 앱 종료로 바꿀 수 있습니다.
- **완료·놓침 보드:** 오른쪽에 놓친 항목을 먼저 보여 줍니다. 놓침이 없으면 `ALL CLEAR` 한 줄로 접혀 완료 이력이 넓어집니다. 항목에서 한 번의 클릭으로 `다시 시작` · `이력` · `편집` · `삭제`를 선택할 수 있습니다. 명령이 있는 단발 타이머를 다시 시작하면 재승인이 필요합니다.
- **알림 강도** — `설정 → 종류별 발화 알림`에서 한 번·반복·알람의 기본값을 정합니다. 타이머 하나에만 적용하려면 `추가` 또는 `편집`에서 `이 타이머만 따로 설정`을 선택하세요.
- **언어:** 설정에서 `한국어`(기본) · `日本語` · `中文` · `EN` 중 하나를 골라 저장하면 재시작 없이 설정, 메인 HUD, 미니 바, 승인 팝업, 트레이와 알림에 반영됩니다. EVA 스타일의 한자·명조 제목과 본문에 OFL CJK 서브셋 글꼴을 내장해 시스템 글꼴 의존성을 줄였습니다. [글꼴 목록](assets/fonts/MANIFEST.txt)과 라이선스는 Windows 압축 폴더의 `licenses/`, macOS 앱의 `Contents/Resources/licenses/`에 있습니다.

## 경보 메시지가 보이는 곳

| 알림 화면 | 메시지 위치 |
|---|---|
| 짧은 띵 · 기본 팝업 | 팝업의 판정 문구 아래 강조 영역 |
| 기본음 · 직접 선택 | 상단 배너와 OS 알림의 본문, 앱 팝업. 테두리 빛만 쓰면 화면 상단에 표시 |
| 적색 경보 | 중앙 팝업의 큰 글자와 화면 상단의 붉은 표지 |
| 최대 102 · 자동 화면 | 중앙 경보창과 각 화면 위쪽 사선 띠 사이 |

긴 메시지는 배너나 띠에서 생략될 수 있습니다. 앱 팝업을 사용하면 본문을 스크롤해 끝까지 읽을 수 있습니다. 메시지는 예약된 알림 전용 타이머의 발화에 적용됩니다. 명령 실패와 놓침은 원래 안내를 유지합니다. 화면 공유 중에는 다른 사람에게도 메시지가 보일 수 있습니다.

## 알림음과 화면 조합

| 알림음 | 화면이 ‘자동’일 때 | 소리를 켰을 때 |
|---|---|---|
| 짧은 띵 | 팝업 하나 | 종소리 한 번, 0.26초 |
| 기본음 | 직접 선택한 알림 방식 | 기존 종류별 알림음 한 번 |
| 사이렌 | 팝업과 붉은 화면 | 음높이가 두 번 오르내리는 1.9초 신호를 팝업을 닫을 때까지 반복 |
| 최대 102 | 모든 화면에 움직이는 비상 경고 띠와 적색 배경, 중앙 경보창 | 약 10.57초 길이의 원음을 닫을 때까지 반복 |

- **최대 102**를 누르면 화면이 자동으로 바뀝니다. `소리 켜기`와 `음량`은 그대로 유지합니다. `미리 듣기`와 `팝업만`에서는 앞 두 박자(1.32초)만 재생합니다. `최대 102`를 다시 누르면 전체 화면으로 돌아갑니다. 동작 줄이기가 켜져 있으면 경고 띠와 배경은 정지합니다.
- [UNKNOWNMAER의 CODE 102 영상](https://www.youtube.com/watch?v=dfWW7oTWhMg)에서 추출한 스테레오 음원을 개인용 `~/.seal-timer/theme/code102.wav`에 설치합니다. 음량 `보통`은 디코딩한 원음 그대로입니다. 파일이 없거나 설치본과 다르면 기존 사이렌으로 대체합니다. 원본 영상과 음원은 저장소에 포함하지 않습니다.
- 화면에서 **팝업만**을 고르면 사이렌도 한 차례만 울립니다. **적색 경보**는 팝업에서 `경보 끄기`를 누르거나 `Esc`로 닫을 때까지 반투명 붉은 배경과 테두리를 유지합니다. 소리를 꺼도 화면은 켜지며 다른 창을 클릭할 수 있습니다.
- **직접 선택**에서는 상단 배너, 테두리 빛, OS 알림, 앱 팝업을 조합합니다. 적색 경보에서 사이렌 또는 최대 102를 고르면 소리가 반복됩니다. 같은 타이머에서 적색 경보가 다시 발생해도 팝업은 겹치지 않습니다.
- **음량**은 작게·보통·크게 세 단계로 앱 알림음에만 적용합니다. `미리 듣기`는 무음 설정 중에도 한 번 재생합니다. 설정의 작은 화면에서 표시 방식을 확인한 뒤 `저장`하세요. 기존 알림 방식과 개별 설정은 유지됩니다.
- 실패 정지·결과 유실은 OS 알림과 앱 팝업, 놓침은 OS 알림과 보드로 표시합니다. 명령 실패와 승인 요청은 별도의 알림음을 사용합니다. OS 알림의 소리는 시스템 설정을 따릅니다.

## v0.2.2 로컬 설치

Windows에서 실행 중인 앱을 종료한 뒤 이 소스 폴더에서 `cargo install --path . --locked --force`로 설치하고 `seal-timer --version`으로 확인합니다. 기존 타이머와 설정은 그대로 사용합니다.

## v0.2.0 다운로드 및 설치

[GitHub Releases에서 v0.2.0](https://github.com/tipsy-kereru/seal-timer/releases/tag/v0.2.0)이 공개되면 아래 두 파일을 **같은 빈 폴더**에 받으세요. GitHub CLI(`gh`)를 쓴다면 해당 폴더에서 플랫폼별 첫 명령으로 내려받을 수 있습니다. 브라우저로 받았다면 `gh` 줄은 건너뛰세요.

| 플랫폼 | 압축 파일 | SHA-256 검증 파일 |
|---|---|---|
| Windows x86_64 | `seal-timer-windows-x86_64.zip` | `seal-timer-windows-x86_64.zip.sha256` |
| macOS arm64 (Apple Silicon) | `seal-timer-macos-arm64.zip` | `seal-timer-macos-arm64.zip.sha256` |

### Windows (PowerShell)

```powershell
gh release download v0.2.0 -R tipsy-kereru/seal-timer -p 'seal-timer-windows-x86_64.zip*'
$zip = 'seal-timer-windows-x86_64.zip'
$expected = (Get-Content "$zip.sha256" -Raw -ErrorAction Stop).Split(' ')[0]
if ((Get-FileHash $zip -Algorithm SHA256 -ErrorAction Stop).Hash -eq $expected) {
    Expand-Archive $zip -DestinationPath . -ErrorAction Stop
    .\seal-timer-windows-x86_64\seal-timer.exe --version
} else {
    throw 'SHA-256 불일치: 설치를 중단합니다.'
}
```

압축을 푼 `seal-timer-windows-x86_64` 폴더를 원하는 위치에 두고 `seal-timer.exe`를 실행하세요. CLI를 어디서나 쓰려면 이 폴더를 `PATH`에 추가하세요.

### macOS (터미널)

```bash
gh release download v0.2.0 -R tipsy-kereru/seal-timer -p 'seal-timer-macos-arm64.zip*'
shasum -a 256 -c seal-timer-macos-arm64.zip.sha256 &&
  ditto -x -k seal-timer-macos-arm64.zip .
```

검증 결과가 `OK`이면 Finder에서 `Seal Timer.app`을 응용 프로그램 폴더로 옮겨 여세요. CLI는 다음과 같이 실행합니다.

```bash
"/Applications/Seal Timer.app/Contents/MacOS/seal-timer" --version
```

앱은 **ad-hoc 서명**이며 Apple Developer ID로 서명하거나 공증하지 않았습니다. 다운로드 격리(Quarantine)로 Gatekeeper가 실행을 막으면 출처와 해시를 확인한 뒤 **시스템 설정 → 개인정보 보호 및 보안 → 그래도 열기**를 선택하세요. **macOS 실기에서 GUI, 미니 바, 알림, 로그인 자동 시작은 아직 검증하지 않았습니다.**

### v0.1.0에서 업데이트

1. 트레이 메뉴에서 **종료**를 선택하고 실행 중인 CLI와 MCP 서버도 종료합니다. 창만 닫으면 앱이 계속 실행될 수 있습니다.
2. 위 절차로 새 압축 파일을 검증하고 풉니다. Windows는 기존 위치의 실행 파일과 동봉 문서·라이선스를, macOS는 `.app` 전체를 교체합니다.
3. 같은 사용자로 다시 실행하면 `%USERPROFILE%\.seal-timer`(macOS `~/.seal-timer`)의 타이머·이력·설정이 자동으로 유지됩니다. `SEAL_TIMER_HOME`을 지정했다면 기존 값을 유지하세요.
4. `seal-timer --version`으로 `0.2.0`을 확인합니다. 실행 파일을 옮겼다면 MCP 등록 경로를 수정하고, 로그인 자동 시작을 사용 중이라면 새 경로에서 `seal-timer autostart on`을 다시 실행하세요.

### 소스에서 설치

CI 기준 Rust `1.100.0`과 Windows MSVC Build Tools 또는 macOS Xcode 및 Metal 도구가 필요합니다. v0.2.0 태그가 공개된 뒤 다음과 같이 설치합니다.

```bash
git clone --branch v0.2.0 https://github.com/tipsy-kereru/seal-timer.git
cd seal-timer
cargo install --path . --locked
```

## CLI 사용법

### Windows에서 실행하기

파일이나 바로가기를 열면 콘솔 창 없이 앱이 시작됩니다. 명령을 호출하는 PowerShell 스크립트에서 종료를 기다리고 `$LASTEXITCODE`를 확인하려면 `seal-timer list | Out-Host`처럼 파이프를 사용하세요. JSON 결과는 `$timers = seal-timer list --json | ConvertFrom-Json`으로 받을 수 있습니다. 표준 입출력을 연결한 MCP 실행 방식은 유지됩니다.

### 빠른 시작 예제

```bash
# 1) 1회 카운트다운 (알림 전용 — 추가 즉시 활성)
seal-timer add --title "라면" --in 3m
seal-timer add --title "발표 10분 전" --in 1h30m

# 2) 반복 타이머 (알림 전용)
seal-timer add --title "물 마시기" --every 30m

# 3) 시각 알람 (로컬 24시간 HH:MM)
seal-timer add --title "오후 회의" --at 15:30                  # 다음 15:30에 1회
seal-timer add --title "출근 스탠드업" --at 09:00 --days mon,tue,wed,thu,fri

# 4) 명령 실행 타이머 (GUI 승인 전까지 pending 대기)
seal-timer add --title "주기 빌드" --in 10m --cmd "cargo build" --cwd "/path/to/repo" --timeout 300s

# 5) 조회 · 제어 · 이력 확인
seal-timer list --json
seal-timer show t1 --json
seal-timer pause t1
seal-timer resume t1
seal-timer fire t1          # 즉시 발화 (승인 대기·일시정지 상태는 거부됨)
seal-timer runs t1 --limit 20 --json
seal-timer rm t1
```

### 메시지와 알림 강도

```powershell
seal-timer add --title "발표" --in 10m --message "회의실로 이동하세요" --tone code102 --sound true --json | ConvertFrom-Json
seal-timer notify t1 --screen popup --volume low | Out-Host
seal-timer notify t1 --message "물 한 잔 마시기" --tone ding | Out-Host
seal-timer notify t1 --reset | Out-Host
```

`add`와 `notify`에 다음 옵션을 사용합니다. MCP에서는 `timer_add`와 `timer_notify`의 같은 이름 필드에 값을 전달합니다.

| CLI 옵션 | 값과 동작 |
|---|---|
| `--message` | 제목과 별도인 한 줄 메시지. 빈 문자열로 지우고 생략하면 유지합니다. |
| `--tone` | `ding`, `standard`, `siren`, `code102`. 음을 선택하면 화면은 자동으로 돌아갑니다. |
| `--screen` | `auto`, `popup`, `red`, `channels`. 음과 함께 지정하면 이 화면을 우선합니다. |
| `--sound` | `true` 또는 `false`. 앱 알림음만 바꿉니다. |
| `--volume` | `low`, `normal`, `high`. 기본 음량은 시스템 설정과 별개입니다. |
| `--methods` | `banner,edge_glow,os_toast,app_popup` 중 선택. 화면은 `channels`로 지정되며 MCP에서는 문자열 배열을 사용합니다. |
| `notify <ID> --reset` | 메시지는 유지하고 종류별 알림 기본값으로 복원합니다. 다른 알림 옵션과 함께 쓸 수 없습니다. |

`list`와 `show`의 JSON 및 MCP 응답에 `message`와 `notify`가 포함됩니다. `notify.screen`은 선택값, `effectiveScreen`은 실제 화면, `methods`는 적용 채널, `custom`은 개별 알림 설정 여부입니다. 메시지만 바꾸면 기존 알림 방식과 명령 승인 상태는 유지됩니다. 음·음량·화면은 한 묶음으로 저장되어 별도 값을 설정하면 나머지 항목도 해당 시점의 값을 유지합니다.

### 명령어 · 옵션 요약

| 명령 / 옵션 | 설명 | 비고 |
|---|---|---|
| `seal-timer [--hidden]` | 데스크톱 GUI 실행 (`--hidden`이면 트레이 상주) | `-V, --version`, `-h, --help` |
| `add --title <T> (--in\|--every\|--at ...)` | 타이머·알람 추가 | `--days`, `--cmd`, `--cwd`, `--timeout`(최대 `600s`), `--json` |
| `notify <ID> [옵션] [--json]` | 메시지·알림 방식 편집 | 일정과 명령은 유지 |
| `list [--json]` | 전체 타이머 목록 조회 | AI/스크립트 연동 시 `--json` 권장 |
| `show <ID> [--json]` | 특정 타이머 상세 조회 | 상태·명령·작업 폴더·타임아웃·승인 상태 포함 |
| `pause <ID>` / `resume <ID>` | 일시정지 / 재개 | 재개 시 즉시 실행하지 않고 다음 회차부터 동작 |
| `rm <ID>` | 타이머 삭제 | — |
| `fire <ID>` | 즉시 실행(앱 없이도 CLI 단독 실행 가능) | 명령 실행 시 최대 `600s` 대기, `pending`/`paused` 거부 |
| `runs <ID> [--limit N] [--json]` | 실행 이력 조회 | 기본 최근 20개(오래된 순 출력) |
| `autostart <on\|off\|status [--json]>` | 로그인 시 `--hidden` 자동 시작 관리 | Windows: `HKCU\...\Run`, macOS: `LaunchAgent` |
| `mcp` | stdio 기반 MCP 서버 실행 | AI 에이전트 하네스에서 실행 |

### 동작 세부 사항 및 종료 코드

- **종료 코드 (`exit code`):** `0` 성공 · `1` 입력/인자 오류 · `2` 상태 때문에 거부(`pending`/`paused`에서 `fire` 호출 등) · `3` 내부/저장소 오류
- **데이터 폴더:** 기본값은 `%USERPROFILE%\.seal-timer\`(macOS `~/.seal-timer/`)이며, `SEAL_TIMER_HOME` 환경 변수로 분리·변경할 수 있습니다(테스트·격리 환경 권장).
- **백그라운드 앱 자동 기동:** `add`, `notify`, `pause`, `resume`, `rm` 성공 후 앱이 꺼져 있으면 `seal-timer --hidden` 실행을 시도합니다. `SEAL_TIMER_NO_LAUNCH=1`로 끌 수 있습니다. `fire`는 앱을 띄우지 않습니다.

---

## MCP 서버 & AI 에이전트 하네스 연동

`seal-timer mcp`는 **stdio MCP 서버**로 동작합니다(`stdout`은 MCP 프로토콜 전용, 진단은 `stderr`). CLI와 같은 데이터 폴더와 파일 잠금을 사용합니다. 추가·일시정지·재개·삭제 후의 앱 자동 기동 규칙도 CLI와 같습니다.

### 제공 MCP 도구 (총 9종)

| 도구 이름 | 필수 / 주요 인자 | 설명 |
|---|---|---|
| `timer_add` | `title`, (`in` \| `every` \| `at` 중 하나), `days?`, `cmd?`, `cwd?`, `timeout?` | 타이머·알람 추가와 메시지·알림 옵션 지정 (`cmd` 없으면 즉시 활성, `cmd` 있으면 `pending`) |
| `timer_notify` | `id`, `message?`, `tone?`, `sound?`, `volume?`, `screen?`, `methods?`, `reset?` | 개별 알림 변경 후 갱신된 타이머 반환 |
| `timer_list` | — | 전체 타이머 목록(`list --json`과 동일 스키마) |
| `timer_show` | `id` | 타이머 상세 정보 |
| `timer_remove` | `id` | 타이머 삭제 |
| `timer_pause` | `id` | 일시정지 |
| `timer_resume` | `id` | 재개 |
| `timer_fire_now` | `id` | 지금 즉시 발화(명령 완료까지 최대 `600s` 대기) |
| `timer_runs` | `id`, `limit?` | 실행 이력(`runs --json`과 동일 스키마) |

오류 응답은 MCP `isError` 페이로드 `{"error":{"kind":"input|state|internal","message":...}}` 형식을 따릅니다(`input` → exit 1, `state` → exit 2, `internal` → exit 3 대응).

`timer_add`의 메시지와 최대 단계 예시

```json
{"title":"발표 준비","in":"10m","message":"자료를 열고 회의실로 이동하세요","tone":"code102","sound":true}
```

`timer_notify`의 기존 타이머 수정 예시

```json
{"id":"t1","message":"물 한 잔 마시기","tone":"ding","screen":"popup","volume":"low"}
```

### AI 에이전트 하네스 등록 예시

아래 예시는 사용자의 전역/프로젝트 설정을 변경하므로 직접 실행해 등록하세요.

#### 1) Claude Code

```bash
# Windows 예시 (설치 폴더를 PATH에 추가한 경우)
claude mcp add seal-timer -- seal-timer.exe mcp

# macOS 예시
claude mcp add seal-timer -- "/Applications/Seal Timer.app/Contents/MacOS/seal-timer" mcp
```

전역 등록 없이 한 세션만 일회성으로 쓰려면 `seal.json`을 만든 뒤 `--strict-mcp-config`를 사용할 수 있습니다:

```bash
claude -p --strict-mcp-config --mcp-config seal.json "10분 뒤에 빌드 확인 알람 걸어줘"
```

#### 2) OpenAI Codex CLI

```bash
codex mcp add seal-timer -- seal-timer mcp
```
(`seal-timer`가 `PATH`에 없다면 실행 파일 전체 경로를 입력하세요.)

#### 3) 범용 MCP 설정 JSON (`mcpServers` — Antigravity · Cursor · Claude Desktop · Hermes 등)

Windows 예시:
```json
{
  "mcpServers": {
    "seal-timer": {
      "command": "C:\\path\\to\\seal-timer.exe",
      "args": ["mcp"]
    }
  }
}
```

macOS 예시:
```json
{
  "mcpServers": {
    "seal-timer": {
      "command": "/Applications/Seal Timer.app/Contents/MacOS/seal-timer",
      "args": ["mcp"]
    }
  }
}
```

## 외부 명령 승인과 보안

CLI의 `--cmd` 또는 MCP `timer_add`의 `cmd`로 등록한 새 명령 타이머를 감지하면 GUI가 독립 승인 팝업을 엽니다. **설정 → 외부 명령 승인 → 외부 CLI·MCP 명령 등록 시 승인 팝업 자동 열기**는 기본 켜짐입니다(`settings.json`의 `autoApprovalPopup: true`, Rust 필드 `auto_approval_popup`). 앱을 시작할 때는 등록 후 15초 이내인 대기 항목만 자동으로 띄웁니다. 팝업을 끄거나 닫아도 대기 상태는 유지되며 메인 목록의 `승인…`에서 검토할 수 있습니다.

1. **원문 확인:** 명령 전문을 끝까지 스크롤하고 작업 폴더(`cwd`)와 타임아웃을 확인하세요. 고정폭 표시(`visible_mono`)는 명령과 경로에 숨은 문자나 글자 순서를 바꾸는 제어 문자가 있으면 빨간 밑줄로 강조합니다. 유니코드 코드 포인트(`⟦U+XXXX⟧`)는 화면에 `\u{XXXX}` 형식으로 나타납니다. 예를 들어 제로 폭 공백은 `\u{200B}`입니다.
2. **승인 또는 거부:** 명령·작업 폴더·타임아웃의 SHA-256 해시 64자를 16자씩 네 묶음으로 표시합니다. 승인과 거부·삭제는 포인터 클릭으로만 확정할 수 있습니다. `Enter`나 `Space`로는 승인되지 않습니다. CLI와 MCP에는 승인·명령 편집 기능이 없습니다.
3. **무결성 재확인:** 승인 시 표시한 해시와 현재 값을 다시 비교합니다. 창을 연 뒤 내용이 바뀌었다면 `COMMAND CHANGED (F12)`로 승인을 거부합니다. 승인 후에도 저장된 명령 원문에서 해시를 다시 계산하며, 승인과 일치하지 않으면 실행하지 않고 재승인을 요구합니다.

이 보호는 공식 CLI·MCP를 통한 요청에 적용됩니다. 같은 OS 사용자 권한으로 `timers.json`의 명령과 승인 해시를 함께 조작하는 프로세스까지 차단하지는 못합니다. 출처를 모르는 명령은 승인하지 마세요.

## 개발 · 테스트 · CI

### 로컬 검사 및 형식 명세

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

- 테스트를 돌릴 때는 사용자 실제 데이터 폴더를 건드리지 않도록 항상 임시 `SEAL_TIMER_HOME`과 `SEAL_TIMER_NO_LAUNCH=1`을 함께 사용하세요.
- 로컬 `.app` 번들 생성과 기기별 확인 절차는 [macOS 개발·실기 검증 가이드](docs/macos-dev.md)를 참고하세요.
- 상태 머신 전이·승인 불변식을 변경할 때는 Lean 4 형식 명세([`formal/`](formal/README.md))를 먼저 확인·증명하고 `fixtures/traces.json` 적합성 테스트를 함께 통과해야 합니다.

### GitHub Actions 워크플로

[빌드 워크플로](.github/workflows/build.yml)는 Rust `1.100.0`으로 Windows x86_64와 macOS arm64를 검사·빌드합니다. ZIP과 SHA-256 파일을 Actions 아티팩트로 30일간 보관하며, 태그나 GitHub Release를 자동 생성하지 않습니다.
