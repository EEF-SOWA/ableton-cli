# Ableton Live 기능 지원표와 로드맵

현재 기준은 macOS와 Live 12다. 표의 CLI 지원은 저장소 문서에 근거한다. 실행 환경별 검증은 Live 버전·에디션, OS, Remote Script 버전, 플러그인 버전과 함께 기록한다. 이번 점검에서는 Live 12.4.6 Suite를 실행했다. `ping`과 `tracks list`는 `ABLETON_NOT_REACHABLE`로 종료됐고, 실행 후 `wait-ready`도 60초 내 연결하지 못했다.

| 기능 | 현재 경로 | 다음 검증 또는 작업 |
| --- | --- | --- |
| 연결·진단·일괄 실행 | `wait-ready`, `doctor`, `ping`, `batch` | 연결 복구, 실행 순서, 실패 보고 검증 |
| Live Set 생성·열기·저장·Undo/Redo | `song` 명령은 Live API 가용성에 의존. macOS의 `live-set`은 열기·저장에 GUI 사용 | 테스트용 Set 생성부터 다른 이름으로 저장하고 다시 열기까지 확인 |
| Transport·템포·박자·녹음 | `transport`, `song`, `session`, `arrangement record` | 지정 위치 재생, Session 캡처, Arrangement 녹음, Back to Arrangement 확인 |
| 트랙·그룹·씬 | `tracks`, `track`, `return-tracks`, `scenes`, macOS 그룹화 메뉴 | 그룹·리턴 생성, 삭제·씬 이동의 버전별 가용성 확인 |
| Session·Arrangement 편집 | `clip`, `scenes`, `arrangement` | 클립 배치·잘라내기·복제·루프, 로케이터, Follow Action 확인 |
| MIDI 편집·변환 | 클립 및 Arrangement 노트 편집, macOS 오디오→MIDI 메뉴 | 노트·벨로시티 작업, MIDI Tools·MPE 노출 범위 확인 |
| 오디오 편집 | 클립 속성, 트랜지언트·Groove 도구, Drum Rack 슬라이싱 | Warp·테이크 레인·컴핑의 지원 범위와 Live 버전 요구사항 확인 |
| 브라우저·라이브러리 | `browser search`, `browser load` 및 명령의 경로·항목 유형 필터 | 팩·프리셋·사용자 라이브러리 탐색과 설치 콘텐츠에 따른 차이 확인 |
| 디바이스·Rack·플러그인 | `device`, `synth`, `effect`; Configure·플러그인 프리셋·LFO 매핑은 오프라인 `set plugins`/`set modulator` | Rack 매크로·체인, 서드파티 파라미터 저장·복구 확인 |
| 믹서·라우팅·사이드체인 | `mixer`, 트랙 라우팅·Send, `master`; 문서상 디바이스 사이드체인은 Compressor 지원 | 리턴·Send 흐름과 다른 디바이스의 라우팅 가용성 확인 |
| 자동화·모듈레이션 | Session 클립 엔벌로프, 오프라인 `set automation write`, Arrangement GUI 플레이북 | Arrangement 실시간 API, 플러그인 자동화, Max for Live 매핑 확인 |
| Freeze·Bounce·렌더·내보내기 | macOS `live-menu`에 Freeze·Bounce. `song export`는 API 가용성에 의존 | 테스트용 Set의 Bounce와 최종 오디오 내보내기 검증 |
| 오프라인 Set·오디오 분석 | `set inspect/lint/diff`, 일부 `set` 편집, `audio` 분석 | 수정본을 새 파일로 열어 변경 확인. `audio stems split`은 현재 미구현 |
| 환경설정·MIDI 매핑·외부 장치 | CLI 설정·설치·진단. Live 환경설정, Push·Link·외부 MIDI 매핑은 기능별 확인 필요 | 에디션, 장치·라이선스 요구사항과 검증 가능한 조합 기록 |
| ARA2 | Live 13 공개 베타에 호스트 기능이 있음. CLI 노출 미확인. Live 12 Melodyne은 Transfer 사용 | 아래 ARA2 검증 절차 수행 |

현재 명령과 제한은 [README](../README.md), [스킬 명령 목록](../skills/ableton-cli/SKILL.md), [GUI 플레이북](computer-use/README.md), [CLI 제약 목록](computer-use/cli-gaps.md)을 참조한다.

## 우선순위 백로그

1. **P0 — 연결과 기본 제작 흐름.** 이번 `doctor`에서 설치된 Remote Script와 패키지의 차이가 감지됐다. Live의 Control Surface 선택과 스크립트 버전을 확인한 뒤 테스트용 Set으로 `wait-ready` → `doctor` → `tracks list`를 통과시킨다. MIDI 트랙 생성, 브라우저에서 악기 검색·로드, 노트 작성·재생, Arrangement 배치, 믹서 조정 순으로 실행하고 단계별 상태를 다시 읽는다. 작업 완료 기준은 명령 성공과 읽어 온 상태의 일치다.
2. **P1 — 녹음과 완성.** Arrangement 녹음, 자동화, 그룹·리턴, 사이드체인, 저장·내보내기 순으로 P0에서 막힌 작업을 해결한다. Live API 동작을 확인한 항목부터 기존 명령 구조로 구현한다. GUI 작업은 플레이북에 동작과 확인 방법을 기록한다.
3. **P1 — Live 13 베타와 ARA2 조사.** 베타에 접근 가능한 환경에서 아래 절차를 P0/P1과 병행할 수 있다. 설치한 빌드에서 재현 가능한 근거를 확보한 뒤 명령 범위를 정한다.
4. **P2 — 고급 편집·장치·Live 13 추가 기능.** Warp·Groove·컴핑, Rack 매크로, Max for Live, Push·MIDI 장치를 검증한다. Live 13의 Step Sequencer, Capture Automation, Contextual Browsing과 새 Rack 기능도 같은 기준으로 기능표에 추가한다. [Live 13 발표](https://www.ableton.com/en/blog/live-13-is-coming/)
5. **릴리스 검증.** 변경한 동작의 테스트와 JSON 계약 스냅샷, README, 스킬 예제를 맞춘다. Live 검증은 테스트용 Set을 사용하고 저장·재열기와 렌더는 결과 파일까지 확인한다. 청취와 외부 장치 확인 결과를 따로 기록한다.

## ARA2 검증

Ableton은 정식 출시를 2027년 초로 예고했다. 공개 베타 릴리스 노트에 Melodyne ARA 수정 사항이 있다. [Live 13 발표](https://www.ableton.com/en/blog/live-13-is-coming/) · [베타 릴리스 노트](https://www.ableton.com/en/release-notes/live-13-beta/)

1. Live 13 베타 빌드와 에디션, Remote Script 버전, Melodyne 버전·형식을 기록한다. 테스트용 Arrangement 오디오 클립에서 ARA 편집기를 열어 호스트 동작을 확인한다.
2. Remote Script에서 플러그인 검색, 클립 연결 상태 조회, 편집기 열기, 연결 해제를 각각 확인한다. 일반 플러그인 로드 성공과 ARA 클립 연결 성공을 별도로 검증한다. 확인된 API만 명령으로 노출하고, GUI에서 가능한 나머지 작업은 플레이북에 기록한다. 이미 노출한 명령을 실행 중인 Live API가 지원하지 않으면 기존 `not_supported_by_live_api` 규약을 적용한다.
3. 피치·타이밍을 편집한 뒤 이동·트림·복제와 테이크 레인 컴핑을 확인한다. 테스트용 Set을 저장하고 다시 열어 편집 유지 여부를 확인하고, 렌더 결과에 편집이 반영됐는지 청취한다. [Celemony의 Live 13 ARA 안내](https://services.celemony.com/en/live_13_ara)
4. Live 12는 Melodyne Transfer 절차를 기록한다. ARA2 지원 결과는 실제 검증한 Live 빌드와 플러그인 조합으로 표시한다. [Celemony의 Live 가이드](https://helpcenter.celemony.com/M5/doc/melodyneEditor5/en/M5tour_DAW_Live?env=live)
