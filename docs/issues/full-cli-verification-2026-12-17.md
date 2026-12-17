# ableton-cli 전체 명령 검증 (2026-12-17)

## 요약
- 대상: PATH의 `ableton-cli` 0.6.0(Rust 빌드, 커밋 1e39fd2와 같은 시각 빌드), 실패 항목은 `uv run ableton-cli`(Python)로 다시 확인했다.
- 환경: macOS, Ableton Live 12.4.6 Suite, Remote Script 0.6.0, 프로토콜 3, 포트 8766.
- 명령 수: 364개. `command_specs.COMMAND_DESCRIPTORS`의 이름 집합과 Typer 트리의 이름 집합이 같다(집합 비교로 확인).
- 쓰기·파괴 명령은 빈 스크래치 세트(`/private/tmp/livee2e/E2E Project/Base.als` 사본)에서 돌렸다. 사용자 세트는 먼저 저장하고, 끝난 뒤 `live-set open --unsaved discard --yes`로 다시 열었다.
- 2차 확인: 1차에서 ok 응답만 본 쓰기 명령 75개를 새 스크래치 세트에서 모두 다시 돌렸다. 명령마다 효과를 `clip notes get`, `lom get`, `lom query envelope value_at_time` 같은 읽기 명령으로 되읽고 값을 단언했다. 녹음 명령은 WAV 파일의 peak를 쟀다.

## 게이트
| 게이트 | 결과 |
| --- | --- |
| `uv run python -m ableton_cli.dev_checks` (ruff check, ruff format --check, pytest) | 1~3차 2052 passed. 4차 수정 뒤 2073 passed, 5차 뒤 2098 passed, EXIT 0 |
| `cargo test --release` (`rust/app`) | 1~3차 226 + 17 + 2 passed. 4차 수정 뒤 236 + 17 + 2 + 2 passed, 5차 뒤 246 + 17 + 2 + 2 passed, `cargo fmt --check`와 `cargo clippy --all-targets -D warnings` 통과 |
| 364개 전 명령 `--dry-run` / `--plan` | 350/350 통과. 나머지 14개(install-*, config init/set, plugins install/update/uninstall/sync, live-set *, completion)는 아래에서 따로 검증 |
| `doctor` | 11/11 PASS, 원격 명령 214/214 지원(4차 설치본으로 두 빌드 모두 다시 확인) |
| `ableton-cli-mcp` stdio | initialize, tools/list(298개), tools/call `song_info`, `tracks_list` 정상(1차, 4차 새 바이너리로 다시 확인) |
| `./rust/safe-env.sh rust-anything app replay . --build rust/app/target/release/ableton-cli` | 4차 수정 뒤, 5차 뒤 모두 809/809 passed |

## Live 명령
상태별 개수는 아래 "전체 집계"에 있다. `live-set restart`는 사용자 규칙상 실제 재시작을 하지 않았다. `--yes` 없이 exit 2로 막히는 것과 dry-run, plan만 확인했다.

1~4차의 expected-unsupported 10개(`mixer cue-routing get/set`, `scenes move`, `song new`, `song save`, `song export audio`, `clip file replace`, `arrangement clip file replace`, `clip groove clear`, `live-menu flatten`)는 5차에서 우회 경로를 만들고 Live로 되읽어 확인했다. 아래 "5차" 참조.

전역 옵션은 README대로 동작했다.
- `--read-only`: 쓰기 명령을 exit 20으로 막는다.
- `--require-confirmation`: `--yes` 없는 파괴 명령을 exit 20으로 막는다.
- `--plan`, `--dry-run`, `--record`/`--replay`, `--compact`, `--quiet`, human 출력, `--headless`: 정상.
- 연결 실패는 exit 10, 프로토콜 불일치는 exit 13. `--log-file`은 파일을 만들지만 정상 실행에서는 아무것도 쓰지 않는다(Python도 같음, 설계대로로 보임).

## 발견한 결함 (모두 4차에서 고침. 4차 표 참조)
1. `arrangement clip list`(트랙 미지정): Group/Return 트랙이 있는 세트에서 `INTERNAL_ERROR`(exit 99) "Main, Group and Return Tracks have no arrangement clips". 해당 트랙을 건너뛰어야 한다. `--track N`은 정상.
2. `track meter get`: MIDI 출력 트랙에서 `INTERNAL_ERROR`(exit 99) "Tracks with MIDI output have no 'output_meter_left' property!". 오디오 트랙은 정상. INVALID_ARGUMENT로 막거나 meter 없음으로 답해야 한다.
3. `clip-edit duplicate-loop`: 오디오 클립에서 `INTERNAL_ERROR`(exit 99) "only available for Midi clips". 사전 검증이 없다. MIDI 클립은 정상.
4. `clip-edit crop`: 세션 오디오 클립에서 `INTERNAL_ERROR`(exit 99), Boost 시그니처 불일치 메시지가 그대로 노출된다. MIDI 클립은 정상.
5. `record set --count-in N`: `INTERNAL_ERROR`(exit 99) "property of 'Song' object has no setter". `--overdub`, `--session-record`, `--punch-in`은 정상. count-in은 Live API에서 읽기 전용이므로 `not_supported_by_live_api`로 막아야 한다.
6. `plugin-window open`: 창이 닫혀 있을 때는 창을 연다(System Events 창 목록에 `AUDynamicsProcessor/11-Audio`가 생김). `plugin-window toggle`은 두 번 모두 창을 닫고 열었다. 결함: `toggle`로 창을 숨긴 직후 `open`은 `already_open: true`, `pressed: false`를 반환하고 창을 열지 않는다. 창 목록에는 세트 창만 있다. `open`은 AX 체크박스 `PluginEdit` 값만 믿는데, 이 값이 숨긴 창을 연 상태로 보고하는 것으로 보인다. 1차의 "toggle did not change state"도 같은 상태에서 나온 것으로 보인다. 다른 앱(Melodyne)이 앞에 오면 Live는 플러그인 창을 숨기므로, 창 목록은 Live를 앞에 둔 상태에서 읽었다. `uv run ableton-cli`(Python)도 같다: toggle로 숨긴 뒤 `open`이 `already_open: true`를 반환하고 창이 없다.
7. `live-menu to-midi drums|melody`(3차에는 Rust만으로 보였음. 4차에서 두 빌드 모두로 확인): 세션 오디오 클립에서 "Convert ... is not available for this selection"(exit 20). `lom query clip is_convertible_to_midi`는 `true`다. 같은 세트, 같은 종류의 새 클립에서 비교했다.
   - Rust 기본 경로: 2번 모두 실패, 트랙 수 그대로.
   - Python 기본 경로: 성공, "Drums to MIDI" 트랙이 생김.
   - Rust `--headless`, Python `--headless`: 둘 다 성공(3차). 4차에서 다른 트랙 헤더를 눌러 초점을 옮긴 뒤 다시 하니 두 빌드 모두 실패했다. 헤드리스 경로도 같은 결함이 있었다.
   4차 결론: Rust만의 문제가 아니었다. 3차의 Python 성공은 클립이 막 만들어져 초점이 클립 칸에 있었기 때문이다. 원인은 두 빌드의 `select_track` 전경 경로(헤더 클릭)다. Remote Script와 메뉴 클릭은 같다. 1차에서 `view select` 후 `live-menu run Create "Convert Drums to New MIDI Track"`이 실패한 것도 Rust 빌드였다.
8. `clip envelope set`(기본 `--mode replace`): 점 사이를 계단으로 채운다(`insert_step(start, 다음 점까지 길이, 값)`). 마지막 점은 길이 0으로 들어가서 유지되지 않는다. 예: `[{0, 0.2}, {2, 0.8}]`을 쓰면 `value_at_time`은 0.5와 1.9에서 0.2이고, 3에서는 0.8이 아니라 원래 값 0.37이다. t=0에서도 원래 값이 남는다. 도움말은 "breakpoints"라고만 하므로 선형 보간을 기대하게 한다. `--mode events`는 "Only mode=replace is currently supported"로 막힌다. `clip envelope shape`(ramp)는 0.9 → 0.153으로 정상 감소했다. Python 빌드로도 같은 결과다(0.5와 1.9에서 0.2, 3.0에서 원래 값 1.0).
9. `remix mastering apply --yes`: 빈 메인 트랙에서는 Utility, EQ Eight, Compressor, Limiter를 넣고 Limiter ceiling을 0.971로 맞췄다. 결함: 메인에 Utility가 이미 있으면 2단계 `master_effect_utility_set`이 "master device query matched multiple items"(`BATCH_STEP_FAILED`)로 멈춘다. 1단계에서 넣은 Utility는 지우지 않고 남긴다. 그래서 같은 명령을 다시 돌리면 항상 실패하고, 돌릴 때마다 Utility가 하나씩 늘어난다. Python도 같다.

## 문서 차이
- `skills/ableton-cli/SKILL.md`의 예시 `clip groove clear`, `mixer cue-routing set`, `scenes move`는 Live 12.4.6에서 항상 `not_supported_by_live_api`로 실패한다.
- `track panning set -0.25`처럼 음수 값은 옵션으로 해석된다. `track panning set --track-index 0 -- -0.25`처럼 `--`가 필요하다.
- `session watch --count N`은 변경이 N번 생겨야 끝난다. 변경이 없으면 끝나지 않는다(도움말대로).

## 부수 효과
- `session capture*`는 녹음 파일을 Live의 임시 프로젝트 폴더(`~/Music/Ableton/Live Recordings/...Temp Project`)에 남겼다.
- `device learn --name VerifyLearn`은 2차에서 `~/Library/Application Support/ableton-cli/device_profiles.json`을 새로 만들었다(별칭 1개). 원래 없던 파일이므로 스크래치패드로 옮겨 원래 상태로 되돌렸다.
- `record capture-midi` 시험을 위해 Live의 Options > Computer MIDI Keyboard를 두 번 눌렀다. 체크 표시는 AX로 읽히지 않았다. 잡힌 노트가 8개(두 번째 연주분 없음)이므로 두 번째 누름 뒤에 꺼졌고, 처음 상태(꺼짐)로 돌아간 것으로 본다.
- 2차 녹음 파일은 `~/Music/Ableton/Live Recordings/2026-12-17 200233 Temp Project`에 남았다(지우지 않음).
- 4차: GitHub private 저장소 `<owner>/ableton-cli-plugin-smoke`와 로컬 `ableton-cli-plugin-smoke`를 남겼다. Remote Script를 여러 번 다시 설치했다(백업은 `~/Music/Ableton/User Library/Remote Script Backups/`, `remote_config.json`은 그대로). Live를 `kill -9`로 다섯 번 끝내고 다시 열었다(복구 시험 1번, 수정본 적재 4번). 모두 스크래치 세트나 빈 세트가 열려 있을 때였다. PATH의 `ableton-cli`, `ableton-cli-mcp`를 새 Rust 빌드로 바꿨다(이전 바이너리는 스크래치패드에 사본).
- 사용자 세트: `live-set save` 뒤 파일 크기가 3.9M에서 3.8M로 줄었다. `set lint`는 오류 0, 경고 0이고, 저장 전 백업과의 `set diff`는 비어 있다.

## 오프라인 명령 67개
모든 실행에 `--port 1`을 주어 Live에 닿지 않게 했다. `config`는 스크래치 `--config`, plugins는 스크래치 `ABLETON_CLI_PLUGIN_MANIFEST`, `install-skill`은 스크래치 `CODEX_HOME`을 썼다.

| 상태 | 개수 |
| --- | --- |
| pass (쓰기 결과를 inspect/list/show로 되읽어 확인) | 56 (4차 뒤 59) |

이 56개 중 `remix apply`, `remix mastering apply`는 2차에서 Live로 실행했으므로 전체 집계에서는 Live 쪽 상태로 옮겼다. 그래서 전체 집계의 오프라인 pass는 54개다. 4차에서 `plugins install/update/uninstall` 3개(결함 10)를 고쳐 pass로 옮겼으므로 57개가 됐다.

| expected-not-implemented (exit 20, `reason=not_implemented`) | 7 |
| dry-run only | 1 (`install-remote-script`: 이 단계에서는 dry-run만. 3차에서 실제 설치함) |
| fail | 3 (4차에서 고쳐 pass로 옮김) |

`clip notes export-midi`, `clip notes import-midi`, `clip notes groove extract`는 Live가 필요해서 Live 단계에서 통과로 셌다.

expected-not-implemented: `remix setup-sound`, `remix mix-macro`, `remix setup-mix`, `remix setup-returns`, `remix setup-sidechain`, `remix device-chain apply`, `audio stems split`.

### 발견한 결함 (Rust만)
10. `plugins install`, `plugins update`, `plugins uninstall`: Rust 빌드에 핸들러가 없다(`rust/app/src/commands.rs`는 `plugins list/sync/info`만 파싱한다). 어떤 인자든 usage 오류를 내고 JSON 봉투 없이 exit 2로 끝난다. `--plan`과 `--dry-run`에서도 같다. Python은 JSON 봉투로 답한다. 예: `--dry-run plugins uninstall nosuch`는 Python에서 exit 0 plan, Rust에서 exit 2.

### Rust와 Python 출력 차이 (결함 아님)
- `audio groove extract`: `velocity_scale` 4개 값이 소수 6번째 자리에서 다르다(0.957768 대 0.957769).
- `set group create`: 넣은 그룹 트랙 XML의 공백만 다르다. 정규화한 XML은 같고 `set diff` 결과는 비어 있다.
- 나머지 `set` 쓰기 결과 `.als`, `audio render` WAV는 바이트 단위로 같다. remix manifest는 `created_at`만 다르다.

### 두 빌드 공통 (문서 또는 검증 차이)
- 필수 옵션이나 인자가 빠지면 `--output json`에서도 JSON 봉투 없이 usage 텍스트를 stderr에 쓴다(exit 2).
- README는 NOT_IMPLEMENTED보다 인자 검증이 먼저라고 한다. 하지만 `remix setup-sound`에 없는 `--project`를 주거나 `remix device-chain apply --chain ""`를 주어도 NOT_IMPLEMENTED(exit 20)가 나온다.
- 다음 잘못된 값은 오류 없이 받아들인다: `remix init`의 없는 `--source`, `audio asset add`의 없는 파일, 감소하는 `--downbeats`, `audio analyze --manual-bpm -1`, 모르는 `--detect` 값, 모르는 `remix plan --style`/`--length`, 모르는 `remix arrange --form`.
- `audio analyze`는 실제 검출을 하지 않는다(provider "manual"). `--manual-*`을 주지 않으면 bpm과 key는 null이다.
- `set automation shape`에 모르는 shape를 주면 오류 메시지가 쓸 수 있는 이름을 알려 주지 않는다.
- `remix mastering qa --strict`는 실패가 있어도 exit 0과 `result.ok=false`를 낸다.

### 3차에서 실행한 것
- `install-remote-script --yes --verify`(사용자 요청으로 실제 설치): action `update`. 기존 폴더는 `~/Music/Ableton/User Library/Remote Script Backups/AbletonCliRemote.backup-20261217112856`으로 옮겨졌다. 설치본은 저장소 `remote_script/AbletonCliRemote`와 같고 `remote_config.json`만 더 있다. `remote_config.json`(포트 8766)은 설치 전 사본과 바이트 단위로 같다. 함께 돈 doctor는 11/11 PASS, 원격 명령 214/214. 버전이 같아서(0.6.0) Live 재시작은 하지 않았다.
- `set plugins params --available`: `ableton-cli-scratch/Probe Project/probe.als`의 Serum VST3, AU, VST2에서 각각 315, 288, 316개 파라미터를 돌려줬다.
- `set plugins configure`(AU, VST2): `--out`으로 쓴 세트를 `params`로 되읽으면 configured가 `A Fine`이고, `set lint` findings 0.
- `set plugins preset`: VST2 Serum에 `.fxp`를 넣은 세트를 Live에서 열면 `device preset list`가 `LEAD - Neon`이다. AU Serum은 쓸 수 있는 `.aupreset`이 `Default.aupreset` 하나뿐이었다. 플러그인 상태 XML 467줄이 바뀌고 Live에서 `Default`로 읽히는 것까지만 확인했다. `set diff`는 플러그인 상태 블롭을 비교하지 않아서 두 경우 모두 비어 있다. 원본 `probe.als`는 바뀌지 않았다(md5 같음).
- `--show-completion`, `--install-completion`: tty가 있는 터미널에서 격리한 HOME으로 돌렸다. Rust와 Python 모두 zsh 스크립트를 출력하고, 설치는 `~/.zfunc/_ableton-cli`와 `~/.zshrc` 줄을 만든다. tty가 없는 셸에서는 두 빌드 모두 셸 감지에 실패한다("Shell  not supported").
  11. (Rust만, 작음) 셸 감지를 끈 상태(`_TYPER_COMPLETE_TEST_DISABLE_SHELL_DETECTION=1`)에서 Python은 `--install-completion zsh`처럼 셸 이름을 받는다. Rust는 `runtime.rs`가 `handle_completion(..., None)`으로 불러 셸 이름을 버리고 "Shell None is not supported"로 끝난다.

### 4차: 결함 수정과 재검증
결함마다 고친 뒤 Remote Script를 설치하고, 스크래치 세트에서 Rust(PATH, 새로 빌드)와 Python(`uv run`) 두 빌드로 다시 확인했다.

| 결함 | 수정 | Live 재확인 |
| --- | --- | --- |
| 1 `arrangement clip list` | 전체 목록에서 그룹 트랙을 건너뜀. 그룹 트랙을 `--track`으로 주면 INVALID_ARGUMENT | 전체: 일반 트랙 클립 1개. 그룹: exit 2 |
| 2 `track meter get` | MIDI 출력 트랙은 `left`/`right`를 null로, `level`만 읽음(계약 변경: null 허용) | MIDI 트랙 `left: null`, 오디오 트랙 정상 |
| 3 `clip-edit duplicate-loop` | 오디오 클립을 먼저 INVALID_ARGUMENT로 막음 | exit 2 |
| 4 `clip-edit crop` | 세션 오디오 클립을 `not_supported_by_live_api`로 막음(Live API 바인딩 한계: 워프, 루프 상태와 관계없이 항상 실패) | 오디오 exit 2, MIDI 정상 |
| 5 `record set --count-in` | 다른 플래그를 바꾸기 전에 `not_supported_by_live_api` | exit 2, `--punch-in`도 바뀌지 않음 |
| 6 `plugin-window open` | AX 체크박스 대신 창 목록(`<장치>/<트랙>`)으로 판단. 체크박스가 켜져 있는데 창이 없으면 다시 누름 | toggle로 숨긴 뒤 `open`이 창을 염. 다시 `open`은 `already_open: true` |
| 7 `live-menu to-midi` | 클립을 고른 뒤 `application.view.focus_view("Detail/Clip")`으로 키보드 초점을 클립에 줌. 전경 경로와 `--headless` 경로 모두(두 빌드). 키 입력이 필요 없음 | 초점을 다른 트랙 헤더로 옮긴 상태에서 drums, melody, harmony, slice × Rust/Python × 전경/`--headless` 16가지 모두 성공. 새 트랙의 같은 칸에 클립이 생김. slice는 Live의 "Slice to New MIDI track" 대화상자를 연 채로 `dialog`를 돌려주고(설계대로), OK를 누르면 트랙이 생김 |
| 8 `clip envelope set` | 점마다 `create_event`로 breakpoint를 씀. Live 12.4의 `create_event`는 `Live.Envelope.EnvelopeEvent` 하나를 받음. 시작 breakpoint는 `delete_events_in_range`로 지움. `shape lfo-square`는 모서리 앞에 유지 점을 추가 | `[{0,0.2},{2,0.8}]` → 이벤트 2개, `value_at_time` 0/1/1.9/3 = 0.2/0.5/0.77/0.8. square, ramp 모양도 맞음 |
| 9 `remix mastering apply --yes` | 설정 단계가 방금 넣은 장치를 인덱스로 가리킴(기존 장치 수 + n) | 두 빌드에서 연속 실행 성공, 메인 장치 4 → 8 → 12 |
| 10 Rust `plugins install/update/uninstall` | Python과 같은 인자, 검사, plan/dry-run 뒤 `NOT_IMPLEMENTED`(ADR-003) | 오프라인 출력이 Python과 바이트 단위로 같음 |
| 11 Rust completion | 셸 감지를 끈 상태에서 셸 이름 인자를 받음 | `--show-completion zsh`, `--install-completion zsh` 정상 |
| 12 `lom call envelope create_event`(4차 발견) | 결함 8과 같은 원인. 같은 도우미로 `EnvelopeEvent`를 만듦 | 이벤트 (3, 0.4) 추가됨, 두 빌드 |
| 13 `device insert`(4차 발견) | 악기를 오디오 트랙에 넣거나 없는 이름을 주면 exit 99였음. Live의 거절을 INVALID_ARGUMENT로 바꿈 | 두 경우 모두 exit 2 |
| 14 `clip create`(4차 발견) | 오디오 트랙에 MIDI 클립을 만들면 exit 99였음. 먼저 INVALID_ARGUMENT로 막음 | exit 2 |

함께 확인한 것:
- `plugins sync`(비어 있지 않은 manifest): 사용자 허락을 받아 private 저장소 `<owner>/ableton-cli-plugin-smoke`를 만들었다. 스크래치 venv와 manifest에서 Python으로 시험했다. `install` 뒤 `smoke tempo`가 120.0을 반환했다. 패키지를 지운 뒤 `plugins list`는 `not_installed`를 보였다. `--require-confirmation`만 준 `sync`는 `CONFIRMATION_REQUIRED`(exit 20)였다. `--yes sync`는 다시 설치했고, 다음 `sync`는 `unchanged`였다. 새 커밋 뒤 `update`는 0.1.0 → 0.1.1이었다. `uninstall` 뒤 manifest는 비었다. Rust `sync`는 `NOT_IMPLEMENTED`(exit 20)다.
- `live-dialog recover`(실제 복구): 사용자 허락을 받아 Live를 `kill -9`로 끝내고 다시 열었다. `live-dialog status`가 복구 대화상자를 읽었고, `recover`는 `recovered: true`였다. 저장하지 않은 "Drums to MIDI" 트랙들이 돌아왔다(강제 종료 직전의 마지막 변경 하나는 복구본에 없었다).
- `plugin-window toggle`: 앞서 실패한 것은 다른 트랙의 장치가 선택돼 있었기 때문이다. 대상 장치를 선택하면 두 빌드 모두 열고 닫는다.

### 4차 검토에서 찾은 것과 남은 것
- 서브에이전트가 Rust에서 함께 바꾼 것(Python과 바이트 단위로 같은지 확인함):
  - "requires an argument" 오류는 usage 두 줄 없이 오류 상자만 쓴다(Click이 문맥 없이 내는 오류). `--output`, 하위 명령 옵션 값 없음, 인자 없음, 잘못된 선택값, 모르는 옵션 5가지로 비교했다.
  - bash 완성 스크립트의 `IFS=$'\n'`이 Typer처럼 실제 줄바꿈이 됐다. `--show-completion bash/zsh/fish`와 `--install-completion bash` 결과(.bashrc 포함)가 같다.
  - Rust `plugins install/update`도 Python처럼 `git ls-remote`로 ref를 커밋으로 바꾼다. 실제 저장소로 `--dry-run plugins install`을 돌리면 두 빌드의 JSON이 같다(rev `88028eb…`).
- 녹음 사례 `example-105/106`: 원래 녹음은 셸 감지를 켠 rust-anything 하네스에서 Python이 낸 출력이다. `cargo test`의 `app_cases`는 감지를 끄므로, toml에 하네스 환경을 맞추는 `env.add` 줄을 넣었다. rust-anything이 손으로 고친 사례로 보고 실패시켜서, 도구 안내대로 `rust-anything.cases.json`에서 두 항목의 digest를 지웠다. 두 하네스 모두 통과한다.
- 바이너리 설치: `cp`로 서명된 실행 파일을 덮어쓰면 macOS가 새 `ableton-cli-mcp`를 SIGKILL(exit 137)로 죽였다. 이번 세션 중간부터 PATH의 MCP 서버가 뜨지 않았다. 새 파일로 복사한 뒤 `mv`로 바꾸어 고쳤고, stdio 스모크가 다시 통과한다.
- `record set --count-in`의 도움말은 아직 이 옵션을 값 설명과 함께 보여 준다. 실행하면 항상 `not_supported_by_live_api`다. 도움말을 바꾸면 녹음된 help 출력도 바뀌므로 이번에는 고치지 않았다.
- `device insert`는 Live의 `insert_device` 예외를 종류와 관계없이 INVALID_ARGUMENT로 바꾼다. Live가 던지는 예외 형식은 확인하지 못했다(메시지만 확인).
- 계약 변경: `track|return-track|master meter get`의 `left`, `right`가 null을 허용한다(`tests/snapshots/public_contract_snapshot.json`).
- `tests/test_mcp_server.py::test_run_interrupts_a_timed_out_child_so_its_cleanup_runs`가 cargo 빌드와 동시에 돈 전체 실행에서 한 번 실패했다. 혼자 3번 돌리면 통과하고, 마지막 전체 실행(2072 passed)에서도 통과했다. 부하에 따른 시간 문제로 보이며 원인은 확인하지 않았다.

### 5차: Live API가 막던 명령 10개
Live 12.4.6 API에는 아래 기능의 메서드가 없다(`lom describe`의 dir 목록으로 확인). Remote Script는 같은 결과를 다른 API로 만들고, CLI는 Remote Script가 `not_supported_by_live_api`를 낼 때만 macOS에서 Live 창을 조작한다. `--headless`면 두 빌드 모두 원래 `not_supported_by_live_api`를 그대로 낸다(7개 GUI 명령을 두 빌드로 확인).

| 명령 | 방법 | Live 확인(두 빌드) |
| --- | --- | --- |
| `mixer cue-routing get/set` | Cue Out 선택기(AX). `available_routings`는 null | `1/2` → `2` → `1/2`. 없는 이름 `9/10`은 실패하고 값이 그대로 |
| `clip groove clear` | 클립 Groove 선택기를 None으로 | 그루브 지정 뒤 clear, `has_groove: false`, 선택기 None |
| `live-menu flatten` | Live 12에 Flatten 메뉴가 없어 Bounce Track in Place | 얼린 트랙이 `(Bounce)` 오디오 트랙이 되고 `is_frozen: false` |
| `scenes move` | Remote Script: 씬 삽입, 트랙마다 `duplicate_clip_to`, 씬 속성 복사, 옛 씬 삭제(undo 한 단계) | 0→2, 2→0, 3→1, 1→3 그리드 되읽기. 왕복 뒤 저장 세트 `set diff` 비어 있음(한 번만 옮긴 세트는 씬 3개 차이로 잡힘) |
| `clip file replace` | Remote Script: 삭제 뒤 `create_audio_clip`, 속성 복원 | `file_path`가 바뀌고 이름, 색 유지. `restored` 18개, `lost: [warp_markers]` |
| `arrangement clip file replace` | 같은 방법, 같은 시작 위치 | `file_path` 바뀜, 시작 위치와 이름 유지, 옆 클립 그대로. 길이는 새 파일을 따라간다: 저장한 `.als`의 `CurrentEnd`로 쟀더니 8~16이 8~24, 24~32가 24~40이 됐다. 이때 `not_restored: [end_time]`을 낸다 |
| `song save --path` | File > Save Live Set As..., 저장 패널 Go To | 두 빌드 저장 성공. 프로젝트 폴더 밖이면 Live가 `<이름> Project/`를 만들어 그 경로를 돌려준다 |
| `song export audio --path` | Export Audio/Video 대화상자 | WAV(24-bit 48 kHz, 12초)와 MP3 생성, `files`에 둘 다 |
| `song new` | File > New Live Set | 저장 안 한 변경이 있으면 대화상자를 Cancel하고 `CONFIRMATION_REQUIRED`. 저장한 세트에서는 Untitled 세트. 두 빌드 모두 저장된 스크래치 세트에서 두 경우를 확인 |

검증하면서 고친 것:
- 저장 패널 Go To: 한글 입력 소스에서 `keystroke "g"`가 단축키로 가지 않아 `key code 5`로 바꿨다. `AXFocusedUIElement` 읽기가 Go To 시트에서 24초 걸려 15초 제한을 넘었다. 시트의 `text field 1`을 바로 읽는다(0.2초).
- `song save`는 Live가 만든 `<이름> Project/<이름>.als`도 성공으로 받고 실제 경로를 돌려준다.
- `arrangement clip file replace`의 `end_time` 판정을 한때 오탐으로 보고 뺐다가, `.als`의 `CurrentEnd`로 길이가 실제로 바뀌는 것을 재고 되돌렸다. `end_time`은 CLI 읽기 명령으로 나오지 않는다(`lom get`, `props get` 모두 null). `length`는 루프 길이라 span이 아니다.

원래 세트: 다시 열고 `set diff`(백업과 비교)가 비어 있다. 파일 바이트는 백업과 다르다(플러그인 상태 블롭). 파일 수정 시각은 18:53이고, 이번 5차에서는 쓰지 않았다.

환경 문제: 검증 중 다른 앱가 "Keychain Not Found" 시스템 알림을 반복해서 띄워 Live의 키 입력을 막았다. 사용자 허락을 받아 알림의 Cancel만 눌렀다.

### 실행하지 않은 것
- 없음. 4차 마지막에 사용자 허락을 받아 스크래치 세트에서 Live 재시작 명령 두 개를 실제로 돌렸다:
  - `--yes live-set restart --unsaved discard`: exit 0. Live가 정상 종료(`force_killed: false`)하고 새 pid로 떴다. 같은 세트가 다시 열렸고(트랙 4개 같음), 대화상자 없음, doctor 11/11.
  - `install-remote-script --yes --restart-live --verify --no-recover`: exit 0, action `update`, 백업 `AbletonCliRemote.backup-20261217132718`. Live가 정상 종료 뒤 새 pid로 떴고, `verification` 11/11. `remote_config.json`은 설치 전 사본과 같고, 설치본은 저장소와 같다. 이 명령은 전역 `--yes`가 아니라 자기 `--yes`를 요구한다(두 빌드 같음, `--plan`과 `--dry-run`은 전역 `--yes`로도 통과).
- 1차에서 빠졌던 `remix apply --yes`, `remix mastering apply --yes`는 2차에서 Live로 실행했다(위 결함 9와 아래 집계 참조).

## 전체 집계 (364개)
스크립트로 364개 이름마다 상태를 정확히 하나씩 매겼다. 빈 이름과 중복은 없다.

| 상태 | 개수 |
| --- | --- |
| pass: 읽기 명령, ok 응답 확인 | 106 |
| pass: 쓰기 뒤 같은 그룹의 읽기 명령으로 되읽음(1차) | 96 |
| pass: 2~5차에서 효과를 읽기 명령, 녹음 파일, 설치 파일로 되읽어 단언함 | 98 |
| pass: 오프라인, 결과 파일이나 list/show로 되읽음 | 57 |
| expected-unsupported (`not_supported_by_live_api`, exit 2) | 0 |
| expected-not-implemented (exit 20) | 7 |

- 3차까지의 partial 8개(결함 1~6, 8, 9)와 fail 4개(결함 7, 10)는 4차에서 고치고 다시 확인해서 pass로 옮겼다. `live-dialog recover`는 4차에서 실제 복구를 확인했다. `plugins install/update/uninstall`은 Python으로 실제 저장소를 설치했고, Rust는 ADR-003대로 검사와 plan을 한 뒤 `NOT_IMPLEMENTED`로 끝난다.
- `live-set restart`는 4차 마지막에 사용자 허락을 받아 실제로 돌렸다(아래 참조). dry-run only는 0개다.
- 2차 되읽기 기록은 명령 75개 + `record capture-midi`, `remix apply`, `remix mastering apply`, `plugin-window toggle`이다. 단언 실패는 `clip envelope set`과 `remix mastering apply` 재실행뿐이다.
- `device preset set`: AU 플러그인은 프리셋이 "Default" 하나뿐이라 효과를 볼 수 없었다. VST2 Sylenth1(프리셋 512개)에서 0 → 1("ARP 303 Pulse")로 바뀌는 것을 `device preset list`로 확인했다.

## 부록: 명령별 상태
| 명령 | 상태 |
| --- | --- |
| `doctor` | pass-read |
| `install-remote-script` | pass-live-readback |
| `install-skill` | pass-offline-readback |
| `ping` | pass-read |
| `wait-ready` | pass-read |
| `completion` | pass-offline-readback |
| `screenshot` | pass-write-readback |
| `shortcuts` | pass-offline-readback |
| `config init` | pass-offline-readback |
| `config show` | pass-offline-readback |
| `config set` | pass-offline-readback |
| `remix init` | pass-offline-readback |
| `remix inspect` | pass-offline-readback |
| `remix set-target` | pass-offline-readback |
| `remix plan` | pass-offline-readback |
| `remix arrange` | pass-offline-readback |
| `remix apply` | pass-live-readback |
| `remix import-assets` | pass-offline-readback |
| `remix vocal-chop` | pass-offline-readback |
| `remix qa` | pass-offline-readback |
| `remix export-plan` | pass-offline-readback |
| `remix setup-sound` | expected-not-implemented |
| `remix mix-macro` | expected-not-implemented |
| `remix setup-mix` | expected-not-implemented |
| `remix setup-returns` | expected-not-implemented |
| `remix setup-sidechain` | expected-not-implemented |
| `remix generate drums` | pass-offline-readback |
| `remix generate bass` | pass-offline-readback |
| `remix generate chords` | pass-offline-readback |
| `remix device-chain apply` | expected-not-implemented |
| `remix mastering plan` | pass-offline-readback |
| `remix mastering apply` | pass-live-readback |
| `remix mastering qa` | pass-offline-readback |
| `remix mastering profile list` | pass-offline-readback |
| `remix mastering target set` | pass-offline-readback |
| `remix mastering reference add` | pass-offline-readback |
| `remix mastering reference list` | pass-offline-readback |
| `remix mastering reference remove` | pass-offline-readback |
| `remix mastering report add` | pass-offline-readback |
| `audio analyze` | pass-offline-readback |
| `audio render` | pass-offline-readback |
| `audio asset add` | pass-offline-readback |
| `audio asset list` | pass-offline-readback |
| `audio asset remove` | pass-offline-readback |
| `audio sections import` | pass-offline-readback |
| `audio beatgrid import` | pass-offline-readback |
| `audio stems split` | expected-not-implemented |
| `audio stems list` | pass-offline-readback |
| `audio transient analyze` | pass-offline-readback |
| `audio groove extract` | pass-offline-readback |
| `set inspect` | pass-offline-readback |
| `set lint` | pass-offline-readback |
| `set diff` | pass-offline-readback |
| `set follow-action` | pass-offline-readback |
| `set automation write` | pass-offline-readback |
| `set automation shape` | pass-offline-readback |
| `set clip replace-audio` | pass-offline-readback |
| `set locators replace` | pass-offline-readback |
| `set group create` | pass-offline-readback |
| `set tempo set` | pass-offline-readback |
| `set plugins list` | pass-offline-readback |
| `set plugins params` | pass-offline-readback |
| `set plugins preset` | pass-offline-readback |
| `set plugins configure` | pass-offline-readback |
| `set modulator map` | pass-offline-readback |
| `batch run` | pass-live-readback |
| `batch stream` | pass-write-readback |
| `song info` | pass-read |
| `song new` | pass-live-readback |
| `song undo` | pass-live-readback |
| `song undo-step` | pass-live-readback |
| `song redo` | pass-live-readback |
| `song save` | pass-live-readback |
| `song capture` | pass-live-readback |
| `song build` | pass-live-readback |
| `song export audio` | pass-live-readback |
| `song scale get` | pass-read |
| `song scale set` | pass-write-readback |
| `arrangement from-session` | pass-live-readback |
| `arrangement locator list` | pass-read |
| `arrangement locator add` | pass-write-readback |
| `arrangement locator delete` | pass-write-readback |
| `arrangement record start` | pass-live-readback |
| `arrangement record stop` | pass-live-readback |
| `arrangement clip create` | pass-write-readback |
| `arrangement clip list` | pass-live-readback |
| `arrangement clip delete` | pass-write-readback |
| `arrangement clip notes add` | pass-live-readback |
| `arrangement clip notes get` | pass-read |
| `arrangement clip notes clear` | pass-write-readback |
| `arrangement clip notes replace` | pass-write-readback |
| `arrangement clip notes import-browser` | pass-write-readback |
| `arrangement clip props get` | pass-read |
| `arrangement clip loop set` | pass-write-readback |
| `arrangement clip marker set` | pass-write-readback |
| `arrangement clip warp get` | pass-read |
| `arrangement clip warp set` | pass-write-readback |
| `arrangement clip gain set` | pass-write-readback |
| `arrangement clip transpose set` | pass-write-readback |
| `arrangement clip file replace` | pass-live-readback |
| `session info` | pass-read |
| `session snapshot` | pass-read |
| `session diff` | pass-read |
| `session capture` | pass-live-readback |
| `session capture-tracks` | pass-live-readback |
| `session capture-direct` | pass-live-readback |
| `session capture-mix` | pass-live-readback |
| `session watch` | pass-read |
| `session events` | pass-write-readback |
| `session stop-all-clips` | pass-live-readback |
| `scenes list` | pass-read |
| `scenes create` | pass-write-readback |
| `scenes fire` | pass-write-readback |
| `scenes delete` | pass-write-readback |
| `scenes move` | pass-live-readback |
| `scenes name set` | pass-write-readback |
| `master info` | pass-read |
| `master volume get` | pass-read |
| `master volume set` | pass-write-readback |
| `master meter get` | pass-read |
| `master panning get` | pass-read |
| `master panning set` | pass-write-readback |
| `master devices list` | pass-read |
| `master effect eq8 keys` | pass-read |
| `master effect eq8 set` | pass-write-readback |
| `master effect eq8 observe` | pass-read |
| `master effect limiter keys` | pass-read |
| `master effect limiter set` | pass-write-readback |
| `master effect limiter observe` | pass-read |
| `master effect compressor keys` | pass-read |
| `master effect compressor set` | pass-write-readback |
| `master effect compressor observe` | pass-read |
| `master effect utility keys` | pass-read |
| `master effect utility set` | pass-live-readback |
| `master effect utility observe` | pass-read |
| `mixer audit` | pass-read |
| `mixer crossfader get` | pass-read |
| `mixer crossfader set` | pass-write-readback |
| `mixer cue-volume get` | pass-read |
| `mixer cue-volume set` | pass-write-readback |
| `mixer cue-routing get` | pass-live-readback |
| `mixer cue-routing set` | pass-live-readback |
| `return-tracks list` | pass-read |
| `return-tracks create` | pass-write-readback |
| `return-tracks rename` | pass-live-readback |
| `return-tracks delete` | pass-write-readback |
| `return-track volume get` | pass-read |
| `return-track volume set` | pass-write-readback |
| `return-track mute get` | pass-read |
| `return-track mute set` | pass-write-readback |
| `return-track solo get` | pass-read |
| `return-track solo set` | pass-write-readback |
| `return-track meter get` | pass-read |
| `tracks list` | pass-read |
| `tracks delete` | pass-write-readback |
| `tracks create midi` | pass-write-readback |
| `tracks create audio` | pass-write-readback |
| `transport play` | pass-write-readback |
| `transport stop` | pass-live-readback |
| `transport toggle` | pass-live-readback |
| `transport continue` | pass-live-readback |
| `transport tap-tempo` | pass-live-readback |
| `transport rewind` | pass-live-readback |
| `transport tempo get` | pass-read |
| `transport tempo set` | pass-write-readback |
| `transport metronome get` | pass-read |
| `transport metronome set` | pass-write-readback |
| `transport position get` | pass-read |
| `transport position set` | pass-write-readback |
| `track info` | pass-read |
| `track volume get` | pass-read |
| `track volume set` | pass-write-readback |
| `track name set` | pass-write-readback |
| `track mute get` | pass-read |
| `track mute set` | pass-write-readback |
| `track solo get` | pass-read |
| `track solo set` | pass-write-readback |
| `track arm get` | pass-read |
| `track arm set` | pass-write-readback |
| `track panning get` | pass-read |
| `track panning set` | pass-write-readback |
| `track send get` | pass-read |
| `track send set` | pass-write-readback |
| `track routing input get` | pass-read |
| `track routing input set` | pass-write-readback |
| `track routing output get` | pass-read |
| `track routing output set` | pass-write-readback |
| `track meter get` | pass-live-readback |
| `clip create` | pass-write-readback |
| `clip fire` | pass-live-readback |
| `clip stop` | pass-live-readback |
| `clip delete` | pass-write-readback |
| `clip duplicate` | pass-live-readback |
| `clip duplicate-many` | pass-live-readback |
| `clip place-pattern` | pass-live-readback |
| `clip cut-to-drum-rack` | pass-write-readback |
| `clip notes add` | pass-write-readback |
| `clip notes get` | pass-read |
| `clip notes clear` | pass-write-readback |
| `clip notes replace` | pass-live-readback |
| `clip notes update` | pass-write-readback |
| `clip notes import-browser` | pass-write-readback |
| `clip notes import-midi` | pass-write-readback |
| `clip notes export-midi` | pass-live-readback |
| `clip notes quantize` | pass-live-readback |
| `clip notes humanize` | pass-live-readback |
| `clip notes velocity-scale` | pass-write-readback |
| `clip notes transpose` | pass-write-readback |
| `clip notes transpose-in-scale` | pass-write-readback |
| `clip notes arpeggiate` | pass-live-readback |
| `clip notes euclidean` | pass-live-readback |
| `clip notes ratchet` | pass-live-readback |
| `clip notes retrograde` | pass-live-readback |
| `clip notes apply-groove` | pass-live-readback |
| `clip notes analyze` | pass-read |
| `clip notes groove extract` | pass-live-readback |
| `clip chords set` | pass-live-readback |
| `clip melody set` | pass-live-readback |
| `clip envelope set` | pass-live-readback |
| `clip envelope shape` | pass-live-readback |
| `clip envelope clear` | pass-live-readback |
| `clip name set` | pass-write-readback |
| `clip name set-many` | pass-live-readback |
| `clip active get` | pass-read |
| `clip active set` | pass-write-readback |
| `clip color get` | pass-read |
| `clip color set` | pass-write-readback |
| `clip props get` | pass-read |
| `clip loop set` | pass-write-readback |
| `clip marker set` | pass-write-readback |
| `clip warp get` | pass-read |
| `clip warp set` | pass-write-readback |
| `clip warp conform` | pass-write-readback |
| `clip warp-marker list` | pass-read |
| `clip warp-marker add` | pass-write-readback |
| `clip warp-marker move` | pass-write-readback |
| `clip warp-marker remove` | pass-live-readback |
| `clip gain set` | pass-write-readback |
| `clip transpose set` | pass-write-readback |
| `clip file replace` | pass-live-readback |
| `clip file path get` | pass-read |
| `clip groove get` | pass-read |
| `clip groove set` | pass-write-readback |
| `clip groove clear` | pass-live-readback |
| `clip groove amount set` | pass-live-readback |
| `browser tree` | pass-read |
| `browser items-at-path` | pass-read |
| `browser item` | pass-read |
| `browser categories` | pass-read |
| `browser items` | pass-read |
| `browser search` | pass-read |
| `browser load` | pass-live-readback |
| `browser load-main` | pass-live-readback |
| `browser load-drum-kit` | pass-live-readback |
| `browser rescan` | pass-read |
| `device delete` | pass-write-readback |
| `device move` | pass-live-readback |
| `device insert` | pass-write-readback |
| `device learn` | pass-live-readback |
| `device parameter set` | pass-write-readback |
| `device parameter select` | pass-live-readback |
| `device parameter set-display` | pass-write-readback |
| `device chains list` | pass-read |
| `device macro list` | pass-read |
| `device macro set` | pass-write-readback |
| `device parameters list` | pass-read |
| `device active get` | pass-read |
| `device active set` | pass-write-readback |
| `device preset list` | pass-read |
| `device preset set` | pass-live-readback |
| `device sidechain get` | pass-read |
| `device sidechain set` | pass-live-readback |
| `synth find` | pass-read |
| `synth observe` | pass-read |
| `synth parameters list` | pass-read |
| `synth parameter set` | pass-live-readback |
| `synth wavetable keys` | pass-read |
| `synth wavetable set` | pass-write-readback |
| `synth wavetable observe` | pass-read |
| `synth drift keys` | pass-read |
| `synth drift set` | pass-write-readback |
| `synth drift observe` | pass-read |
| `synth meld keys` | pass-read |
| `synth meld set` | pass-write-readback |
| `synth meld observe` | pass-read |
| `effect find` | pass-read |
| `effect observe` | pass-read |
| `effect parameters list` | pass-read |
| `effect parameter set` | pass-write-readback |
| `effect eq8 keys` | pass-read |
| `effect eq8 set` | pass-write-readback |
| `effect eq8 observe` | pass-read |
| `effect limiter keys` | pass-read |
| `effect limiter set` | pass-write-readback |
| `effect limiter observe` | pass-read |
| `effect compressor keys` | pass-read |
| `effect compressor set` | pass-write-readback |
| `effect compressor observe` | pass-read |
| `effect auto-filter keys` | pass-read |
| `effect auto-filter set` | pass-write-readback |
| `effect auto-filter observe` | pass-read |
| `effect reverb keys` | pass-read |
| `effect reverb set` | pass-write-readback |
| `effect reverb observe` | pass-read |
| `effect utility keys` | pass-read |
| `effect utility set` | pass-write-readback |
| `effect utility observe` | pass-read |
| `effect roar keys` | pass-read |
| `effect roar set` | pass-write-readback |
| `effect roar observe` | pass-read |
| `effect hybrid-reverb keys` | pass-read |
| `effect hybrid-reverb set` | pass-write-readback |
| `effect hybrid-reverb observe` | pass-read |
| `effect shifter keys` | pass-read |
| `effect shifter set` | pass-write-readback |
| `effect shifter observe` | pass-read |
| `plugins list` | pass-offline-readback |
| `plugins info` | pass-offline-readback |
| `plugins install` | pass-offline-readback |
| `plugins update` | pass-offline-readback |
| `plugins uninstall` | pass-offline-readback |
| `plugins sync` | pass-offline-readback |
| `plugin-window toggle` | pass-live-readback |
| `plugin-window open` | pass-live-readback |
| `live-dialog status` | pass-read |
| `live-dialog recover` | pass-live-readback |
| `live-menu group` | pass-live-readback |
| `live-menu ungroup` | pass-live-readback |
| `live-menu freeze` | pass-live-readback |
| `live-menu unfreeze` | pass-live-readback |
| `live-menu flatten` | pass-live-readback |
| `live-menu bounce` | pass-live-readback |
| `live-menu to-midi` | pass-live-readback |
| `live-menu list` | pass-read |
| `live-menu run` | pass-live-readback |
| `live-set save` | pass-write-readback |
| `live-set open` | pass-write-readback |
| `live-set restart` | pass-live-readback |
| `live-set start` | pass-write-readback |
| `live-set hide` | pass-write-readback |
| `lom get` | pass-read |
| `lom set` | pass-write-readback |
| `lom call` | pass-write-readback |
| `lom query` | pass-read |
| `lom describe` | pass-read |
| `arrange duplicate-track` | pass-live-readback |
| `arrange duplicate-scene` | pass-live-readback |
| `arrange stop-track` | pass-live-readback |
| `arrange clip-to-arrangement` | pass-live-readback |
| `arrange cue-jump` | pass-live-readback |
| `arrange jump-by` | pass-live-readback |
| `arrange reenable-automation` | pass-live-readback |
| `clip-edit duplicate-loop` | pass-live-readback |
| `clip-edit crop` | pass-live-readback |
| `rack chain-insert` | pass-live-readback |
| `rack variation` | pass-live-readback |
| `rack randomize` | pass-live-readback |
| `rack param-reset` | pass-live-readback |
| `view select` | pass-live-readback |
| `view show` | pass-live-readback |
| `view follow` | pass-live-readback |
| `record status` | pass-read |
| `record set` | pass-live-readback |
| `record capture-midi` | pass-live-readback |
