# Live 12에서 레퍼런스 보컬 피치 곡선 맞추기

`MAIN VOX`의 목소리를 유지하면서 `REF VOX`의 피치에 접근하는 작업으로 해석했다. 두 파일이 같은 가사와 멜로디를 부른 드라이 보컬이라고 가정한다. 비브라토·슬라이드까지 자동으로 맞추려면 Revoice Pro 5가 가장 직접적인 후보이고, Melodyne 5 Studio는 Transfer와 시각 비교, 수동 수정에 적합하다.

## Live 12와 Melodyne

1. Arrangement View의 서로 다른 오디오 트랙에 두 보컬을 놓고 같은 가사의 시작점을 맞춘다.
2. 각 트랙의 첫 인서트에 Melodyne VST3를 넣는다. 재생 헤드를 구간 직전에 놓고 두 인스턴스에서 **Transfer**를 활성화한 뒤 Live에서 한 번 재생하고 끝에서 정지한다. 두 트랙에 분석된 노트가 나타나는지 확인한다. [Celemony Live 가이드](https://helpcenter.celemony.com/M5/doc/melodyneEditor5/en/M5tour_DAW_Live?env=live) · [Transfer 매뉴얼](https://helpcenter.celemony.com/M5/doc/melodyneStudio5/en/M5tour_TransferARA?env=live)
3. Studio에서 MAIN은 주황색 **Edit**, REF는 회색 **Reference**로 표시하고 **Show Pitch Curve**를 켠다. MAIN의 Pitch Center, Drift, Modulation 순서로 손본다. **Compare**로 MAIN의 수정 전후를 확인한다. 한 창에서 두 트랙을 겹치는 기능은 Studio 에디션에 있다. [멀티트랙 매뉴얼](https://helpcenter.celemony.com/M5/doc/melodyneStudio5/en/M5tour_Multitrack_2?env=dawsWithoutAra) · [에디션 비교](https://www.celemony.com/en/melodyne/melodyne-5-editions)

Reference는 비교 표시다. Melodyne의 노트 붙여넣기는 대상 노트를 복사한 소스 노트로 교체한다. MAIN 음색을 유지하면서 REF 피치 곡선을 자동으로 이식하는 Melodyne 기능은 공식 문서에서 확인하지 못했다. [노트 복사 매뉴얼](https://helpcenter.celemony.com/M5/doc/melodyneEssential5/en/M5tour_CopyingNotes?env=standAlone)

## 자동 매칭 비교

| 도구 | 흐름 | 비교 기준 |
| --- | --- | --- |
| Revoice Pro 5 | Live의 VST3 Link로 REF를 Guide, MAIN을 Dub로 보내고 Match의 Music 모드 사용 | Tuning은 장기 음정, Fit은 비브라토 같은 단기 변화. 각각 조절하고 Guide·Dub·Output 피치 표시로 비교 |
| VocAlign 7 Pro | MAIN에 VST3 인서트, REF를 Guide로 캡처해 SmartPitch 적용 | 타이밍과 피치를 함께 정렬하는 빠른 작업에 적합. Standard는 타이밍 정렬용. Ableton의 사이드체인 캡처 절차는 제조사의 v6 가이드에서 확인 |
| Melodyne 5 Studio | 두 트랙 Transfer 후 수동 비교·편집 | 문제 음절만 수정하거나 MAIN 표현을 선택적으로 유지하기 쉬움 |

[Revoice Live 가이드](https://www.synchroarts.com/manuals/RevoiceProV5/Manual/HTML/ableton-live.html) · [Match 설정](https://www.synchroarts.com/manuals/RevoiceProV5/Manual/HTML/adjusting-match-settings.html) · [피치 표시](https://www.synchroarts.com/manuals/RevoiceProV5/Manual/HTML/seeing-pitch-information.html) · [VocAlign 에디션 비교](https://www.synchroarts.com/vocalign) · [VocAlign 6 Ableton 가이드](https://www.synchroarts.com/video/vocalign-6-for-ableton-guide)

같은 한두 마디에서 MAIN 원본, Melodyne 수정본, 자동 매칭본을 같은 음량으로 비교한다. 같은 음절을 기준으로 맞춘 뒤 두 트랙 모두 유성음인 구간에서 F0 차이를 cents로 비교하고, 자음 타이밍과 슬라이드·비브라토·음색은 따로 들어본다. 연구에서도 피치 정확도와 청취 선호는 일치하지 않을 수 있었다. [레퍼런스 기반 보컬 보정 연구](https://arxiv.org/abs/2010.12196) · [CREPE F0 추정 연구](https://arxiv.org/abs/1802.06182)

## 조사 범위와 현재 상태

- 제조사 자료, 검색, 사용자 사례, 논문, 로컬 명령 및 실행 환경을 확인했다. 커뮤니티에서 동일한 입력으로 비교한 최신 결과는 확인하지 못했다. [사용자 사례](https://www.reddit.com/r/audioengineering/comments/1owl0z9/)
- 로컬에서 Live 12와 Melodyne 5.4.2 VST3/AU를 확인했다. 열린 Set은 Untitled였고 화면에 MAIN VOX·REF VOX 트랙이 없었다. Remote Script는 연결되지 않았다. Transfer와 실제 오디오 A/B를 하려면 두 트랙이 포함된 Set 또는 두 오디오 파일이 필요하다.
