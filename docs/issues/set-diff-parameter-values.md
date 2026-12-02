# set diff: 디바이스 파라미터 값 변경을 보지 못함

## 요약
`set diff`는 트랙, 디바이스 목록, 플러그인 목록의 추가·삭제·변경만 비교한다. 같은 디바이스의 파라미터 값(EQ 밴드 게인, 컴프레서 threshold 등)이나 디바이스 on/off가 바뀌어도 차이로 나오지 않는다.

## 재현 환경
- ableton-cli 0.6.0 (58707ac)
- Live 12.4.6에서 저장한 .als 두 개

## 재현 절차
1. 세트를 복사해 둔다.
2. `device parameter set-display`로 EQ Eight 밴드 게인과 Compressor threshold를 바꾸고 `live-set save`로 저장한다.
3. `ableton-cli --output json set diff --from <복사본.als> --to <저장본.als>`를 실행한다. → 파라미터 변경이 나오지 않는다.

## 관찰된 사실
- `src/ableton_cli/liveset/diff.py`의 `_diffable`은 `inspect_live_set` 요약(version, song, tracks, return_tracks, scenes, locators, plugins)만 비교한다. 파라미터 값은 요약에 없다.
- 변경을 확인하려고 .als XML을 직접 풀어 읽어야 했다.

## 기대 동작
네이티브 디바이스의 파라미터 값 변경이 `changed` 항목으로 나온다. 최소한 디바이스 on/off와 사용자가 바꾼 파라미터의 이전 값과 이후 값을 보여준다.

## 할 일
- [ ] `set` 계열의 오프라인 파라미터 읽기 경로가 있는지 확인하고 diff에 연결한다.
- [ ] 출력이 커지지 않도록 파라미터 비교를 옵션으로 둘지 정한다. 출력 형식이 바뀌면 공개 계약 변경 절차를 따른다.
