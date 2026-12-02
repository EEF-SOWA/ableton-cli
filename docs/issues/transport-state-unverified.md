# transport play/stop: 상태 확인 실패를 성공으로 반환함

## 요약
Live가 과부하(CPU 140–213%)일 때 `transport play`와 `transport stop`이 실제 재생 상태와 다른 `is_playing`을 반환하면서 `ok: true`로 끝났다. 이어서 Remote Script 요청이 TIMEOUT으로 실패했다.

## 재현 환경
- macOS, Ableton Live 12.4.6 Suite, 120 BPM 아레인지먼트 세트
- ableton-cli 0.6.0 (58707ac), Remote Script 0.6.0, protocol 3
- 직전 상황: 오디오 트랙 체인 맨 앞에 Melodyne VST3를 넣고 Transfer를 켠 상태. 같은 시간에 Melodyne 단독 앱을 열었다 닫았고, 그 뒤 Live 상태바 샘플레이트가 48 kHz에서 44.1 kHz로 바뀌어 있었다.

## 관찰된 사실 (순서대로)
1. `transport play` → `ok: true`, `is_playing: true`.
2. 바로 뒤 `song info` → `is_playing: false`, `current_time`이 115.477에 멈춤.
3. `transport stop` → `ok: true`, `{"is_playing": true}`. 정지 요청이 재생 중 상태를 돌려줬다.
4. `track meter get` → 모든 값 0.
5. `ping`, `lom get application` → TIMEOUT. Computer Use의 스크린샷과 접근성 조회도 `-10005 timeoutReached`로 실패했다.
6. CPU가 213%인 상태에서도 몇십 초 뒤 `ping`이 다시 성공했다. 약 45분 뒤에는 `ping` rtt 550 ms, `song info`의 `current_time` 0.0, CPU 192%였다.

## 원인 후보
- `remote_script/AbletonCliRemote/live_backend_parts/song_transport.py`의 `_wait_for_transport_state`는 1초(`_TRANSPORT_STATE_TIMEOUT_SECONDS`) 안에 기대 상태가 안 되면 그때의 `is_playing`을 그대로 반환한다. `start_playback`과 `stop_playback`은 그 값을 오류 없이 돌려준다. 그래서 3번처럼 정지 실패가 `ok: true`로 보인다.
- 1번의 `is_playing: true` 뒤 2번에서 false가 된 것은 오디오 엔진이 샘플레이트 변경이나 과부하로 멈춘 것일 수 있다. 미검증.

## 기대 동작
- 기대 상태에 도달하지 못하면 `ok: false`와 명시적인 오류 코드, 원인 hint(오디오 엔진 정지, 과부하 등)를 반환한다.
- `transport play` 결과가 이후 `song info`와 모순되지 않는다.

## 할 일
- [ ] `_wait_for_transport_state` 타임아웃을 오류로 올리는 방안을 정한다. JSON 결과와 오류 코드가 바뀌므로 공개 계약 변경 절차를 따른다.
- [ ] 재생 중인데 `current_time`이 움직이지 않는 경우를 감지할지 검토한다.
- [ ] Live 오디오 엔진 상태와 샘플레이트를 `doctor`에서 보여줄 수 있는지 확인한다.
