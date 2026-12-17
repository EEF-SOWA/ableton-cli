# ableton-cli 전체 명령 검증 (2026-12-17)

## 요약
- 대상: PATH의 `ableton-cli` 0.6.0(Rust 빌드, 커밋 1e39fd2와 같은 시각 빌드), 실패 항목은 `uv run ableton-cli`(Python)로 다시 확인했다.
- 환경: macOS, Ableton Live 12.4.6 Suite, Remote Script 0.6.0, 프로토콜 3, 포트 8766.
- 명령 수: 364개. `command_specs.COMMAND_DESCRIPTORS`의 이름 집합과 Typer 트리의 이름 집합이 같다(집합 비교로 확인).
- 쓰기·파괴 명령은 빈 스크래치 세트(`/private/tmp/livee2e/E2E Project/Base.als` 사본)에서 돌렸다. 사용자 세트는 먼저 저장하고, 끝난 뒤 `live-set open --unsaved discard --yes`로 다시 열었다.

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

## 발견한 결함 (Rust와 Python 모두 같음: Remote Script 또는 공유 로직)
1. `arrangement clip list`(트랙 미지정): Group/Return 트랙이 있는 세트에서 `INTERNAL_ERROR`(exit 99) "Main, Group and Return Tracks have no arrangement clips". 해당 트랙을 건너뛰어야 한다. `--track N`은 정상.
2. `track meter get`: MIDI 출력 트랙에서 `INTERNAL_ERROR`(exit 99) "Tracks with MIDI output have no 'output_meter_left' property!". 오디오 트랙은 정상. INVALID_ARGUMENT로 막거나 meter 없음으로 답해야 한다.
3. `clip-edit duplicate-loop`: 오디오 클립에서 `INTERNAL_ERROR`(exit 99) "only available for Midi clips". 사전 검증이 없다. MIDI 클립은 정상.
4. `clip-edit crop`: 세션 오디오 클립에서 `INTERNAL_ERROR`(exit 99), Boost 시그니처 불일치 메시지가 그대로 노출된다. MIDI 클립은 정상.
5. `record set --count-in N`: `INTERNAL_ERROR`(exit 99) "property of 'Song' object has no setter". `--overdub`, `--session-record`, `--punch-in`은 정상. count-in은 Live API에서 읽기 전용이므로 `not_supported_by_live_api`로 막아야 한다.
6. 미확정: `plugin-window open`은 AUDynamicsProcessor(AUv2)에서 `already_open: true`를 반환했다. 그때 셸에서 본 System Events 창 목록과 `screenshot --window AUDynamics`에는 플러그인 창이 없었다. 이어서 `plugin-window toggle --device AUDynamicsProcessor`는 `INTERNAL_ERROR`(exit 20) "did not change state"로 실패했다. `rust/HANDOFF.md`는 2026-12-09에 같은 플러그인으로 두 명령을 검증했다고 적는다. Live가 앞 창이 아닐 때 플러그인 창을 숨겼을 수 있으므로, Live를 앞에 둔 상태에서 `agent-desktop list-windows`로 다시 확인해야 한다.
7. `live-menu to-midi drums|melody`: 오디오 클립(세션)에서 "Convert ... is not available for this selection"(exit 20). `view select --track --scene --clip` 후 `live-menu run Create "Convert Drums to New MIDI Track"`도 같았다. 메뉴가 회색이라 클립 선택이 Live 메뉴가 보는 선택이 되지 않는 것으로 보인다(원인 미확정).

## 문서 차이
- `skills/ableton-cli/SKILL.md`의 예시 `clip groove clear`, `mixer cue-routing set`, `scenes move`는 Live 12.4.6에서 항상 `not_supported_by_live_api`로 실패한다.
- `track panning set -0.25`처럼 음수 값은 옵션으로 해석된다. `track panning set --track-index 0 -- -0.25`처럼 `--`가 필요하다.
- `session watch --count N`은 변경이 N번 생겨야 끝난다. 변경이 없으면 끝나지 않는다(도움말대로).

## 부수 효과
- `session capture*`는 녹음 파일을 Live의 임시 프로젝트 폴더(`~/Music/Ableton/Live Recordings/...Temp Project`)에 남겼다.
- `device learn`은 `~/Library/Application Support/ableton-cli/device_profiles.json`을 대상으로 하지만, 바뀐 파라미터가 없어서 파일을 만들지 않았다(파일 없음 확인).
- 사용자 세트: `live-set save` 뒤 파일 크기가 3.9M에서 3.8M로 줄었다. `set lint`는 오류 0, 경고 0이고, 저장 전 백업과의 `set diff`는 비어 있다.

## 오프라인 명령 67개
모든 실행에 `--port 1`을 주어 Live에 닿지 않게 했다. `config`는 스크래치 `--config`, plugins는 스크래치 `ABLETON_CLI_PLUGIN_MANIFEST`, `install-skill`은 스크래치 `CODEX_HOME`을 썼다.

| 상태 | 개수 |
| --- | --- |
| pass (쓰기 결과를 inspect/list/show로 되읽어 확인) | 56 |
| expected-not-implemented (exit 20, `reason=not_implemented`) | 7 |
| dry-run only | 1 (`install-remote-script`: 실제 설치는 격리 HOME이라도 실행하지 않음) |
| fail | 3 |

`clip notes export-midi`, `clip notes import-midi`, `clip notes groove extract`는 Live가 필요해서 Live 단계에서 통과로 셌다.

expected-not-implemented: `remix setup-sound`, `remix mix-macro`, `remix setup-mix`, `remix setup-returns`, `remix setup-sidechain`, `remix device-chain apply`, `audio stems split`.

### 발견한 결함 (Rust만)
8. `plugins install`, `plugins update`, `plugins uninstall`: Rust 빌드에 핸들러가 없다(`rust/app/src/commands.rs`는 `plugins list/sync/info`만 파싱한다). 어떤 인자든 usage 오류를 내고 JSON 봉투 없이 exit 2로 끝난다. `--plan`과 `--dry-run`에서도 같다. Python은 JSON 봉투로 답한다. 예: `--dry-run plugins uninstall nosuch`는 Python에서 exit 0 plan, Rust에서 exit 2.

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

### 실행하지 않은 것
- Python `plugins sync`(비어 있지 않은 manifest는 GitHub에서 설치함), `set plugins params --available`, `set plugins preset`/`configure`의 AU/VST2 경로, `--install-completion`/`--show-completion`.
- `remix apply --yes`, `remix mastering apply --yes`(Live로 보냄). 이 둘은 dry-run과 plan만 확인했다.

## 전체 집계 (364개)
스크립트로 364개 이름마다 상태를 정확히 하나씩 매겼다. 빈 이름과 중복은 없다.

| 상태 | 개수 |
| --- | --- |
| pass: 읽기 명령, ok 응답 확인 | 106 |
| pass: 쓰기 뒤 같은 그룹의 읽기 명령으로 되읽음 | 96 |
| pass: 쓰기 명령이 ok를 반환함(효과를 되읽는 단계가 바로 뒤에 없음) | 75 |
| pass: 오프라인, 결과 파일이나 list/show로 되읽음 | 56 |
| expected-unsupported (`not_supported_by_live_api`, exit 2) | 10 |
| expected-not-implemented (exit 20) | 7 |
| partial: 일부 대상에서 INTERNAL_ERROR | 5 |
| fail | 4 |
| 미확정 | 2 |
| dry-run only | 2 |
| 미검증: MIDI 입력 필요 | 1 |

`pass-ok-only`는 보수적으로 분류했다. 실행 직후 같은 그룹의 읽기 명령이 오지 않은 쓰기 명령은 모두 여기에 넣었다. 예를 들어 `clip notes quantize`, `humanize`, `retrograde`, `arpeggiate`, `song undo`는 ok만 확인했다.
`arrangement record start`/`stop`도 ok만 확인했고 녹음 상태는 되읽지 않았다.

## 부록: 명령별 상태
| 명령 | 상태 |
| --- | --- |
| `doctor` | pass-read |
| `install-remote-script` | dry-run only |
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
| `remix apply` | pass-offline-readback |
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
| `remix mastering apply` | pass-offline-readback |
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
| `batch run` | pass-ok-only |
| `batch stream` | pass-write-readback |
| `song info` | pass-read |
| `song new` | expected-unsupported |
| `song undo` | pass-ok-only |
| `song undo-step` | pass-ok-only |
| `song redo` | pass-ok-only |
| `song save` | expected-unsupported |
| `song capture` | pass-ok-only |
| `song build` | pass-ok-only |
| `song export audio` | expected-unsupported |
| `song scale get` | pass-read |
| `song scale set` | pass-write-readback |
| `arrangement from-session` | pass-ok-only |
| `arrangement locator list` | pass-read |
| `arrangement locator add` | pass-write-readback |
| `arrangement locator delete` | pass-write-readback |
| `arrangement record start` | pass-ok-only |
| `arrangement record stop` | pass-ok-only |
| `arrangement clip create` | pass-write-readback |
| `arrangement clip list` | partial |
| `arrangement clip delete` | pass-write-readback |
| `arrangement clip notes add` | pass-ok-only |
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
| `session capture` | pass-ok-only |
| `session capture-tracks` | pass-ok-only |
| `session capture-direct` | pass-ok-only |
| `session capture-mix` | pass-ok-only |
| `session watch` | pass-read |
| `session events` | pass-write-readback |
| `session stop-all-clips` | pass-ok-only |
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
| `master effect utility set` | pass-ok-only |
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
| `return-tracks rename` | pass-ok-only |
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
| `transport stop` | pass-ok-only |
| `transport toggle` | pass-ok-only |
| `transport continue` | pass-ok-only |
| `transport tap-tempo` | pass-ok-only |
| `transport rewind` | pass-ok-only |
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
| `clip fire` | pass-ok-only |
| `clip stop` | pass-ok-only |
| `clip delete` | pass-write-readback |
| `clip duplicate` | pass-ok-only |
| `clip duplicate-many` | pass-ok-only |
| `clip place-pattern` | pass-ok-only |
| `clip cut-to-drum-rack` | pass-write-readback |
| `clip notes add` | pass-write-readback |
| `clip notes get` | pass-read |
| `clip notes clear` | pass-write-readback |
| `clip notes replace` | pass-ok-only |
| `clip notes update` | pass-write-readback |
| `clip notes import-browser` | pass-write-readback |
| `clip notes import-midi` | pass-write-readback |
| `clip notes export-midi` | pass-ok-only |
| `clip notes quantize` | pass-ok-only |
| `clip notes humanize` | pass-ok-only |
| `clip notes velocity-scale` | pass-write-readback |
| `clip notes transpose` | pass-write-readback |
| `clip notes transpose-in-scale` | pass-write-readback |
| `clip notes arpeggiate` | pass-ok-only |
| `clip notes euclidean` | pass-ok-only |
| `clip notes ratchet` | pass-ok-only |
| `clip notes retrograde` | pass-ok-only |
| `clip notes apply-groove` | pass-ok-only |
| `clip notes analyze` | pass-read |
| `clip notes groove extract` | pass-ok-only |
| `clip chords set` | pass-ok-only |
| `clip melody set` | pass-ok-only |
| `clip envelope set` | pass-ok-only |
| `clip envelope shape` | pass-ok-only |
| `clip envelope clear` | pass-ok-only |
| `clip name set` | pass-write-readback |
| `clip name set-many` | pass-ok-only |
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
| `clip warp-marker remove` | pass-ok-only |
| `clip gain set` | pass-write-readback |
| `clip transpose set` | pass-write-readback |
| `clip file replace` | expected-unsupported |
| `clip file path get` | pass-read |
| `clip groove get` | pass-read |
| `clip groove set` | pass-write-readback |
| `clip groove clear` | expected-unsupported |
| `clip groove amount set` | pass-ok-only |
| `browser tree` | pass-read |
| `browser items-at-path` | pass-read |
| `browser item` | pass-read |
| `browser categories` | pass-read |
| `browser items` | pass-read |
| `browser search` | pass-read |
| `browser load` | pass-ok-only |
| `browser load-main` | pass-ok-only |
| `browser load-drum-kit` | pass-ok-only |
| `browser rescan` | pass-read |
| `device delete` | pass-write-readback |
| `device move` | pass-ok-only |
| `device insert` | pass-write-readback |
| `device learn` | pass-ok-only |
| `device parameter set` | pass-write-readback |
| `device parameter select` | pass-ok-only |
| `device parameter set-display` | pass-write-readback |
| `device chains list` | pass-read |
| `device macro list` | pass-read |
| `device macro set` | pass-write-readback |
| `device parameters list` | pass-read |
| `device active get` | pass-read |
| `device active set` | pass-write-readback |
| `device preset list` | pass-read |
| `device preset set` | pass-ok-only |
| `device sidechain get` | pass-read |
| `device sidechain set` | pass-ok-only |
| `synth find` | pass-read |
| `synth observe` | pass-read |
| `synth parameters list` | pass-read |
| `synth parameter set` | pass-ok-only |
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
| `plugin-window toggle` | unconfirmed |
| `plugin-window open` | unconfirmed |
| `live-dialog status` | pass-read |
| `live-dialog recover` | pass-ok-only |
| `live-menu group` | pass-ok-only |
| `live-menu ungroup` | pass-ok-only |
| `live-menu freeze` | pass-ok-only |
| `live-menu unfreeze` | pass-ok-only |
| `live-menu flatten` | expected-unsupported |
| `live-menu bounce` | pass-ok-only |
| `live-menu to-midi` | fail |
| `live-menu list` | pass-read |
| `live-menu run` | pass-ok-only |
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
| `arrange duplicate-track` | pass-ok-only |
| `arrange duplicate-scene` | pass-ok-only |
| `arrange stop-track` | pass-ok-only |
| `arrange clip-to-arrangement` | pass-ok-only |
| `arrange cue-jump` | pass-ok-only |
| `arrange jump-by` | pass-ok-only |
| `arrange reenable-automation` | pass-ok-only |
| `clip-edit duplicate-loop` | partial |
| `clip-edit crop` | partial |
| `rack chain-insert` | pass-ok-only |
| `rack variation` | pass-ok-only |
| `rack randomize` | pass-ok-only |
| `rack param-reset` | pass-ok-only |
| `view select` | pass-ok-only |
| `view show` | pass-ok-only |
| `view follow` | pass-ok-only |
| `record status` | pass-read |
| `record set` | partial |
| `record capture-midi` | not-verified (needs MIDI input) |
