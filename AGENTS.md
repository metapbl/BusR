<!-- metarche -->
# busr — 서울시내버스 운행기록 수집 프로그램

서울시 버스 노선(검색해서 여러 개 선택)의 출발·종료 시각을 서울시 API로 기록해 엑셀과 분석 탭을 만드는 데스크톱 프로그램. 파이썬 v1.23을 Rust로 옮길 준비 중. 자매 프로젝트 DBR(`../Daejin`, 대진여객판)의 Rust 코드를 복사해 시작한다. 자세한 것은 docs/PRD.md.

## 구조
- `Seoul_Bus_Drive_Recorder_v1_23.py` — 파이썬 원본, 동작의 기준. 주석의 【번호】로 위치를 찾는다
- `docs/` — PRD·진행·결정. 서울시 API 활용가이드 docx와 노선·정류소 xlsx
- `assets/` — 아이콘
- Rust 작업 공간(`crates/busr-core`, `crates/busr`)은 아직 없다. 만들 때 DBR의 구조를 따른다 (D002)

## 명령
- 아직 Rust 코드가 없다. 생기면 DBR `AGENTS.md`의 명령을 그대로 쓴다(`cargo test --workspace`, `cargo clippy --workspace --all-targets --config 'build.warnings="deny"'`).
- 먼저 묻고 실행: 의존성 추가, `cargo update`, `cargo clean`, `cargo build --release`, `cargo install`, 커밋, `git push`, 기록 엑셀 삭제·덮어쓰기

## 이 프로젝트 규칙
- 파이썬 `.py`는 CRLF다. `sed -i`로 고치지 말고 Edit 도구나 `newline=""`로 쓰고 `file`로 확인한다.
- 동작을 옮기거나 바꿀 때는 원본의 해당 【번호】를 먼저 읽는다. 문서에 없는 세부는 원본이 정의다.
- DBR(`../Daejin`)은 읽기만 한다. 고치지 않는다. 가져온 결정은 `DBR D###`로 가리킨다.
- 분석 탭은 서울버스운행분석기 v1.0(`../서울버스운행분석기v1.0.py`)과 셀 단위로 같아야 한다(정한 예외 말고). (D004)
- `_완료`는 덮어쓰지 않는다. 쓰기는 임시 이름에 쓴 뒤 이름 바꾸기. 인증키는 로그·파일·화면·오류 메시지(URL 포함)에 남기지 않는다. (D010 → DBR D014)
- PRD가 `Status: approved`가 되기 전에는 코드·뼈대·의존성 설치를 하지 않는다.
- 주석과 문서는 최종 상태만 적는다.

## 문서 지도
- `docs/PRD.md` — 무엇을 왜 (초안)
- `docs/PROGRESS.md` — 상태와 다음 단계
- `docs/discovery/DECISIONS.md` — 결정, `docs/discovery/OPEN.md` — 물을 것

## 작업 기록
- 커밋은 작업당 1개, 한국어 한 줄, main에서. 커밋·푸시 전에 묻는다.
- 새 결정은 DECISIONS에. 세션이 끝날 때 PROGRESS 머리를 고친다.
- 비밀 파일을 읽지 않는다: `.env`, `.env.*`, `*.pem`, `*.key`, `Seoul_Bus_Config.ini`(dist 안 것 포함).
