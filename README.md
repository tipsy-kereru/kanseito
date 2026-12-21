<p align="center"><img src="assets/brand/kanseito-hero.jpg" alt="KANSEITO - 管制塔 timer and alert control" width="100%"></p>

# Kanseito (管制塔)

Windows와 macOS에서 쓰는 타이머·알람입니다. 실행 파일은 `kanseito` 하나이며 데스크톱 앱, 개인용 CLI, stdio MCP 서버, 서버 모드의 관리 CLI(`kanseito server`)를 모두 담고 있습니다. 이 소스의 버전은 **v0.3.0**입니다([Cargo.toml](Cargo.toml)).

> 알림만 등록하면 바로 활성화됩니다. 명령을 넣으면 **승인 대기(`pending`)** 상태가 됩니다. 승인 창은 자동으로 열릴 수 있지만, 명령은 사용자가 GUI에서 직접 승인해야 실행됩니다.

## 이전 이름(seal-timer)에서 옮기기

이 프로젝트는 `seal-timer`에서 **kanseito**로 이름이 바뀌었습니다. 이름과 함께 바뀐 것은 실행 파일(`kanseito`), 환경 변수 접두어(`KANSEITO_`), 기본 데이터 폴더(`~/.kanseito`), 로그인 자동 시작 값 이름입니다. 옛 이름을 받아 주는 별칭은 없습니다.

1. 앱을 종료한 뒤 데이터 폴더를 복사합니다: `~/.seal-timer` → `~/.kanseito`(Windows는 `%USERPROFILE%`). 복사가 끝나고 새 앱이 정상 동작하는 것을 확인한 뒤에 옛 폴더를 지우세요. 옛 폴더를 그대로 쓰려면 `KANSEITO_HOME`에 그 경로를 지정하면 됩니다.
2. 로그인 자동 시작을 쓰던 경우 옛 실행 파일로 `seal-timer autostart off`를 실행해 옛 값을 지우고, 새 실행 파일로 `kanseito autostart on`을 실행합니다.
3. `cargo uninstall seal-timer` 후 `cargo install --path . --locked --force`로 새 이름을 설치합니다.

저장된 명령 승인과 로컬 PIN은 이름이 바뀌어도 그대로 유효합니다(내부 해시 라벨은 호환을 위해 옛 값을 유지합니다).

## 네트워크 관제

앱은 하나이고 **작동 모드**가 이 PC의 역할을 정합니다. 처음에는 `로컬`이며 모드를 묻는 창은 없습니다. 어느 모드에서나 개인 타이머, 명령 승인, 데이터 폴더는 같습니다. 한 PC가 클라이언트이면서 동시에 서버일 수는 없습니다.

| 모드 | 이 모드에서 실행되는 것 |
|---|---|
| `로컬` (기본) | 네트워크 없이 이 PC의 개인 타이머만. |
| `클라이언트` | 개인 타이머와, 서버가 배정한 관리 예약·알림. 헤더의 `LINK` 버튼(`서버 연결`)에서 서버에 연결합니다. |
| `서버` | 개인 타이머와, 기기를 관리하는 서버 및 관제창. 헤더의 `SERVER` 버튼이나 트레이의 `서버 관제…`로 관제창을 엽니다. |

### 모드 고르기와 적용

- `설정 → 작동 모드`에서 카드를 고르고 `적용(다시 시작 후)`을 누르면 **저장만** 하고, 앱을 종료했다가 다시 실행하면 적용됩니다. 지금 켜져 있는 모드와 저장된 모드를 같은 화면에 함께 보여 주며, 다르면 재시작 안내가 나옵니다. 앱 안에 `지금 재시작` 버튼은 없습니다.
- `settings.json`에 모드가 없고 기존 데이터만 있으면 `managed.sqlite`는 클라이언트로, `server/server.sqlite`는 서버로 읽습니다. 둘 다 있으면 `로컬`로 시작하고 설정에서 고르라고 안내합니다. 이 판단은 어떤 파일도 쓰거나 지우지 않습니다. 모드를 바꿔도 데이터 파일은 삭제·이동하지 않습니다.
- 바꿀 수 있는 조건:
  - `로컬`에서는 언제나 클라이언트·서버로 바꿀 수 있습니다.
  - `클라이언트`에서 나가려면 표시됐거나 서버에 아직 보고하지 못한 관리 알림이 없어야 합니다. 있으면 건수와 함께 거부되고, 모두 확인되어 서버에 전달된 뒤에 바꿀 수 있습니다. 서버에 닿을 수 없을 때의 유일한 우회는 `서버 연결` 창의 `관리 연결 폐기…`이며, 이 경우 미결 건은 미확인으로 기록되고 확인으로 집계되지 않습니다.
  - `서버`에서 나가려면 기기가 오프라인이 된다는 안내를 확인해야 합니다.
  - 같은 모드를 다시 고르면 아무것도 바뀌지 않고, 거부된 변경은 설정 파일을 쓰지 않습니다.
- **시작할 때 재조정:** 저장된 모드가 클라이언트가 아니어도 서버에 보고하지 못한 관리 알림이 남아 있으면 이번 실행은 클라이언트로 동작하고 그 사실을 화면에 알립니다. 저장된 설정은 바꾸지 않으며, 알림을 처리하거나 `관리 연결 폐기…`를 한 뒤 다시 시작하면 저장된 모드를 따릅니다.

### 서버 모드

- 관제창은 같은 앱의 창입니다. 창이 보이게 시작하면 관제창도 함께 열리고, `--hidden`(자동 시작)이면 창 없이 서버만 실행됩니다. 관제창의 닫기는 **창만** 닫고 서버는 계속 동작합니다.
- 서버를 끄려면 관제창의 `서버 중지…`를 누르세요. 확인하면 모드를 `로컬`로 저장하며, 다시 시작할 때 서버가 꺼집니다. 그전까지 실행 중인 서버는 계속 동작합니다.
- 서버가 켜져 있을 때 앱을 종료하면(헤더 `QUIT`, 트레이 `종료`, 닫기 동작이 `앱 종료`인 창 닫기) 먼저 확인 창이 뜹니다. 종료하면 서버도 꺼져, 앱을 다시 실행할 때까지 관리 중인 기기는 오프라인이 되고 새 예약·해제·PIN 확인을 받지 못합니다. 기기에 이미 저장된 예약은 계속 울립니다. 취소하면 모두 그대로 동작합니다. 로컬·클라이언트 모드에는 이 확인이 없습니다.
- 로그오프·시스템 종료·프로세스 강제 종료처럼 운영체제가 앱을 끝내는 경우는 앱이 가로챌 수 없어 확인 없이 서버가 꺼집니다.
- 같은 데이터 폴더에서는 앱이 한 번에 하나만 실행되므로, 두 번째 앱이 서버를 또 열 수 없습니다.

### 연결 절차

1. 운영자 PC를 `서버` 모드로 저장하고 앱을 다시 시작하세요. 관제창의 **기기 연결**에서 직접 소유한 사설 LAN 또는 Tailscale `IP:포트`를 지정합니다. 여러 주소는 쉼표로 구분합니다(최대 8개, 예: `192.168.0.10:8543,100.64.0.1:8543`). 호스트명은 쓸 수 없습니다. 기본으로 외부에 열리지 않습니다. 방화벽과 tailnet 정책에서 신뢰할 기기만 허용하세요. 관리받을 PC는 `클라이언트` 모드로 저장하고 다시 시작합니다.
2. 서버에서 5분짜리 일회용 초대를 발급하고 신뢰할 수 있는 경로로 전달하세요. 클라이언트의 **서버 연결**에서 컴퓨터 이름·초대 정보·허용할 확인 방식을 지정하고 등록을 요청합니다. 양쪽에서 요청 ID를 비교한 뒤 서버에서 승인하세요. 개인 명령, 로컬 타이머, 승인 이력은 전송하지 않습니다.
3. 기기별 예약을 추가하세요. 예: `저녁 식사` / `밥먹어` / `18:00` / 매일 / `Asia/Seoul`. 저장과 기기 적용은 다릅니다. 기기가 저장한 범위만 오프라인에서도 울리고, 앱이 종료된 동안은 울리지 않습니다.
4. 일반 알림은 수신자 확인으로, 관리 PIN은 서버 운영자가 해당 회차에서 확인한 네 자리를 수신자가 직접 입력해, 서버 해제형은 서버 결정으로 닫힙니다. 연결이 끊기면 PIN·서버 해제는 재연결까지 기다립니다. 음소거는 확인이 아닙니다. 서버를 영구 분실했을 때만 관리 관계를 폐기하세요. 미확인 건은 읽은 것으로 처리하지 않습니다.

관제창의 기기 목록과 상세에서 **최초 접속 전 · 온라인 · 오프라인 · 배정 중지**와 마지막 접촉 시각을 확인하세요. 온라인이어도 이벤트나 PIN 요청만 도착했다면 최근 동기화 성공 기록이 없을 수 있습니다. 동기화 성공은 서버가 요청을 처리했다는 뜻입니다. 기기 적용 버전이 서버 버전보다 낮으면 아직 적용 대기입니다.

화면에 표시된 회차는 한 번만 재알림할 수 있습니다. 배정 중지가 아니고, 서버가 이번 실행 중 최근 65초 안에 접촉을 확인하고 같은 시간 범위에 도착한 동기화 요청을 성공적으로 처리해야 합니다. 버튼이 비활성화되면 회차에서 사유를 확인하세요.

관제창의 기기별 영수증은 **서버 저장 → 기기 적용 → 화면 표시 → 확인**을 구분합니다. 다른 예약이 바뀌어도 적용된 회차가 다시 대기로 돌아가지 않습니다. 서버는 변경된 기기의 동기화 요청만 깨웁니다.

TLS 연결 수립 중이거나 인증서 없이 등록 중인 연결은 서버의 모든 수신 주소를 합해 최대 16개, 출발지 IP당 최대 4개입니다. 같은 NAT를 쓰는 기기는 IP 한도를 공유합니다. 초과 연결은 즉시 닫히며, 승인된 기기의 동기화 연결은 별도 한도(64개)를 사용합니다.

보고가 영구 거절되면 클라이언트에는 `REPORT_REJECTED`와 사유가, 관제창에는 해당 기기의 최근 거절 시각과 오류 코드가 표시됩니다. 최근 거절은 과거 기록이며 현재 연결 상태와 별개입니다. 다음 보고와 동기화는 계속되지만 전달되지 않은 확인은 미결로 남습니다. 운영자가 기기를 폐기하면 해당 기기의 예약과 관리 PIN도 삭제됩니다.

개인용 PIN은 명령 없는 알림에 설정합니다. 앞자리 0을 포함한 네 자리 숫자를 회차별로 다르게 입력하세요. N개를 지정하면 N회까지만 울립니다. PIN 소진 시 `list`에 `PIN 추가 필요`가 표시되고 JSON과 MCP의 `nextDue`는 보충 전까지 `null`입니다.

### 에이전트에서 서버 CLI 사용

서버 모드의 앱이 실행 중일 때 `kanseito server <명령>`으로 같은 관리 기능을 씁니다. 저장된 작동 모드가 `서버`가 아니거나 앱이 실행 중이 아니면 구조화된 오류 `SERVER_UNAVAILABLE`(종료 코드 3)을 반환하며, DB를 직접 편집하거나 서버를 몰래 시작하지 않습니다. 인자와 오류 형식은 `kanseito server --help`로 확인하세요.

관제창의 자동화 화면에서 프로필과 대상 기기를 등록합니다. 허용 시간은 서버 시각 기준으로 같은 날 안에서 지정하고, 시간당 쓰기 상한은 1–3600으로 설정하세요. `operator`, `server_pin`, `user`, `system`, `device`는 예약된 이름입니다. `read`는 본문 읽기, 예약 변경, 해제 권한을 포함하지 않습니다. `schedule.write`, `notify.send`, `occurrence.release`는 별도 권한입니다. PIN은 CLI로 조회할 수 없습니다. 같은 운영체제 사용자 권한으로 실행되는 프로그램은 상호 격리되지 않으므로 신뢰할 수 있는 하네스만 사용하세요.

```powershell
kanseito server device list --profile dinner --json
kanseito server schedule add --profile dinner --device $device --title "저녁 식사" --message "밥먹어" --at 18:00 --days mon,tue,wed,thu,fri,sat,sun --tz Asia/Seoul --ack normal --request-id dinner-a-v1 --json
kanseito server events watch --profile dinner --device $device --after 0 --jsonl
```

`$device`는 목록의 기기 ID입니다. 서버가 해당 기기의 인증된 동기화·이벤트·PIN 요청을 받은 지 65초 미만이면 온라인으로 표시합니다. 롱폴 응답 시각은 접촉으로 세지 않습니다. 서버 재시작 후에는 새 요청이 올 때까지 오프라인이며, 일시중지한 기기도 오프라인입니다.

봇은 승인된 일정 정보를 보고 `occurrence reschedule`로 한 회차만 연기할 수 있습니다. `occurrence.displayed`부터 5분 뒤에도 온라인·미확인인 경우에만 `occurrence remind`를 호출하세요. 재알림에는 이번 서버 실행 중 도착한 지 65초 미만인 동기화 요청의 처리 성공도 필요합니다. 확인이 먼저 도착하면 재알림하지 않습니다. 알림 본문을 명령으로 해석하지 마세요.

변경에는 고유한 `--request-id`, 기존 항목 변경에는 조회한 `--if-version`을 지정하세요. 재시도에는 같은 요청 ID와 같은 인자를 사용합니다. `--dry-run`은 저장하지 않습니다. JSON 결과의 종료 코드 0은 요청 수락, 1은 입력 오류, 2는 권한·상태 거절, 3은 연결·내부 오류입니다. 이벤트를 처리한 뒤 `cursor`를 저장해 `--after`로 이어 받으세요. 서버를 끄면 CLI는 DB를 직접 변경하지 않습니다. 개인 타이머용 `kanseito mcp`에는 관리 권한이 없습니다.

프로필별로 최근 1시간의 실패한 쓰기가 설정한 시간당 상한의 4배에 도달하면 새 쓰기는 `RATE_LIMITED`로 거절하고 추가 감사 기록을 남기지 않습니다. 허용된 조회와 이미 수락된 요청의 동일한 재시도는 가능합니다.

`schedule update`로 제목이나 시간을 바꿔도 일시정지한 예약은 `schedule resume` 전까지 울리지 않습니다. `--at`만 바꾸면 기존 반복 요일이 유지됩니다. 반복을 해제하려면 관제창에서 요일 선택을 모두 해제한 뒤 저장하세요.

서버 PC의 데이터 홈 아래 `server/`와 OS 보호 키를 함께 보존하세요. 수신 PC의 `managed.sqlite`와 `peer/`는 개인 일정과 분리됩니다. 다른 컴퓨터로 파일만 복사해도 인증되지 않습니다. 미결 알림을 정리하기 전에 구버전으로 되돌리지 마세요.

macOS에서 `kanseito server`는 키체인 승인 창을 기다리지 않습니다. 키체인이 잠겼거나 접근 권한이 없거나 키 조회가 5초를 넘으면 `KEY_UNAVAILABLE`(종료 코드 3)로 종료합니다. 먼저 로그인 키체인을 잠금 해제하고 서버 앱과 **같은 실행 파일**을 사용하세요(예: `"/Applications/Kanseito.app/Contents/MacOS/kanseito" server …`). 별도 빌드가 필요하면 **키체인 접근 → 로그인 → `kanseito.network` → 접근 제어**에서 신뢰하는 해당 실행 파일만 추가하세요.

**검증 범위:** 서로 다른 두 PC 사이의 LAN·Tailscale 연결, macOS 빌드·실기, Windows Hello 실제 인증은 아직 검증하지 않았습니다.

## 데스크톱 앱

- **첫 타이머 만들기** — 빈 화면에서 `한 번`, `반복`, `알람` 중 하나를 선택하세요. 한 번과 반복은 `0분`에서 시작합니다. 제목과 1초 이상의 시간을 입력한 뒤 `저장`을 누르세요. 알람은 시각을 지정합니다. 헤더의 `추가…`는 기존처럼 반복으로 열립니다.
- **메시지** — 타이머나 알람을 만들거나 편집할 때 경보에 표시할 한 줄을 최대 200자로 입력할 수 있습니다. 비워 두면 기존 안내를 표시합니다. 메시지는 일반 텍스트로 저장되며 명령으로 실행되지 않습니다.
- **관제 화면** — 왼쪽 목록에서 타이머를 선택하면 오른쪽에 남은 시간, 경과율(`ELAPSED`), 다음 발화 시각이 표시됩니다. 마지막 1분에는 붉은 경고선이 움직입니다. 시스템에서 동작 줄이기를 켜고 앱을 다시 시작하면 계기판과 경고선은 정지하고 밀리초를 숨깁니다. 기본 창은 `1100×720`입니다.
- **접기 / 펼치기:** `접기`를 누르면 화면 상단에 항상 위로 표시되는 가로형 미니 바(`480×48`)가 열립니다. 다음 타이머의 남은 시간을 보다가 `펼치기`로 돌아오세요. `닫기`는 기본적으로 트레이로 숨기며, 설정에서 앱 종료로 바꿀 수 있습니다.
- **완료·놓침 보드:** 오른쪽에 놓친 항목을 먼저 보여 줍니다. 놓침이 없으면 `ALL CLEAR` 한 줄로 접혀 완료 이력이 넓어집니다. 항목에서 한 번의 클릭으로 `다시 시작` · `이력` · `편집` · `삭제`를 선택할 수 있습니다. 명령이 있는 단발 타이머를 다시 시작하면 재승인이 필요합니다.
- **알림 강도** — `설정 → 종류별 발화 알림`에서 한 번·반복·알람의 기본값을 정합니다. 타이머 하나에만 적용하려면 `추가` 또는 `편집`에서 `이 타이머만 따로 설정`을 선택하세요.
- **언어:** 설정에서 `한국어`(기본) · `日本語` · `中文` · `EN` 중 하나를 골라 저장하면 재시작 없이 설정, 메인 HUD, 미니 바, 승인 팝업, 트레이와 알림에 반영됩니다. 한자·명조 제목과 본문에 OFL CJK 서브셋 글꼴을 내장해 시스템 글꼴 의존성을 줄였습니다. [글꼴 목록](assets/fonts/MANIFEST.txt)과 라이선스는 Windows 압축 폴더의 `licenses/`, macOS 앱의 `Contents/Resources/licenses/`에 있습니다.

## 경보 메시지가 보이는 곳

| 알림 화면 | 메시지 위치 |
|---|---|
| 짧은 띵 · 기본 팝업 | 팝업의 판정 문구 아래 강조 영역 |
| 기본음 · 직접 선택 | 상단 배너와 OS 알림의 본문, 앱 팝업. 테두리 빛만 쓰면 화면 상단에 표시 |
| 적색 경보 | 중앙 팝업의 큰 글자와 화면 상단의 붉은 표지 |
| 사이렌 (최대 102) · 자동 화면 | 중앙 경보창과 각 화면 위쪽 사선 띠 사이 |

긴 메시지는 배너나 띠에서 생략될 수 있습니다. 앱 팝업을 사용하면 본문을 스크롤해 끝까지 읽을 수 있습니다. 메시지는 예약된 알림 전용 타이머의 발화에 적용됩니다. 명령 실패와 놓침은 원래 안내를 유지합니다. 화면 공유 중에는 다른 사람에게도 메시지가 보일 수 있습니다.

## 알림음과 화면 조합

| 알림음 | 화면이 ‘자동’일 때 | 소리를 켰을 때 |
|---|---|---|
| 띵 | 팝업 하나 | 종소리 한 번, 0.26초 |
| 기본음 | 직접 선택한 알림 방식 | 기존 종류별 알림음 한 번 |
| 사이렌 (최대 102) | 모든 화면에 움직이는 비상 경고 띠와 적색 배경, 중앙 경보창 | 약 10.57초 길이의 원음을 닫을 때까지 반복 |

- **사이렌 (최대 102)**을 누르면 화면이 자동으로 바뀝니다. `소리 켜기`와 `음량`은 그대로 유지합니다. `미리 듣기`와 `팝업만`에서는 앞 두 박자(1.32초)만 재생합니다. `사이렌 (최대 102)`을 다시 누르면 전체 화면으로 돌아갑니다. 동작 줄이기가 켜져 있으면 경고 띠와 배경은 정지합니다.
- 사용자가 직접 준비한 스테레오 원음(WAV)을 씁니다. 음량 `보통`에서는 원음을 그대로 반복합니다. 두 기기용 개인 빌드에는 검증된 음원이 들어 있습니다. 음원을 넣지 않고 빌드한 앱은 `~/.kanseito/theme/code102.wav`를 확인하고, 파일이 없거나 검증에 실패하면 기본음을 사용합니다. 파일을 복구하면 다음 재생부터 원음을 씁니다.
- 화면에서 **팝업만**을 고르면 사이렌도 한 차례만 울립니다. **적색 경보**는 팝업에서 `경보 끄기`를 누르거나 `Esc`로 닫을 때까지 반투명 붉은 배경과 테두리를 유지합니다. 소리를 꺼도 화면은 켜지며 다른 창을 클릭할 수 있습니다.
- **직접 선택**에서는 상단 배너, 테두리 빛, OS 알림, 앱 팝업을 조합합니다. 적색 경보에서 사이렌을 고르면 소리가 반복됩니다. 같은 타이머에서 적색 경보가 다시 발생해도 팝업은 겹치지 않습니다.
- **음량**은 작게·보통·크게 세 단계로 앱 알림음에만 적용합니다. `미리 듣기`는 무음 설정 중에도 한 번 재생합니다. 설정의 작은 화면에서 표시 방식을 확인한 뒤 `저장`하세요. 기존 알림 방식과 개별 설정은 유지됩니다.
- 실패 정지·결과 유실은 OS 알림과 앱 팝업, 놓침은 OS 알림과 보드로 표시합니다. 명령 실패와 승인 요청은 별도의 알림음을 사용합니다. OS 알림의 소리는 시스템 설정을 따릅니다.

## v0.2.6 로컬 설치

영상 원음을 포함하려면 빌드 전에 현재 셸에서만 환경 변수 `KANSEITO_CODE102_WAV`에 개인용 WAV 파일의 절대 경로를 지정하세요. SHA-256이 다른 파일을 지정하면 빌드가 중단됩니다. 원본 영상, 음원과 이를 포함한 개인용 실행 파일은 저장소와 공개 배포에서 제외합니다.

Windows에서 실행 중인 앱을 종료한 뒤 이 소스 폴더에서 `cargo install --path . --locked --force`로 설치하고 `kanseito --version`으로 확인합니다. 기존 타이머와 설정은 그대로 사용합니다.

macOS에서 버튼과 숫자 등 글자가 보이지 않으면 v0.2.5 이상으로 다시 빌드한 앱을 사용하세요. 글꼴을 따로 설치할 필요가 없습니다. [Mac용 앱 빌드 방법](docs/macos-dev.md)을 참고하세요.

## 압축 파일로 설치

압축 파일과 SHA-256 검증 파일을 같은 빈 폴더에 두세요. [v0.2.0 공개 릴리스](https://github.com/tipsy-kereru/kanseito/releases/tag/v0.2.0)의 Windows 파일과 로컬에서 빌드한 macOS 수정본은 버전이 다릅니다.

| 플랫폼 | 압축 파일 | SHA-256 검증 파일 |
|---|---|---|
| Windows x86_64 (v0.2.0) | `kanseito-windows-x86_64.zip` | `kanseito-windows-x86_64.zip.sha256` |
| macOS arm64 (Apple Silicon, 로컬 v0.2.6) | `kanseito-macos-arm64.zip` | `kanseito-macos-arm64.zip.sha256` |

### Windows (PowerShell)

브라우저에서 두 파일을 받았다면 첫 줄은 건너뛰세요.

```powershell
gh release download v0.2.0 -R tipsy-kereru/kanseito -p 'kanseito-windows-x86_64.zip*'
$zip = 'kanseito-windows-x86_64.zip'
$expected = (Get-Content "$zip.sha256" -Raw -ErrorAction Stop).Split(' ')[0]
if ((Get-FileHash $zip -Algorithm SHA256 -ErrorAction Stop).Hash -eq $expected) {
    Expand-Archive $zip -DestinationPath . -ErrorAction Stop
    .\kanseito-windows-x86_64\kanseito.exe --version
} else {
    throw 'SHA-256 불일치: 설치를 중단합니다.'
}
```

압축을 푼 `kanseito-windows-x86_64` 폴더를 원하는 위치에 두고 `kanseito.exe`를 실행하세요. CLI를 어디서나 쓰려면 이 폴더를 `PATH`에 추가하세요.

### macOS (터미널)

v0.2.0의 macOS 빌드에는 글자 표시 오류가 있습니다. 아래 명령은 v0.2.6로 만든 ZIP에 사용하세요.

```bash
shasum -a 256 -c kanseito-macos-arm64.zip.sha256 &&
  ditto -x -k kanseito-macos-arm64.zip .
```

검증 결과가 `OK`이면 Finder에서 `Kanseito.app`을 응용 프로그램 폴더로 옮겨 여세요. CLI는 다음과 같이 실행합니다.

```bash
"/Applications/Kanseito.app/Contents/MacOS/kanseito" --version
```

앱은 **ad-hoc 서명**이며 Apple Developer ID로 서명하거나 공증하지 않았습니다. 다운로드 격리(Quarantine)로 Gatekeeper가 실행을 막으면 출처와 해시를 확인한 뒤 **시스템 설정 → 개인정보 보호 및 보안 → 그래도 열기**를 선택하세요. Apple Silicon에서 메인 창과 타이머 추가 창의 글자 표시를 확인했습니다. 미니 바·알림·로그인 자동 시작은 별도 검증이 필요합니다.

### 이전 버전에서 업데이트

1. 트레이 메뉴에서 **종료**를 선택하고 실행 중인 CLI와 MCP 서버도 종료합니다. 창만 닫으면 앱이 계속 실행될 수 있습니다.
2. 위 절차로 새 압축 파일을 검증하고 풉니다. Windows는 기존 위치의 실행 파일과 동봉 문서·라이선스를, macOS는 `.app` 전체를 교체합니다.
3. 같은 사용자로 다시 실행하면 `%USERPROFILE%\.kanseito`(macOS `~/.kanseito`)의 타이머·이력·설정이 자동으로 유지됩니다. `KANSEITO_HOME`을 지정했다면 기존 값을 유지하세요.
4. `kanseito --version`으로 설치한 버전을 확인합니다. 실행 파일을 옮겼다면 MCP 등록 경로를 수정하고, 로그인 자동 시작을 사용 중이라면 새 경로에서 `kanseito autostart on`을 다시 실행하세요.

### 소스에서 설치

현재 소스 폴더에서 실행하세요. CI 기준 Rust `1.100.0`과 Windows MSVC Build Tools 또는 macOS Xcode 및 Metal 도구가 필요합니다.

```bash
cargo install --path . --locked
```

`cargo build --locked`도 실행 파일 `kanseito` 하나만 만듭니다. 서버 모드와 `kanseito server`는 별도 프로그램 없이 이 파일에 들어 있습니다.

## CLI 사용법

### Windows에서 실행하기

파일이나 바로가기를 열면 콘솔 창 없이 앱이 시작됩니다. 명령을 호출하는 PowerShell 스크립트에서 종료를 기다리고 `$LASTEXITCODE`를 확인하려면 `kanseito list | Out-Host`처럼 파이프를 사용하세요. JSON 결과는 `$timers = kanseito list --json | ConvertFrom-Json`으로 받을 수 있습니다. 표준 입출력을 연결한 MCP 실행 방식은 유지됩니다.

### 빠른 시작 예제

```bash
# 1) 1회 카운트다운 (알림 전용 — 추가 즉시 활성)
kanseito add --title "라면" --in 3m
kanseito add --title "발표 10분 전" --in 1h30m

# 2) 반복 타이머 (알림 전용)
kanseito add --title "물 마시기" --every 30m

# 3) 시각 알람 (로컬 24시간 HH:MM)
kanseito add --title "오후 회의" --at 15:30                  # 다음 15:30에 1회
kanseito add --title "출근 스탠드업" --at 09:00 --days mon,tue,wed,thu,fri

# 4) 명령 실행 타이머 (GUI 승인 전까지 pending 대기)
kanseito add --title "주기 빌드" --in 10m --cmd "cargo build" --cwd "/path/to/repo" --timeout 300s

# 5) 조회 · 제어 · 이력 확인
kanseito list --json
kanseito show t1 --json
kanseito pause t1
kanseito resume t1
kanseito fire t1          # 즉시 발화 (승인 대기·일시정지 상태는 거부됨)
kanseito runs t1 --limit 20 --json
kanseito rm t1
```

### 메시지와 알림 강도

```powershell
kanseito add --title "발표" --in 10m --message "회의실로 이동하세요" --tone code102 --sound true --json | ConvertFrom-Json
kanseito notify t1 --screen popup --volume low | Out-Host
kanseito notify t1 --message "물 한 잔 마시기" --tone ding | Out-Host
kanseito notify t1 --reset | Out-Host
```

`add`와 `notify`에 다음 옵션을 사용합니다. MCP에서는 `timer_add`와 `timer_notify`의 같은 이름 필드에 값을 전달합니다.

| CLI 옵션 | 값과 동작 |
|---|---|
| `--message` | 제목과 별도인 한 줄 메시지. 빈 문자열로 지우고 생략하면 유지합니다. |
| `--tone` | `ding`(띵), `standard`(기본음), `code102`(사이렌). 이전 `siren` 입력과 저장값은 `code102`로 읽습니다. 음을 선택하면 화면은 자동으로 돌아갑니다. |
| `--screen` | `auto`, `popup`, `red`, `channels`. 음과 함께 지정하면 이 화면을 우선합니다. |
| `--sound` | `true` 또는 `false`. 앱 알림음만 바꿉니다. |
| `--volume` | `low`, `normal`, `high`. 기본 음량은 시스템 설정과 별개입니다. |
| `--methods` | `banner,edge_glow,os_toast,app_popup` 중 선택. 화면은 `channels`로 지정되며 MCP에서는 문자열 배열을 사용합니다. |
| `notify <ID> --reset` | 메시지는 유지하고 종류별 알림 기본값으로 복원합니다. 다른 알림 옵션과 함께 쓸 수 없습니다. |

`list`와 `show`의 JSON 및 MCP 응답에 `message`와 `notify`가 포함됩니다. `notify.screen`은 선택값, `effectiveScreen`은 실제 화면, `methods`는 적용 채널, `custom`은 개별 알림 설정 여부입니다. 메시지만 바꾸면 기존 알림 방식과 명령 승인 상태는 유지됩니다. 음·음량·화면은 한 묶음으로 저장되어 별도 값을 설정하면 나머지 항목도 해당 시점의 값을 유지합니다.

### 명령어 · 옵션 요약

| 명령 / 옵션 | 설명 | 비고 |
|---|---|---|
| `kanseito [--hidden]` | 데스크톱 GUI 실행 (`--hidden`이면 트레이 상주) | `-V, --version`, `-h, --help` |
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
| `server <명령…>` | 서버 모드의 관리 CLI | 앱이 서버 모드로 실행 중일 때만 동작, 아니면 `SERVER_UNAVAILABLE`(종료 코드 3). 인자는 `kanseito server --help` |

### 동작 세부 사항 및 종료 코드

- **종료 코드 (`exit code`):** `0` 성공 · `1` 입력/인자 오류 · `2` 상태 때문에 거부(`pending`/`paused`에서 `fire` 호출 등) · `3` 내부/저장소 오류
- **데이터 폴더:** 기본값은 `%USERPROFILE%\.kanseito\`(macOS `~/.kanseito/`)이며, `KANSEITO_HOME` 환경 변수로 분리·변경할 수 있습니다(테스트·격리 환경 권장).
- **백그라운드 앱 자동 기동:** `add`, `notify`, `pause`, `resume`, `rm` 성공 후 앱이 꺼져 있으면 `kanseito --hidden` 실행을 시도합니다. `KANSEITO_NO_LAUNCH=1`로 끌 수 있습니다. `fire`는 앱을 띄우지 않습니다.

---

## MCP 서버 & AI 에이전트 하네스 연동

`kanseito mcp`는 **stdio MCP 서버**로 동작합니다(`stdout`은 MCP 프로토콜 전용, 진단은 `stderr`). CLI와 같은 데이터 폴더와 파일 잠금을 사용합니다. 추가·일시정지·재개·삭제 후의 앱 자동 기동 규칙도 CLI와 같습니다.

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
claude mcp add kanseito -- kanseito.exe mcp

# macOS 예시
claude mcp add kanseito -- "/Applications/Kanseito.app/Contents/MacOS/kanseito" mcp
```

전역 등록 없이 한 세션만 일회성으로 쓰려면 `kanseito.json`을 만든 뒤 `--strict-mcp-config`를 사용할 수 있습니다:

```bash
claude -p --strict-mcp-config --mcp-config kanseito.json "10분 뒤에 빌드 확인 알람 걸어줘"
```

#### 2) OpenAI Codex CLI

```bash
codex mcp add kanseito -- kanseito mcp
```
(`kanseito`가 `PATH`에 없다면 실행 파일 전체 경로를 입력하세요.)

#### 3) 범용 MCP 설정 JSON (`mcpServers` — Antigravity · Cursor · Claude Desktop · Hermes 등)

Windows 예시:
```json
{
  "mcpServers": {
    "kanseito": {
      "command": "C:\\path\\to\\kanseito.exe",
      "args": ["mcp"]
    }
  }
}
```

macOS 예시:
```json
{
  "mcpServers": {
    "kanseito": {
      "command": "/Applications/Kanseito.app/Contents/MacOS/kanseito",
      "args": ["mcp"]
    }
  }
}
```

## 외부 명령 승인과 보안

앱은 모든 모드에서 개인 타이머의 예약 명령을 최대 4개까지 동시에 실행합니다. 작업자가 모두 바쁘면 남은 명령은 다음 확인 주기에 순서를 이어서 처리합니다. 반복 타이머는 지난 회차를 몰아서 실행하지 않습니다. 일반 알람과 PIN 알림은 명령이 끝나기를 기다리지 않습니다. 별도 프로세스인 CLI·MCP의 수동 `fire`는 이 제한에 포함되지 않지만 같은 타이머의 중복 실행은 차단합니다.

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

- 테스트를 돌릴 때는 사용자 실제 데이터 폴더를 건드리지 않도록 항상 임시 `KANSEITO_HOME`과 `KANSEITO_NO_LAUNCH=1`을 함께 사용하세요.
- 로컬 `.app` 번들 생성과 기기별 확인 절차는 [macOS 개발·실기 검증 가이드](docs/macos-dev.md)를 참고하세요.
- 상태 머신 전이·승인 불변식을 변경할 때는 Lean 4 형식 명세([`formal/`](formal/README.md))를 먼저 확인·증명하고 `fixtures/traces.json` 적합성 테스트를 함께 통과해야 합니다.

### GitHub Actions 워크플로

[빌드 워크플로](.github/workflows/build.yml)는 Rust `1.100.0`으로 Windows x86_64와 macOS arm64를 검사·빌드합니다. ZIP과 SHA-256 파일을 Actions 아티팩트로 30일간 보관하며, 태그나 GitHub Release를 자동 생성하지 않습니다.

## 라이선스

소스 코드는 [MIT](LICENSE-MIT) 또는 [Apache-2.0](LICENSE-APACHE) 중 원하는 쪽으로 쓸 수 있습니다. `assets/fonts/`의 글꼴은 각자의 OFL 라이선스를 따르며 전문이 같은 폴더에 있습니다. 개인용 음원 등 저장소에 넣지 않은 자료에는 이 라이선스가 적용되지 않습니다.
