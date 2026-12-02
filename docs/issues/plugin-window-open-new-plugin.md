# plugin-window toggle: 새로 넣은 플러그인 창을 열지 못함

## 요약
방금 브라우저로 로드한 뒤 한 번도 열지 않은 플러그인은 `plugin-window toggle`로 창을 열 수 없다. `INTERNAL_ERROR: plug-in window for 'Melodyne' did not change state`가 반환된다. 같은 디바이스는 디바이스 타이틀바의 렌치 아이콘을 Computer Use로 누르면 열린다.

## 재현 환경
- macOS, Ableton Live 12.4.6 Suite
- ableton-cli 0.6.0 (58707ac)
- 대상: Melodyne 5 VST3 (Celemony)

## 재현 절차
1. `browser load`로 `query:Plugins#VST3:Celemony:Melodyne`를 오디오 트랙에 로드한다.
2. `view select`로 그 디바이스를 선택한다.
3. `ableton-cli --output json plugin-window toggle --device Melodyne`를 실행한다. → `open_before: false`, `open_after: false`, 위 오류.

## 관찰된 사실
- 오류 hint가 이미 "한 번도 연 적 없는 창은 렌치 아이콘으로 먼저 열라"고 안내한다. Command+Option+P가 기존 플러그인 창의 표시/숨김만 바꾸고 새 창은 만들지 않는 것으로 보인다.
- Live의 접근성 트리에 `TrackView.Device[N].TitleBar.PluginEdit` 체크박스("Show/Hide Plug-In Window")가 있다. 이것을 누르면 창이 바로 열렸다. N은 트랙 디바이스 체인의 인덱스다.

## 기대 동작
새로 로드한 플러그인도 `plugin-window toggle` 한 번으로 열린다.

## 할 일
- [x] 단축키 대신 `TrackView.Device[N].TitleBar.PluginEdit` 접근성 요소를 누르는 경로를 검토한다. → `plugin-window open --track-index T --device-index D` (실기 검증 전). 디바이스 이름 대신 트랙·디바이스 인덱스 셀렉터를 받을 수 있다.
- [ ] 경로를 바꾸지 않으면 `docs/computer-use/cli-gaps.md`에 "첫 열기는 렌치 아이콘"을 명시한다.
