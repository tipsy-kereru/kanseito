# macOS 개발·실기 검증 가이드

## 1. 현재 상태 (v0.2.5)

- **글자 표시** — GPUI 0.3.16의 macOS 백엔드는 `font-kit`이 꺼지면 `NoopTextSystem`을 사용합니다. 이때 글꼴 등록이 성공해도 모든 글리프의 크기가 0입니다. [Cargo.toml](../Cargo.toml)에서 `gpui_platform`의 `font-kit`을 켰고 macOS 빌드에서 실제 의존성에 이 기능이 포함됐는지 검사합니다.
- **실기 확인** — Apple Silicon과 macOS 27.2.1 환경에서 v0.2.4의 글자 누락을 재현한 뒤 v0.2.5 메인 창, 추가 창, 시간 선택기의 한글·영문·숫자 표시를 확인했습니다. 이 검증은 `gpui_platform/runtime_shaders`로 빌드했습니다.

- **이전 버전(v0.2.0) CI** — [GitHub Actions 빌드](../.github/workflows/build.yml)의 `macos-15`(arm64)에서 `cargo clippy`, `cargo test`, `cargo build --release`, `Kanseito.app` 생성, ad-hoc 서명(`codesign --force --deep --sign -`)과 엄격 검증(`--verify --deep --strict`)까지 통과했습니다.
- **미검증(BLOCKED)** — 미니 바, 트레이, OS 알림, 사운드, 로그인 자동 시작과 전체 언어 전환은 이번 실기 검증 범위 밖입니다. 아래 체크리스트는 합격 기준이지 실행 결과가 아닙니다.

## 2. 개발 환경 준비 · 로컬 빌드 · 번들링

Apple Silicon Mac에 rustup과 Xcode 및 Command Line Tools를 준비합니다. GPUI 셰이더 빌드에는 Metal 도구도 필요합니다. 저장소 루트에서 **새 Bash 세션**을 열고 아래 블록을 순서대로 실행하세요. 로컬에서는 `RUSTUP_TOOLCHAIN`으로 이 셸에만 버전을 고정합니다. `fmt`는 CI의 Windows 잡에서 실행하지만 로컬 검사에도 포함합니다.

```bash
set -euo pipefail
export RUSTUP_TOOLCHAIN=1.100.0
rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal --component clippy,rustfmt
rustc -vV  # host: aarch64-apple-darwin, release: 1.100.0 확인
xcodebuild -version
if ! xcrun -sdk macosx metal -v >/dev/null 2>&1; then
  xcodebuild -downloadComponent MetalToolchain
fi
xcrun -sdk macosx metal -v

KANSEITO_HOME=$(mktemp -d)
export KANSEITO_HOME KANSEITO_NO_LAUNCH=1
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

`KANSEITO_HOME`은 테스트 데이터를 격리하고 `KANSEITO_NO_LAUNCH=1`은 CLI·MCP가 앱을 자동으로 띄우지 않게 합니다. 실기 확인 때도 같은 환경에서 앱을 직접 실행하세요.

Metal 도구를 추가로 설치하지 않고 로컬 빌드하려면 위의 Metal 도구 확인·다운로드 단계를 건너뛰고 `cargo clippy`, `cargo test`, `cargo build`에 각각 `--features gpui_platform/runtime_shaders`를 추가하세요. 예를 들어 `cargo build --release --locked --features gpui_platform/runtime_shaders`를 사용합니다. 이 경우 앱 실행 시 Metal 셰이더를 컴파일합니다.

**번들 생성:** 기존 `dist/Kanseito.app`이 있으면 먼저 다른 곳으로 옮기세요. 아래 절차는 CI와 달리 기존 앱을 삭제하지 않습니다. `LSMinimumSystemVersion`은 GPUI Metal 셰이더의 최소 대상인 `12.0`입니다.

```bash
DIST_DIR=dist
name=kanseito-macos-arm64
pkgid=$(cargo pkgid)
version=${pkgid##*[#@]}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Cargo 버전 해석 실패: $pkgid"; exit 1; }
app="$DIST_DIR/Kanseito.app"
mkdir -p "$DIST_DIR"
mkdir "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/licenses"
cp target/release/kanseito "$app/Contents/MacOS/kanseito"
cp assets/icons/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
cp README.md "$app/Contents/Resources/"
cp assets/fonts/OFL-*.txt assets/fonts/MANIFEST.txt "$app/Contents/Resources/licenses/"
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>com.kanseito</string>
  <key>CFBundleExecutable</key><string>kanseito</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleName</key><string>Kanseito</string>
  <key>CFBundleDisplayName</key><string>Kanseito</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>Find or advertise Kanseito servers on your local network when you enable LAN discovery.</string>
  <key>NSBonjourServices</key><array><string>_kanseito._tcp</string></array>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist"
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict --verbose=2 "$app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$DIST_DIR/$name.zip"
(cd "$DIST_DIR" && shasum -a 256 "$name.zip" > "$name.zip.sha256" && cat "$name.zip.sha256")
```

결과물은 `dist/Kanseito.app`, `dist/kanseito-macos-arm64.zip`, `dist/kanseito-macos-arm64.zip.sha256`입니다.

## 3. macOS 구현 맵

| 영역 · 소스 | 동작과 주의점 |
|---|---|
| 메인 창 · [window.rs](../src/ui/window.rs) | `1100×720` 고정. `is_resizable: false`와 `configure_main_window`의 `NSWindowStyleMask::Resizable` 제거로 리사이즈·줌을 막습니다. `접기`는 메인을 숨기고 미니 바를 열며, HUD와 macOS의 `닫기`는 모두 `CloseAction` 설정을 따릅니다. |
| 미니 바 · [overlays.rs](../src/ui/hud/overlays.rs), [parts.rs](../src/ui/hud/parts.rs) | `MiniBarView`는 기본 화면 상단 중앙에 `480×48`로 열립니다. 몸통은 `WindowControlArea::Drag`, `펼치기`는 `HudWinCtrlButton`의 `.occlude()`로 드래그와 분리합니다. |
| 미니 바·승인 팝업 · [window.rs](../src/ui/window.rs) | 둘 다 `WindowKind::PopUp`, `focus: false`, `NSFloatingWindowLevel`, `NSWindowCollectionBehavior::CanJoinAllSpaces`를 씁니다. `with_ns_window`는 `setHidesOnDeactivate(false)`와 `setCanHide(false)`를 적용하고 `orderFrontRegardless()`로 앱을 활성화하지 않고도 창을 올립니다. |
| 명령 승인 · [dialogs.rs](../src/ui/hud/dialogs.rs), [store.rs](../src/store.rs) | `ApprovalPopupView`가 자동으로 열려도 명령은 승인 대기 상태입니다. 승인·거부·삭제는 `.click_only()`로 포인터 입력만 받습니다. `Store::approve`는 표시한 SHA-256과 현재 명령·작업 폴더·타임아웃의 해시가 일치해야 승인합니다(F12). CLI·MCP로는 승인할 수 없습니다. |
| 트레이 · [tray.rs](../src/ui/tray.rs) | GPUI 메인 이벤트 루프에서 `TrayController`를 만듭니다. `열기` / `설정…` / `종료`는 `TrayCmd::Open` / `Settings` / `Quit`입니다. 언어 저장 시 메뉴와 툴팁을 재시작 없이 갱신합니다. 아이콘 우선순위는 실패 정지 → 승인 대기 → 평소입니다. |
| 알림 · [mod.rs](../src/ui/mod.rs), [logic.rs](../src/ui/hud/logic.rs), [window.rs](../src/ui/window.rs) | 스케줄러의 `Notice`를 `resolve_notify_dispatch`가 분기합니다. 발화는 타이머별 설정과 종류별 기본값을 따르고, 실패는 OS 알림과 앱 팝업, 놓침은 OS 알림을 보냅니다. `toast`는 `notify_rust::Notification`의 `.show()`를 호출합니다. 앱 상단 배너는 별도 창입니다. |
| 소리 · [sound.rs](../src/ui/sound.rs) | 순수 Rust DSP로 `Countdown`·`Interval`·`Alarm`·`Failed`·`Approval`을 44.1 kHz, 16비트 모노 PCM WAV로 합성합니다. 전용 스레드가 시스템 임시 폴더의 `kanseito-sound-*.wav`를 `/usr/bin/afplay`로 순차 재생합니다. 재생을 기다린 뒤 `NamedTempFile`이 해제되면서 파일이 삭제됩니다. |
| 로그인 · [autostart.rs](../src/autostart.rs) | `autostart on`은 `~/Library/LaunchAgents/com.kanseito.plist`에 현재 실행 파일의 절대 경로와 `--hidden`을 `ProgramArguments`로 쓰고 `RunAtLoad`를 켭니다. `off`는 등록 파일을 삭제합니다. 등록 상태와 프로세스 실행 여부는 별개입니다. |
| 데이터·단일 인스턴스 · [lib.rs](../src/lib.rs), [store.rs](../src/store.rs), [instance.rs](../src/instance.rs) | `home()`은 `KANSEITO_HOME`이 없으면 `~/.kanseito`를 씁니다. `store.lock`은 데이터 접근용입니다. GUI 중복 실행은 데이터 경로를 소문자로 바꿔 해시한 이름의 Unix 로컬 소켓을 먼저 바인딩해 막습니다. IPC는 창 복원 신호 `show\n`만 받습니다. |
| 글꼴·아이콘 · [fonts.rs](../src/ui/hud/fonts.rs), [글꼴 목록](../assets/fonts/MANIFEST.txt), [아이콘 사양](icons.md) | 한·일·중·영 OFL 글꼴 8개 패밀리(16개 파일)를 내장합니다. CoreText 등록은 GPUI의 `cx.text_system().add_fonts`에 맡기며, 혼합 문자열은 내장 글리프 표를 보고 `with_font_family_overrides`로 구간별 글꼴을 지정합니다. 번들 아이콘은 `AppIcon.icns`(1×/2×), 트레이는 상태별 PNG입니다. |

## 4. macOS 실기 검증 체크리스트

같은 Bash 세션에서 `bin="$app/Contents/MacOS/kanseito"`로 지정합니다. 종료를 확인한 뒤 다음 항목을 진행할 때는 `"$bin" &`로 다시 실행하세요. 각 항목에 macOS 버전과 실제 결과를 기록합니다.

1. **단일 인스턴스·트레이** — `"$bin" --hidden &`로 시작합니다. 빈 데이터 폴더에서 메인 창 없이 트레이 아이콘 하나만 보여야 합니다. `"$bin" --hidden`을 다시 실행해도 창은 숨겨져 있고, `"$bin"`으로 재실행하면 기존 창만 복원되어야 합니다. 숨긴 뒤 메뉴의 `열기`와 `설정…`으로 각각 복원하고, `종료` 후 프로세스와 아이콘이 모두 사라지는지 확인합니다.
2. **고정 창·닫기** — 모서리 드래그와 줌을 시도해도 `1100×720`을 유지해야 합니다. `접기` 때만 미니 바가 생겨야 합니다. HUD와 macOS 닫기 버튼을 각각 시험합니다. 기본 설정에서는 미니 바 없이 트레이에 남고, 앱 종료로 바꾸면 프로세스가 끝나야 합니다.
3. **상단 미니 바** — 남은 시간이 다른 타이머 두 개를 만들고 접습니다. 다른 앱으로 전환하고 Mission Control에서 Space를 바꿔도 바가 일반 창 위에 남아야 합니다. 몸통을 드래그한 뒤 표시 대상이 바뀔 때만 내용이 좌→우로 약 300ms 동안 이동하는지 확인합니다(동작 줄이기 시 즉시 교체). `펼치기`를 누르면 바가 사라지고 메인 창 하나만 복원되어야 합니다.
4. **외부 명령 승인** — 자동 팝업을 켜고 `"$bin" add --title CLI --in 10m --cmd 'echo CLI'`와 같은 환경의 `"$bin" mcp`에 연결한 클라이언트의 `timer_add` 요청(`{"title":"MCP","in":"10m","cmd":"echo MCP"}`)을 각각 시험합니다. 다른 앱에서 입력 중일 때 팝업이 포커스를 빼앗지 않아야 합니다. `Enter`·`Space`로 승인·거부·삭제되지 않고 닫으면 `pending`입니다. 원문을 확인한 뒤 포인터 클릭으로만 승인되어야 합니다.

   **F12 불일치 재현:** 별도 대기 항목에서 디버거로 `handle_popup_action`의 `Store::approve` 호출 직전에 앱을 멈춥니다. 격리한 `timers.json`에서 해당 항목의 `command.command`만 다른 무해한 문자열로 바꾼 뒤 재개합니다. 이전 해시로는 `COMMAND CHANGED (F12)`가 표시되고 승인·실행되지 않아야 합니다. 앱을 멈추지 않으면 팝업이 먼저 새 내용으로 갱신될 수 있습니다.
5. **사운드** — 시스템 음량을 낮게 시작해 설정의 `미리 듣기 TEST`로 5종을 각각 듣고 연속 클릭합니다. 음색이 구별되고 중복·겹침·과도한 음량 차이가 없으며, 소리를 끈 상태에서도 미리 듣기는 작동해야 합니다. `afplay` 종료 후 이번 재생의 임시 WAV가 남지 않아야 합니다. `KANSEITO_SOUND_LOG`의 `played=true`는 큐 수락이지 실제 출력 증거가 아닙니다.
6. **언어·Retina** — 2× 화면에서 `ko → ja → zh → en → ko` 순서로 저장합니다. 혼합 제목 `한국어 日本語 中文 EN`과 메인·설정·미니 바·승인 창·트레이를 확인합니다. 재시작 없이 문구가 바뀌고 글꼴 등록 오류, 누락 글리프(`□`), 줄 넘침·클리핑이 모두 0건이어야 합니다.
7. **알림·로그인** — macOS 알림 권한과 배너 표시를 허용하고 집중 모드 영향을 확인합니다. 카운트다운의 OS 알림을 켜고 앱 배너는 끈 뒤 `"$bin" add --title TEST --in 10s`로 시스템 배너와 제목을 확인합니다.

   **자동 시작은 별도 테스트 계정에서만** 확인하세요. `KANSEITO_HOME`은 LaunchAgent 경로를 격리하지 않으며 로그인 때 전달되지 않습니다. 설치 위치의 실행 파일로 `autostart status --json`이 미등록인지 먼저 확인합니다. 기존 등록이 있으면 중단하세요. `autostart on` → `autostart status --json`에서 `registered`와 `matchesCurrent`가 모두 `true`이고 재로그인하면 `--hidden`으로 상주해야 합니다. `autostart off` 후 `registered: false`, plist 삭제, 다음 로그인에서 미실행까지 확인합니다.

## 5. 서명 · 공증 · 배포

현재 ad-hoc 서명은 Apple Developer ID 서명이나 공증이 아닙니다. 다운로드 격리(Quarantine)로 Gatekeeper가 차단하면 [설치 안내](../README.md#macos-터미널)에 따라 출처와 SHA-256을 확인한 앱에 한해 **시스템 설정 → 개인정보 보호 및 보안 → 그래도 열기**를 사용하세요.

향후 공증 배포 시 [빌드 워크플로](../.github/workflows/build.yml)의 ad-hoc 서명을 **Developer ID Application** 서명과 Hardened Runtime(`--options runtime`), 타임스탬프로 대체합니다. 서명을 검증한 뒤 `ditto`로 만든 ZIP을 `xcrun notarytool submit`으로 제출합니다. 공증 승인 후 원본 `.app`에 `xcrun stapler staple`을 적용하고 `xcrun stapler validate`로 확인한 다음 **배포용 ZIP과 SHA-256을 다시 생성**합니다. 현재 CI는 아티팩트만 올리며 릴리스를 만들지 않습니다.
