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
| `uv run python -m ableton_cli.dev_checks` (ruff check, ruff format --check, pytest) | 2052 passed, EXIT 0 |
| `cargo test --release` (`rust/app`) | 226 + 17 + 2 passed, EXIT 0 |
| 364개 전 명령 `--dry-run` / `--plan` | 350/350 통과. 나머지 14개(install-*, config init/set, plugins install/update/uninstall/sync, live-set *, completion)는 아래에서 따로 검증 |
| `doctor` | 11/11 PASS, 원격 명령 214/214 지원 |
| `ableton-cli-mcp` stdio | initialize, tools/list(298개), tools/call `song_info`, `tracks_list` 정상 |

## Live 명령
상태별 개수는 아래 "전체 집계"에 있다. `live-set restart`는 사용자 규칙상 실제 재시작을 하지 않았다. `--yes` 없이 exit 2로 막히는 것과 dry-run, plan만 확인했다.

expected-unsupported: `mixer cue-routing get/set`, `scenes move`, `song new`, `song save`, `song export audio`, `clip file replace`, `arrangement clip file replace`, `clip groove clear`, `live-menu flatten`(이 Live 버전에 Edit > Flatten 없음).

전역 옵션은 README대로 동작했다.
- `--read-only`: 쓰기 명령을 exit 20으로 막는다.
- `--require-confirmation`: `--yes` 없는 파괴 명령을 exit 20으로 막는다.
- `--plan`, `--dry-run`, `--record`/`--replay`, `--compact`, `--quiet`, human 출력, `--headless`: 정상.
- 연결 실패는 exit 10, 프로토콜 불일치는 exit 13. `--log-file`은 파일을 만들지만 정상 실행에서는 아무것도 쓰지 않는다(Python도 같음, 설계대로로 보임).

## 발견한 결함 (7은 Rust만, 나머지는 Rust와 Python 모두 같음)
1. `arrangement clip list`(트랙 미지정): Group/Return 트랙이 있는 세트에서 `INTERNAL_ERROR`(exit 99) "Main, Group and Return Tracks have no arrangement clips". 해당 트랙을 건너뛰어야 한다. `--track N`은 정상.
2. `track meter get`: MIDI 출력 트랙에서 `INTERNAL_ERROR`(exit 99) "Tracks with MIDI output have no 'output_meter_left' property!". 오디오 트랙은 정상. INVALID_ARGUMENT로 막거나 meter 없음으로 답해야 한다.
3. `clip-edit duplicate-loop`: 오디오 클립에서 `INTERNAL_ERROR`(exit 99) "only available for Midi clips". 사전 검증이 없다. MIDI 클립은 정상.
4. `clip-edit crop`: 세션 오디오 클립에서 `INTERNAL_ERROR`(exit 99), Boost 시그니처 불일치 메시지가 그대로 노출된다. MIDI 클립은 정상.
5. `record set --count-in N`: `INTERNAL_ERROR`(exit 99) "property of 'Song' object has no setter". `--overdub`, `--session-record`, `--punch-in`은 정상. count-in은 Live API에서 읽기 전용이므로 `not_supported_by_live_api`로 막아야 한다.
6. `plugin-window open`: 창이 닫혀 있을 때는 창을 연다(System Events 창 목록에 `AUDynamicsProcessor/11-Audio`가 생김). `plugin-window toggle`은 두 번 모두 창을 닫고 열었다. 결함: `toggle`로 창을 숨긴 직후 `open`은 `already_open: true`, `pressed: false`를 반환하고 창을 열지 않는다. 창 목록에는 세트 창만 있다. `open`은 AX 체크박스 `PluginEdit` 값만 믿는데, 이 값이 숨긴 창을 연 상태로 보고하는 것으로 보인다. 1차의 "toggle did not change state"도 같은 상태에서 나온 것으로 보인다. 다른 앱(Melodyne)이 앞에 오면 Live는 플러그인 창을 숨기므로, 창 목록은 Live를 앞에 둔 상태에서 읽었다. `uv run ableton-cli`(Python)도 같다: toggle로 숨긴 뒤 `open`이 `already_open: true`를 반환하고 창이 없다.
7. `live-menu to-midi drums|melody`(Rust만): 세션 오디오 클립에서 "Convert ... is not available for this selection"(exit 20). `lom query clip is_convertible_to_midi`는 `true`다. 같은 세트, 같은 종류의 새 클립에서 비교했다.
   - Rust 기본 경로: 2번 모두 실패, 트랙 수 그대로.
   - Python 기본 경로: 성공, "Drums to MIDI" 트랙이 생김.
   - Rust `--headless`, Python `--headless`: 둘 다 성공.
   따라서 원인은 Rust `rust/app/src/gui/live_menu.rs`의 `select_track` 전경 경로(트랙 헤더 찾기와 클릭)로 좁혀진다. Remote Script와 메뉴 클릭은 같다. 1차에서 `view select` 후 `live-menu run Create "Convert Drums to New MIDI Track"`이 실패한 것도 Rust 빌드였다.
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
- 사용자 세트: `live-set save` 뒤 파일 크기가 3.9M에서 3.8M로 줄었다. `set lint`는 오류 0, 경고 0이고, 저장 전 백업과의 `set diff`는 비어 있다.

## 오프라인 명령 67개
모든 실행에 `--port 1`을 주어 Live에 닿지 않게 했다. `config`는 스크래치 `--config`, plugins는 스크래치 `ABLETON_CLI_PLUGIN_MANIFEST`, `install-skill`은 스크래치 `CODEX_HOME`을 썼다.

| 상태 | 개수 |
| --- | --- |
| pass (쓰기 결과를 inspect/list/show로 되읽어 확인) | 56 |

이 56개 중 `remix apply`, `remix mastering apply`는 2차에서 Live로 실행했으므로 전체 집계에서는 Live 쪽 상태로 옮겼다. 그래서 전체 집계의 오프라인 pass는 54개다.

| expected-not-implemented (exit 20, `reason=not_implemented`) | 7 |
| dry-run only | 1 (`install-remote-script`: 이 단계에서는 dry-run만. 3차에서 실제 설치함) |
| fail | 3 |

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

### 실행하지 않은 것
- Python `plugins sync`의 비어 있지 않은 manifest: GitHub에서 파일을 내려받아 설치하므로 사용자 허락이 필요하다. 빈 manifest와 Rust 경로는 위 오프라인 표에서 통과했다.
- `live-dialog recover`의 실제 복구: Live가 비정상 종료해야 대화상자가 나온다. 사용자 규칙상 Live 재시작이나 강제 종료를 하지 않았다.
- `live-set restart`, `install-remote-script --restart-live`: 같은 이유로 dry-run, plan, `--yes` 없을 때 막히는 것만 확인했다.
- 1차에서 빠졌던 `remix apply --yes`, `remix mastering apply --yes`는 2차에서 Live로 실행했다(위 결함 9와 아래 집계 참조).

## 전체 집계 (364개)
스크립트로 364개 이름마다 상태를 정확히 하나씩 매겼다. 빈 이름과 중복은 없다.

| 상태 | 개수 |
| --- | --- |
| pass: 읽기 명령, ok 응답 확인 | 106 |
| pass: 쓰기 뒤 같은 그룹의 읽기 명령으로 되읽음(1차) | 96 |
| pass: 2·3차에서 효과를 읽기 명령, 녹음 파일, 설치 파일로 되읽어 단언함 | 77 |
| pass: 할 일이 없는 상태만 되읽음 | 1 |
| pass: 오프라인, 결과 파일이나 list/show로 되읽음 | 54 |
| expected-unsupported (`not_supported_by_live_api`, exit 2) | 10 |
| expected-not-implemented (exit 20) | 7 |
| partial: 일부 대상이나 조건에서 실패 | 8 |
| fail | 4 |
| dry-run only | 1 |

- `pass-noop-readback`: `live-dialog recover`. 복구 대화상자가 없을 때 `recovered: false`를 반환하고 `live-dialog status`도 대화상자 없음이다. 복구 대화상자는 Live가 비정상 종료해야 나오므로 시험하지 않았다.
- partial 8개: `arrangement clip list`, `track meter get`, `clip-edit duplicate-loop`, `clip-edit crop`, `record set`, `plugin-window open`, `clip envelope set`, `remix mastering apply`(결함 1~6, 8, 9).
- fail 4개: `live-menu to-midi`(결함 7), `plugins install/update/uninstall`(결함 10, Rust만).
- dry-run only 1개: `live-set restart`. `install-remote-script`는 3차에서 실제로 설치했다.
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
| `remix mastering apply` | partial |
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
| `song new` | expected-unsupported |
| `song undo` | pass-live-readback |
| `song undo-step` | pass-live-readback |
| `song redo` | pass-live-readback |
| `song save` | expected-unsupported |
| `song capture` | pass-live-readback |
| `song build` | pass-live-readback |
| `song export audio` | expected-unsupported |
| `song scale get` | pass-read |
| `song scale set` | pass-write-readback |
| `arrangement from-session` | pass-live-readback |
| `arrangement locator list` | pass-read |
| `arrangement locator add` | pass-write-readback |
| `arrangement locator delete` | pass-write-readback |
| `arrangement record start` | pass-live-readback |
| `arrangement record stop` | pass-live-readback |
| `arrangement clip create` | pass-write-readback |
| `arrangement clip list` | partial |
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
| `arrangement clip file replace` | expected-unsupported |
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
| `scenes move` | expected-unsupported |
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
| `mixer cue-routing get` | expected-unsupported |
| `mixer cue-routing set` | expected-unsupported |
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
| `track meter get` | partial |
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
| `clip envelope set` | partial |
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
| `clip file replace` | expected-unsupported |
| `clip file path get` | pass-read |
| `clip groove get` | pass-read |
| `clip groove set` | pass-write-readback |
| `clip groove clear` | expected-unsupported |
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
| `plugins install` | fail |
| `plugins update` | fail |
| `plugins uninstall` | fail |
| `plugins sync` | pass-offline-readback |
| `plugin-window toggle` | pass-live-readback |
| `plugin-window open` | partial |
| `live-dialog status` | pass-read |
| `live-dialog recover` | pass-noop-readback |
| `live-menu group` | pass-live-readback |
| `live-menu ungroup` | pass-live-readback |
| `live-menu freeze` | pass-live-readback |
| `live-menu unfreeze` | pass-live-readback |
| `live-menu flatten` | expected-unsupported |
| `live-menu bounce` | pass-live-readback |
| `live-menu to-midi` | fail |
| `live-menu list` | pass-read |
| `live-menu run` | pass-live-readback |
| `live-set save` | pass-write-readback |
| `live-set open` | pass-write-readback |
| `live-set restart` | dry-run only |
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
| `clip-edit duplicate-loop` | partial |
| `clip-edit crop` | partial |
| `rack chain-insert` | pass-live-readback |
| `rack variation` | pass-live-readback |
| `rack randomize` | pass-live-readback |
| `rack param-reset` | pass-live-readback |
| `view select` | pass-live-readback |
| `view show` | pass-live-readback |
| `view follow` | pass-live-readback |
| `record status` | pass-read |
| `record set` | partial |
| `record capture-midi` | pass-live-readback |
