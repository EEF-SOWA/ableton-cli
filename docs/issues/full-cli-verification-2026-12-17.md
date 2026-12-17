# ableton-cli 전체 명령 검증 (2026-12-17)

## 요약
- 대상: PATH의 `ableton-cli` 0.6.0(Rust 빌드, 커밋 1e39fd2와 같은 시각 빌드), 실패 항목은 `uv run ableton-cli`(Python)로 다시 확인했다.
- 환경: macOS, Ableton Live 12.4.6 Suite, Remote Script 0.6.0, 프로토콜 3, 포트 8766.
- 명령 수: 364개(`command_specs.COMMAND_DESCRIPTORS`와 Typer 트리가 같다). Live 명령 297개, 오프라인 명령 67개.
- 쓰기·파괴 명령은 빈 스크래치 세트(`/private/tmp/livee2e/E2E Project/Base.als` 사본)에서 돌렸다. 사용자 세트는 먼저 저장하고, 끝난 뒤 `live-set open --unsaved discard --yes`로 다시 열었다.

## 게이트
| 게이트 | 결과 |
| --- | --- |
| `uv run python -m ableton_cli.dev_checks` (ruff check, ruff format --check, pytest) | 2052 passed, EXIT 0 |
| `cargo test --release` (`rust/app`) | 226 + 17 + 2 passed, EXIT 0 |
| 364개 전 명령 `--dry-run` / `--plan` | 350/350 통과. 나머지 14개(install-*, config init/set, plugins install/update/uninstall/sync, live-set *, completion)는 아래에서 따로 검증 |
| `doctor` | 11/11 PASS, 원격 명령 214/214 지원 |
| `ableton-cli-mcp` stdio | initialize, tools/list(298개), tools/call `song_info`, `tracks_list` 정상 |

## Live 명령 297개
| 상태 | 개수 |
| --- | --- |
| pass (실행 후 get으로 되읽어 확인) | 278 |
| expected-unsupported (`not_supported_by_live_api`, exit 2) | 10 |
| partial (일부 대상에서 INTERNAL_ERROR) | 5 |
| fail | 3 |
| dry-run only | 1 (`live-set restart`: Live 재시작은 사용자 규칙상 제외. `--yes` 없으면 exit 2 확인) |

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
6. `plugin-window open`: AUDynamicsProcessor(AUv2)에서 `already_open: true`를 반환하지만 화면에 플러그인 창이 없다(System Events 창 목록, `screenshot --window AUDynamics` 모두 없음). 렌치 체크박스 값만 보고 판단한다.
7. `plugin-window toggle --device AUDynamicsProcessor`: 위 상태에서 `INTERNAL_ERROR`(exit 20) "did not change state".
8. `live-menu to-midi drums|melody`: 오디오 클립(세션)에서 "Convert ... is not available for this selection"(exit 20). `view select --track --scene --clip` 후 `live-menu run Create "Convert Drums to New MIDI Track"`도 같았다. 메뉴가 회색이라 클립 선택이 Live 메뉴가 보는 선택이 되지 않는 것으로 보인다(원인 미확정).

## 문서 차이
- `skills/ableton-cli/SKILL.md`의 예시 `clip groove clear`, `mixer cue-routing set`, `scenes move`는 Live 12.4.6에서 항상 `not_supported_by_live_api`로 실패한다.
- `track panning set -0.25`처럼 음수 값은 옵션으로 해석된다. `track panning set --track-index 0 -- -0.25`처럼 `--`가 필요하다.
- `session watch --count N`은 변경이 N번 생겨야 끝난다. 변경이 없으면 끝나지 않는다(도움말대로).

## 부수 효과
- `session capture*`는 녹음 파일을 Live의 임시 프로젝트 폴더(`~/Music/Ableton/Live Recordings/...Temp Project`)에 남겼다.
- `device learn`은 `~/Library/Application Support/ableton-cli/device_profiles.json`을 대상으로 한다(이번 실행에서 바뀐 파라미터 없음).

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
9. `plugins install`, `plugins update`, `plugins uninstall`: Rust 빌드에 핸들러가 없다(`rust/app/src/commands.rs`는 `plugins list/sync/info`만 파싱한다). 어떤 인자든 usage 오류를 내고 JSON 봉투 없이 exit 2로 끝난다. `--plan`과 `--dry-run`에서도 같다. Python은 JSON 봉투로 답한다. 예: `--dry-run plugins uninstall nosuch`는 Python에서 exit 0 plan, Rust에서 exit 2.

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
| 상태 | 개수 |
| --- | --- |
| pass | 334 |
| expected-unsupported 또는 not-implemented | 17 |
| partial | 5 |
| fail | 6 |
| dry-run only | 2 |
