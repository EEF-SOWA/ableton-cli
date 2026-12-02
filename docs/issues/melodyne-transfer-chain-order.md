# Melodyne Transfer: 체인 중간에 넣으면 약 1초만 받고 꺼짐

## 요약
Live 오디오 트랙에서 Melodyne VST3를 다른 플러그인 뒤(디바이스 인덱스 2)에 넣고 Transfer를 켜면, 재생해도 약 1초만 기록되고 Transfer가 스스로 꺼졌다. 같은 트랙에서 Melodyne을 인덱스 0으로 옮기자 재생 중에도 Transfer가 켜진 채 유지됐다. ableton-cli 버그라기보다 Live와 Melodyne의 동작이고, 보컬 튠 작업 문서와 Computer Use 플레이북에 남길 내용이다.

## 재현 환경
- macOS, Ableton Live 12.4.6 Suite, Melodyne 5 VST3
- ableton-cli 0.6.0 (58707ac)
- 트랙 체인: VocAlign(ARA 플러그인), RX 11, Melodyne 순서

## 재현 절차
1. `browser load`로 Melodyne을 로드하고 `device move`로 인덱스 2(VocAlign과 RX 뒤)에 둔다.
2. 렌치 아이콘으로 창을 열고 Transfer를 켠다.
3. `transport position set`으로 보컬 구간 앞에 두고 `transport play`로 약 3분 재생한 뒤 `transport stop`한다.

## 관찰된 사실
- 두 트랙 모두 Melodyne 시간 1:25.5–1:26.6 부근 약 1초만 기록됐다. Live 재생 시작 위치와 20–35초 어긋난 위치였다.
- 10초짜리 재시도에서는 작은 조각만 더 기록됐고 재생 중 Transfer 버튼이 꺼져 있었다. Melodyne 재생 커서는 Live 트랜스포트를 따라가지 않았다.
- Melodyne 플러그인 안에서 `Zoom All`이 파일 전체가 아니라 사이클 범위로 확대됐다.
- 인덱스 0으로 옮긴 뒤 Transfer는 켜진 채 유지됐지만, 그 직후 Live가 응답하지 않아 기록 결과는 확인하지 못했다. `transport-state-unverified.md` 참고.

## 할 일
- [ ] 인덱스 0 배치에서 Transfer 전체 구간 기록을 다시 확인한다.
- [ ] 확인되면 `docs/live12-vocal-pitch-match.md`와 `docs/computer-use/`에 "Melodyne은 체인 맨 앞"을 근거와 함께 적는다.
