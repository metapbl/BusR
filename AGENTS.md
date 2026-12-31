<!-- metarche -->
# BusR — 서울시내버스 운행기록 수집 프로그램

서울시 버스 노선(검색해서 여러 개 선택)의 출발·종료 시각을 서울시 API로 기록해 엑셀과 분석 탭을 만드는 데스크톱 프로그램. 파이썬 v1.24를 Rust로 옮기는 중. 자매 프로젝트 DBR(`../Daejin`, 대진여객판)의 Rust 코드를 복사해 시작했다. 자세한 것은 docs/PRD.md.

## 구조
- `Seoul_Bus_Drive_Recorder_v1_23.py` — 파이썬 원본, 동작의 기준. 주석의 【번호】로 위치를 찾는다
- `docs/` — PRD·진행·결정. 서울시 API 활용가이드 docx와 노선·정류소 xlsx
- `assets/` — 아이콘
- `crates/busr-core/` — 판정·저장·분석 (화면 없음, 자동 테스트 대상). DBR `dbr-core` 복사, 4f69d18까지 따라감 (D002, D022)
- `crates/busr/` — egui 화면과 실행 파일(`BusR.exe`, D030). DBR `dbr` 복사(4f69d18까지 따라감)를 서울판으로 바꾸는 중(계획 2). keyring `Seoul_Bus_Drive_Recorder`, ini `busr.ini`(실행 파일 폴더, D043)

## 명령
- 전체 테스트: `cargo test --workspace` · 빠른 확인: `cargo check -p busr-core` · 테스트 하나: `cargo test -p busr-core {이름 일부}`
- 끝 점검: `cargo clippy --workspace --all-targets --config 'build.warnings="deny"'` (`.metarche/hooks/finish.ps1`), 파일별 `rustfmt --check --edition 2024` (`check.ps1`)
- `cargo fmt`는 CRLF `.rs`를 LF로 다시 쓴다. 고친 파일을 CRLF로 되돌리고 `file`로 확인 (DBR R§4 T8)
- 먼저 묻고 실행: 의존성 추가, `cargo update`, `cargo clean`, `cargo build --release`, `cargo install`, 커밋, `git push`, 기록 엑셀 삭제·덮어쓰기

## 이 프로젝트 규칙
- 파이썬 `.py`는 CRLF다. `sed -i`로 고치지 말고 Edit 도구나 `newline=""`로 쓰고 `file`로 확인한다.
- 동작을 옮기거나 바꿀 때는 원본의 해당 【번호】를 먼저 읽는다. 문서에 없는 세부는 원본이 정의다.
- 작업을 시작하기 전에 `git -C ../Daejin log 4f69d18..HEAD`(마지막으로 살펴본 DBR 커밋)와 DBR의 해당 코드를 본다. 같은 기능은 DBR을 최대한 그대로 따른다. DBR에서 아직 해결되지 않은 것이면 진행하지 말고 사용자에게 보고해 정한다. (D019)
- DBR(`../Daejin`)은 읽기만 한다. 고치지 않는다. 가져온 결정은 `DBR D###`로 가리킨다.
- 분석 탭은 DBR 모양이고, 바퀴별 운행·휴식은 서울버스운행분석기 v1.0(`../서울버스운행분석기v1.0.py`)과 같아야 한다. 불법 판정은 운행 횟수·교대가 모두 입력된 노선만, DBR과 같은 규칙으로. (D020, D021)
- `_완료`는 덮어쓰지 않는다. 쓰기는 임시 이름에 쓴 뒤 이름 바꾸기. 인증키는 로그·파일·화면·오류 메시지(URL 포함)에 남기지 않는다. (D010 → DBR D014)
- 의존성 판은 DBR과 같게 둔다. 추가·`cargo update`는 먼저 묻는다.
- 주석과 문서는 최종 상태만 적는다.

## 문서 지도
- `docs/PRD.md` — 무엇을 왜 (승인됨)
- `docs/SECURITY_POLICY.md` — 데이터 등급·경계 (승인됨). 인증키·파일·네트워크 작업 전에 읽는다
- `docs/REFERENCE.md` — 근거·외부 사양·원본 번호 대응
- `docs/plans/` — 작업 계획(체크박스)
- `docs/PROGRESS.md` — 상태와 다음 단계
- `docs/discovery/DECISIONS.md` — 결정, `docs/discovery/OPEN.md` — 물을 것

## 작업 기록
- 커밋은 작업당 1개, 한국어 한 줄, main에서. 커밋·푸시 전에 묻는다.
- 새 결정은 DECISIONS에. 세션이 끝날 때 PROGRESS 머리를 고친다.
- 비밀 파일을 읽지 않는다: `.env`, `.env.*`, `*.pem`, `*.key`, `busr.ini`와 옛 이름 `Seoul_Bus_Config.ini`(dist 안 것 포함).
