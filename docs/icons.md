# seal-timer 앱·트레이 아이콘 자산

## 디자인 방향 (eva-hud 토큰)
- **팔레트**: `design/screens/index.html` `:root` 토큰만 사용.
  - 바탕 `#080705` (`--taste-ground`)
  - 주 잉크 `#e8652a` (`--taste-ink`)
  - 완료·주 동작 바 `#35ffb0` (`--taste-done`)
  - 노치·승인 대기 `#f2b134` (`--taste-amber`)
  - 실패·위험 `#eb3e44` (`--taste-danger`)
  - 꺼진 세그먼트 `.16` (`--hud-o-off`), 어두운 쉐브론 `.28` (`--hud-o-dim`)
- **모티프**:
  - **큰 크기(48–1024 px, `seal-timer.svg`)**: 둥근 검은 타일(`rx=128`) + 주황 HUD 외곽 프레임 + 왼쪽 완료 쉐브론 4단(아래 3단 점등, 위 1단 어두운 판, 앰버 노치) + 오른쪽 7세그먼트 `S`/`5` + 하단 민트 주 동작 바.
  - **작은 크기(16–40 px, `seal-timer-small.svg`)**: 16px 정수 격자에 맞춘 단순화 버전(1px 주황 프레임 + 2px 획 7세그먼트 `S` + 1px 하단 민트 바).
  - **트레이(16·32 px, `tray*.svg`)**: 외곽 프레임 없이 둥근 검은 타일(`#080705`) 위에 7세그먼트 `S`를 배치해 어두운·밝은 작업표시줄 양쪽에서 모두 읽히게 설계.
    - 상태 배지는 밝은 작업표시줄(`#f3f3f3`)에서도 검은 타일 테두리가 배지를 감싸 `>=3:1` 대비(`#f2b134` 대 `#080705` `10.66:1`, `#eb3e44` 대 `#080705` `5.09:1`)를 유지하도록 타일 **1px 안쪽**에 배치하고, 주황 `S`(`x=3..10`)와 2px 간격을 확보한다.
    - 색 단독 구분을 피하기 위해 위치와 형태를 분리한다: `tray.svg`(평소, 배지 없음), `tray-pending.svg`(승인 대기, 우측 상단 안쪽 `3×3` 앰버 정사각 `■`), `tray-failed.svg`(실패 정지, 우측 하단 안쪽 `2×5 + 2×2` 빨강 세로 느낌표 `!`).

## 파일 목록 (`assets/icons/`)
| 경로 | 용도 | 비고 |
|---|---|---|
| `seal-timer.svg` | 앱 아이콘 원본 (1024×1024) | 48–1024 px 렌더 원본 |
| `seal-timer-small.svg` | 소형 앱 아이콘 원본 (16×16 격자) | 16–40 px 렌더 원본 |
| `tray.svg`, `tray-pending.svg`, `tray-failed.svg` | 트레이 상태별 SVG 원본 | 평소 / 승인 대기 / 실패 정지 |
| `png/seal-timer-{16..1024}.png` | 크기별 PNG 11종 | 16·20·24·32·40·48·64·128·256·512·1024 |
| `seal-timer.ico` | Windows 앱 멀티 해상도 아이콘 | 16·20·24·32·40·48·64·128·256 (9개 PNG 항목) |
| `AppIcon.icns` | macOS `.app` 번들 아이콘 | `icp4`–`icp6`, `ic07`–`ic14` (11개 PNG 항목, 1×/2× Retina) |
| `tray-16.png`, `tray-32.png`, `tray.ico` | 기본 트레이 자산 | `tray-pending-*`, `tray-failed-*` 포함 |

## 재현 방법
Node 18+ 와 Chrome/Chromium/Edge(헤드리스)만으로 오프라인 재현한다(전역 패키지 불필요):

```powershell
node tools/icons/build_icons.mjs
```

- 헤드리스 Chrome(`--headless=new --disable-gpu --force-color-profile=srgb`)으로 투명 배경 PNG를 렌더하고, 비필수 PNG 청크를 제거(`IHDR`, `PLTE`, `tRNS`, `IDAT`, `IEND`만 유지)해 실행마다 SHA-256이 바이트 단위로 일치한다.
- 시각 검증 시트 PNG 생성(저장소 밖 경로 권장):

```powershell
node tools/icons/build_icons.mjs --sheet D:\agent-workspace\workspaces\seal-timer\reports\N12\a-design\icon-sheet.png
```

## 빌드 통합 (N12b 참조)
- **Windows**: `build.rs`에서 `winresource`로 `assets/icons/seal-timer.ico`를 실행 파일 리소스에 임베딩하고, 트레이는 `tray-16.png`/`tray-32.png`(또는 `tray*.ico`)를 `tray-icon`으로 로드.
- **macOS**: `.app/Contents/Resources/AppIcon.icns`에 복사하고 `Info.plist`에 `CFBundleIconFile = AppIcon` 지정.
