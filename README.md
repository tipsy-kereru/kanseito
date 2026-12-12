# seal-timer

로컬 환경에서 동작하는 개인용 데스크톱 타이머 · 알람 · 조건부 명령 실행기입니다.
EVA HUD 스타일의 **데스크톱 GUI 앱(Windows · macOS)** 과 **CLI**, **AI 에이전트용 stdio MCP 서버**를 하나의 단일 바이너리(`seal-timer`)로 제공합니다.

> **핵심 보안 원칙 — 승인은 GUI에서만:** CLI나 AI 에이전트(MCP)로 명령(`--cmd`)이 포함된 타이머를 만들면 즉시 실행되지 않고 **`승인 대기(pending)`** 상태로 멈춥니다. 반드시 사용자가 GUI에서 명령 전문(숨은 유니코드 강조 포함)·작업 폴더·타임아웃·SHA-256 해시를 눈으로 확인하고 승인해야 실행됩니다.

---

## 주요 기능

- **3가지 스케줄 방식:** 1회 카운트다운(`--in 5m`), 반복 간격(`--every 30m`), 로컬 시각 알람(`--at 09:00` / `--days mon,tue,wed,thu,fri`)
- **EVA HUD 데스크톱 앱 (`1100×720` 고정 창):**
  - **좌측 계기판 목록:** 실행·임박(`<= 1m`)·재시도·실패 정지·일시정지·승인 대기·변조 의심·완료·놓침 상태를 한눈에 구분
  - **우측 완료 · 놓침 보드:** 놓친 알람 우선 복구 카드(`놓침 0`일 때는 `ALL CLEAR`로 압축), 최근 완료 이력 및 1클릭 `다시 시작` · `이력` · `편집` · `삭제`
  - **최상단 미니 바 (`접기`):** 메인 창을 숨기고 데스크톱 최상단에 가로 미니 바를 띄워 가장 빨리 끝날 타이머·알람을 우선 표시하며, 종료 시 다음 항목으로 좌→우 슬라이드 전환
  - **트레이 연동 (`닫기`):** 설정에 따라 닫기 시 시스템 트레이로 최소화하거나 앱 전체 종료
  - **종류별 알림:** 경보/경고/주의 발화 팝업, 상단 HUD 배너, 화면 테두리 글로우, 종류별 사운드 및 타이머별 알림 오버라이드
- **CLI & MCP 통합:** 터미널 스크립트 및 Claude Code · OpenAI Codex CLI 등 AI 에이전트 하네스에서 타이머 생성·조회·제어·이력 확인

---

## 릴리즈 및 배포 정보 (`v0.1.0`)

- **현재 버전 / 태그:** `v0.1.0` ([`Cargo.toml`](Cargo.toml) 기준 `0.1.0`)
- **저장소:** [tipsy-kereru/seal-timer](https://github.com/tipsy-kereru/seal-timer)
- **배포 방식:** 현재 별도 GitHub Release 페이지(`gh release`)는 생성하지 않고, `.github/workflows/build.yml`이 `main` 브랜치 또는 `v*` 태그 push 시 **GitHub Actions 아티팩트**를 자동 빌드해 업로드합니다(보관 기간 **30일**).

| 플랫폼 | 타깃 / 러너 | 검사 항목 | 아티팩트 파일 (`.sha256` 포함) |
|---|---|---|---|
| **Windows** | `x86_64-pc-windows-msvc` (`windows-latest`) | `fmt --check` · `clippy -D warnings` · `test` · `build --release` | `seal-timer-windows-x86_64.zip` |
| **macOS** | `aarch64-apple-darwin` (`macos-15`) | `clippy -D warnings` · `test` · `build --release` · `.app` ad-hoc 서명 | `seal-timer-macos-arm64.zip` (`Seal Timer.app`) |

> **macOS 안내:** `Seal Timer.app`은 Apple Developer ID 공증 없이 **ad-hoc 서명(`codesign --sign -`)** 으로 패키징됩니다. 또한 CI에서 macOS 컴파일·`clippy`·`cargo test`·번들링까지는 통과를 검증했으나, **실제 macOS GUI 런타임(창 숨김·복원, 미니 바, 알림, LaunchAgent)은 실기 미검증 상태**입니다.

---

## 설치 방법

### 1. Windows (`x86_64`) — 권장

GitHub CLI(`gh`)가 로그인되어 있다면 최근 성공한 워크플로에서 바로 받아 무결성 검증 후 설치할 수 있습니다. (웹 브라우저에서 **GitHub Actions → `build` 최신 성공 실행 → Artifacts**로 직접 다운로드해도 됩니다.)

```powershell
# 1) 최근 성공한 CI 실행 ID 확인
gh run list -R tipsy-kereru/seal-timer --status success --limit 5

# 2) 임시 폴더에 Windows 아티팩트 다운로드 (<RUN_ID> 교체)
$tmp = Join-Path $env:TEMP 'seal-timer-install'
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
gh run download <RUN_ID> -R tipsy-kereru/seal-timer -n seal-timer-windows-x86_64 -D $tmp

# 3) SHA-256 무결성 검증
Get-FileHash -Algorithm SHA256 (Join-Path $tmp 'seal-timer-windows-x86_64.zip')
Get-Content (Join-Path $tmp 'seal-timer-windows-x86_64.zip.sha256')

# 4) 압축 해제 후 PATH에 있는 폴더(예: %USERPROFILE%\.cargo\bin)로 복사
Expand-Archive -Path (Join-Path $tmp 'seal-timer-windows-x86_64.zip') -DestinationPath $tmp -Force
Copy-Item (Join-Path $tmp 'seal-timer-windows-x86_64\seal-timer.exe') "$env:USERPROFILE\.cargo\bin\seal-timer.exe" -Force

# 5) 동작 및 로그인 자동 시작 확인
seal-timer --version
seal-timer autostart on
```

- 실행 파일 위치를 옮겼다면 `seal-timer autostart status` 확인 후 `seal-timer autostart on`을 다시 실행하세요.

### 2. macOS (`Apple Silicon arm64`)

```bash
# 1) 아티팩트 다운로드 (<RUN_ID> 교체)
mkdir -p /tmp/seal-timer-install
gh run download <RUN_ID> -R tipsy-kereru/seal-timer -n seal-timer-macos-arm64 -D /tmp/seal-timer-install

# 2) SHA-256 검증
(cd /tmp/seal-timer-install && shasum -a 256 -c seal-timer-macos-arm64.zip.sha256)

# 3) 압축 해제 후 /Applications 배치
ditto -x -k /tmp/seal-timer-install/seal-timer-macos-arm64.zip /tmp/seal-timer-install/out
cp -R "/tmp/seal-timer-install/out/Seal Timer.app" /Applications/
```

- **Gatekeeper 처음 열기:** ad-hoc 서명 앱이므로 첫 실행 시 경고가 뜹니다. Finder에서 **Control-클릭(우클릭) → 열기 → 열기** 또는 실행 시도 후 **시스템 설정 → 개인정보 보호 및 보안 → "그래도 열기"** 를 선택하세요. 출처를 직접 확인한 뒤 터미널에서 `xattr -dr com.apple.quarantine "/Applications/Seal Timer.app"`로 격리 속성을 해제할 수도 있습니다.
- **macOS CLI 실행 경로:**
  ```bash
  "/Applications/Seal Timer.app/Contents/MacOS/seal-timer" list
  "/Applications/Seal Timer.app/Contents/MacOS/seal-timer" autostart on
  ```
- ad-hoc 서명은 새 빌드로 교체할 때마다 서명 해시가 바뀌므로 macOS 알림 권한을 다시 물을 수 있습니다.

### 3. 소스에서 직접 빌드

- **필수 도구:** Rust `1.100.0` (`.github/workflows/build.yml` 기준), C/빌드 툴체인(Windows: MSVC Build Tools, macOS: Xcode + Metal toolchain)

```bash
git clone https://github.com/tipsy-kereru/seal-timer.git
cd seal-timer
cargo install --path . --locked
```

---

## CLI 사용법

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

### 명령어 · 옵션 요약

| 명령 / 옵션 | 설명 | 비고 |
|---|---|---|
| `seal-timer [--hidden]` | 데스크톱 GUI 실행 (`--hidden`이면 트레이 상주) | `-V, --version`, `-h, --help` |
| `add --title <T> (--in\|--every\|--at ...)` | 타이머·알람 추가 | `--days`, `--cmd`, `--cwd`, `--timeout`(최대 `600s`), `--json` |
| `list [--json]` | 전체 타이머 목록 조회 | AI/스크립트 연동 시 `--json` 권장 |
| `show <ID> [--json]` | 특정 타이머 상세 조회 | 상태·명령·타임아웃·해시 포함 |
| `pause <ID>` / `resume <ID>` | 일시정지 / 재개 | 재개 시 즉시 실행하지 않고 다음 회차부터 동작 |
| `rm <ID>` | 타이머 삭제 | — |
| `fire <ID>` | 즉시 실행(앱 없이도 CLI 단독 실행 가능) | 명령 실행 시 최대 `600s` 대기, `pending`/`paused` 거부 |
| `runs <ID> [--limit N] [--json]` | 실행 이력 조회 | 기본 최근 20개(오래된 순 출력) |
| `autostart <on\|off\|status>` | 로그인 시 `--hidden` 자동 시작 관리 | Windows: `HKCU\...\Run`, macOS: `LaunchAgent` |
| `mcp` | stdio 기반 MCP 서버 실행 | AI 에이전트 하네스에서 실행 |

### 동작 세부 사항 및 종료 코드

- **종료 코드 (`exit code`):** `0` 성공 · `1` 입력/인자 오류 · `2` 상태 때문에 거부(`pending`/`paused`에서 `fire` 호출 등) · `3` 내부/저장소 오류
- **데이터 폴더:** 기본값은 `%USERPROFILE%\.seal-timer\`이며, `SEAL_TIMER_HOME` 환경 변수로 분리·변경할 수 있습니다(테스트·격리 환경 권장).
- **백그라운드 앱 자동 기동:** 쓰기 명령(`add`, `pause`, `resume`, `rm`, `fire`) 실행 시 앱이 떠 있지 않으면 자동으로 `seal-timer --hidden`을 백그라운드에 띄웁니다(`SEAL_TIMER_NO_LAUNCH=1` 설정 시 비활성화).

---

## MCP 서버 & AI 에이전트 하네스 연동

`seal-timer mcp`는 **stdio MCP 서버**로 동작합니다(`stdout`은 MCP 프로토콜 전용, 진단은 `stderr`). CLI와 동일한 파일 락(`SEAL_TIMER_HOME`)을 사용하며 앱이 꺼져 있으면 쓰기 도구 실행 후 `--hidden` 백그라운드를 자동 실행합니다.

### 제공 MCP 도구 (총 8종)

| 도구 이름 | 필수 / 주요 인자 | 설명 |
|---|---|---|
| `timer_add` | `title`, (`in` \| `every` \| `at` 중 하나), `days?`, `cmd?`, `cwd?`, `timeout?` | 타이머·알람 추가 (`cmd` 없으면 즉시 활성, `cmd` 있으면 `pending`) |
| `timer_list` | — | 전체 타이머 목록(`list --json`과 동일 스키마) |
| `timer_show` | `id` | 타이머 상세 정보 |
| `timer_remove` | `id` | 타이머 삭제 |
| `timer_pause` | `id` | 일시정지 |
| `timer_resume` | `id` | 재개 |
| `timer_fire_now` | `id` | 지금 즉시 발화(명령 완료까지 최대 `600s` 대기) |
| `timer_runs` | `id`, `limit?` | 실행 이력(`runs --json`과 동일 스키마) |

오류 응답은 MCP `isError` 페이로드 `{"error":{"kind":"input|state|internal","message":...}}` 형식을 따릅니다(`input` → exit 1, `state` → exit 2, `internal` → exit 3 대응).

### AI 에이전트 하네스 등록 예시

아래 예시는 사용자의 전역/프로젝트 설정을 변경하므로 직접 실행해 등록하세요.

#### 1) Claude Code

```bash
# Windows 예시 (설치 경로에 맞게 지정)
claude mcp add seal-timer -- "%USERPROFILE%\.cargo\bin\seal-timer.exe" mcp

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

### AI 에이전트 실전 워크플로 팁

- **알림 · 리마인더 (`cmd` 없음):** 에이전트가 `timer_add(title="PR 체크 확인", in="15m")`를 호출하는 즉시 활성화되어 지정 시각에 데스크톱 팝업·사운드·배너로 알려 줍니다.
- **자동 명령 타이머 (`cmd` 포함):** 에이전트가 `timer_add(title="테스트 재실행", every="30m", cmd="cargo test", cwd="...")`로 등록하면 타이머는 `pending` 상태로 들어갑니다. 사용자가 `seal-timer` GUI 목록에서 명령을 검토하고 승인 버튼을 눌러야 실제 실행이 시작됩니다.

---

## 보안 모델 (승인은 GUI에서만)

- **CLI · MCP 신뢰 경계:** CLI와 MCP에는 고의로 **승인 도구(`approve`)나 명령 수정 도구를 두지 않았습니다.** AI 에이전트가 프롬프트 인젝션이나 오작동으로 위험한 셸 명령을 등록하더라도 GUI 승인 없이는 단 한 번도 실행되지 않습니다.
- **해시 고정 및 자동 강등:** 승인 시 사용자가 GUI 화면에서 확인한 `(명령어, cwd, timeout)`의 SHA-256 해시를 저장합니다. 명령 텍스트·작업 폴더·타임아웃이 바뀌거나 완료된 명령 타이머를 `다시 시작(reuse)`하면 즉시 `pending` 상태로 돌아가 재승인을 요구합니다.
- **숨은 문자 가시화:** Zero-width space나 양방향(bidi) 제어 문자 등 보이지 않는 문자가 명령에 섞여 있으면 승인 창에서 `⟦U+XXXX⟧` 형태로 강조해 드러냅니다.
- **권한 범위 안내 (F16):** 이 통제는 공식 CLI/MCP 경로와 GUI 승인 사이의 경계를 보호합니다. 동일한 OS 사용자 권한으로 동작하는 악성 프로세스가 데이터 폴더(`timers.json`)를 직접 변조하는 것까지 OS 수준에서 차단하지는 않으며, 대신 GUI가 승인된 모든 명령의 전문·경로·해시 변조 의심(`SUSPECT`) 상태를 투명하게 표시합니다.

---

## 개발 · 테스트 · CI

### 로컬 검사 및 형식 명세

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

- 테스트를 돌릴 때는 사용자 실제 데이터 폴더를 건드리지 않도록 항상 임시 `SEAL_TIMER_HOME`과 `SEAL_TIMER_NO_LAUNCH=1`을 함께 사용하세요.
- 상태 머신 전이·승인 불변식을 변경할 때는 Lean 4 형식 명세([`formal/`](formal/README.md))를 먼저 확인·증명하고 `fixtures/traces.json` 적합성 테스트를 함께 통과해야 합니다.

### GitHub Actions 워크플로

[`.github/workflows/build.yml`](.github/workflows/build.yml)은 최소 권한(`contents: read`, 시크릿 미사용)으로 동작하며 `RUST_TOOLCHAIN`(`1.100.0`)을 고정해 Windows `x86_64`와 macOS `arm64` 패키지를 빌드합니다.
