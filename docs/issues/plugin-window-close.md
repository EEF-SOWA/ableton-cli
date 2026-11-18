# plugin-window toggle: 열린 창을 닫지 못함

## 요약
`ableton-cli plugin-window toggle --device Silk` 가 Silk 플러그인 창을 **여는 것**은 한 번 확인했지만, 이미 열린 창을 **닫지 못한다**. 여러 번 실행해도 창 상태가 바뀌지 않고 `INTERNAL_ERROR: plug-in window ... did not change state` 가 반환된다.

## 재현 환경
- macOS, Ableton Live 12 Suite
- ableton-cli d1bd7ac (feat(plugin-window): toggle a device plug-in window with Command+Option+P)
- 대상: Silk VST3 (`Silk/5-Audio` 창 제목)

## 재현 절차
1. Live 에서 Silk 디바이스가 올라간 트랙을 선택하고 디바이스를 선택 상태로 둔다.
2. `ableton-cli --output json plugin-window toggle --device Silk` 를 실행한다. → 창이 열린다 (확인됨).
3. 같은 명령을 다시 실행한다. → `open_before: true` 인데 `open_after: true` 로 남고 오류가 난다.
4. Escape 키를 먼저 보낸 뒤 Command+Option+P 를 보내도 동일하다.

## 관찰된 사실
- 창 목록(`list_onscreen_windows`)에 `Silk/5-Audio` (960x619) 가 계속 남아 있다.
- Live 는 실행 시점부터 전면에 있다 (`NSWorkspace.frontmostApplication` 확인).
- 키 이벤트는 `CGEventPost` 로 보내며, 열기 동작이 같은 경로로 성공했다.

## 가설 (미검증)
- 단축키가 선택된 디바이스 기준으로 동작하므로, 키 입력 시점의 선택 디바이스가 Silk 가 아닐 수 있다.
- 플러그인 창이 키 윈도우가 아니어서 Live 가 키를 무시할 수 있다.
- Command+Option+P 가 열기/닫기 토글이 아니라 포커스 이동일 수 있다.

## 기대 동작
열린 창이 있으면 같은 명령으로 닫히고, 결과의 `open_after` 가 `false` 가 된다.

## 할 일
- [ ] 키 입력 전후에 선택된 디바이스를 Remote Script 로 확인한다.
- [ ] 창 포커스 상태에 따라 토글 결과가 달라지는지 확인한다.
- [ ] 닫기 실패 시 원인 힌트를 명확히 하고, 실패 경로를 테스트로 고정한다.
